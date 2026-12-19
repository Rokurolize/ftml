import json
import tempfile
import unittest
from pathlib import Path

from scripts.coverage_change_classifier import (
    EXPECTED_MISSING,
    MEASURED,
    OUT_OF_SCOPE,
    Classifier,
    codecov_flag_names,
    codecov_patch_target,
    load_config,
    main,
    policy_errors,
    proposed_config_errors,
    read_changes,
)

ROOT = Path(__file__).resolve().parents[1]

SPLIT_CONFIG = {
    "version": 1,
    "repository": "example/split",
    "policy_paths": ["codecov.yml", "scripts/coverage_change_classifier.json"],
    "codecov_flags": [],
    "lanes": [
        {
            "id": "backend",
            "kind": "measured",
            "paths": ["deepwell/src/**"],
            "shared_inputs": ["deepwell/Cargo.lock"],
            "workflows": [".github/workflows/codecov.yml"],
        },
        {
            "id": "frontend",
            "kind": "measured",
            "paths": ["framerail/src/**"],
            "shared_inputs": ["framerail/pnpm-lock.yaml"],
            "workflows": [".github/workflows/codecov.yml"],
        },
    ],
    "out_of_scope": [
        {"paths": ["docs/**", "**/*.md"], "reason": "documentation"},
        {"paths": ["fixtures/**"], "reason": "fixture corpus"},
        {"paths": ["deepwell/src/generated/**"], "reason": "generated code inside the backend tree"},
    ],
    "unmeasured": [
        {"paths": ["legacy/**"], "reason": "legacy production code has no coverage lane yet"},
    ],
}

VALID_CODECOV = "coverage:\n  status:\n    patch:\n      default:\n        target: 80%\n"


def change(status, path, previous_path=None):
    return {"status": status, "path": path, "previous_path": previous_path}


def classify(config, changes, event="pull_request", policy=None):
    return Classifier(config).classify(event, changes, policy=policy)


def write_policy_root(test_case, codecov_text=VALID_CODECOV, workflow=True):
    root = Path(test_case.mkdtemp())
    (root / "codecov.yml").write_text(codecov_text, encoding="utf-8")
    if workflow:
        workflow_path = root / ".github" / "workflows" / "codecov.yml"
        workflow_path.parent.mkdir(parents=True)
        workflow_path.write_text("name: Codecov Coverage\n", encoding="utf-8")
    return root


