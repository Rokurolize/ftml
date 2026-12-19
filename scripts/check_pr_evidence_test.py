import unittest
from pathlib import Path

from scripts.check_pr_evidence import validate_pr_evidence, validate_receipt_record

LIVE_RECEIPT = "```parity-receipt\nkind: live-capture\nsource-url: https://sandbox-for-codex.wikidot.com/wpr-261219-vm-tl01\npage-id: 1470360825\nrevision-id: 0\ncaptured-at: 2026-12-19T06:32:00+09:00\nevidence: saved-page\n```"
REPLAY_RECEIPT = "```parity-receipt\nkind: fixture-replay\noracle: wikidot-php-reference snapshot-155\nsuite: refcorr365\nrenderer-checkout: 6a7b121944c42e020c599c05606cf09a79c5f5d8\n```"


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
        self.assertIn("pr-policy:", workflow)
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

    def test_complete_live_capture_receipt_passes(self):
        body = f"## Summary\n\nMatches the live capture.\n\n{LIVE_RECEIPT}\n\n## Validation\n\n- differ run\n"
        self.assertEqual(validate_pr_evidence(**evidence(body=body, labels=["wikidot-parity"])), [])

    def test_live_claim_without_receipt_fails(self):
        body = "## Summary\n\nMatches the live capture from the saved page.\n\n## Validation\n\n- differ run\n"
        errors = validate_pr_evidence(**evidence(body=body, labels=["wikidot-parity"]))
        self.assertTrue(any("no complete parity receipt" in error for error in errors))

    def test_incomplete_live_receipt_names_each_missing_field(self):
        partial = "```parity-receipt\nkind: live-capture\nsource-url: https://sandbox-for-codex.wikidot.com/x\npage-id: 1470360825\n```"
        body = f"## Summary\n\nLive capture.\n\n{partial}\n\n## Validation\n\n- differ run\n"
        errors = validate_pr_evidence(**evidence(body=body, labels=["wikidot-parity"]))
        joined = "\n".join(errors)
        self.assertIn("revision-id", joined)
        self.assertIn("captured-at", joined)
        self.assertIn("saved-page", joined)

    def test_preview_is_not_live_evidence(self):
        preview = LIVE_RECEIPT.replace("evidence: saved-page", "evidence: preview")
        body = f"## Summary\n\nLive capture.\n\n{preview}\n\n## Validation\n\n- differ run\n"
        errors = validate_pr_evidence(**evidence(body=body, labels=["wikidot-parity"]))
        self.assertTrue(any("preview is not live evidence" in error for error in errors))

    def test_unzoned_timestamp_fails(self):
        unzoned = LIVE_RECEIPT.replace("2026-12-19T06:32:00+09:00", "2026-12-19 06:32")
        body = f"## Summary\n\nLive capture.\n\n{unzoned}\n\n## Validation\n\n- differ run\n"
        errors = validate_pr_evidence(**evidence(body=body))
        self.assertTrue(any("explicit zone" in error for error in errors))

    def test_fixture_replay_receipt_passes_and_unpinned_oracle_fails(self):
        body = f"## Summary\n\nReplay.\n\n{REPLAY_RECEIPT}\n\n## Validation\n\n- differ run\n"
        self.assertEqual(validate_pr_evidence(**evidence(body=body)), [])
        unpinned = REPLAY_RECEIPT.replace("snapshot-155", "latest")
        body = f"## Summary\n\nReplay.\n\n{unpinned}\n\n## Validation\n\n- differ run\n"
        errors = validate_pr_evidence(**evidence(body=body))
        self.assertTrue(any("pinned oracle" in error for error in errors))

    def test_receipt_record_json_validation(self):
        good = {"kind": "live-capture", "source_url": "https://sandbox-for-codex.wikidot.com/x", "page_id": "1470360825", "revision_id": "0", "captured_at": "2026-12-19T06:32:00+09:00", "evidence": "saved-page"}
        self.assertEqual(validate_receipt_record(good), [])
        bad = dict(good, page_id="unknown")
        self.assertTrue(any("page-id" in error for error in validate_receipt_record(bad)))
        replay = {"kind": "fixture-replay", "oracle": "snapshot-155", "suite": "refcorr365", "renderer_checkout": "6a7b121944c42e020c599c05606cf09a79c5f5d8"}
        self.assertEqual(validate_receipt_record(replay), [])
        self.assertTrue(validate_receipt_record({"kind": "deployment", "coverage": "91%"}))


if __name__ == "__main__":
    unittest.main()
