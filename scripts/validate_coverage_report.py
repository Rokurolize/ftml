#!/usr/bin/env python3

import argparse
import json
import posixpath
import re
import sys
import time
import xml.etree.ElementTree
from pathlib import Path, PurePosixPath

EXECUTABLE_EXTENSIONS = {
    ".c",
    ".cc",
    ".cjs",
    ".cpp",
    ".cts",
    ".go",
    ".h",
    ".hpp",
    ".java",
    ".js",
    ".jsx",
    ".mjs",
    ".mts",
    ".py",
    ".rb",
    ".rs",
    ".sh",
    ".svelte",
    ".ts",
    ".tsx",
}
EXCEPTION_KINDS = {"declarative", "generated", "non-executable", "target-gated"}
UNINSTRUMENTABLE_KINDS = {"generated", "target-gated"}
DRIVE_PREFIX = re.compile(r"^[A-Za-z]:")
RUST_VISIBILITY = r"(?:pub(?:\s*\(\s*[\w:\s]+\))?\s+)?"
RUST_CFG = r"#\[\s*cfg\s*\([^\]\"]*(?:\"[^\"]*\"[^\]\"]*)*\)\s*\]"
RUST_MODULE = RUST_VISIBILITY + r"mod\s+(?:r#)?\w+\s*"
RUST_DECLARATION = re.compile(
    r"\s+|//[^\n]*|/\*(?:[^*/]|/(?!\*)|\*(?!/))*\*/|"
    rf"{RUST_CFG}|{RUST_VISIBILITY}use\b[\w\s:#{{}},*]+;|{RUST_MODULE};|"
    rf"(?P<open_module>{RUST_MODULE}\{{)|(?P<close_module>\}})"
)


class FileCoverage:
    def __init__(self, path):
        self.path = path
        self.lines_found = 0
        self.lines_hit = 0
        self.branches_found = 0
        self.branches_hit = 0


class Validation:
    def __init__(self):
        self.errors = []
        self.warnings = []
        self.notes = []

    def error(self, kind, detail):
        self.errors.append({"kind": kind, "detail": detail})

    def warn(self, kind, detail):
        self.warnings.append({"kind": kind, "detail": detail})

    def note(self, detail):
        self.notes.append(detail)


def normalize_report_path(raw, repo_root_posix):
    path = raw.strip().replace("\\", "/")
    if not path:
        return None, "empty-path"
    if DRIVE_PREFIX.match(path):
        return None, "foreign-path"
    if path.startswith("/"):
        if path == repo_root_posix:
            return None, "foreign-path"
        prefix = repo_root_posix + "/"
        if not path.startswith(prefix):
            return None, "foreign-path"
        path = path[len(prefix):]
        normalized = posixpath.normpath(path)
    else:
        normalized = posixpath.normpath(path)
    if normalized == ".." or normalized.startswith("../") or normalized.startswith("/"):
        return None, "foreign-path"
    return normalized, None


def parse_lcov(text):
    files = {}
    current = None
    for raw_line in text.splitlines():
        line = raw_line.strip()
        if line.startswith("SF:"):
            current = FileCoverage(line[3:].strip())
            files[current.path] = current
        elif line.startswith("DA:"):
            if current is None:
                raise ValueError("DA record before any SF record")
            parts = line[3:].split(",")
            if len(parts) < 2:
                raise ValueError(f"malformed DA record: {line}")
            hits = int(parts[1])
            current.lines_found += 1
            if hits > 0:
                current.lines_hit += 1
        elif line.startswith("BRDA:"):
            if current is None:
                raise ValueError("BRDA record before any SF record")
            parts = line[5:].split(",")
            if len(parts) < 4:
                raise ValueError(f"malformed BRDA record: {line}")
            current.branches_found += 1
            if parts[3] not in ("-", "0"):
                current.branches_hit += 1
        elif line == "end_of_record":
            current = None
    return files


