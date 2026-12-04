import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def select(paths, separator="\0"):
    with tempfile.NamedTemporaryFile(delete=False) as handle:
        handle.write(separator.join(paths).encode())
        name = handle.name
    try:
        output = subprocess.check_output(
            ["python3", "scripts/select_verification_checks.py", "--paths-file", name],
            cwd=ROOT,
            text=True,
        )
        return json.loads(output)
    finally:
        os.unlink(name)


class SelectVerificationChecksTest(unittest.TestCase):
    def test_unrelated_paths_select_nothing(self):
        self.assertEqual(select(["README.md"]), {"checks": [], "proofs": []})

    def test_newline_paths_select_checks(self):
        self.assertEqual(
            select(["src/render/html/element/highlight.rs"], separator="\n"),
            {"checks": ["render-emission"], "proofs": []},
        )

    def test_math_selects_both_plain_checks(self):
        self.assertEqual(
            select(["src/render/html/element/math.rs"]),
            {"checks": ["render-walk", "render-emission"], "proofs": []},
        )

    def test_highlight_selects_emission_only(self):
        self.assertEqual(
            select(["src/render/html/element/highlight.rs"]),
            {"checks": ["render-emission"], "proofs": []},
        )

    def test_walk_harness_selects_plain_check_and_proofs(self):
        self.assertEqual(
            select(["verification/render/walk/extract.py"]),
            {"checks": ["render-walk"], "proofs": ["render-walk"]},
        )

    def test_shared_render_verification_input_selects_all_proofs(self):
        self.assertEqual(
            select(["verification/render/shared.rs"]),
            {"checks": ["render-walk", "render-emission"], "proofs": ["render-walk", "render-emission"]},
        )

    def test_skill_selects_all_proofs(self):
        self.assertEqual(
            select([".claude/skills/verify-ftml-render/SKILL.md"]),
            {"checks": ["render-walk", "render-emission"], "proofs": ["render-walk", "render-emission"]},
        )

    def test_infrastructure_selects_all_plain_checks_without_proofs(self):
        self.assertEqual(
            select(["scripts/run_selected_verification.py"]),
            {"checks": ["render-walk", "render-emission"], "proofs": []},
        )

    def test_pull_request_workflow_runs_selector_and_tests(self):
        workflow = (ROOT / ".github/workflows/fmt.yml").read_text()
        self.assertIn("verification-formal:", workflow)
        self.assertIn("scripts/select_verification_checks.py --paths-file /tmp/pr-changed-files.txt", workflow)
        self.assertIn("python3 -m unittest scripts/select_verification_checks_test.py", workflow)
        self.assertIn("scripts/run_selected_verification.py --paths-file /tmp/pr-changed-files.txt", workflow)

    def test_manifest_scripts_exist(self):
        manifest = json.loads((ROOT / "scripts/verification-checks.json").read_text())
        for check in manifest["checks"]:
            self.assertTrue((ROOT / check["script"]).is_file())
            self.assertTrue(os.access(ROOT / check["script"], os.X_OK))
            self.assertEqual(len(check["paths"]), len(set(check["paths"])))
            for path in check["paths"]:
                self.assertTrue((ROOT / path).is_file(), path)


if __name__ == "__main__":
    unittest.main()
