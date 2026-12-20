#!/usr/bin/env python3

import argparse
import hashlib
import json
import os
import platform
import re
import subprocess
import sys
import tempfile
import tomllib
import xml.etree.ElementTree as ET
from datetime import datetime, timezone
from pathlib import Path

SCHEMA = "coverage-receipt/v1"
GENERATOR_VERSION = "1.1.0"
SHA_RE = re.compile(r"^[0-9a-f]{40}$")
ZERO_SHA = "0" * 40
TOP_LEVEL_KEYS = {
    "schema",
    "repository",
    "lane",
    "lane_inventory_ref",
    "event",
    "pull_request",
    "checkout_sha",
    "codecov_commit_sha",
    "base_sha",
    "tests",
    "toolchain",
    "report",
    "coverage",
    "exclusions",
    "generated_at",
    "generator",
}


def empty_totals():
    return {"files": 0, "lines": 0, "hits": 0, "misses": 0, "partials": 0, "branches": 0, "methods": 0}


def normalize_path(raw):
    path = raw.strip()
    while path.startswith("./"):
        path = path[2:]
    return path


def parse_lcov(text):
    totals = empty_totals()
    mapped = set()
    current = None
    functions = 0
    functions_total = None

    def flush():
        if current is not None:
            mapped.add(current)

    for line in text.splitlines():
        if line.startswith("SF:"):
            flush()
            current = normalize_path(line[3:])
            totals["files"] += 1
        elif line.startswith("DA:"):
            parts = line[3:].split(",")
            if len(parts) >= 2:
                totals["lines"] += 1
                if int(parts[1]) > 0:
                    totals["hits"] += 1
                else:
                    totals["misses"] += 1
        elif line.startswith("BRDA:"):
            totals["branches"] += 1
        elif line.startswith("FN:"):
            functions += 1
        elif line.startswith("FNF:"):
            try:
                functions_total = int(line[4:])
            except ValueError:
                pass
        elif line == "end_of_record":
            totals["methods"] += functions_total if functions_total is not None else functions
            functions = 0
            functions_total = None
            flush()
            current = None
    totals["methods"] += functions_total if functions_total is not None else functions
    flush()
    return totals, sorted(mapped)


def parse_cobertura(text):
    totals = empty_totals()
    mapped = set()
    root = ET.fromstring(text)
    for cls in root.iter("class"):
        filename = cls.get("filename")
        if filename:
            mapped.add(normalize_path(filename))
            totals["files"] = len(mapped)
        for method in cls.iter("method"):
            totals["methods"] += 1
        lines_el = cls.find("lines")
        if lines_el is None:
            continue
        for line_el in lines_el.findall("line"):
            totals["lines"] += 1
            if int(line_el.get("hits", "0")) > 0:
                totals["hits"] += 1
            else:
                totals["misses"] += 1
            if line_el.get("branch") == "true":
                match = re.search(r"\((\d+)/(\d+)\)", line_el.get("condition-coverage", ""))
                if match:
                    covered, total = int(match.group(1)), int(match.group(2))
                    totals["branches"] += total
                    if 0 < covered < total:
                        totals["partials"] += 1
    return totals, sorted(mapped)


def parse_report(path):
    text = Path(path).read_text(encoding="utf-8", errors="replace")
    if text.lstrip().startswith("<"):
        return "cobertura", *parse_cobertura(text)
    return "lcov", *parse_lcov(text)


def git_head():
    out = subprocess.run(
        ["git", "rev-parse", "HEAD"], capture_output=True, text=True, check=True
    )
    return out.stdout.strip()


def generator_path():
    try:
        top = subprocess.run(
            ["git", "rev-parse", "--show-toplevel"], capture_output=True, text=True, check=True
        ).stdout.strip()
        return os.path.relpath(Path(__file__).resolve(), top)
    except Exception:
        return "scripts/coverage_measurement.py"


