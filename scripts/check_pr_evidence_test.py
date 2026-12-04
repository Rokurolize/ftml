import unittest
from pathlib import Path

from scripts.check_pr_evidence import validate_pr_evidence


def evidence(**overrides):
    data = {
        "title": "change",
        "body": "## Summary\n\nA change.\n\n## Validation\n\n- `cargo test --all-features --lib`\n",
        "labels": [],
        "files": ["scripts/example.py"],
    }
    data.update(overrides)
    return data


class PrEvidenceTest(unittest.TestCase):
    def test_pull_request_workflow_runs_the_validator_and_tests(self):
        workflow = Path(".github/workflows/fmt.yml").read_text(encoding="utf-8")
        self.assertIn("pr-evidence:", workflow)
        self.assertIn("scripts/check_pr_evidence.py --github-event", workflow)
        self.assertIn("scripts/check_pr_evidence_test.py", workflow)

    def test_ordinary_workflow_change_with_validation_passes(self):
        self.assertEqual(validate_pr_evidence(**evidence()), [])

    def test_classification_labels_are_mutually_exclusive(self):
        errors = validate_pr_evidence(**evidence(labels=["coverage-only", "wikidot-parity"]))
        self.assertTrue(any("mutually exclusive" in error for error in errors))

    def test_coverage_only_cannot_mutate_parity_oracle_metadata(self):
        errors = validate_pr_evidence(**evidence(labels=["coverage-only"], files=["tests/fixtures/wikidot-parity/bindings.json"]))
        self.assertTrue(any("must not mutate the parity oracle" in error for error in errors))

    def test_wikidot_parity_requires_machine_evidence(self):
        errors = validate_pr_evidence(**evidence(labels=["wikidot-parity"], files=["src/render/html/mod.rs"]))
        self.assertTrue(any("machine-readable parity evidence" in error for error in errors))

        passing = evidence(labels=["wikidot-parity"], files=["tests/fixtures/wikidot-parity/bindings.json"])
        self.assertFalse(any("machine-readable parity evidence" in error for error in validate_pr_evidence(**passing)))

        cited = evidence(labels=["wikidot-parity"], body="## Summary\n\ntest--code--basic\n\n## Validation\n\n- `cargo test`\n", files=["src/render/html/mod.rs"])
        self.assertFalse(any("machine-readable parity evidence" in error for error in validate_pr_evidence(**cited)))

    def test_behavior_changes_need_regression_evidence_or_impact_token(self):
        errors = validate_pr_evidence(**evidence(files=["src/parsing/mod.rs"]))
        self.assertTrue(any("parser or renderer changes" in error for error in errors))

        with_tests = evidence(files=["src/parsing/mod.rs", "tests/integration.rs"])
        self.assertFalse(any("parser or renderer changes" in error for error in validate_pr_evidence(**with_tests)))

        with_impact = evidence(
            body="## Summary\n\nA refactor.\n\n## Behavior Impact\n\n`non-impact`\n\n## Validation\n\n- `cargo test`\n",
            files=["src/parsing/mod.rs"],
        )
        self.assertFalse(any("parser or renderer changes" in error for error in validate_pr_evidence(**with_impact)))

    def test_legacy_local_validation_heading_is_accepted(self):
        legacy = evidence(body="## Summary\n\nA change.\n\n## Local Validation\n\n- `cargo test`\n")
        self.assertEqual(validate_pr_evidence(**legacy), [])

    def test_validation_section_is_required_and_must_record_a_check(self):
        missing = validate_pr_evidence(**evidence(body="## Summary\n\nA change.\n"))
        self.assertTrue(any("needs a Validation section" in error for error in missing))

        empty = validate_pr_evidence(**evidence(body="## Summary\n\nA change.\n\n## Validation\n\nNothing yet.\n"))
        self.assertTrue(any("at least one bullet" in error for error in empty))


if __name__ == "__main__":
    unittest.main()