class SplitClassifierTest(unittest.TestCase):
    def mkdtemp(self):
        return tempfile.mkdtemp()

    def test_docs_only_change_is_out_of_scope(self):
        result = classify(SPLIT_CONFIG, [change("modified", "docs/guide.md"), change("added", "README.md")])
        self.assertEqual(result["verdict"]["result"], "pass")
        self.assertEqual(result["verdict"]["change_label"], OUT_OF_SCOPE)
        self.assertTrue(all(lane["expected"] is False for lane in result["lanes"]))

    def test_backend_production_change_is_measured(self):
        result = classify(SPLIT_CONFIG, [change("modified", "deepwell/src/page.rs")])
        self.assertEqual(result["verdict"]["change_label"], MEASURED)
        lanes = {lane["id"]: lane for lane in result["lanes"]}
        self.assertTrue(lanes["backend"]["expected"])
        self.assertFalse(lanes["frontend"]["expected"])

    def test_frontend_production_change_is_measured(self):
        result = classify(SPLIT_CONFIG, [change("added", "framerail/src/lib/Widget.svelte")])
        self.assertEqual(result["verdict"]["change_label"], MEASURED)
        lanes = {lane["id"]: lane for lane in result["lanes"]}
        self.assertTrue(lanes["frontend"]["expected"])
        self.assertFalse(lanes["backend"]["expected"])

    def test_mixed_backend_frontend_and_docs(self):
        changes = [
            change("modified", "deepwell/src/page.rs"),
            change("modified", "framerail/src/routes/+page.svelte"),
            change("modified", "docs/guide.md"),
        ]
        result = classify(SPLIT_CONFIG, changes)
        self.assertEqual(result["verdict"]["result"], "pass")
        self.assertEqual(result["verdict"]["change_label"], MEASURED)
        self.assertTrue(all(lane["expected"] for lane in result["lanes"]))

    def test_fixture_only_change_is_out_of_scope(self):
        result = classify(SPLIT_CONFIG, [change("added", "fixtures/case-01/input.txt")])
        self.assertEqual(result["verdict"]["result"], "pass")
        self.assertEqual(result["verdict"]["change_label"], OUT_OF_SCOPE)

    def test_unclaimed_production_path_is_expected_missing(self):
        result = classify(SPLIT_CONFIG, [change("added", "deepwell/newcrate/src/lib.rs")])
        self.assertEqual(result["verdict"]["result"], "fail")
        self.assertEqual(result["verdict"]["change_label"], EXPECTED_MISSING)
        self.assertEqual(result["verdict"]["expected_missing"], ["deepwell/newcrate/src/lib.rs"])

    def test_shared_input_only_change_expects_its_lane(self):
        result = classify(SPLIT_CONFIG, [change("modified", "deepwell/Cargo.lock")])
        self.assertEqual(result["verdict"]["result"], "pass")
        self.assertEqual(result["verdict"]["change_label"], MEASURED)
        lanes = {lane["id"]: lane for lane in result["lanes"]}
        self.assertTrue(lanes["backend"]["expected"])
        self.assertFalse(lanes["frontend"]["expected"])
        self.assertEqual(result["files"][0]["reasons"][0].split(";")[0], "shared input claimed by lane backend")

    def test_shared_input_claimed_by_two_lanes_expects_both(self):
        config = json.loads(json.dumps(SPLIT_CONFIG))
        config["lanes"][1]["shared_inputs"] = ["deepwell/Cargo.lock"]
        result = classify(config, [change("modified", "deepwell/Cargo.lock")])
        self.assertEqual(result["verdict"]["result"], "pass")
        self.assertTrue(all(lane["expected"] for lane in result["lanes"]))

    def test_unclaimed_shared_input_is_expected_missing(self):
        config = json.loads(json.dumps(SPLIT_CONFIG))
        config["lanes"][0]["shared_inputs"] = []
        result = classify(config, [change("modified", "deepwell/Cargo.lock")])
        self.assertEqual(result["verdict"]["result"], "fail")
        self.assertEqual(result["verdict"]["expected_missing"], ["deepwell/Cargo.lock"])

    def test_rename_within_measured_lane_stays_measured(self):
        result = classify(SPLIT_CONFIG, [change("renamed", "deepwell/src/new.rs", "deepwell/src/old.rs")])
        self.assertEqual(result["verdict"]["result"], "pass")
        self.assertEqual(result["files"][0]["label"], MEASURED)

    def test_rename_out_of_measured_lane_to_unclaimed_path_is_expected_missing(self):
        result = classify(SPLIT_CONFIG, [change("renamed", "tools/src/main.rs", "deepwell/src/old.rs")])
        self.assertEqual(result["verdict"]["result"], "fail")
        self.assertEqual(result["files"][0]["label"], EXPECTED_MISSING)

    def test_rename_into_measured_lane_from_docs_is_measured(self):
        result = classify(SPLIT_CONFIG, [change("renamed", "deepwell/src/imported.rs", "docs/imported.md")])
        self.assertEqual(result["verdict"]["result"], "pass")
        self.assertEqual(result["files"][0]["label"], MEASURED)

    def test_rename_out_of_measured_lane_into_docs_is_measured(self):
        result = classify(SPLIT_CONFIG, [change("renamed", "docs/retired.md", "deepwell/src/retired.rs")])
        self.assertEqual(result["verdict"]["result"], "pass")
        self.assertEqual(result["files"][0]["label"], MEASURED)

    def test_rename_between_out_of_scope_paths_is_out_of_scope(self):
        result = classify(SPLIT_CONFIG, [change("renamed", "fixtures/b.txt", "fixtures/a.txt")])
        self.assertEqual(result["verdict"]["result"], "pass")
        self.assertEqual(result["files"][0]["label"], OUT_OF_SCOPE)

    def test_delete_of_production_file_is_measured(self):
        result = classify(SPLIT_CONFIG, [change("deleted", "deepwell/src/gone.rs")])
        self.assertEqual(result["verdict"]["result"], "pass")
        self.assertEqual(result["files"][0]["label"], MEASURED)

    def test_delete_of_unclaimed_path_is_expected_missing(self):
        result = classify(SPLIT_CONFIG, [change("deleted", "mystery/src/gone.rs")])
        self.assertEqual(result["verdict"]["result"], "fail")
        self.assertEqual(result["files"][0]["label"], EXPECTED_MISSING)

    def test_more_specific_exclusion_beats_lane_claim(self):
        result = classify(SPLIT_CONFIG, [change("added", "deepwell/src/generated/bindings.rs")])
        self.assertEqual(result["verdict"]["result"], "pass")
        self.assertEqual(result["files"][0]["label"], OUT_OF_SCOPE)

    def test_declared_unmeasured_population_is_expected_missing(self):
        result = classify(SPLIT_CONFIG, [change("modified", "legacy/src/main.rs")])
        self.assertEqual(result["verdict"]["result"], "fail")
        self.assertEqual(result["files"][0]["label"], EXPECTED_MISSING)
        self.assertIn("no coverage lane yet", result["files"][0]["reasons"][0])

    def test_manual_and_scheduled_events_audit_without_a_change_set(self):
        for event in ("workflow_dispatch", "schedule"):
            result = classify(SPLIT_CONFIG, [], event=event)
            self.assertEqual(result["mode"], "audit")
            self.assertEqual(result["verdict"]["result"], "pass")
            self.assertIsNone(result["verdict"]["change_label"])

    def test_policy_only_change_validates_the_proposed_policy(self):
        root = write_policy_root(self)
        policy = {"errors": policy_errors(SPLIT_CONFIG, root)}
        result = classify(SPLIT_CONFIG, [change("modified", "codecov.yml")], policy=policy)
        self.assertEqual(result["verdict"]["result"], "pass")
        self.assertTrue(result["policy"]["changed"])
        self.assertTrue(result["policy"]["validated"])
        self.assertTrue(all(lane["expected"] for lane in result["lanes"]))

    def test_policy_only_change_with_broken_policy_fails(self):
        root = write_policy_root(self, codecov_text="coverage:\n  status:\n    project:\n      default:\n        target: auto\n")
        policy = {"errors": policy_errors(SPLIT_CONFIG, root)}
        self.assertTrue(policy["errors"])
        result = classify(SPLIT_CONFIG, [change("modified", "codecov.yml")], policy=policy)
        self.assertEqual(result["verdict"]["result"], "fail")

    def test_classifier_config_only_change_is_a_policy_change(self):
        root = write_policy_root(self)
        policy = {"errors": policy_errors(SPLIT_CONFIG, root)}
        result = classify(SPLIT_CONFIG, [change("modified", "scripts/coverage_change_classifier.json")], policy=policy)
        self.assertTrue(result["policy"]["changed"])
        self.assertEqual(result["verdict"]["result"], "pass")
        self.assertEqual(result["files"][0]["label"], OUT_OF_SCOPE)


