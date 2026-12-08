#!/usr/bin/env python3

import argparse
import json
import re
import sys
from pathlib import Path

COVERAGE_LABEL = "coverage-only"
PARITY_LABEL = "wikidot-parity"
CLASSIFICATION_LABELS = {COVERAGE_LABEL, PARITY_LABEL}
BEHAVIOR_PREFIXES = ("src/parsing/", "src/render/", "src/tree/", "src/includes/", "src/preproc/")
REGRESSION_PREFIXES = ("test/", "tests/", "verification/")
PARITY_ORACLE_PREFIX = "tests/fixtures/wikidot-parity/"
PARITY_EVIDENCE_PREFIXES = ("tests/fixtures/wikidot-parity/", "tests/fixtures/parity-gaps/")
CASE_ID = re.compile(r"\b(?:test|tests)--[a-z0-9][a-z0-9-]*\b")
BEHAVIOR_TOKENS = {"fixture-regression", "non-impact", "parity-evidence"}


def read_event(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def event_pull_request(event):
    pull_request = event.get("pull_request")
    if not isinstance(pull_request, dict):
        raise ValueError("GitHub event does not carry pull_request data")
    return pull_request


def section(body, *headings):
    for heading in headings:
        match = re.search(rf"^## {re.escape(heading)}\s*$", body, re.M)
        if match is not None:
            rest = body[match.end() :]
            end = re.search(r"^##\s+", rest, re.M)
            return rest[: end.start() if end else len(rest)].strip()
    return None


def behavior_surface(files):
    return [path for path in files if path.startswith(BEHAVIOR_PREFIXES)]


def regression_evidence(files):
    return [path for path in files if path.startswith(REGRESSION_PREFIXES)]


def parity_evidence_present(body, files):
    if any(path.startswith(PARITY_EVIDENCE_PREFIXES) for path in files):
        return True
    if CASE_ID.search(body):
        return True
    return "tests/fixtures/wikidot-parity/" in body or "caller-runtime-contracts.json" in body


def validate_pr_evidence(*, title, body, labels, files):
    errors = []
    labels = set(labels)
    files = list(files)
    body = body or ""
    title = title or ""

    if CLASSIFICATION_LABELS <= labels:
        errors.append("coverage-only and wikidot-parity classifications are mutually exclusive")

    if COVERAGE_LABEL in labels and any(path.startswith(PARITY_ORACLE_PREFIX) for path in files):
        errors.append("coverage-only pull requests must not mutate the parity oracle metadata")

    if PARITY_LABEL in labels and not parity_evidence_present(body, files):
        errors.append("wikidot-parity pull requests must cite or change machine-readable parity evidence")

    behavior = behavior_surface(files)
    if behavior:
        impact = section(body, "Behavior Impact", "Parser Behavior Impact")
        impact_tokens = set(re.findall(r"`([^`]+)`", impact or ""))
        if not regression_evidence(files) and not (impact_tokens & BEHAVIOR_TOKENS):
            errors.append("parser or renderer changes need regression evidence or a Behavior Impact section naming `fixture-regression`, `non-impact`, or `parity-evidence`")

    validation = section(body, "Validation", "Local Validation")
    if validation is None:
        errors.append("pull request body needs a Validation section")
    elif not any(line.startswith("- ") and len(line.removeprefix("- ").strip()) >= 2 for line in validation.splitlines()):
        errors.append("Validation section needs at least one bullet recording the check that was run")

    return errors


def main(argv=None):
    parser = argparse.ArgumentParser()
    parser.add_argument("--github-event")
    parser.add_argument("--title", default="")
    parser.add_argument("--body-file")
    parser.add_argument("--labels", default="")
    parser.add_argument("--paths-file", required=True)
    args = parser.parse_args(argv)

    if args.github_event:
        event = read_event(args.github_event)
        pull_request = event_pull_request(event)
        title = pull_request.get("title") or ""
        body = pull_request.get("body") or ""
        labels = [label.get("name", "") for label in pull_request.get("labels", []) if isinstance(label, dict)]
    elif args.body_file:
        title = args.title or ""
        body = Path(args.body_file).read_text(encoding="utf-8")
        labels = [item.strip() for item in args.labels.split(",") if item.strip()]
    else:
        parser.error("either --github-event or --body-file is required")

    files = [line.strip() for line in Path(args.paths_file).read_text(encoding="utf-8").splitlines() if line.strip()]
    errors = validate_pr_evidence(
        title=title,
        body=body,
        labels=labels,
        files=files,
    )
    if errors:
        for error in errors:
            print(f"pr evidence: {error}", file=sys.stderr)
        return 1
    print("pr evidence: ok")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
