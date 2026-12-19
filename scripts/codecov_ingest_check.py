#!/usr/bin/env python3
import argparse
import json
import sys


def classify_commit(payload, expected_sha, allow_zero_files):
    if not isinstance(payload, dict):
        return "not_yet_ingested"
    commitid = payload.get("commitid")
    if commitid is not None and commitid != expected_sha:
        return "not_yet_ingested"
    state = payload.get("state")
    report = payload.get("report")
    totals = payload.get("totals")
    if totals is None and isinstance(report, dict):
        totals = report.get("totals")
    files = totals.get("files") if isinstance(totals, dict) else None
    if state == "error":
        if allow_zero_files and files == 0:
            return "ingested_not_applicable"
        return "ingestion_error"
    if state != "complete" or report is None or totals is None or files is None:
        return "not_yet_ingested"
    if files > 0:
        return "ingested"
    if allow_zero_files:
        return "ingested_not_applicable"
    return "ingestion_error"


def main(argv=None):
    parser = argparse.ArgumentParser()
    parser.add_argument("--sha", required=True)
    parser.add_argument("--allow-zero-files", action="store_true")
    args = parser.parse_args(argv)
    try:
        payload = json.load(sys.stdin)
    except ValueError:
        print("not_yet_ingested")
        return 0
    print(classify_commit(payload, args.sha, args.allow_zero_files))
    return 0


if __name__ == "__main__":
    sys.exit(main())