def parse_cobertura(text):
    root = xml.etree.ElementTree.fromstring(text)
    if root.tag != "coverage":
        raise ValueError(f"unexpected Cobertura root element: {root.tag}")
    files = {}
    for element in root.iter("class"):
        filename = element.get("filename")
        if not filename:
            continue
        coverage = FileCoverage(filename)
        lines_element = element.find("lines")
        if lines_element is not None:
            for line_element in lines_element.iter("line"):
                coverage.lines_found += 1
                if int(line_element.get("hits", "0")) > 0:
                    coverage.lines_hit += 1
                if line_element.get("branch") == "true":
                    coverage.branches_found += 1
        files[filename] = coverage
    return files


PARSERS = {"lcov": parse_lcov, "cobertura": parse_cobertura}


def glob_matches(pattern, path):
    regex = re.escape(pattern)
    regex = regex.replace(r"\*\*", ".*").replace(r"\*", "[^/]*").replace(r"\?", ".")
    return re.fullmatch(regex, path) is not None


def matching_exception(exceptions, path):
    for exception in exceptions:
        if glob_matches(exception["glob"], path):
            return exception
    return None


def exception_glob_is_scoped(pattern):
    segments = pattern.split("/")
    for index, segment in enumerate(segments):
        if segment == "**" and index == len(segments) - 1:
            continue
        if "*" in segment or "?" in segment:
            return False
    return True


def classify_path(path, lane, production_prefixes=None):
    for prefix in lane.get("test_only_prefixes", []):
        if path.startswith(prefix):
            return "test-only"
    for pattern in lane.get("test_only_globs", []):
        if glob_matches(pattern, path):
            return "test-only"
        if "/" not in pattern and glob_matches(pattern, path.rsplit("/", 1)[-1]):
            return "test-only"
    if production_prefixes is None:
        production_prefixes = lane.get("expected_path_prefixes", [])
    for prefix in production_prefixes:
        if path.startswith(prefix):
            return "production"
    return "unmapped"


def report_path_candidates(path, prefixes):
    candidates = [path]
    for prefix in prefixes:
        if path.startswith(prefix):
            relative = path[len(prefix):]
            for other in prefixes:
                if other != prefix:
                    candidates.append(other + relative)
            break
    return candidates


def check_source_on_disk(normalized, repo_root, validation, origin):
    candidate = repo_root / normalized
    if candidate.is_file():
        return True
    parent = candidate.parent
    if parent.is_dir():
        folded = normalized.rsplit("/", 1)[-1].casefold()
        for sibling in parent.iterdir():
            if sibling.name.casefold() == folded:
                validation.error(
                    "path-case-mismatch",
                    f"{origin}: report path {normalized} differs in case from on-disk {sibling.relative_to(repo_root).as_posix()}",
                )
                return False
    validation.error("missing-source", f"{origin}: reported source {normalized} is not present in the checkout")
    return False


def validate_report(report_path, lane, repo_root, repo_root_posix, validation, freshness):
    label = f"lane {lane['name']} report {report_path}"
    if not report_path.is_file():
        validation.error("missing-report", f"{label}: file does not exist")
        return None
    if freshness is not None:
        kind, floor = freshness
        mtime = report_path.stat().st_mtime
        if kind == "marker" and mtime < floor:
            validation.error("stale-report", f"{label}: report is older than the job start marker")
            return None
        if kind == "max-age" and time.time() - mtime > floor:
            validation.error("stale-report", f"{label}: report is older than the maximum age of {floor} seconds")
            return None
    raw_bytes = report_path.read_bytes()
    if not raw_bytes:
        validation.error("empty-report", f"{label}: file is zero bytes")
        return None
    text = raw_bytes.decode("utf-8", errors="replace")
    parser = PARSERS[lane["format"]]
    try:
        parsed = parser(text)
    except (ValueError, xml.etree.ElementTree.ParseError) as error:
        validation.error("unparseable-report", f"{label}: {error}")
        return None
    if not parsed:
        validation.error("unparseable-report", f"{label}: no file records found")
        return None
    files = {}
    for raw_path, coverage in parsed.items():
        normalized, problem = normalize_report_path(raw_path, repo_root_posix)
        if problem is not None:
            validation.error(problem, f"{label}: path {raw_path} is not inside this checkout")
            continue
        if normalized != raw_path.replace("\\", "/"):
            validation.note(f"{label}: normalized path {raw_path} to {normalized}")
        coverage.path = normalized
        files[normalized] = coverage
    return files


