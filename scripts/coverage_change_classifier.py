#!/usr/bin/env python3

import argparse
import json
import re
import sys
from pathlib import Path

SCHEMA = "coverage-change-classification/v1"
CONFIG_VERSION = 1
MEASURED = "measured"
OUT_OF_SCOPE = "out_of_scope"
EXPECTED_MISSING = "expected_missing"
LABELS = (MEASURED, OUT_OF_SCOPE, EXPECTED_MISSING)
CHANGE_EVENTS = ("pull_request", "merge_group", "push")
AUDIT_EVENTS = ("workflow_dispatch", "schedule")
STATUS_ALIASES = {
    "a": "added",
    "added": "added",
    "m": "modified",
    "modified": "modified",
    "changed": "modified",
    "d": "deleted",
    "deleted": "deleted",
    "removed": "deleted",
    "r": "renamed",
    "renamed": "renamed",
    "c": "copied",
    "copied": "copied",
    "t": "modified",
    "typechange": "modified",
}
LABEL_RANK = {OUT_OF_SCOPE: 0, MEASURED: 1, EXPECTED_MISSING: 2}


def normalize_status(raw):
    token = raw.strip().lower().rstrip("0123456789")
    if token in STATUS_ALIASES:
        return STATUS_ALIASES[token]
    raise ValueError(f"unknown change status: {raw!r}")


def _read_changes_nul(text):
    tokens = text.split("\0")
    if tokens and tokens[-1] == "":
        tokens.pop()
    changes = []
    index = 0
    while index < len(tokens):
        status = normalize_status(tokens[index])
        index += 1
        if status in ("renamed", "copied"):
            if index + 1 >= len(tokens):
                raise ValueError(f"a {status} entry needs the previous path and the new path")
            changes.append({"status": status, "path": tokens[index + 1], "previous_path": tokens[index]})
            index += 2
        else:
            if index >= len(tokens):
                raise ValueError("a change entry is missing its path")
            changes.append({"status": status, "path": tokens[index], "previous_path": None})
            index += 1
    return changes


def read_changes(path):
    raw = Path(path).read_bytes()
    if b"\0" in raw:
        return _read_changes_nul(raw.decode("utf-8", errors="replace"))
    changes = []
    for line_number, line in enumerate(raw.decode("utf-8", errors="replace").splitlines(), 1):
        if not line.strip():
            continue
        fields = line.split("\t")
        if len(fields) < 2:
            raise ValueError(f"{path}:{line_number}: expected tab-separated status and path")
        status = normalize_status(fields[0])
        if status in ("renamed", "copied"):
            if len(fields) < 3:
                raise ValueError(f"{path}:{line_number}: a {status} entry needs the previous path and the new path")
            changes.append({"status": status, "path": fields[2], "previous_path": fields[1]})
        else:
            changes.append({"status": status, "path": fields[1], "previous_path": None})
    return changes


def match_pattern(pattern, path):
    return _match_segments(pattern.split("/"), path.split("/"))


def _match_segments(pattern_parts, path_parts):
    if not pattern_parts:
        return not path_parts
    head, rest = pattern_parts[0], pattern_parts[1:]
    if head == "**":
        return any(_match_segments(rest, path_parts[skip:]) for skip in range(len(path_parts) + 1))
    if not path_parts:
        return False
    if not _segment_matches(head, path_parts[0]):
        return False
    return _match_segments(rest, path_parts[1:])


def _segment_matches(pattern_segment, path_segment):
    regex = re.escape(pattern_segment)
    regex = regex.replace(r"\*", "[^/]*").replace(r"\?", "[^/]")
    return re.fullmatch(regex, path_segment) is not None


def specificity(pattern):
    return sum(1 for char in pattern if char not in "*?")


def best_match(patterns, path):
    winner = None
    for pattern in patterns:
        if match_pattern(pattern, path):
            score = specificity(pattern)
            if winner is None or score > winner[0]:
                winner = (score, pattern)
    return winner[1] if winner else None


def _string_list(value, field):
    if not isinstance(value, list) or not all(isinstance(item, str) for item in value):
        raise ValueError(f"classifier config field {field} must be an array of strings")
    return list(value)