def load_event_payload(env):
    path = env.get("GITHUB_EVENT_PATH")
    if path and Path(path).is_file():
        return json.loads(Path(path).read_text(encoding="utf-8"))
    return {}


def parse_exclude(raw):
    first = raw.find(":")
    last = raw.rfind(":")
    if first <= 0 or last <= first:
        raise ValueError(f"exclusion must be kind:value:reason, got: {raw!r}")
    return {"kind": raw[:first], "value": raw[first + 1:last], "reason": raw[last + 1:]}


def nextest_default_filter(path):
    try:
        data = tomllib.loads(Path(path).read_text(encoding="utf-8"))
    except Exception:
        return None
    profile = data.get("profile", {}).get("default", {})
    value = profile.get("default-filter")
    return value if isinstance(value, str) and value else None


def build_receipt(args, env):
    payload = load_event_payload(env)
    event_name = env.get("GITHUB_EVENT_NAME", "unknown")
    checkout_sha = git_head()
    pr = payload.get("pull_request") if event_name == "pull_request" else None
    if pr:
        pull_request = {
            "number": int(pr["number"]),
            "head_sha": pr["head"]["sha"],
            "base_sha": pr["base"]["sha"],
            "merge_revision_sha": env.get("GITHUB_SHA", ""),
        }
        codecov_commit_sha = pr["head"]["sha"]
        base_sha = pr["base"]["sha"]
    else:
        pull_request = None
        codecov_commit_sha = checkout_sha
        before = payload.get("before")
        base_sha = before if before and before != ZERO_SHA else None

    exclusions = [parse_exclude(raw) for raw in args.exclude]
    config_files = list(args.config_file)
    nextest_config = getattr(args, "nextest_config", None)
    if nextest_config:
        default_filter = nextest_default_filter(nextest_config)
        if default_filter:
            exclusions.append(
                {
                    "kind": "test_selector",
                    "value": default_filter,
                    "reason": "Nextest default filter from .config/nextest.toml, applied in addition to the workflow selector",
                }
            )
        if nextest_config not in config_files:
            config_files.append(nextest_config)
    if args.report:
        report_path = Path(args.report)
        data = report_path.read_bytes()
        report_format, totals, mapped_files = parse_report(report_path)
        report = {
            "path": normalize_path(args.report),
            "bytes": len(data),
            "sha256": hashlib.sha256(data).hexdigest(),
        }
        coverage = dict(totals)
        coverage["mapped_files"] = mapped_files
    else:
        if not args.not_applicable:
            raise ValueError("a receipt without a report requires --not-applicable")
        exclusions.append(
            {"kind": "not_applicable", "value": args.lane, "reason": args.not_applicable}
        )
        report_format = "none"
        report = None
        coverage = dict(empty_totals())
        coverage["mapped_files"] = []

    server = env.get("GITHUB_SERVER_URL", "https://github.com")
    repository = env.get("GITHUB_REPOSITORY", "")
    run_id = env.get("GITHUB_RUN_ID")
    run_attempt = env.get("GITHUB_RUN_ATTEMPT")
    receipt = {
        "schema": SCHEMA,
        "repository": repository,
        "lane": args.lane,
        "lane_inventory_ref": getattr(args, "lane_inventory_ref", None),
        "event": {
            "name": event_name,
            "workflow": env.get("GITHUB_WORKFLOW"),
            "job": env.get("GITHUB_JOB"),
            "run_id": run_id,
            "run_attempt": int(run_attempt) if run_attempt else None,
            "url": f"{server}/{repository}/actions/runs/{run_id}" if run_id else None,
            "conclusion": None,
            "created_at": None,
        },
        "pull_request": pull_request,
        "checkout_sha": checkout_sha,
        "codecov_commit_sha": codecov_commit_sha,
        "base_sha": base_sha,
        "tests": {
            "selector": args.selector,
            "runner": args.runner,
            "run": args.tests_run,
            "passed": args.tests_passed,
            "failed": args.tests_failed,
            "skipped": args.tests_skipped,
        },
        "toolchain": {
            "generator": args.tool,
            "generator_version": args.tool_version,
            "report_format": report_format,
            "runner_os": env.get("RUNNER_OS") or platform.system(),
            "config_files": config_files,
        },
        "report": report,
        "coverage": coverage,
        "exclusions": exclusions,
        "generated_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "generator": {"path": generator_path(), "version": GENERATOR_VERSION},
    }
    return receipt