class PolicyValidationTest(unittest.TestCase):
    def mkdtemp(self):
        return tempfile.mkdtemp()

    def test_valid_policy_passes(self):
        root = write_policy_root(self)
        self.assertEqual(policy_errors(SPLIT_CONFIG, root), [])

    def test_missing_workflow_is_an_error(self):
        root = write_policy_root(self, workflow=False)
        errors = policy_errors(SPLIT_CONFIG, root)
        self.assertTrue(any("does not exist" in error for error in errors))

    def test_non_percentage_patch_target_is_an_error(self):
        root = write_policy_root(self, codecov_text="coverage:\n  status:\n    patch:\n      default:\n        target: banana\n")
        errors = policy_errors(SPLIT_CONFIG, root)
        self.assertTrue(any("patch target" in error for error in errors))

    def test_missing_codecov_yml_is_an_error(self):
        root = Path(self.mkdtemp())
        errors = policy_errors(SPLIT_CONFIG, root)
        self.assertTrue(any("codecov.yml" in error for error in errors))

    def test_expected_flag_must_be_defined(self):
        config = json.loads(json.dumps(SPLIT_CONFIG))
        config["codecov_flags"] = ["deepwell"]
        root = write_policy_root(self)
        errors = policy_errors(config, root)
        self.assertTrue(any("deepwell" in error for error in errors))
        flagged = "flags:\n  deepwell:\n    paths:\n      - deepwell/src/\n" + VALID_CODECOV
        root = write_policy_root(self, codecov_text=flagged)
        self.assertEqual(policy_errors(config, root), [])

    def test_codecov_subset_parsers(self):
        self.assertEqual(codecov_patch_target(VALID_CODECOV), "80%")
        self.assertIsNone(codecov_patch_target("coverage:\n  status:\n    project:\n      default:\n        target: auto\n"))
        self.assertEqual(codecov_flag_names("flags:\n  deepwell:\n    paths: []\n  framerail:\n    paths: []\ncoverage:\n  precision: 2\n"), ["deepwell", "framerail"])

    def test_patch_target_accepts_quoted_and_commented_forms(self):
        self.assertEqual(codecov_patch_target("coverage:\n  status:\n    patch:\n      default:\n        target: \"100%\"\n"), "100%")
        self.assertEqual(codecov_patch_target("coverage:\n  status:\n    patch:\n      default:\n        target: 'auto'\n"), "auto")
        self.assertEqual(codecov_patch_target("coverage:\n  status:\n    patch:\n      default:\n        target: 100% # the patch gate\n"), "100%")

    def test_patch_target_ignores_a_patch_block_outside_coverage_status(self):
        self.assertIsNone(codecov_patch_target("coverage:\n  unrelated:\n    patch:\n      default:\n        target: 100%\n"))
        self.assertIsNone(codecov_patch_target("patch:\n  default:\n    target: 100%\n"))
        root = write_policy_root(self, codecov_text="coverage:\n  unrelated:\n    patch:\n      default:\n        target: 100%\n")
        self.assertTrue(any("patch status target" in error for error in policy_errors(SPLIT_CONFIG, root)))

    def test_flag_names_accept_other_child_indents(self):
        self.assertEqual(codecov_flag_names("flags:\n    deepwell:\n        paths: []\n    framerail:\n        paths: []\n"), ["deepwell", "framerail"])

    def test_flag_names_accept_quoted_keys(self):
        self.assertEqual(codecov_flag_names("flags:\n  \"deepwell\":\n    paths: []\n  'framerail':\n    paths: []\n"), ["deepwell", "framerail"])


