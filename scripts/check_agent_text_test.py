import tempfile
import unittest
from pathlib import Path

from scripts.check_agent_text import lint_change_set, parse_diff, parse_name_status, prose_wrap_violations


def patch(path, lines):
    body = "\n".join(f"+{line}" for line in lines)
    return parse_diff(f"diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -0,0 +1,{len(lines)} @@\n{body}\n")


class AgentTextTest(unittest.TestCase):
    def test_added_documentation_is_rejected_and_attribution_is_allowed(self):
        rows = [
            {"status": "A", "path": "docs/new-guide.md"},
            {"status": "A", "path": "tests/ATTRIBUTION.md"},
        ]
        violations = lint_change_set(rows, [])
        self.assertTrue(any("docs/new-guide.md" in violation.get("path", "") for violation in violations))
        self.assertFalse(any("tests/ATTRIBUTION.md" in violation.get("path", "") for violation in violations))

    def test_adjacent_added_markdown_prose_is_rejected(self):
        violations = lint_change_set([], patch("AGENTS.md", ["one line of a paragraph", "the wrapped continuation"]))
        self.assertTrue(any("hard-wrapped" in violation["message"] for violation in violations))

    def test_single_line_markdown_paragraph_is_allowed(self):
        violations = lint_change_set([], patch("AGENTS.md", ["one complete paragraph"]))
        self.assertFalse(any("hard-wrapped" in violation["message"] for violation in violations))

    def test_narration_comment_is_rejected(self):
        violations = lint_change_set([], patch("src/lib.rs", ["// Then we parse the input", "fn parse() {}"]))
        self.assertTrue(any("narration" in violation["message"] for violation in violations))

    def test_external_constraint_comment_is_allowed(self):
        violations = lint_change_set([], patch("src/lib.rs", ["// Wikidot emits this attribute verbatim", "fn render() {}"]))
        self.assertFalse(any("comment" in violation["message"] for violation in violations))

    def test_bulk_wikidot_content_is_rejected(self):
        lines = ["[[div]]", "[[module ListPages]]", "[[include component:x]]", "[[span]]", "[[table]]", "[[tabview]]", "[[collapsible]]", "[[iftags]]", "x" * 21000]
        violations = lint_change_set([], patch("tests/fixtures/live.jsonl", lines))
        self.assertTrue(any("bulk Wikidot" in violation["message"] for violation in violations))

    def test_relocated_bulk_wikidot_content_is_allowed(self):
        lines = ["[[div]]", "[[module ListPages]]", "[[include component:x]]", "[[span]]", "[[table]]", "[[tabview]]", "[[collapsible]]", "[[iftags]]", "x" * 21000]
        removed = "\n".join(f"-    {line}" for line in lines)
        added = "\n".join(f"+{line}" for line in lines)
        diff = (
            f"diff --git a/src/parsing/inline_scope.rs b/src/parsing/inline_scope.rs\n--- a/src/parsing/inline_scope.rs\n+++ /dev/null\n@@ -1,{len(lines)} +0,0 @@\n{removed}\n"
            f"diff --git a/tests/parity/inline_scope.rs b/tests/parity/inline_scope.rs\n--- /dev/null\n+++ b/tests/parity/inline_scope.rs\n@@ -0,0 +1,{len(lines)} @@\n{added}\n"
        )
        violations = lint_change_set([], parse_diff(diff))
        self.assertFalse(any("bulk Wikidot" in violation["message"] for violation in violations))

    def test_harvest_fixture_requires_attribution_update(self):
        rows = [{"status": "A", "path": "test/harvest-example/input.ftml"}]
        violations = lint_change_set(rows, [])
        self.assertTrue(any("LICENSES/ATTRIBUTION-test-corpus.json" in violation["message"] for violation in violations))

    def test_harvest_fixture_with_attribution_update_is_allowed(self):
        rows = [
            {"status": "A", "path": "test/harvest-example/input.ftml"},
            {"status": "M", "path": "LICENSES/ATTRIBUTION-test-corpus.json"},
        ]
        violations = lint_change_set(rows, [])
        self.assertFalse(any("wiki-derived" in violation["message"] for violation in violations))

    def test_instruction_reference_to_missing_path_is_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            violations = lint_change_set([], patch("AGENTS.md", ["Read `scripts/missing.py` first."]), root=Path(directory))
        self.assertTrue(any("missing repository path" in violation["message"] for violation in violations))

    def test_pr_body_hardwrap_is_rejected(self):
        violations = prose_wrap_violations("A paragraph starts here\nand continues here\n", "pull request body")
        self.assertEqual(len(violations), 1)

    def test_name_status_parser_reads_nul_rows(self):
        rows = parse_name_status("A\0src/lib.rs\0M\0AGENTS.md\0")
        self.assertEqual(rows, [{"status": "A", "path": "src/lib.rs"}, {"status": "M", "path": "AGENTS.md"}])

    def test_coverage_dodge_rust_idioms_are_rejected(self):
        bad = patch("src/example.rs", [
            "let _ = (a == b).then(|| step());",
            "let _ = (a == b).then(|| step()).transpose()?.map(|_| ());",
            "rows.last_mut().into_iter().for_each(|row| row.clear());",
        ])
        violations = lint_change_set([], bad)
        self.assertEqual(len(violations), 4)
        good = patch("src/example.rs", [
            "// External reference: https://example.test mentions let _ = (a == b).then(|| step())",
            "if a == b { let _ = step(); }",
            "if let Some(row) = rows.last_mut() { row.clear(); }",
        ])
        self.assertEqual(lint_change_set([], good), [])

    def test_multiline_coverage_dodge_rust_idioms_are_rejected(self):
        bad = patch("src/example.rs", [
            "let _ = (a == b)",
            "    .then(|| step());",
            "let _ = (a == b)",
            "    .then(|| step())",
            "    .transpose()?",
            "    .map(|_| ());",
            "rows.last_mut()",
            "    // keep going",
            "    .into_iter()",
            "    .for_each(|row| row.retain(|value| !value.trim().is_empty()));",
            "let _ = ((a == b).then(|| step()));",
        ])
        violations = lint_change_set([], bad)
        self.assertEqual([(v["line"], v["message"].split(" to ")[0]) for v in violations], [
            (1, "do not rewrite an `if` into `let _ = (...).then(...)`"),
            (3, "do not rewrite an `if` into `let _ = (...).then(...)`"),
            (11, "do not rewrite an `if` into `let _ = (...).then(...)`"),
            (5, "do not chain `.transpose()?.map(|_| ())`"),
            (7, "do not rewrite `if let Some(...)` into `.last_mut().into_iter().for_each(...)`"),
        ])

        partial = [{"path": "src/example.rs", "hunks": [[
            {"kind": "context", "line": "rows.last_mut()", "number": 10},
            {"kind": "added", "line": "    .into_iter()", "number": 11},
            {"kind": "context", "line": "    .for_each(|row| row.clear());", "number": 12},
        ]]}]
        self.assertEqual([v["line"] for v in lint_change_set([], partial)], [11])

        context_only = [{"path": "src/example.rs", "hunks": [[
            {"kind": "context", "line": "rows.last_mut()", "number": 10},
            {"kind": "context", "line": "    .into_iter()", "number": 11},
            {"kind": "context", "line": "    .for_each(|row| row.clear());", "number": 12},
        ]]}]
        self.assertEqual(lint_change_set([], context_only), [])

        clean = patch("src/example.rs", [
            "let _ = a;",
            "if b.then(|| step()).is_some() {}",
            "let _ = std::thread::spawn(move || ready.then(|| work()));",
            'let s = "rows.last_mut().into_iter().for_each(|r| r.clear());";',
            'let raw = r#"let _ = (a == b).then(|| step());"#;',
            "let _ = a",
            "}",
            "fn other() {",
            "    b.then(|| step());",
            "}",
        ])
        self.assertEqual(lint_change_set([], clean), [])

        with tempfile.TemporaryDirectory() as directory:
            fixture = Path(directory) / "src/fixture.rs"
            fixture.parent.mkdir(parents=True)
            fixture.write_text(
                'fn sample() {\n'
                '    let text = r#"\n'
                'line 1\n'
                'line 2\n'
                'line 3\n'
                'rows.last_mut().into_iter().for_each(|r| r.clear());\n'
                '"#;\n'
                '}\n',
                encoding="utf-8",
            )
            interior = [{"path": "src/fixture.rs", "hunks": [[
                {"kind": "context", "line": "line 3", "number": 5},
                {"kind": "added", "line": "rows.last_mut().into_iter().for_each(|r| r.clear());", "number": 6},
                {"kind": "context", "line": '"#;', "number": 7},
            ]]}]
            self.assertEqual(lint_change_set([], interior, root=Path(directory)), [])

            ordinary = Path(directory) / "src/ordinary.rs"
            ordinary.write_text(
                'fn sample() {\n'
                '    let text = "line 0\n'
                'line 1\n'
                'line 2\n'
                'line 3\n'
                'rows.last_mut().into_iter().for_each(|r| r.clear());\n'
                '";\n'
                '}\n',
                encoding="utf-8",
            )
            ordinary_interior = [{"path": "src/ordinary.rs", "hunks": [[
                {"kind": "context", "line": "line 3", "number": 5},
                {"kind": "added", "line": "rows.last_mut().into_iter().for_each(|r| r.clear());", "number": 6},
                {"kind": "context", "line": '";', "number": 7},
            ]]}]
            self.assertEqual(lint_change_set([], ordinary_interior, root=Path(directory)), [])

            nested = Path(directory) / "src/nested.rs"
            nested.write_text(
                "/* outer\n"
                "/* inner */\n"
                "rows.last_mut().into_iter().for_each(|r| r.clear());\n"
                "*/\n",
                encoding="utf-8",
            )
            nested_interior = [{"path": "src/nested.rs", "hunks": [[
                {"kind": "context", "line": "/* inner */", "number": 2},
                {"kind": "added", "line": "rows.last_mut().into_iter().for_each(|r| r.clear());", "number": 3},
                {"kind": "context", "line": "*/", "number": 4},
            ]]}]
            self.assertEqual(lint_change_set([], nested_interior, root=Path(directory)), [])


if __name__ == "__main__":
    unittest.main()