def validate_receipt(receipt):
    errors = []
    if set(receipt) != TOP_LEVEL_KEYS:
        errors.append(f"top-level keys differ from schema: {sorted(set(receipt) ^ TOP_LEVEL_KEYS)}")
        return errors
    if receipt["schema"] != SCHEMA:
        errors.append("schema field is not coverage-receipt/v1")
    if not re.match(r"^[^/\s]+/[^/\s]+$", receipt["repository"] or ""):
        errors.append("repository is not owner/name")
    if not receipt["lane"]:
        errors.append("lane is empty")
    for field in ("checkout_sha", "codecov_commit_sha"):
        if not SHA_RE.match(receipt[field] or ""):
            errors.append(f"{field} is not a full lowercase SHA")
    if receipt["base_sha"] is not None and not SHA_RE.match(receipt["base_sha"]):
        errors.append("base_sha is not a full lowercase SHA")
    event = receipt["event"]
    pr = receipt["pull_request"]
    if event["name"] == "pull_request":
        if pr is None:
            errors.append("pull_request event without pull_request object")
        else:
            for field in ("head_sha", "base_sha", "merge_revision_sha"):
                if not SHA_RE.match(pr[field] or ""):
                    errors.append(f"pull_request.{field} is not a full lowercase SHA")
            if receipt["codecov_commit_sha"] != pr["head_sha"]:
                errors.append("codecov_commit_sha does not equal the PR head SHA")
    elif pr is not None:
        errors.append("non-pull_request event with a pull_request object")
    if receipt["report"] is None:
        if not any(e["kind"] == "not_applicable" for e in receipt["exclusions"]):
            errors.append("report is null without a not_applicable exclusion")
        if receipt["toolchain"]["report_format"] != "none":
            errors.append("report is null but report_format is not none")
    else:
        if not re.match(r"^[0-9a-f]{64}$", receipt["report"]["sha256"]):
            errors.append("report.sha256 is not a hex digest")
        if receipt["report"]["bytes"] < 0:
            errors.append("report.bytes is negative")
    coverage = receipt["coverage"]
    for field in ("files", "lines", "hits", "misses", "partials", "branches", "methods"):
        if not isinstance(coverage[field], int) or coverage[field] < 0:
            errors.append(f"coverage.{field} is not a non-negative integer")
    if coverage["hits"] + coverage["misses"] != coverage["lines"]:
        errors.append("coverage hits + misses does not equal lines")
    mapped = coverage["mapped_files"]
    if mapped != sorted(set(mapped)):
        errors.append("coverage.mapped_files is not sorted and unique")
    for exclusion in receipt["exclusions"]:
        if set(exclusion) != {"kind", "value", "reason"}:
            errors.append("exclusion keys differ from schema")
        if not exclusion["kind"] or not exclusion["reason"]:
            errors.append("exclusion with empty kind or reason")
    for field in ("run", "passed", "failed", "skipped"):
        value = receipt["tests"][field]
        if value is not None and (not isinstance(value, int) or value < 0):
            errors.append(f"tests.{field} is not a non-negative integer or null")
    return errors


