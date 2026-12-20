import json
import os
import tempfile
import time
import unittest
from pathlib import Path

from scripts import validate_coverage_report as validator


def lcov(entries):
    chunks = []
    for path, hits in entries:
        chunks.append(f"SF:{path}")
        for index, hit in enumerate(hits, 1):
            chunks.append(f"DA:{index},{hit}")
        chunks.append("end_of_record")
    return "\n".join(chunks) + "\n"


def cobertura(entries):
    classes = []
    for path, hits in entries:
        lines = "".join(f'<line number="{index}" hits="{hit}"/>' for index, hit in enumerate(hits, 1))
        classes.append(f'<class filename="{path}" name="c"><lines>{lines}</lines></class>')
    return '<coverage><packages><package name="p"><classes>' + "".join(classes) + "</classes></package></packages></coverage>"


class ValidateCoverageReportTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        (self.root / "src").mkdir()
        (self.root / "src" / "lib.rs").write_text("pub fn f() {}\n", encoding="utf-8")
        (self.root / "src" / "test").mkdir()
        (self.root / "src" / "test" / "helper.rs").write_text("pub fn h() {}\n", encoding="utf-8")
        self.config_path = self.root / "lanes.json"

    def tearDown(self):
        self.temp.cleanup()

    def write_config(self, lane_overrides=None):
        lane = {
            "name": "test-lane",
            "reports": ["lcov.info"],
            "format": "lcov",
            "expected_path_prefixes": ["src/"],
            "test_only_prefixes": ["src/test/"],
            "exceptions": [],
        }
        if lane_overrides:
            lane.update(lane_overrides)
        self.config_path.write_text(json.dumps({"lanes": [lane]}), encoding="utf-8")
        return lane

    def run_validator(self, extra_args=()):
        argv = ["--config", str(self.config_path), "--repo-root", str(self.root), *extra_args]
        return validator.main(argv)

    def write_report(self, text, name="lcov.info"):
        path = self.root / name
        path.write_text(text, encoding="utf-8")
        return path

    def test_valid_report_passes(self):
        self.write_config()
        self.write_report(lcov([("src/lib.rs", [3, 0, 1])]))
        self.assertEqual(self.run_validator(), 0)

    def test_zero_hit_report_is_valid_and_distinct_from_missing(self):
        self.write_config()
        self.write_report(lcov([("src/lib.rs", [0, 0])]))
        self.assertEqual(self.run_validator(), 0)

    def test_zero_hit_classification_is_recorded(self):
        lane = self.write_config()
        self.write_report(lcov([("src/lib.rs", [0, 0])]))
        validation = validator.Validation()
        summary = validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, None)
        self.assertTrue(summary["zero_hit_report"])
        self.assertEqual(summary["zero_hit_files"], ["src/lib.rs"])
        self.assertEqual(validation.errors, [])

    def test_missing_report_fails_with_missing_kind(self):
        lane = self.write_config()
        validation = validator.Validation()
        summary = validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, None)
        self.assertIsNone(summary)
        self.assertEqual([e["kind"] for e in validation.errors], ["missing-report"])

    def test_missing_report_exit_code(self):
        self.write_config()
        self.assertEqual(self.run_validator(), 1)

    def test_stale_report_fails(self):
        self.write_config()
        report = self.write_report(lcov([("src/lib.rs", [1])]))
        marker = self.root / "job-start.marker"
        marker.write_text("", encoding="utf-8")
        future = time.time() + 60
        os.utime(marker, (future, future))
        self.assertEqual(self.run_validator(["--job-start-file", str(marker)]), 1)
        self.assertLess(report.stat().st_mtime, marker.stat().st_mtime)

    def test_fresh_report_passes_marker_check(self):
        self.write_config()
        marker = self.root / "job-start.marker"
        marker.write_text("", encoding="utf-8")
        past = time.time() - 60
        os.utime(marker, (past, past))
        self.write_report(lcov([("src/lib.rs", [1])]))
        self.assertEqual(self.run_validator(["--job-start-file", str(marker)]), 0)

    def test_unparseable_report_fails(self):
        self.write_config()
        self.write_report("this is not lcov\nDA:1,2\n")
        self.assertEqual(self.run_validator(), 1)

    def test_empty_report_file_fails(self):
        lane = self.write_config()
        self.write_report("")
        validation = validator.Validation()
        validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, None)
        self.assertIn("empty-report", [e["kind"] for e in validation.errors])

    def test_foreign_absolute_path_fails(self):
        lane = self.write_config()
        self.write_report(lcov([("/other/checkout/src/lib.rs", [1])]))
        validation = validator.Validation()
        validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, None)
        self.assertIn("foreign-path", [e["kind"] for e in validation.errors])

    def test_escaping_relative_path_fails(self):
        lane = self.write_config()
        self.write_report(lcov([("../outside.rs", [1])]))
        validation = validator.Validation()
        validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, None)
        self.assertIn("foreign-path", [e["kind"] for e in validation.errors])

    def test_absolute_path_inside_checkout_is_normalized(self):
        lane = self.write_config()
        absolute = (self.root / "src" / "lib.rs").as_posix()
        self.write_report(lcov([(absolute, [5])]))
        validation = validator.Validation()
        summary = validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, None)
        self.assertEqual(validation.errors, [])
        self.assertEqual(summary["production_files"], 1)

    def test_backslash_separators_are_normalized(self):
        self.write_config()
        self.write_report(lcov([("src\\lib.rs", [5])]))
        self.assertEqual(self.run_validator(), 0)

    def test_case_mismatch_fails(self):
        lane = self.write_config()
        self.write_report(lcov([("src/LIB.rs", [5])]))
        validation = validator.Validation()
        validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, None)
        self.assertIn("path-case-mismatch", [e["kind"] for e in validation.errors])

    def test_missing_expected_prefix_fails(self):
        lane = self.write_config({"expected_path_prefixes": ["src/", "crates/other/src/"]})
        self.write_report(lcov([("src/lib.rs", [5])]))
        validation = validator.Validation()
        validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, None)
        self.assertIn("missing-expected-path", [e["kind"] for e in validation.errors])

    def test_reported_source_missing_on_disk_fails(self):
        lane = self.write_config()
        self.write_report(lcov([("src/ghost.rs", [5])]))
        validation = validator.Validation()
        validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, None)
        self.assertIn("missing-source", [e["kind"] for e in validation.errors])

    def test_unmapped_new_executable_changed_file_fails(self):
        lane = self.write_config()
        (self.root / "src" / "new.rs").write_text("pub fn n() {}\n", encoding="utf-8")
        self.write_report(lcov([("src/lib.rs", [5])]))
        changed = self.root / "changed.txt"
        changed.write_text("src/new.rs\n", encoding="utf-8")
        validation = validator.Validation()
        validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, ["src/new.rs"])
        self.assertIn("unmapped-changed-file", [e["kind"] for e in validation.errors])

    def test_missing_reexport_module_is_excepted_only_while_declaration_only(self):
        config_path = Path(validator.__file__).with_name("coverage-report-lanes.json")
        config = validator.load_config(config_path, validator.Validation())
        lane = next(lane for lane in config["lanes"] if lane["name"] == "ftml-workspace")
        path = "src/parsing/rule/impls/mod.rs"
        source = self.root / path
        source.parent.mkdir(parents=True)
        reported_files = []
        for prefix in lane["expected_path_prefixes"]:
            reported = self.root / prefix / "lib.rs"
            reported.parent.mkdir(parents=True, exist_ok=True)
            reported.write_text("pub fn covered() {}\n", encoding="utf-8")
            reported_files.append((reported.relative_to(self.root).as_posix(), [5]))
        self.write_report(lcov(reported_files))
        reexports = (
            "/* Module header */\n"
            "mod table;\n"
            "mod prelude { pub use crate::parser::Parser; }\n"
            "pub(crate) use self::table::{\n    rule, renamed_rule as rule_alias,\n};\n"
        )
        source.write_text(reexports, encoding="utf-8")
        validation = validator.Validation()
        summary = validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, [path])
        self.assertEqual(validation.errors, [])
        self.assertEqual(summary["changed_unmapped"], [])
        self.assertEqual(
            [(entry["path"], entry["kind"]) for entry in summary["changed_excepted"]],
            [(path, "declaration-only")],
        )

        for added_source in (b"mod runtime { pub fn run() -> u8 { 1 } }", b"define_rules!();", b"}", b"\xff"):
            with self.subTest(added_source=added_source):
                source.write_bytes(reexports.encode("utf-8") + added_source)
                validation = validator.Validation()
                summary = validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, [path])
                self.assertEqual(summary["changed_excepted"], [])
                self.assertEqual(summary["changed_unmapped"], [path])
                self.assertEqual(validation.errors, [{
                    "kind": "unmapped-changed-file",
                    "detail": f"lane ftml-workspace: changed executable source {path} is missing from the coverage report",
                }])

    def test_invalid_config_allow_rust_declaration_only_rejected(self):
        self.write_config({"allow_rust_declaration_only": "true"})
        self.assertEqual(self.run_validator(), 2)

    def test_unmapped_declarative_changed_file_with_exception_is_counted(self):
        lane = self.write_config(
            {"exceptions": [{"glob": "src/grammar.pest", "kind": "declarative", "reason": "grammar data"}]}
        )
        (self.root / "src" / "grammar.pest").write_text("rule = { \"x\" }\n", encoding="utf-8")
        self.write_report(lcov([("src/lib.rs", [5])]))
        validation = validator.Validation()
        summary = validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, ["src/grammar.pest"])
        self.assertEqual(validation.errors, [])
        self.assertEqual(len(summary["changed_excepted"]), 1)
        self.assertEqual(summary["changed_excepted"][0]["kind"], "declarative")

    def test_unmapped_declarative_changed_file_without_exception_warns_but_passes(self):
        lane = self.write_config()
        (self.root / "src" / "notes.txt").write_text("notes\n", encoding="utf-8")
        self.write_report(lcov([("src/lib.rs", [5])]))
        validation = validator.Validation()
        summary = validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, ["src/notes.txt"])
        self.assertEqual(validation.errors, [])
        self.assertEqual(summary["changed_unmapped_nonexecutable"], ["src/notes.txt"])
        self.assertIn("unmapped-declarative-changed-file", [w["kind"] for w in validation.warnings])

    def test_exception_cannot_cover_executable_file(self):
        lane = self.write_config({"exceptions": [{"glob": "src/*.rs", "kind": "generated", "reason": "claimed"}]})
        (self.root / "src" / "new.rs").write_text("pub fn n() {}\n", encoding="utf-8")
        self.write_report(lcov([("src/lib.rs", [5])]))
        validation = validator.Validation()
        validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, ["src/new.rs"])
        self.assertIn("exception-covers-executable", [e["kind"] for e in validation.errors])

    def test_target_gated_exception_excuses_changed_executable_file(self):
        lane = self.write_config(
            {"exceptions": [{"glob": "src/wasm/**", "kind": "target-gated", "reason": "wasm-only module"}]}
        )
        config = validator.load_config(self.config_path, validator.Validation())
        self.assertIsNotNone(config)
        wasm_dir = self.root / "src" / "wasm"
        wasm_dir.mkdir()
        (wasm_dir / "settings.rs").write_text("pub fn s() {}\n", encoding="utf-8")
        self.write_report(lcov([("src/lib.rs", [5])]))
        validation = validator.Validation()
        summary = validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, ["src/wasm/settings.rs"])
        self.assertEqual(validation.errors, [])
        self.assertEqual(len(summary["changed_excepted"]), 1)
        self.assertEqual(summary["changed_excepted"][0]["path"], "src/wasm/settings.rs")
        self.assertEqual(summary["changed_excepted"][0]["kind"], "target-gated")

    def test_generated_exception_excuses_exact_changed_executable_file(self):
        lane = self.write_config(
            {"exceptions": [{"glob": "src/tables.rs", "kind": "generated", "reason": "generated tables"}]}
        )
        (self.root / "src" / "tables.rs").write_text("pub static T: u8 = 0;\n", encoding="utf-8")
        self.write_report(lcov([("src/lib.rs", [5])]))
        validation = validator.Validation()
        summary = validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, ["src/tables.rs"])
        self.assertEqual(validation.errors, [])
        self.assertEqual(len(summary["changed_excepted"]), 1)
        self.assertEqual(summary["changed_excepted"][0]["kind"], "generated")

    def test_uninstrumentable_exception_with_unscoped_glob_still_fails(self):
        lane = self.write_config(
            {"exceptions": [{"glob": "src/**/*.rs", "kind": "target-gated", "reason": "claimed"}]}
        )
        gen_dir = self.root / "src" / "gen"
        gen_dir.mkdir()
        (gen_dir / "new.rs").write_text("pub fn n() {}\n", encoding="utf-8")
        self.write_report(lcov([("src/lib.rs", [5])]))
        validation = validator.Validation()
        validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, ["src/gen/new.rs"])
        self.assertIn("exception-covers-executable", [e["kind"] for e in validation.errors])

    def test_declarative_exception_cannot_excuse_executable_file(self):
        lane = self.write_config(
            {"exceptions": [{"glob": "src/data.rs", "kind": "declarative", "reason": "claimed"}]}
        )
        (self.root / "src" / "data.rs").write_text("pub fn d() {}\n", encoding="utf-8")
        self.write_report(lcov([("src/lib.rs", [5])]))
        validation = validator.Validation()
        validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, ["src/data.rs"])
        self.assertIn("exception-covers-executable", [e["kind"] for e in validation.errors])

    def test_changed_file_outside_changed_path_prefixes_is_out_of_scope(self):
        lane = self.write_config(
            {
                "expected_path_prefixes": ["render/src/", "src/"],
                "expected_prefix_mode": "any",
                "changed_path_prefixes": ["render/src/"],
            }
        )
        (self.root / "src" / "core.rs").write_text("pub fn c() {}\n", encoding="utf-8")
        self.write_report(lcov([("src/lib.rs", [5])]))
        validation = validator.Validation()
        summary = validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, ["src/core.rs"])
        self.assertEqual(validation.errors, [])
        self.assertEqual(summary["changed_out_of_scope"], 1)
        self.assertEqual(summary["changed_out_of_scope_files"], ["src/core.rs"])
        unscoped = self.write_config({"expected_path_prefixes": ["render/src/", "src/"], "expected_prefix_mode": "any"})
        validation_unscoped = validator.Validation()
        validator.validate_lane(unscoped, self.root, self.root.as_posix(), validation_unscoped, None, ["src/core.rs"])
        self.assertIn("unmapped-changed-file", [e["kind"] for e in validation_unscoped.errors])

    def test_changed_file_matches_report_under_swapped_prefix(self):
        lane = self.write_config({"expected_path_prefixes": ["render/src/", "src/"], "expected_prefix_mode": "any"})
        render_dir = self.root / "render" / "src"
        render_dir.mkdir(parents=True)
        (render_dir / "widget.rs").write_text("pub fn w() {}\n", encoding="utf-8")
        (self.root / "src" / "widget.rs").write_text("pub fn w() {}\n", encoding="utf-8")
        self.write_report(lcov([("src/widget.rs", [4])]))
        validation = validator.Validation()
        summary = validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, ["render/src/widget.rs"])
        self.assertEqual(validation.errors, [])
        self.assertEqual(summary["changed_checked"], 1)

    def test_invalid_config_changed_path_prefixes_rejected(self):
        self.config_path.write_text(
            json.dumps({"lanes": [{"name": "x", "reports": ["r"], "format": "lcov", "changed_path_prefixes": "render/src/"}]}),
            encoding="utf-8",
        )
        self.assertEqual(self.run_validator(), 2)

    def test_deleted_changed_file_is_skipped(self):
        lane = self.write_config()
        self.write_report(lcov([("src/lib.rs", [5])]))
        validation = validator.Validation()
        summary = validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, ["src/gone.rs"])
        self.assertEqual(validation.errors, [])
        self.assertEqual(summary["changed_deleted"], 1)

    def test_contamination_ab_counts_test_only_separately(self):
        lane = self.write_config()
        contaminated = lcov([("src/lib.rs", [3, 1]), ("src/test/helper.rs", [0, 2])])
        self.write_report(contaminated)
        validation = validator.Validation()
        summary = validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, None)
        self.assertEqual(summary["production_files"], 1)
        self.assertEqual(summary["production_lines_found"], 2)
        self.assertEqual(summary["test_only_files"], 1)
        self.assertEqual(summary["test_only_lines_found"], 2)
        self.assertIn("test-only-contamination", [w["kind"] for w in validation.warnings])
        clean = lcov([("src/lib.rs", [3, 1])])
        self.write_report(clean)
        validation_b = validator.Validation()
        summary_b = validator.validate_lane(lane, self.root, self.root.as_posix(), validation_b, None, None)
        self.assertEqual(summary_b["production_lines_found"], summary["production_lines_found"])
        self.assertEqual(summary_b["test_only_files"], 0)

    def test_unmapped_report_file_is_counted_not_dropped(self):
        lane = self.write_config()
        (self.root / "tools").mkdir()
        (self.root / "tools" / "probe.rs").write_text("fn main() {}\n", encoding="utf-8")
        self.write_report(lcov([("src/lib.rs", [5]), ("tools/probe.rs", [1])]))
        validation = validator.Validation()
        summary = validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, None)
        self.assertEqual(summary["unmapped_report_files"], ["tools/probe.rs"])
        self.assertIn("unmapped-report-files", [w["kind"] for w in validation.warnings])

    def test_cobertura_valid_and_zero_hit(self):
        lane = self.write_config({"format": "cobertura", "reports": ["coverage.xml"]})
        self.write_report(cobertura([("src/lib.rs", [0, 0])]), name="coverage.xml")
        validation = validator.Validation()
        summary = validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, None)
        self.assertEqual(validation.errors, [])
        self.assertTrue(summary["zero_hit_report"])

    def test_cobertura_unparseable_fails(self):
        lane = self.write_config({"format": "cobertura", "reports": ["coverage.xml"]})
        self.write_report("<coverage><broken>", name="coverage.xml")
        validation = validator.Validation()
        validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, None)
        self.assertIn("unparseable-report", [e["kind"] for e in validation.errors])

    def test_invalid_config_exception_kind_rejected(self):
        self.config_path.write_text(
            json.dumps({"lanes": [{"name": "x", "reports": ["r"], "format": "lcov", "exceptions": [{"glob": "a", "kind": "whatever", "reason": "r"}]}]}),
            encoding="utf-8",
        )
        self.assertEqual(self.run_validator(), 2)

    def test_lane_filter_selects_named_lane(self):
        lane = self.write_config()
        other = dict(lane)
        other["name"] = "other-lane"
        other["reports"] = ["missing.info"]
        self.config_path.write_text(json.dumps({"lanes": [lane, other]}), encoding="utf-8")
        self.write_report(lcov([("src/lib.rs", [1])]))
        self.assertEqual(self.run_validator(["--lane", "test-lane"]), 0)
        self.assertEqual(self.run_validator(["--lane", "other-lane"]), 1)
        self.assertEqual(self.run_validator(["--lane", "nope"]), 2)

    def test_expected_prefix_mode_any_accepts_one_of_several(self):
        lane = self.write_config({"expected_path_prefixes": ["src/", "pkg/src/"], "expected_prefix_mode": "any"})
        self.write_report(lcov([("src/lib.rs", [1])]))
        validation = validator.Validation()
        validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, None)
        self.assertEqual(validation.errors, [])
        strict = self.write_config({"expected_path_prefixes": ["src/", "pkg/src/"]})
        validation_strict = validator.Validation()
        validator.validate_lane(strict, self.root, self.root.as_posix(), validation_strict, None, None)
        self.assertIn("missing-expected-path", [e["kind"] for e in validation_strict.errors])

    def test_test_only_globs_classify_by_suffix_pattern(self):
        lane = self.write_config({"test_only_globs": ["*.test.ts"]})
        widget_dir = self.root / "src" / "lib"
        widget_dir.mkdir(parents=True)
        (widget_dir / "widget.ts").write_text("export {};\n", encoding="utf-8")
        (widget_dir / "widget.test.ts").write_text("export {};\n", encoding="utf-8")
        self.write_report(lcov([("src/lib.rs", [2]), ("src/lib/widget.ts", [1, 1]), ("src/lib/widget.test.ts", [0, 1])]))
        validation = validator.Validation()
        summary = validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, None)
        self.assertEqual(summary["test_only_files"], 1)
        self.assertEqual(summary["production_files"], 2)

    def test_changed_typescript_source_missing_from_report_fails(self):
        lane = self.write_config()
        (self.root / "src" / "new.ts").write_text("export {};\n", encoding="utf-8")
        self.write_report(lcov([("src/lib.rs", [1])]))
        changed = self.root / "changed.txt"
        changed.write_text("src/new.ts\n", encoding="utf-8")
        validation = validator.Validation()
        validator.validate_lane(lane, self.root, self.root.as_posix(), validation, None, ["src/new.ts"])
        self.assertIn("unmapped-changed-file", [e["kind"] for e in validation.errors])


if __name__ == "__main__":
    unittest.main()


class ProtectionProbe(unittest.TestCase):
    def test_disposable_branch_failure(self):
        self.fail("Intentional A1 demonstration failure. Close this PR without merging.")