class ProposedConfigTest(unittest.TestCase):
    def mkdtemp(self):
        return tempfile.mkdtemp()

    def write_proposed(self, text):
        path = Path(self.mkdtemp()) / "coverage_change_classifier.json"
        path.write_text(text, encoding="utf-8")
        return path

    def test_malformed_proposed_config_is_an_error(self):
        root = write_policy_root(self)
        errors = proposed_config_errors(self.write_proposed("{"), root)
        self.assertTrue(any("not valid JSON" in error for error in errors))

    def test_missing_proposed_config_is_an_error(self):
        root = write_policy_root(self)
        errors = proposed_config_errors(Path(self.mkdtemp()) / "absent.json", root)
        self.assertTrue(any("missing" in error for error in errors))

    def test_structurally_invalid_proposed_config_is_an_error(self):
        root = write_policy_root(self)
        config = json.loads(json.dumps(SPLIT_CONFIG))
        config["version"] = 99
        errors = proposed_config_errors(self.write_proposed(json.dumps(config)), root)
        self.assertTrue(any("unsupported classifier config version" in error for error in errors))

    def test_string_valued_pattern_fields_are_errors(self):
        root = write_policy_root(self)
        config = json.loads(json.dumps(SPLIT_CONFIG))
        config["lanes"][0]["paths"] = "deepwell/src/**"
        errors = proposed_config_errors(self.write_proposed(json.dumps(config)), root)
        self.assertTrue(any("must be an array of strings" in error for error in errors))
        self.assertTrue(any("must be an array of strings" in error for error in policy_errors(config, root)))

    def test_non_array_lane_populations_are_errors(self):
        root = write_policy_root(self)
        config = json.loads(json.dumps(SPLIT_CONFIG))
        config["lanes"] = {}
        errors = proposed_config_errors(self.write_proposed(json.dumps(config)), root)
        self.assertTrue(any("must be an array" in error for error in errors))

    def test_valid_proposed_config_passes(self):
        root = write_policy_root(self)
        self.assertEqual(proposed_config_errors(self.write_proposed(json.dumps(SPLIT_CONFIG)), root), [])

    def test_classify_fails_when_the_proposed_config_is_malformed(self):
        root = write_policy_root(self)
        directory = Path(self.mkdtemp())
        config_path = directory / "trusted.json"
        config_path.write_text(json.dumps(SPLIT_CONFIG), encoding="utf-8")
        changes_path = directory / "changes.tsv"
        changes_path.write_text("modified\tscripts/coverage_change_classifier.json\n", encoding="utf-8")
        proposed_path = directory / "proposed.json"
        proposed_path.write_text("{", encoding="utf-8")
        out_path = directory / "classification.json"
        code = main(["classify", "--config", str(config_path), "--event", "pull_request", "--changes-file", str(changes_path), "--policy-root", str(root), "--proposed-config", str(proposed_path), "--out", str(out_path)])
        self.assertEqual(code, 1)
        result = json.loads(out_path.read_text(encoding="utf-8"))
        self.assertEqual(result["verdict"]["result"], "fail")
        self.assertTrue(any("not valid JSON" in error for error in result["policy"]["errors"]))
        proposed_path.write_text(json.dumps(SPLIT_CONFIG), encoding="utf-8")
        code = main(["classify", "--config", str(config_path), "--event", "pull_request", "--changes-file", str(changes_path), "--policy-root", str(root), "--proposed-config", str(proposed_path), "--out", str(out_path)])
        self.assertEqual(code, 0)


