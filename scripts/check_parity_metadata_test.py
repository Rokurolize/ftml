import copy
import json
import unittest

from scripts import wikidot_parity as parity
from scripts.check_parity_metadata import (
    ATTRIBUTION_SCHEMA,
    ROOT,
    check_repository,
    load_json,
    needs_wikijump,
    validate_attribution,
    validate_feature_contracts,
    validate_normalization_contracts,
    validate_runtime_contracts,
)


def feature_contract():
    return {
        "id": "comments",
        "wikijump_feature_id": "syntax-comments",
        "cases": ["case-one"],
        "property_owners": {f"P{index}": "ftml" for index in range(1, 9)},
    }


def runtime_contract():
    return {"id": "runtime-owner", "wikijump_test": "services::render::service::tests::owned", "cases": ["case-one"]}


def normalization_contract():
    return {
        "case_id": "case-one",
        "difference_class": "browser-rendering-whitespace",
        "wikijump_feature_id": "syntax-comments",
        "review": "Browser comparison is equal after the owned normalization.",
    }


def attribution_document():
    return {
        "schema": ATTRIBUTION_SCHEMA,
        "license": {
            "spdx": "CC-BY-SA-3.0",
            "text": "LICENSES/CC-BY-SA-3.0.txt",
            "url": "https://creativecommons.org/licenses/by-sa/3.0/",
            "communities": ["scp-wiki", "scp-jp"],
            "community_urls": {
                "scp-wiki": "https://scp-wiki.wikidot.com/",
                "scp-jp": "https://scp-jp.wikidot.com/",
            },
        },
        "entries": [
            {
                "id": "captured-case",
                "cases": ["case-one"],
                "evidence": {"kind": "saved-page-probes", "probes": ["probe-one"]},
                "reduction": "minimal-syntax-only",
                "expected_output": "saved-page-rendering",
            }
        ],
    }


class ParityMetadataTest(unittest.TestCase):
    def test_current_repository_metadata_is_valid(self):
        self.assertEqual(check_repository(ROOT), [])

    def test_feature_contract_rejects_unknown_case_and_bad_owner(self):
        contract = feature_contract()
        errors = validate_feature_contracts([contract], {"case-one": {}})
        self.assertEqual(errors, [])
        contract["cases"] = ["missing-case"]
        contract["property_owners"]["P1"] = "nobody"
        errors = validate_feature_contracts([contract], {"case-one": {}})
        self.assertTrue(any("unknown corpus case" in error for error in errors))
        self.assertTrue(any("property owners" in error for error in errors))

    def test_runtime_contract_requires_caller_runtime_binding(self):
        contract = runtime_contract()
        cases = {"case-one": {}}
        self.assertEqual(validate_runtime_contracts([contract], cases, {"case-one": {"disposition": "caller-runtime"}}), [])
        errors = validate_runtime_contracts([contract], cases, {"case-one": {"disposition": "comparison-normalization"}})
        self.assertTrue(any("not bound as caller-runtime" in error for error in errors))

    def test_normalization_contract_requires_matching_binding_and_feature(self):
        contract = normalization_contract()
        cases = {"case-one": {}}
        bindings = {"case-one": {"disposition": "comparison-normalization"}}
        self.assertEqual(validate_normalization_contracts([contract], cases, bindings, {"syntax-comments"}), [])
        errors = validate_normalization_contracts([contract], cases, {"case-one": {"disposition": "caller-runtime"}}, {"syntax-other"})
        self.assertTrue(any("no feature contract" in error for error in errors))
        self.assertTrue(any("binding is not comparison-normalization" in error for error in errors))

    def test_attribution_rejects_missing_cases_duplicate_coverage_and_bad_hashes(self):
        document = attribution_document()
        cases = {"case-one": {}}
        self.assertEqual(validate_attribution(document, cases, ROOT), [])

        missing = copy.deepcopy(document)
        missing["entries"][0]["cases"] = ["missing-case"]
        errors = validate_attribution(missing, cases, ROOT)
        self.assertTrue(any("unknown corpus case" in error for error in errors))

        duplicate = copy.deepcopy(document)
        duplicate["entries"].append(copy.deepcopy(document["entries"][0]) | {"id": "second-entry"})
        errors = validate_attribution(duplicate, cases, ROOT)
        self.assertTrue(any("already covered" in error for error in errors))

        bad_hash = copy.deepcopy(document)
        bad_hash["entries"][0]["evidence"]["capture_sha256"] = ["not-a-hash"]
        errors = validate_attribution(bad_hash, cases, ROOT)
        self.assertTrue(any("invalid hashes" in error for error in errors))

    def test_cross_repository_selection_is_owned_by_parity_paths(self):
        self.assertTrue(needs_wikijump(["tests/fixtures/wikidot-parity/bindings.json"]))
        self.assertTrue(needs_wikijump(["scripts/check_parity_metadata.py"]))
        self.assertFalse(needs_wikijump(["src/lib.rs", "CONTRIBUTING.md"]))

    def test_reference_shape_accepts_legacy_and_rejects_partial_tool_provenance(self):
        source = "**alpha**"
        case = {"case_id": "case-one", "source": source}
        reference = {
            "schema": parity.REFERENCE_SCHEMA,
            "syntax_case": {
                "schema": parity.CASE_SCHEMA,
                "case_id": "case-one",
                "source": source,
                "title": "case-one",
                "wikidot_observation_tier": "page-preview",
                "local_execution_tier": "ftml",
            },
            "source_sha256": parity.sha256(source),
            "raw_html": "<p><strong>alpha</strong></p>",
            "raw_html_sha256": parity.sha256("<p><strong>alpha</strong></p>"),
            "captured_at": "2026-11-05T11:11:57.533831+00:00",
            "provenance": {
                "module": "edit/PagePreviewModule",
                "authenticated": False,
                "mutated": False,
                "site": "sandbox-for-codex",
                "site_domain": "sandbox-for-codex.wikidot.com",
            },
        }
        with self.assertRaisesRegex(ValueError, "acquisition provenance"):
            parity.validate_reference_shape(reference, case)
        parity.validate_reference_shape(reference, case, allow_unrecorded_tool_identity=True)
        reference["provenance"]["wikidot_py_commit"] = "a" * 40
        with self.assertRaisesRegex(ValueError, "acquisition provenance"):
            parity.validate_reference_shape(reference, case, allow_unrecorded_tool_identity=True)


if __name__ == "__main__":
    unittest.main()
