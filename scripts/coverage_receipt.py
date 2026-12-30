#!/usr/bin/env python3
import argparse
import hashlib
import json
import os
import shutil
import sys
import time
import urllib.error
import urllib.request
import xml.etree.ElementTree as ET
from datetime import datetime, timezone
from pathlib import Path

SCHEMA = "coverage-artifact-manifest/v1"
MAX_FILE_BYTES = 32 * 1024 * 1024
MAX_LANE_BYTES = 64 * 1024 * 1024


def utc_now():
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def sha256_of(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def parse_lcov(path):
    counts = {"files": 0, "lines_found": 0, "lines_hit": 0, "branches_found": 0, "branches_hit": 0}
    with open(path, "r", encoding="utf-8", errors="replace") as handle:
        for raw in handle:
            line = raw.strip()
            if line.startswith("SF:"):
                counts["files"] += 1
            elif line.startswith("LF:"):
                counts["lines_found"] += int(line[3:] or 0)
            elif line.startswith("LH:"):
                counts["lines_hit"] += int(line[3:] or 0)
            elif line.startswith("BRF:"):
                counts["branches_found"] += int(line[4:] or 0)
            elif line.startswith("BRH:"):
                counts["branches_hit"] += int(line[4:] or 0)
    return counts


def parse_cobertura(path):
    root = ET.parse(path).getroot()

    def attr_int(name):
        value = root.get(name)
        return int(float(value)) if value else 0

    counts = {
        "files": len(root.findall(".//class")),
        "lines_found": attr_int("lines-valid"),
        "lines_hit": attr_int("lines-covered"),
        "branches_found": attr_int("branches-valid"),
        "branches_hit": attr_int("branches-covered"),
    }
    if counts["lines_found"] == 0:
        line_elements = root.findall(".//line")
        counts["lines_found"] = len(line_elements)
        counts["lines_hit"] = sum(1 for element in line_elements if int(element.get("hits", "0")) > 0)
    return counts


PARSERS = {"lcov": parse_lcov, "cobertura": parse_cobertura}


def parse_codecov_ignore(path):
    entries = []
    if not path:
        return entries
    in_ignore = False
    for raw in Path(path).read_text(encoding="utf-8").splitlines():
        stripped = raw.strip()
        if not stripped or stripped.startswith("#"):
            continue
        if not raw[0].isspace():
            in_ignore = stripped == "ignore:"
            continue
        if in_ignore and stripped.startswith("- "):
            value = stripped[2:].split("#", 1)[0].strip().strip("'\"")
            if value:
                entries.append(value)
    return entries


def canonical_counts(data):
    usable = [entry for entry in data.get("reports", []) if entry.get("present") and entry.get("parse_ok") and entry.get("counts")]
    for fmt in ("lcov", "cobertura"):
        for entry in usable:
            if entry.get("format") == fmt:
                return entry["counts"]
    return usable[0]["counts"] if usable else None


def run_url_from_env():
    server = os.environ.get("GITHUB_SERVER_URL", "https://github.com")
    repo = os.environ.get("GITHUB_REPOSITORY", "")
    run_id = os.environ.get("GITHUB_RUN_ID", "")
    if repo and run_id:
        return f"{server}/{repo}/actions/runs/{run_id}"
    return ""


def stage(args):
    out_lane = Path(args.out) / args.lane
    out_lane.mkdir(parents=True, exist_ok=True)
    reports = []
    staged_total = 0
    for spec in args.report or []:
        raw_path, _, fmt = spec.rpartition(":")
        entry = {
            "path": raw_path,
            "format": fmt,
            "present": False,
            "bytes": 0,
            "sha256": "",
            "parse_ok": False,
            "parse_error": "",
            "counts": None,
            "empty": False,
            "staged": False,
            "staged_as": "",
            "stage_note": "",
        }
        source = Path(raw_path)
        if source.is_file():
            entry["present"] = True
            entry["bytes"] = source.stat().st_size
            entry["sha256"] = sha256_of(source)
            parser = PARSERS.get(fmt)
            if parser is None:
                entry["parse_error"] = f"no parser for format {fmt}"
            else:
                try:
                    entry["counts"] = parser(source)
                    entry["parse_ok"] = True
                    entry["empty"] = entry["counts"]["files"] == 0
                except Exception as error:
                    entry["parse_error"] = f"{type(error).__name__}: {error}"
            if entry["bytes"] > MAX_FILE_BYTES:
                entry["stage_note"] = f"not staged: {entry['bytes']} bytes exceeds the {MAX_FILE_BYTES} byte per-file bound"
            elif staged_total + entry["bytes"] > MAX_LANE_BYTES:
                entry["stage_note"] = f"not staged: lane total would exceed the {MAX_LANE_BYTES} byte bound"
            else:
                target = out_lane / source.name
                shutil.copyfile(source, target)
                entry["staged"] = True
                entry["staged_as"] = f"{args.lane}/{source.name}"
                staged_total += entry["bytes"]
                if entry["stage_note"] == "":
                    entry["stage_note"] = "staged"
            if not entry["staged"]:
                note = out_lane / f"{source.name}.not-staged.txt"
                note.write_text(entry["stage_note"] + "\n", encoding="utf-8")
        reports.append(entry)
    receipt = {
        "schema": SCHEMA,
        "repository": os.environ.get("GITHUB_REPOSITORY", ""),
        "event": os.environ.get("GITHUB_EVENT_NAME", ""),
        "ref": os.environ.get("GITHUB_REF", ""),
        "lane": args.lane,
        "checkout_sha": args.checkout_sha,
        "event_sha": args.event_sha,
        "base_sha": args.base_sha,
        "pr_number": args.pr_number,
        "run_id": os.environ.get("GITHUB_RUN_ID", ""),
        "run_attempt": os.environ.get("GITHUB_RUN_ATTEMPT", ""),
        "run_url": run_url_from_env(),
        "generated_at": utc_now(),
        "uploader": {"outcome": args.uploader_outcome, "conclusion": args.uploader_conclusion},
        "reports": reports,
    }
    (out_lane / "receipt.json").write_text(json.dumps(receipt, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    summary = lane_summary(receipt)
    (out_lane / "summary.md").write_text(summary, encoding="utf-8")
    step_summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if step_summary:
        with open(step_summary, "a", encoding="utf-8") as handle:
            handle.write(summary)
    print(summary)
    return 0


def payload_state(entry):
    if not entry["present"]:
        return "missing (not produced)"
    if not entry["parse_ok"]:
        return f"unverified (parse failed: {entry['parse_error']})"
    if entry["empty"]:
        return "verified, empty (zero source files in report)"
    return "verified (parsed; counts in receipt)"


def lane_summary(receipt):
    lines = []
    lines.append(f"## Coverage artifacts: {receipt['lane']}")
    lines.append("")
    lines.append(f"- Run: {receipt['run_url']}")
    lines.append(f"- Checkout SHA: `{receipt['checkout_sha']}`")
    lines.append(f"- Event SHA: `{receipt['event_sha']}`")
    if receipt["base_sha"]:
        lines.append(f"- Base SHA: `{receipt['base_sha']}`")
    if receipt["pr_number"]:
        lines.append(f"- Pull request: #{receipt['pr_number']}")
    lines.append(f"- Event: {receipt['event']} on {receipt['ref']}")
    lines.append("")
    lines.append("| Report | Format | Bytes | SHA-256 | Files | Lines hit/found | Branches hit/found | Staged |")
    lines.append("| --- | --- | --- | --- | --- | --- | --- | --- |")
    for entry in receipt["reports"]:
        counts = entry["counts"] or {"files": 0, "lines_found": 0, "lines_hit": 0, "branches_found": 0, "branches_hit": 0}
        digest = entry["sha256"][:16] if entry["sha256"] else ""
        lines.append(
            f"| {entry['path']} | {entry['format']} | {entry['bytes']} | {digest} | {counts['files']} | "
            f"{counts['lines_hit']}/{counts['lines_found']} | {counts['branches_hit']}/{counts['branches_found']} | "
            f"{'yes' if entry['staged'] else 'no'} |"
        )
    lines.append("")
    lines.append("### Four states (kept separate on purpose)")
    lines.append("")
    for entry in receipt["reports"]:
        lines.append(f"- Payload verification for {entry['path']}: {payload_state(entry)}")
    uploader = receipt["uploader"]
    lines.append(f"- Uploader process status: outcome `{uploader['outcome']}`, conclusion `{uploader['conclusion']}` (a finished uploader step is not proof that Codecov ingested the report)")
    lines.append("- Ingested report (Codecov): not observable from inside the producing job; the workflow-level coverage review summary records the post-run Codecov API observation")
    lines.append("- GitHub status (Codecov checks): not observable from inside the producing job; the workflow-level coverage review summary records the post-run combined-status observation")
    lines.append("")
    return "\n".join(lines)


def http_get_json(url, token=""):
    request = urllib.request.Request(url, headers={"User-Agent": "coverage-receipt-review", "Accept": "application/json"})
    if token:
        request.add_header("Authorization", f"Bearer {token}")
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            return response.status, json.loads(response.read().decode("utf-8"))
    except urllib.error.HTTPError as error:
        return error.code, None
    except Exception:
        return 0, None


def query_codecov_totals(owner, repo, sha, flag):
    suffix = f"&flag={flag}" if flag else ""
    url = f"https://api.codecov.io/api/v2/github/{owner}/repos/{repo}/totals/?sha={sha}{suffix}"
    return http_get_json(url)


def query_codecov_uploads(owner, repo, sha):
    url = f"https://api.codecov.io/api/v2/github/{owner}/repos/{repo}/commits/{sha}/uploads/"
    return http_get_json(url)


def run_upload_for_lane(uploads, run_url, flag):
    for upload in uploads:
        if upload.get("build_url", "") != run_url:
            continue
        upload_flags = upload.get("flags") or []
        if flag:
            if flag not in upload_flags:
                continue
        elif upload_flags:
            continue
        totals = upload.get("totals") or {}
        if "files" in totals and "lines" in totals:
            return upload
    return None


def query_github_status(owner, repo, sha, token):
    url = f"https://api.github.com/repos/{owner}/{repo}/commits/{sha}/status"
    status, payload = http_get_json(url, token)
    if payload is None:
        return status, []
    contexts = [
        {"context": item.get("context", ""), "state": item.get("state", "")}
        for item in payload.get("statuses", [])
        if str(item.get("context", "")).lower().startswith("codecov")
    ]
    return status, contexts


def review(args):
    root = Path(args.receipts_root)
    receipts = {}
    receipt_paths = sorted(root.glob("*/receipt.json")) + sorted(root.glob("receipt.json"))
    for receipt_path in receipt_paths:
        try:
            data = json.loads(receipt_path.read_text(encoding="utf-8"))
        except Exception:
            continue
        receipts.setdefault(data.get("lane", receipt_path.parent.name), data)
    expected = [lane for lane in args.expected.split(",") if lane]
    flags = {}
    for pair in (args.flags or "").split(","):
        if "=" in pair:
            lane, flag = pair.split("=", 1)
            flags[lane] = flag
    job_results = {}
    for pair in (args.job_results or "").split(","):
        if "=" in pair:
            lane, result = pair.split("=", 1)
            job_results[lane] = result
    owner, _, repo = args.repo.partition("/")
    generated = {}
    for lane, data in receipts.items():
        usable = [entry for entry in data.get("reports", []) if entry.get("present") and entry.get("parse_ok")]
        generated[lane] = len(usable) > 0
    missing = [lane for lane in expected if not generated.get(lane, False)]
    candidates = []
    for sha in [args.pr_head_sha, args.event_sha, args.checkout_sha]:
        if sha and sha not in candidates:
            candidates.append(sha)
    token = os.environ.get("GH_TOKEN") or os.environ.get("GITHUB_TOKEN") or ""
    ignored_entries = parse_codecov_ignore(getattr(args, "codecov_config", ""))
    codecov_config_given = bool(getattr(args, "codecov_config", ""))
    deadline = time.time() + max(0, args.wait_seconds)
    codecov_observed = {}
    github_observed = {}
    uploads_observed = {}
    flag_totals_observed = {}
    lane_accepted = {lane: None for lane in expected}
    while True:
        for sha in candidates:
            if sha not in codecov_observed:
                status, payload = query_codecov_totals(owner, repo, sha, "")
                if status == 200 and payload and payload.get("totals"):
                    codecov_observed[sha] = {"http": status, "totals": payload["totals"]}
            if sha not in github_observed:
                status, contexts = query_github_status(owner, repo, sha, token)
                if contexts:
                    github_observed[sha] = {"http": status, "contexts": contexts}
            status, payload = query_codecov_uploads(owner, repo, sha)
            if status == 200 and payload and payload.get("results"):
                uploads_observed[sha] = payload["results"]
        for lane in expected:
            if lane_accepted[lane] is not None or lane in missing:
                continue
            data = receipts.get(lane)
            if data is None:
                continue
            flag = flags.get(lane, "")
            run_url = data.get("run_url") or args.run_url
            counts = canonical_counts(data)
            staged_empty = not counts or (counts.get("files", 0) == 0 and counts.get("lines_found", 0) == 0)
            for sha in candidates:
                uploads = uploads_observed.get(sha)
                if not uploads:
                    continue
                upload = run_upload_for_lane(uploads, run_url, flag)
                if upload is None:
                    continue
                if staged_empty:
                    lane_accepted[lane] = f"ingested for `{sha}` (this run's upload recorded; the staged report is empty)"
                    break
                totals_key = (sha, flag)
                if totals_key not in flag_totals_observed:
                    status, payload = query_codecov_totals(owner, repo, sha, flag)
                    if status == 200 and payload and payload.get("totals"):
                        candidate_totals = payload["totals"]
                        if (candidate_totals.get("files") or 0) > 0 and (candidate_totals.get("sessions") or 0) > 0:
                            flag_totals_observed[totals_key] = candidate_totals
                totals = flag_totals_observed.get(totals_key)
                if not totals:
                    continue
                upload_totals = upload.get("totals") or {}
                staged_files = counts.get("files") or 0
                upload_files = upload_totals.get("files") or 0
                upload_lines = upload_totals.get("lines") or 0
                min_files = max(1, staged_files - len(ignored_entries)) if codecov_config_given else staged_files
                if (
                    upload_files > 0
                    and upload_files <= staged_files
                    and upload_files >= min_files
                    and upload_lines > 0
                    and (totals.get("files") or 0) > 0
                    and (totals.get("sessions") or 0) > 0
                ):
                    lane_accepted[lane] = f"ingested for `{sha}` (this run's upload matches the staged report: {upload_files} of {staged_files} staged files; Codecov processed {upload_lines} of {counts.get('lines_found')} staged lines)"
                    break
        pending = [lane for lane in expected if lane not in missing and lane_accepted[lane] is None]
        if not pending or time.time() >= deadline:
            break
        time.sleep(max(5, args.poll_seconds))
    for lane in expected:
        if lane in missing:
            lane_accepted[lane] = "not applicable (lane did not generate a usable report)"
        elif lane_accepted[lane] is None:
            lane_accepted[lane] = "not observed (no upload from this run matched the staged report within the polling window)"
    lines = []
    lines.append("## Coverage review summary")
    lines.append("")
    lines.append(f"- Run: {args.run_url}")
    lines.append(f"- Repository: {args.repo}")
    lines.append(f"- Checkout SHA: `{args.checkout_sha}`")
    lines.append(f"- Event SHA: `{args.event_sha}`")
    if args.pr_head_sha:
        lines.append(f"- PR head SHA: `{args.pr_head_sha}`")
    lines.append(f"- Expected lanes: {', '.join(expected) if expected else '(none declared)'}")
    lines.append(f"- Generated lanes: {', '.join(sorted(lane for lane in generated if generated[lane])) or '(none)'}")
    lines.append(f"- Missing lanes: {', '.join(missing) if missing else '(none)'}")
    lines.append("")
    lines.append("| Lane | Expected | Producing job | Generated | Accepted (Codecov ingestion observed) | Measured scope (files, lines hit/found) |")
    lines.append("| --- | --- | --- | --- | --- | --- |")
    for lane in expected:
        data = receipts.get(lane)
        scope = ""
        if data:
            counts = canonical_counts(data)
            if counts:
                scope = f"{counts.get('files', 0)} files, {counts.get('lines_hit', 0)}/{counts.get('lines_found', 0)}"
        lines.append(
            f"| {lane} | yes | {job_results.get(lane, 'unknown')} | {'yes' if generated.get(lane) else 'no'} | "
            f"{lane_accepted[lane]} | {scope} |"
        )
    for lane in sorted(set(receipts) - set(expected)):
        lines.append(f"| {lane} | no (not expected for this event) | {job_results.get(lane, 'unknown')} | {'yes' if generated.get(lane) else 'no'} | not evaluated | see receipt |")
    lines.append("")
    lines.append("### Four states (kept separate on purpose)")
    lines.append("")
    for lane in expected:
        data = receipts.get(lane)
        if data:
            states = "; ".join(f"{entry['path']}: {payload_state(entry)}" for entry in data["reports"])
            uploader = data.get("uploader", {})
            lines.append(f"- {lane} payload verification: {states}")
            lines.append(f"- {lane} uploader process status: outcome `{uploader.get('outcome', '')}`, conclusion `{uploader.get('conclusion', '')}` (not proof of ingestion)")
        else:
            lines.append(f"- {lane} payload verification: no receipt was published for this lane")
            lines.append(f"- {lane} uploader process status: no receipt was published for this lane")
    if codecov_observed:
        for sha, observation in codecov_observed.items():
            totals = observation["totals"]
            lines.append(f"- Ingested report (Codecov): observed for `{sha}` (files: {totals.get('files')}, lines: {totals.get('lines')}, hits: {totals.get('hits')}, misses: {totals.get('misses')})")
    else:
        lines.append(f"- Ingested report (Codecov): not observed within {args.wait_seconds}s of polling the Codecov API for the candidate SHAs; this does not prove the upload failed, only that ingestion was not visible when checked")
    if github_observed:
        for sha, observation in github_observed.items():
            contexts = "; ".join(f"{item['context']}: {item['state']}" for item in observation["contexts"])
            lines.append(f"- GitHub status (Codecov) for `{sha}`: {contexts}")
    else:
        lines.append("- GitHub status (Codecov): no Codecov context was posted on the candidate SHAs when checked")
    lines.append("")
    lines.append("Raw reports and per-lane receipts are in this run's `coverage-raw-*` artifacts; this summary is also published as the `coverage-review` artifact so the run can be reviewed without the Codecov dashboard.")
    lines.append("")
    summary = "\n".join(lines)
    Path(args.out).parent.mkdir(parents=True, exist_ok=True)
    Path(args.out).write_text(summary, encoding="utf-8")
    step_summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if step_summary:
        with open(step_summary, "a", encoding="utf-8") as handle:
            handle.write(summary)
    print(summary)
    return 0


def main():
    parser = argparse.ArgumentParser()
    subparsers = parser.add_subparsers(dest="command", required=True)
    stage_parser = subparsers.add_parser("stage")
    stage_parser.add_argument("--lane", required=True)
    stage_parser.add_argument("--out", required=True)
    stage_parser.add_argument("--report", action="append")
    stage_parser.add_argument("--checkout-sha", default="")
    stage_parser.add_argument("--event-sha", default="")
    stage_parser.add_argument("--base-sha", default="")
    stage_parser.add_argument("--pr-number", default="")
    stage_parser.add_argument("--uploader-outcome", default="")
    stage_parser.add_argument("--uploader-conclusion", default="")
    stage_parser.set_defaults(func=stage)
    review_parser = subparsers.add_parser("review")
    review_parser.add_argument("--receipts-root", required=True)
    review_parser.add_argument("--expected", default="")
    review_parser.add_argument("--flags", default="")
    review_parser.add_argument("--job-results", default="")
    review_parser.add_argument("--repo", required=True)
    review_parser.add_argument("--checkout-sha", default="")
    review_parser.add_argument("--event-sha", default="")
    review_parser.add_argument("--pr-head-sha", default="")
    review_parser.add_argument("--run-url", default="")
    review_parser.add_argument("--out", required=True)
    review_parser.add_argument("--wait-seconds", type=int, default=240)
    review_parser.add_argument("--poll-seconds", type=int, default=10)
    review_parser.add_argument("--codecov-config", default="")
    review_parser.set_defaults(func=review)
    args = parser.parse_args()
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main())