class ReadChangesTest(unittest.TestCase):
    def test_git_name_status_format(self):
        with tempfile.NamedTemporaryFile("w", suffix=".tsv", delete=False) as handle:
            handle.write("M\tsrc/lib.rs\n")
            handle.write("R100\tsrc/old.rs\tsrc/new.rs\n")
            handle.write("D\tsrc/gone.rs\n")
            path = handle.name
        changes = read_changes(path)
        self.assertEqual(changes[0], {"status": "modified", "path": "src/lib.rs", "previous_path": None})
        self.assertEqual(changes[1], {"status": "renamed", "path": "src/new.rs", "previous_path": "src/old.rs"})
        self.assertEqual(changes[2], {"status": "deleted", "path": "src/gone.rs", "previous_path": None})

    def test_api_status_words(self):
        with tempfile.NamedTemporaryFile("w", suffix=".tsv", delete=False) as handle:
            handle.write("removed\tsrc/gone.rs\n")
            handle.write("renamed\tdocs/old.md\tdocs/new.md\n")
            path = handle.name
        changes = read_changes(path)
        self.assertEqual(changes[0]["status"], "deleted")
        self.assertEqual(changes[1]["previous_path"], "docs/old.md")

    def test_git_typechange_status_is_a_modification(self):
        with tempfile.NamedTemporaryFile("w", suffix=".tsv", delete=False) as handle:
            handle.write("T\tsrc/link.rs\n")
            path = handle.name
        changes = read_changes(path)
        self.assertEqual(changes[0], {"status": "modified", "path": "src/link.rs", "previous_path": None})

    def test_nul_delimited_git_format_keeps_unicode_paths(self):
        with tempfile.NamedTemporaryFile("wb", suffix=".tsv", delete=False) as handle:
            handle.write("M\0src/lib.rs\0R100\0docs/\u65e5\u672c\u8a9e.md\0docs/guide.md\0T\0src/link.rs\0".encode("utf-8"))
            path = handle.name
        changes = read_changes(path)
        self.assertEqual(changes[0], {"status": "modified", "path": "src/lib.rs", "previous_path": None})
        self.assertEqual(changes[1], {"status": "renamed", "path": "docs/guide.md", "previous_path": "docs/\u65e5\u672c\u8a9e.md"})
        self.assertEqual(changes[2], {"status": "modified", "path": "src/link.rs", "previous_path": None})

    def test_non_utf8_path_bytes_do_not_abort_reading(self):
        with tempfile.NamedTemporaryFile("wb", suffix=".tsv", delete=False) as handle:
            handle.write(b"M\0src/lib.rs\0M\0fixtures/\xff\xfe.bin\0")
            path = handle.name
        changes = read_changes(path)
        self.assertEqual(len(changes), 2)
        self.assertEqual(changes[0], {"status": "modified", "path": "src/lib.rs", "previous_path": None})
        self.assertEqual(changes[1]["status"], "modified")
        self.assertTrue(changes[1]["path"].endswith(".bin"))


class FtmlConfigTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.config = load_config(ROOT / "scripts" / "coverage_change_classifier.json")

    def classify(self, changes):
        return Classifier(self.config).classify("pull_request", changes)

    def test_docs_only_pull_request(self):
        result = self.classify([change("modified", "AGENTS.md"), change("modified", "docs/agents/domain.md")])
        self.assertEqual(result["verdict"]["result"], "pass")
        self.assertEqual(result["verdict"]["change_label"], OUT_OF_SCOPE)

    def test_production_pull_request(self):
        result = self.classify([change("modified", "src/parsing/mod.rs"), change("added", "crates/ftml-core/src/lib.rs")])
        self.assertEqual(result["verdict"]["change_label"], MEASURED)
        self.assertTrue(result["lanes"][0]["expected"])

    def test_fixture_only_pull_request(self):
        result = self.classify([change("added", "test/div/basic/input.ftml"), change("modified", "tests/integration.rs")])
        self.assertEqual(result["verdict"]["result"], "pass")
        self.assertEqual(result["verdict"]["change_label"], OUT_OF_SCOPE)

    def test_src_test_support_is_out_of_scope_despite_the_src_lane(self):
        result = self.classify([change("modified", "src/test/conf_names.rs")])
        self.assertEqual(result["verdict"]["result"], "pass")
        self.assertEqual(result["files"][0]["label"], OUT_OF_SCOPE)

    def test_crate_integration_tests_are_out_of_scope(self):
        result = self.classify([change("added", "crates/ftml-render/tests/feature_contract.rs")])
        self.assertEqual(result["verdict"]["result"], "pass")
        self.assertEqual(result["verdict"]["change_label"], OUT_OF_SCOPE)
        self.assertEqual(result["files"][0]["label"], OUT_OF_SCOPE)
        self.assertTrue(all(lane["expected"] is False for lane in result["lanes"]))

    def test_crate_tests_exclusion_does_not_reach_crate_production_paths(self):
        result = self.classify([change("modified", "crates/ftml-render/src/lib.rs")])
        self.assertEqual(result["verdict"]["result"], "pass")
        self.assertEqual(result["files"][0]["label"], MEASURED)
        self.assertTrue(result["lanes"][0]["expected"])

    def test_workflow_and_crate_contract_test_pull_request_passes(self):
        changes = [
            change("added", ".github/workflows/feature-matrix.yml"),
            change("added", "crates/ftml-render/tests/feature_contract.rs"),
        ]
        result = self.classify(changes)
        self.assertEqual(result["verdict"]["result"], "pass")
        self.assertEqual(result["verdict"]["change_label"], OUT_OF_SCOPE)
        self.assertEqual(result["verdict"]["expected_missing"], [])

    def test_lockfile_only_pull_request_expects_the_workspace_lane(self):
        result = self.classify([change("modified", "Cargo.lock")])
        self.assertEqual(result["verdict"]["change_label"], MEASURED)
        self.assertTrue(result["lanes"][0]["expected"])

    def test_coverage_workflow_change_is_a_policy_change(self):
        result = self.classify([change("modified", ".github/workflows/codecov.yml")])
        self.assertTrue(result["policy"]["changed"])
        self.assertEqual(result["files"][0]["label"], OUT_OF_SCOPE)

    def test_tooling_and_metadata_files_are_out_of_scope(self):
        for path in (".rustfmt.toml", ".tarpaulin.toml", ".editorconfig", ".mailmap", ".coderabbit.yaml", ".github/dependabot.yaml", "clippy.toml"):
            result = self.classify([change("modified", path)])
            self.assertEqual(result["verdict"]["result"], "pass", path)
            self.assertEqual(result["files"][0]["label"], OUT_OF_SCOPE, path)

    def test_repository_policy_validates(self):
        self.assertEqual(policy_errors(self.config, ROOT), [])


if __name__ == "__main__":
    unittest.main()
