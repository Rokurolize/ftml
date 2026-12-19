#!/usr/bin/env python3
import unittest

from scripts.codecov_ingest_check import classify_commit

SHA = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"

NULL_RESPONSE = {
    "commitid": SHA,
    "state": None,
    "report": None,
    "totals": None,
}

ERROR_RESPONSE = {
    "commitid": SHA,
    "state": "error",
    "report": {"totals": {"files": 0}, "files": []},
    "totals": {
        "files": 0,
        "lines": 0,
        "hits": 0,
        "misses": 0,
        "partials": 0,
        "coverage": 0.0,
        "branches": 0,
        "methods": 0,
        "sessions": 0,
    },
}

COMPLETE_RESPONSE = {
    "commitid": SHA,
    "state": "complete",
    "report": {"totals": {"files": 336}, "files": []},
    "totals": {
        "files": 336,
        "lines": 192392,
        "hits": 175431,
        "misses": 16961,
        "partials": 0,
        "coverage": 91.18,
        "branches": 0,
        "methods": 0,
        "sessions": 1,
    },
}

COMPLETE_ZERO_FILES_RESPONSE = {
    "commitid": SHA,
    "state": "complete",
    "report": {"totals": {"files": 0}, "files": []},
    "totals": {
        "files": 0,
        "lines": 0,
        "hits": 0,
        "misses": 0,
        "partials": 0,
        "coverage": 0.0,
        "branches": 0,
        "methods": 0,
        "sessions": 1,
    },
}

PENDING_RESPONSE = {
    "commitid": SHA,
    "state": "pending",
    "report": None,
    "totals": None,
}


class ClassifyCommitTest(unittest.TestCase):
    def test_null_fields_response_is_not_yet_ingested(self):
        self.assertEqual(classify_commit(NULL_RESPONSE, SHA, False), "not_yet_ingested")

    def test_error_state_response_is_ingestion_error(self):
        self.assertEqual(classify_commit(ERROR_RESPONSE, SHA, False), "ingestion_error")

    def test_error_state_with_zero_files_is_not_applicable_when_allowed(self):
        self.assertEqual(
            classify_commit(ERROR_RESPONSE, SHA, True), "ingested_not_applicable"
        )

    def test_complete_response_with_files_is_ingested(self):
        self.assertEqual(classify_commit(COMPLETE_RESPONSE, SHA, False), "ingested")

    def test_complete_zero_files_is_error_for_a_measured_lane(self):
        self.assertEqual(
            classify_commit(COMPLETE_ZERO_FILES_RESPONSE, SHA, False), "ingestion_error"
        )

    def test_complete_zero_files_is_not_applicable_when_allowed(self):
        self.assertEqual(
            classify_commit(COMPLETE_ZERO_FILES_RESPONSE, SHA, True),
            "ingested_not_applicable",
        )

    def test_pending_response_is_not_yet_ingested(self):
        self.assertEqual(classify_commit(PENDING_RESPONSE, SHA, False), "not_yet_ingested")

    def test_mismatched_commitid_is_not_yet_ingested(self):
        other = dict(COMPLETE_RESPONSE, commitid="b" * 40)
        self.assertEqual(classify_commit(other, SHA, False), "not_yet_ingested")

    def test_non_object_payload_is_not_yet_ingested(self):
        self.assertEqual(classify_commit(None, SHA, False), "not_yet_ingested")
        self.assertEqual(classify_commit([], SHA, False), "not_yet_ingested")


if __name__ == "__main__":
    unittest.main()