class Classifier:
    def __init__(self, config):
        if not isinstance(config, dict):
            raise ValueError("classifier config must be a JSON object")
        if config.get("version") != CONFIG_VERSION:
            raise ValueError(f"unsupported classifier config version: {config.get('version')!r}")
        self.config = config
        self.repository = config.get("repository", "")
        self.policy_paths = _string_list(config.get("policy_paths", []), "policy_paths")
        self.codecov_flags = _string_list(config.get("codecov_flags", []), "codecov_flags")
        for field in ("lanes", "out_of_scope", "unmeasured"):
            if not isinstance(config.get(field, []), list):
                raise ValueError(f"classifier config field {field} must be an array")
        self.lanes = list(config.get("lanes", []))
        self.exclusions = list(config.get("out_of_scope", []))
        self.unmeasured = list(config.get("unmeasured", []))
        for lane in self.lanes:
            if not isinstance(lane, dict) or not isinstance(lane.get("id"), str):
                raise ValueError("classifier config lanes must be objects with a string id")
            for field in ("paths", "shared_inputs", "workflows"):
                if field in lane:
                    _string_list(lane[field], f"lane {lane['id']} {field}")
        for rule in self.exclusions + self.unmeasured:
            if not isinstance(rule, dict):
                raise ValueError("classifier config out_of_scope and unmeasured entries must be objects")
            _string_list(rule.get("paths", []), "out_of_scope or unmeasured paths")
        lane_ids = [lane["id"] for lane in self.lanes]
        if len(set(lane_ids)) != len(lane_ids):
            raise ValueError("classifier config lane ids must be unique")

    def classify_path(self, path):
        policy = best_match(self.policy_paths, path)
        if policy is not None:
            return {"label": OUT_OF_SCOPE, "lane": None, "kind": "policy", "pattern": policy, "expected_lanes": [],
                    "reason": "coverage policy path; the proposed policy is validated as data and no instrumentation is expected for the path itself"}
        candidates = []
        for lane in self.lanes:
            pattern = best_match(lane.get("paths", []), path)
            if pattern is not None:
                candidates.append((specificity(pattern), 3, "lane", lane, pattern))
            pattern = best_match(lane.get("shared_inputs", []), path)
            if pattern is not None:
                candidates.append((specificity(pattern), 2, "shared_input", lane, pattern))
        for rule in self.unmeasured:
            pattern = best_match(rule.get("paths", []), path)
            if pattern is not None:
                candidates.append((specificity(pattern), 1, "unmeasured", rule, pattern))
        for rule in self.exclusions:
            pattern = best_match(rule.get("paths", []), path)
            if pattern is not None:
                candidates.append((specificity(pattern), 0, "exclusion", rule, pattern))
        if not candidates:
            return {"label": EXPECTED_MISSING, "lane": None, "kind": "unclaimed", "pattern": None, "expected_lanes": [],
                    "reason": "no lane, shared-input claim, or declared exclusion matches this path, so a change here would land without any measurement expectation"}
        winner = max(candidates, key=lambda candidate: (candidate[0], candidate[1]))
        _, _, kind, owner, pattern = winner
        expected_lanes = []
        if kind in ("lane", "shared_input"):
            expected_lanes = [candidate[3]["id"] for candidate in candidates if candidate[2] in ("lane", "shared_input") and (candidate[0], candidate[1]) == (winner[0], winner[1])]
        if kind == "lane":
            return {"label": MEASURED, "lane": owner["id"], "kind": kind, "pattern": pattern, "expected_lanes": expected_lanes,
                    "reason": f"production path claimed by lane {owner['id']}"}
        if kind == "shared_input":
            return {"label": MEASURED, "lane": owner["id"], "kind": kind, "pattern": pattern, "expected_lanes": expected_lanes,
                    "reason": f"shared input claimed by lane {owner['id']}; the lane must re-measure even though its own paths did not change"}
        if kind == "unmeasured":
            return {"label": EXPECTED_MISSING, "lane": None, "kind": kind, "pattern": pattern, "expected_lanes": [],
                    "reason": owner.get("reason", "declared as production code with no coverage lane in the classifier config")}
        return {"label": OUT_OF_SCOPE, "lane": None, "kind": kind, "pattern": pattern, "expected_lanes": [],
                "reason": owner.get("reason", "declared out of scope in the classifier config")}

    def classify_change(self, change):
        status = change["status"]
        path = change["path"]
        previous = change.get("previous_path")
        if status in ("renamed", "copied") and previous:
            old = self.classify_path(previous)
            new = self.classify_path(path)
            label = old["label"] if LABEL_RANK[old["label"]] >= LABEL_RANK[new["label"]] else new["label"]
            return {"path": path, "previous_path": previous, "status": status, "label": label,
                    "lane": new["lane"] or old["lane"],
                    "expected_lanes": sorted(set(old["expected_lanes"]) | set(new["expected_lanes"])),
                    "reasons": [f"previous path {previous}: {old['reason']}", f"new path {path}: {new['reason']}"]}
        hit = self.classify_path(path)
        reasons = [hit["reason"]]
        if status == "deleted":
            reasons.append("deletion of a path still classifies by the path's former location, because removing measured code changes the population the lane reports")
        return {"path": path, "previous_path": previous, "status": status, "label": hit["label"],
                "lane": hit["lane"], "expected_lanes": hit["expected_lanes"], "reasons": reasons}

    def classify(self, event, changes, base_sha=None, head_sha=None, policy=None):
        records = [self.classify_change(change) for change in changes]
        expected_lane_ids = set()
        for record in records:
            expected_lane_ids.update(record["expected_lanes"])
        lane_summaries = []
        for lane in self.lanes:
            measured_files = [record["path"] for record in records if record["lane"] == lane["id"] and record["label"] == MEASURED]
            lane_summaries.append({"id": lane["id"], "expected": lane["id"] in expected_lane_ids, "measured_files": measured_files})
        policy_changed = any(self.classify_path(record["path"])["kind"] == "policy" or (record["previous_path"] and self.classify_path(record["previous_path"])["kind"] == "policy") for record in records)
        if policy_changed:
            for summary in lane_summaries:
                summary["expected"] = True
                summary["policy_affected"] = True
        missing = [record["path"] for record in records if record["label"] == EXPECTED_MISSING]
        policy_errors = list((policy or {}).get("errors", []))
        failed = bool(missing) or bool(policy_errors)
        if records:
            change_label = MEASURED if any(record["label"] == MEASURED for record in records) else OUT_OF_SCOPE
            if missing:
                change_label = EXPECTED_MISSING
        else:
            change_label = None
        return {
            "schema": SCHEMA,
            "repository": self.repository,
            "event": event,
            "mode": "changes" if event in CHANGE_EVENTS else "audit",
            "base_sha": base_sha,
            "head_sha": head_sha,
            "files": records,
            "lanes": lane_summaries,
            "policy": {"changed": policy_changed, "validated": bool(policy), "errors": policy_errors},
            "verdict": {"result": "fail" if failed else "pass", "change_label": change_label, "expected_missing": missing},
        }


