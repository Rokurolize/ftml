import argparse
import json
import tempfile
import unittest
from pathlib import Path

from scripts.coverage_measurement import (
    build_receipt,
    git_head,
    parse_cobertura,
    parse_exclude,
    parse_lcov,
    validate_receipt,
)

LCOV = (
    "TN:\nSF:src/a.rs\nDA:1,3\nDA:2,0\nDA:3,1\nBRDA:3,0,0,2\nBRDA:3,0,1,-\n"
    "FN:1,func_a\nend_of_record\nSF:./src/b.rs\nDA:10,0\nend_of_record\n"
)
COBERTURA = (
    '<?xml version="1.0" ?><coverage><packages><package name="p"><classes>'
    '<class name="c" filename="src/c.rs"><methods><method name="m"/></methods>'
    '<lines><line number="1" hits="5"/><line number="2" hits="0"/>'
    '<line number="3" hits="1" branch="true" condition-coverage="50% (1/2)"/>'
    "</lines></class></classes></package></packages></coverage>"
)


def make_args(**overrides):
    args = argparse.Namespace(
        lane="test-lane",
        report=None,
        not_applicable=None,
        selector="cargo test",
        runner="cargo-nextest",
        tool="cargo-llvm-cov",
        tool_version=None,
        config_file=["codecov.yml"],
        nextest_config=None,
        exclude=[],
        tests_run=None,
        tests_passed=None,
        tests_failed=None,
        tests_skipped=None,
    )
    for key, value in overrides.items():
        setattr(args, key, value)
    return args