def self_test():
    lcov = (
        "TN:\nSF:src/a.rs\nDA:1,3\nDA:2,0\nDA:3,1\nBRDA:3,0,0,2\nBRDA:3,0,1,-\n"
        "FN:1,func_a\nend_of_record\nSF:src/b.rs\nDA:10,0\nend_of_record\n"
    )
    totals, mapped = parse_lcov(lcov)
    assert totals == {"files": 2, "lines": 4, "hits": 2, "misses": 2, "partials": 0, "branches": 2, "methods": 1}, totals
    assert mapped == ["src/a.rs", "src/b.rs"], mapped
    cobertura = (
        '<?xml version="1.0" ?><coverage><packages><package name="p"><classes>'
        '<class name="c" filename="src/c.rs"><methods><method name="m"/></methods>'
        '<lines><line number="1" hits="5"/><line number="2" hits="0"/>'
        '<line number="3" hits="1" branch="true" condition-coverage="50% (1/2)"/>'
        "</lines></class></classes></package></packages></coverage>"
    )
    totals, mapped = parse_cobertura(cobertura)
    assert totals == {"files": 1, "lines": 3, "hits": 2, "misses": 1, "partials": 1, "branches": 2, "methods": 1}, totals
    assert mapped == ["src/c.rs"], mapped
    with tempfile.TemporaryDirectory() as tmp:
        head = git_head()
        payload = {
            "pull_request": {
                "number": 7,
                "head": {"sha": head},
                "base": {"sha": head},
            }
        }
        payload_path = Path(tmp) / "event.json"
        payload_path.write_text(json.dumps(payload), encoding="utf-8")
        report_path = Path(tmp) / "lcov.info"
        report_path.write_text(lcov, encoding="utf-8")
        env = {
            "GITHUB_EVENT_NAME": "pull_request",
            "GITHUB_EVENT_PATH": str(payload_path),
            "GITHUB_REPOSITORY": "Rokurolize/ftml",
            "GITHUB_WORKFLOW": "Codecov Coverage",
            "GITHUB_JOB": "coverage",
            "GITHUB_RUN_ID": "123",
            "GITHUB_RUN_ATTEMPT": "1",
            "GITHUB_SHA": head,
            "RUNNER_OS": "Linux",
        }
        args = argparse.Namespace(
            lane="self-test",
            report=str(report_path),
            not_applicable=None,
            selector="cargo test",
            runner="cargo-nextest",
            tool="cargo-llvm-cov",
            tool_version=None,
            config_file=["codecov.yml"],
            exclude=["test_selector:not test(x):reason here"],
            tests_run=None,
            tests_passed=None,
            tests_failed=None,
            tests_skipped=None,
        )
        receipt = build_receipt(args, env)
        errors = validate_receipt(receipt)
        assert not errors, errors
        assert receipt["checkout_sha"] == head
        assert receipt["codecov_commit_sha"] == head
        assert receipt["pull_request"]["merge_revision_sha"] == head
    print("coverage_measurement self-test: ok")
    return 0


def main(argv=None):
    parser = argparse.ArgumentParser(description="Emit a coverage-receipt/v1 JSON receipt for one coverage lane run.")
    parser.add_argument("--lane", required=True)
    parser.add_argument("--lane-inventory-ref")
    parser.add_argument("--report")
    parser.add_argument("--not-applicable")
    parser.add_argument("--selector")
    parser.add_argument("--runner")
    parser.add_argument("--tool")
    parser.add_argument("--tool-version")
    parser.add_argument("--config-file", action="append", default=[])
    parser.add_argument("--nextest-config")
    parser.add_argument("--exclude", action="append", default=[])
    parser.add_argument("--tests-run", type=int)
    parser.add_argument("--tests-passed", type=int)
    parser.add_argument("--tests-failed", type=int)
    parser.add_argument("--tests-skipped", type=int)
    parser.add_argument("--out", default="coverage-receipt.json")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args(argv)
    if args.self_test:
        return self_test()
    receipt = build_receipt(args, os.environ)
    errors = validate_receipt(receipt)
    if errors:
        for error in errors:
            print(f"coverage_measurement: {error}", file=sys.stderr)
        return 1
    Path(args.out).write_text(
        json.dumps(receipt, sort_keys=True, separators=(",", ":")) + "\n", encoding="utf-8"
    )
    print(f"coverage_measurement: wrote {args.out} for lane {args.lane}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