def _yaml_entries(text):
    entries = []
    for raw in text.splitlines():
        stripped = raw.strip()
        if not stripped or stripped.startswith("#"):
            continue
        indent = len(raw) - len(raw.lstrip(" "))
        entries.append((indent, stripped))
    return entries


def _yaml_key_value(stripped):
    match = re.fullmatch(r"(?:\"([^\"]+)\"|'([^']+)'|([A-Za-z0-9_.\-]+))\s*:\s*(.*)", stripped)
    if match is None:
        return None, None
    return match.group(1) or match.group(2) or match.group(3), match.group(4)


def _yaml_scalar(value):
    value = value.strip()
    if value.startswith('"'):
        end = value.find('"', 1)
        return value[1:end] if end > 0 else value.strip('"')
    if value.startswith("'"):
        end = value.find("'", 1)
        return value[1:end] if end > 0 else value.strip("'")
    comment = value.find(" #")
    if comment >= 0:
        value = value[:comment]
    return value.strip()


def _yaml_paths(entries):
    stack = []
    paths = []
    for indent, stripped in entries:
        key, value = _yaml_key_value(stripped)
        while stack and stack[-1][0] >= indent:
            stack.pop()
        paths.append(([name for _, name in stack], key, value))
        if key is not None and not value:
            stack.append((indent, key))
    return paths


def codecov_patch_target(text):
    for path, key, value in _yaml_paths(_yaml_entries(text)):
        if key == "target" and len(path) >= 3 and path[:3] == ["coverage", "status", "patch"]:
            return _yaml_scalar(value)
    return None


def codecov_flag_names(text):
    entries = _yaml_entries(text)
    names = []
    flags_indent = None
    child_indent = None
    for indent, stripped in entries:
        if flags_indent is None:
            key, value = _yaml_key_value(stripped)
            if indent == 0 and key == "flags" and not value:
                flags_indent = indent
            continue
        if indent <= flags_indent:
            break
        if child_indent is None:
            child_indent = indent
        if indent == child_indent:
            key, _ = _yaml_key_value(stripped)
            if key is not None:
                names.append(key)
    return names


def policy_errors(config, policy_root):
    errors = []
    root = Path(policy_root)
    try:
        classifier = Classifier(config)
    except (ValueError, KeyError, TypeError) as error:
        return [f"classifier config: {error}"]
    for lane in classifier.lanes:
        if lane.get("kind", "measured") == "measured":
            if not lane.get("paths"):
                errors.append(f"lane {lane['id']}: a measured lane must claim at least one path pattern")
            if not lane.get("workflows"):
                errors.append(f"lane {lane['id']}: a measured lane must name the workflow that produces its measurement")
        for workflow in lane.get("workflows", []):
            if not (root / workflow).is_file():
                errors.append(f"lane {lane['id']}: workflow {workflow} does not exist in the policy root")
    codecov_path = root / "codecov.yml"
    if not codecov_path.is_file():
        errors.append("codecov.yml: missing from the policy root")
        return errors
    text = codecov_path.read_text(encoding="utf-8", errors="replace")
    target = codecov_patch_target(text)
    if target is None:
        errors.append("codecov.yml: no patch status target found, so the patch gate the policy relies on is not defined")
    elif target != "auto" and not re.fullmatch(r"\d+(\.\d+)?%", target):
        errors.append(f"codecov.yml: patch target {target!r} is neither a percentage nor auto")
    defined_flags = set(codecov_flag_names(text))
    for flag in classifier.codecov_flags:
        if flag not in defined_flags:
            errors.append(f"codecov.yml: classifier config expects flag {flag!r} but the policy does not define it")
    return errors