class CoverageReceiptTest(unittest.TestCase):
    def test_lcov_counts(self):
        totals, mapped = parse_lcov(LCOV)
        self.assertEqual(
            totals,
            {"files": 2, "lines": 4, "hits": 2, "misses": 2, "partials": 0, "branches": 2, "methods": 1},
        )
        self.assertEqual(mapped, ["src/a.rs", "src/b.rs"])

    def test_lcov_fnf_total_overrides_fn_instances(self):
        lcov = "TN:\nSF:src/a.rs\nFN:1,func_a\nFN:2,func_b\nFNF:1\nend_of_record\n"
        totals, mapped = parse_lcov(lcov)
        self.assertEqual(totals["methods"], 1)
        self.assertEqual(mapped, ["src/a.rs"])

    def test_cobertura_counts(self):
        totals, mapped = parse_cobertura(COBERTURA)
        self.assertEqual(
            totals,
            {"files": 1, "lines": 3, "hits": 2, "misses": 1, "partials": 1, "branches": 2, "methods": 1},
        )
        self.assertEqual(mapped, ["src/c.rs"])

    def test_cobertura_files_count_distinct_filenames(self):
        cobertura = (
            '<?xml version="1.0" ?><coverage><packages><package name="p"><classes>'
            '<class name="c1" filename="src/c.rs"><lines><line number="1" hits="1"/></lines></class>'
            '<class name="c2" filename="src/c.rs"><lines><line number="1" hits="1"/></lines></class>'
            '<class name="c3" filename="src/d.rs"><lines><line number="1" hits="1"/></lines></class>'
            "</classes></package></packages></coverage>"
        )
        totals, mapped = parse_cobertura(cobertura)
        self.assertEqual(totals["files"], 2)
        self.assertEqual(mapped, ["src/c.rs", "src/d.rs"])

    def test_exclude_parsing_keeps_colons_in_value(self):
        parsed = parse_exclude("path_ignore:src/a:b.rs:generated file")
        self.assertEqual(parsed, {"kind": "path_ignore", "value": "src/a:b.rs", "reason": "generated file"})

    def test_pull_request_receipt_attributes_codecov_to_head(self):
        head = git_head()
        with tempfile.TemporaryDirectory() as tmp:
            payload_path = Path(tmp) / "event.json"
            payload_path.write_text(
                json.dumps({"pull_request": {"number": 7, "head": {"sha": head}, "base": {"sha": head}}}),
                encoding="utf-8",
            )
            report_path = Path(tmp) / "lcov.info"
            report_path.write_text(LCOV, encoding="utf-8")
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
            receipt = build_receipt(make_args(report=str(report_path)), env)
        self.assertEqual(validate_receipt(receipt), [])
        self.assertEqual(receipt["checkout_sha"], head)
        self.assertEqual(receipt["codecov_commit_sha"], head)
        self.assertEqual(receipt["pull_request"]["merge_revision_sha"], head)
        self.assertEqual(receipt["report"]["bytes"], len(LCOV.encode()))

    def test_push_receipt_uses_before_as_base(self):
        head = git_head()
        with tempfile.TemporaryDirectory() as tmp:
            payload_path = Path(tmp) / "event.json"
            payload_path.write_text(json.dumps({"before": head}), encoding="utf-8")
            report_path = Path(tmp) / "cov.xml"
            report_path.write_text(COBERTURA, encoding="utf-8")
            env = {
                "GITHUB_EVENT_NAME": "push",
                "GITHUB_EVENT_PATH": str(payload_path),
                "GITHUB_REPOSITORY": "Rokurolize/ftml",
                "GITHUB_RUN_ID": "124",
                "RUNNER_OS": "Linux",
            }
            receipt = build_receipt(make_args(report=str(report_path)), env)
        self.assertEqual(validate_receipt(receipt), [])
        self.assertIsNone(receipt["pull_request"])
        self.assertEqual(receipt["base_sha"], head)
        self.assertEqual(receipt["toolchain"]["report_format"], "cobertura")

    def test_nextest_config_filter_is_recorded(self):
        with tempfile.TemporaryDirectory() as tmp:
            config_path = Path(tmp) / "nextest.toml"
            config_path.write_text('[profile.default]\ndefault-filter = "not test(slow_family)"\n', encoding="utf-8")
            report_path = Path(tmp) / "lcov.info"
            report_path.write_text(LCOV, encoding="utf-8")
            env = {"GITHUB_EVENT_NAME": "push", "GITHUB_REPOSITORY": "Rokurolize/ftml", "GITHUB_RUN_ID": "125", "RUNNER_OS": "Linux"}
            receipt = build_receipt(make_args(report=str(report_path), nextest_config=str(config_path)), env)
        self.assertEqual(validate_receipt(receipt), [])
        derived = [e for e in receipt["exclusions"] if e["value"] == "not test(slow_family)"]
        self.assertEqual(len(derived), 1)
        self.assertIn(str(config_path), receipt["toolchain"]["config_files"])

    def test_not_applicable_receipt_has_null_report(self):
        env = {"GITHUB_EVENT_NAME": "workflow_dispatch", "GITHUB_REPOSITORY": "Rokurolize/wikijump", "RUNNER_OS": "Linux"}
        receipt = build_receipt(make_args(not_applicable="lane does not apply"), env)
        self.assertEqual(validate_receipt(receipt), [])
        self.assertIsNone(receipt["report"])
        self.assertEqual(receipt["coverage"]["mapped_files"], [])

    def test_missing_report_without_not_applicable_is_rejected(self):
        env = {"GITHUB_EVENT_NAME": "push", "GITHUB_REPOSITORY": "Rokurolize/ftml"}
        with self.assertRaises(ValueError):
            build_receipt(make_args(), env)

    def test_validation_rejects_malformed_sha(self):
        env = {"GITHUB_EVENT_NAME": "push", "GITHUB_REPOSITORY": "Rokurolize/ftml", "RUNNER_OS": "Linux"}
        receipt = build_receipt(make_args(not_applicable="lane does not apply"), env)
        self.assertEqual(validate_receipt(receipt), [])
        receipt["checkout_sha"] = "not-a-sha"
        self.assertTrue(validate_receipt(receipt))


if __name__ == "__main__":
    unittest.main()