def validate_lane(lane, repo_root, repo_root_posix, validation, freshness, changed_files):
    report_files = {}
    for report_name in lane["reports"]:
        files = validate_report(repo_root / report_name, lane, repo_root, repo_root_posix, validation, freshness)
        if files:
            report_files.update(files)
    if not report_files:
        return None
    summary = {
        "lane": lane["name"],
        "reported_files": len(report_files),
        "production_files": 0,
        "production_lines_found": 0,
        "production_lines_hit": 0,
        "test_only_files": 0,
        "test_only_lines_found": 0,
        "test_only_lines_hit": 0,
        "unmapped_report_files": [],
        "zero_hit_files": [],
        "zero_hit_report": False,
    }
    for path, coverage in sorted(report_files.items()):
        classification = classify_path(path, lane)
        check_source_on_disk(path, repo_root, validation, f"lane {lane['name']}")
        if coverage.lines_found > 0 and coverage.lines_hit == 0:
            summary["zero_hit_files"].append(path)
        if classification == "production":
            summary["production_files"] += 1
            summary["production_lines_found"] += coverage.lines_found
            summary["production_lines_hit"] += coverage.lines_hit
        elif classification == "test-only":
            summary["test_only_files"] += 1
            summary["test_only_lines_found"] += coverage.lines_found
            summary["test_only_lines_hit"] += coverage.lines_hit
        else:
            summary["unmapped_report_files"].append(path)
    if summary["unmapped_report_files"]:
        validation.warn(
            "unmapped-report-files",
            f"lane {lane['name']}: {len(summary['unmapped_report_files'])} reported file(s) match no configured lane prefix and are counted here, not dropped: {', '.join(summary['unmapped_report_files'])}",
        )
    if summary["test_only_files"]:
        validation.warn(
            "test-only-contamination",
            f"lane {lane['name']}: {summary['test_only_files']} test-only file(s) with {summary['test_only_lines_found']} lines are inside the reported population; they are counted separately and left in the uploaded trend until a documented scope change removes them",
        )
    expected_prefixes = lane.get("expected_path_prefixes", [])
    if lane.get("expected_prefix_mode", "all") == "any":
        if expected_prefixes and not any(path.startswith(prefix) for prefix in expected_prefixes for path in report_files):
            validation.error(
                "missing-expected-path",
                f"lane {lane['name']}: no reported file under any expected prefix ({', '.join(expected_prefixes)})",
            )
    else:
        for prefix in expected_prefixes:
            if not any(path.startswith(prefix) for path in report_files):
                validation.error("missing-expected-path", f"lane {lane['name']}: no reported file under expected prefix {prefix}")
    measurable = [c for c in report_files.values() if c.lines_found > 0]
    summary["zero_hit_report"] = bool(measurable) and all(c.lines_hit == 0 for c in measurable)
    if changed_files is not None:
        reconcile_changed(lane, report_files, changed_files, repo_root, validation, summary)
    return summary


def is_rust_declaration_only(path):
    try:
        source = path.read_text(encoding="utf-8")
    except (OSError, UnicodeError):
        return False
    offset = depth = 0
    while offset < len(source):
        item = RUST_DECLARATION.match(source, offset)
        if item is None:
            return False
        if item.lastgroup == "open_module":
            depth += 1
        elif item.lastgroup == "close_module":
            depth -= 1
            if depth < 0:
                return False
        offset = item.end()
    return depth == 0