def load_config(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def proposed_config_errors(proposed_path, policy_root):
    path = Path(proposed_path)
    if not path.is_file():
        return [f"classifier config: proposed config {proposed_path} is missing from the policy root, so the change cannot be validated as proposed"]
    try:
        proposed = json.loads(path.read_text(encoding="utf-8"))
    except ValueError as error:
        return [f"classifier config: proposed config {proposed_path} is not valid JSON: {error}"]
    if not isinstance(proposed, dict):
        return [f"classifier config: proposed config {proposed_path} is not a JSON object"]
    return policy_errors(proposed, policy_root)


def print_summary(result):
    print(f"repository: {result['repository']}")
    print(f"event: {result['event']} (mode: {result['mode']})")
    for record in result["files"]:
        origin = f" (from {record['previous_path']})" if record["previous_path"] else ""
        lane = f" lane={record['lane']}" if record["lane"] else ""
        print(f"{record['label']}: {record['status']} {record['path']}{origin}{lane}")
        for reason in record["reasons"]:
            print(f"  - {reason}")
    for lane in result["lanes"]:
        state = "expected" if lane["expected"] else "not expected"
        print(f"lane {lane['id']}: {state} ({len(lane['measured_files'])} measured file(s))")
    policy = result["policy"]
    if policy["changed"]:
        print(f"policy: changed, validated={policy['validated']}")
    for error in policy["errors"]:
        print(f"policy error: {error}")
    verdict = result["verdict"]
    print(f"verdict: {verdict['result']} (change label: {verdict['change_label']})")


def main(argv=None):
    parser = argparse.ArgumentParser(prog="coverage_change_classifier")
    subparsers = parser.add_subparsers(dest="command", required=True)

    classify_parser = subparsers.add_parser("classify")
    classify_parser.add_argument("--config", required=True)
    classify_parser.add_argument("--event", required=True, choices=CHANGE_EVENTS + AUDIT_EVENTS)
    classify_parser.add_argument("--changes-file")
    classify_parser.add_argument("--policy-root")
    classify_parser.add_argument("--proposed-config")
    classify_parser.add_argument("--base-sha")
    classify_parser.add_argument("--head-sha")
    classify_parser.add_argument("--out")

    policy_parser = subparsers.add_parser("validate-policy")
    policy_parser.add_argument("--config", required=True)
    policy_parser.add_argument("--policy-root", required=True)
    policy_parser.add_argument("--proposed-config")

    args = parser.parse_args(argv)
    try:
        config = load_config(args.config)
        classifier = Classifier(config)
    except (OSError, ValueError, KeyError) as error:
        print(f"classifier config error: {error}", file=sys.stderr)
        return 2

    if args.command == "validate-policy":
        errors = policy_errors(config, args.policy_root)
        if args.proposed_config:
            for error in proposed_config_errors(args.proposed_config, args.policy_root):
                if error not in errors:
                    errors.append(error)
        for error in errors:
            print(error, file=sys.stderr)
        print(f"policy validation: {'ok' if not errors else str(len(errors)) + ' error(s)'}")
        return 1 if errors else 0

    changes = []
    if args.event in CHANGE_EVENTS:
        if not args.changes_file:
            print("classify: --changes-file is required for change events", file=sys.stderr)
            return 2
        try:
            changes = read_changes(args.changes_file)
        except (OSError, ValueError) as error:
            print(f"classify: {error}", file=sys.stderr)
            return 2
    policy = None
    policy_changed = any(classifier.classify_path(change["path"])["kind"] == "policy" or (change.get("previous_path") and classifier.classify_path(change["previous_path"])["kind"] == "policy") for change in changes)
    if args.policy_root and (policy_changed or args.event in AUDIT_EVENTS):
        errors = policy_errors(config, args.policy_root)
        if args.proposed_config:
            for error in proposed_config_errors(args.proposed_config, args.policy_root):
                if error not in errors:
                    errors.append(error)
        policy = {"errors": errors}
    result = classifier.classify(args.event, changes, base_sha=args.base_sha, head_sha=args.head_sha, policy=policy)
    print_summary(result)
    if args.out:
        Path(args.out).write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    return 0 if result["verdict"]["result"] == "pass" else 1


if __name__ == "__main__":
    sys.exit(main())