def reconcile_changed(lane, report_files, changed_files, repo_root, validation, summary):
    summary["changed_checked"] = 0
    summary["changed_test_only"] = 0
    summary["changed_out_of_scope"] = 0
    summary["changed_out_of_scope_files"] = []
    summary["changed_unmapped"] = []
    summary["changed_unmapped_nonexecutable"] = []
    summary["changed_excepted"] = []
    summary["changed_deleted"] = 0
    exceptions = lane.get("exceptions", [])
    changed_prefixes = lane.get("changed_path_prefixes", lane.get("expected_path_prefixes", []))
    declared_prefixes = list(lane.get("expected_path_prefixes", []))
    for prefix in changed_prefixes:
        if prefix not in declared_prefixes:
            declared_prefixes.append(prefix)
    for changed in changed_files:
        normalized, problem = normalize_report_path(changed, repo_root.as_posix())
        if problem is not None or normalized is None:
            validation.error("foreign-path", f"changed path {changed} is not inside this checkout")
            continue
        classification = classify_path(normalized, lane, changed_prefixes)
        if classification == "test-only":
            summary["changed_test_only"] += 1
            continue
        if classification != "production":
            summary["changed_out_of_scope"] += 1
            summary["changed_out_of_scope_files"].append(normalized)
            continue
        summary["changed_checked"] += 1
        if any(candidate in report_files for candidate in report_path_candidates(normalized, declared_prefixes)):
            continue
        source = repo_root / normalized
        if not source.is_file():
            summary["changed_deleted"] += 1
            continue
        exception = matching_exception(exceptions, normalized)
        if PurePosixPath(normalized).suffix in EXECUTABLE_EXTENSIONS:
            if (
                exception is not None
                and exception["kind"] in UNINSTRUMENTABLE_KINDS
                and exception_glob_is_scoped(exception["glob"])
            ):
                summary["changed_excepted"].append({"path": normalized, "kind": exception["kind"], "reason": exception["reason"]})
                continue
            if exception is not None:
                validation.error(
                    "exception-covers-executable",
                    f"lane {lane['name']}: exception {exception['glob']} cannot excuse executable source {normalized}; only a scoped generated or target-gated exception (literal path segments with an optional trailing **) can excuse an uninstrumentable file",
                )
                continue
            if (
                lane.get("allow_rust_declaration_only", False)
                and source.suffix == ".rs"
                and is_rust_declaration_only(source)
            ):
                summary["changed_excepted"].append({
                    "path": normalized,
                    "kind": "declaration-only",
                    "reason": "Rust source contains only imports, module declarations, or comments.",
                })
                continue
            summary["changed_unmapped"].append(normalized)
            validation.error(
                "unmapped-changed-file",
                f"lane {lane['name']}: changed executable source {normalized} is missing from the coverage report",
            )
        elif exception is not None:
            summary["changed_excepted"].append({"path": normalized, "kind": exception["kind"], "reason": exception["reason"]})
        else:
            summary["changed_unmapped_nonexecutable"].append(normalized)
            validation.warn(
                "unmapped-declarative-changed-file",
                f"lane {lane['name']}: changed non-executable source {normalized} is missing from the coverage report and carries no reviewed exception; it is counted here, not dropped",
            )


def load_config(path, validation):
    try:
        config = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        validation.error("invalid-config", f"{path}: {error}")
        return None
    for lane in config.get("lanes", []):
        for key in ("name", "reports", "format"):
            if key not in lane:
                validation.error("invalid-config", f"lane in {path} is missing required key {key}")
                return None
        if lane["format"] not in PARSERS:
            validation.error("invalid-config", f"lane {lane['name']}: unsupported format {lane['format']}")
            return None
        for exception in lane.get("exceptions", []):
            if exception.get("kind") not in EXCEPTION_KINDS or not exception.get("reason"):
                validation.error(
                    "invalid-config",
                    f"lane {lane['name']}: exception {exception.get('glob')} needs a kind in {sorted(EXCEPTION_KINDS)} and a recorded reason",
                )
                return None
        if lane.get("expected_prefix_mode", "all") not in ("all", "any"):
            validation.error("invalid-config", f"lane {lane['name']}: expected_prefix_mode must be all or any")
            return None
        if not isinstance(lane.get("test_only_globs", []), list):
            validation.error("invalid-config", f"lane {lane['name']}: test_only_globs must be a list of glob patterns")
            return None
        if "changed_path_prefixes" in lane and not isinstance(lane["changed_path_prefixes"], list):
            validation.error("invalid-config", f"lane {lane['name']}: changed_path_prefixes must be a list of path prefixes")
            return None
        if not isinstance(lane.get("allow_rust_declaration_only", False), bool):
            validation.error("invalid-config", f"lane {lane['name']}: allow_rust_declaration_only must be a boolean")
            return None
    return config


def main(argv=None):
    argument_parser = argparse.ArgumentParser(description="Validate coverage report contents before upload.")
    argument_parser.add_argument("--config", required=True, type=Path)
    argument_parser.add_argument("--repo-root", type=Path, default=Path.cwd())
    argument_parser.add_argument("--job-start-file", type=Path)
    argument_parser.add_argument("--max-age-seconds", type=float)
    argument_parser.add_argument("--changed-files", type=Path)
    argument_parser.add_argument("--json-out", type=Path)
    argument_parser.add_argument("--lane", action="append", dest="lanes")
    args = argument_parser.parse_args(argv)

    validation = Validation()
    repo_root = args.repo_root.resolve()
    repo_root_posix = repo_root.as_posix()
    config = load_config(args.config, validation)
    if config is None:
        for error in validation.errors:
            print(f"ERROR {error['kind']}: {error['detail']}", file=sys.stderr)
        return 2

    freshness = None
    if args.job_start_file is not None:
        if not args.job_start_file.is_file():
            print(f"ERROR missing-job-start-marker: {args.job_start_file} does not exist", file=sys.stderr)
            return 2
        freshness = ("marker", args.job_start_file.stat().st_mtime)
    elif args.max_age_seconds is not None:
        freshness = ("max-age", args.max_age_seconds)

    changed_files = None
    if args.changed_files is not None:
        changed_files = [line.strip() for line in args.changed_files.read_text(encoding="utf-8").splitlines() if line.strip()]

    lanes = config["lanes"]
    if args.lanes:
        known = {lane["name"] for lane in lanes}
        unknown = [name for name in args.lanes if name not in known]
        if unknown:
            print(f"ERROR invalid-config: unknown lane(s) requested: {', '.join(unknown)}", file=sys.stderr)
            return 2
        lanes = [lane for lane in lanes if lane["name"] in args.lanes]

    summaries = []
    for lane in lanes:
        summary = validate_lane(lane, repo_root, repo_root_posix, validation, freshness, changed_files)
        if summary is not None:
            summaries.append(summary)

    output = {
        "freshness": "not-checked" if freshness is None else freshness[0],
        "changed_files_supplied": changed_files is not None,
        "lanes": summaries,
        "warnings": validation.warnings,
        "notes": validation.notes,
        "errors": validation.errors,
    }
    for note in validation.notes:
        print(f"NOTE: {note}")
    for warning in validation.warnings:
        print(f"WARNING {warning['kind']}: {warning['detail']}")
    for summary in summaries:
        zero_hit = " zero-hit-report" if summary["zero_hit_report"] else ""
        print(
            f"lane {summary['lane']}: {summary['reported_files']} reported file(s), "
            f"{summary['production_files']} production ({summary['production_lines_hit']}/{summary['production_lines_found']} lines hit), "
            f"{summary['test_only_files']} test-only ({summary['test_only_lines_hit']}/{summary['test_only_lines_found']} lines hit), "
            f"{len(summary['zero_hit_files'])} zero-hit file(s){zero_hit}"
        )
    if args.json_out is not None:
        args.json_out.write_text(json.dumps(output, indent=2) + "\n", encoding="utf-8")
    if validation.errors:
        for error in validation.errors:
            print(f"ERROR {error['kind']}: {error['detail']}", file=sys.stderr)
        print(f"coverage report validation: {len(validation.errors)} error(s)", file=sys.stderr)
        return 1
    print("coverage report validation: ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
