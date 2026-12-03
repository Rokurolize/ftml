import tempfile
import unittest
from pathlib import Path

from scripts.check_cargo_target_policy import cargo_workflow_errors, check, shell_policy_errors


class CargoTargetPolicyTest(unittest.TestCase):
    def test_workflow_cargo_commands_require_incremental_zero(self):
        self.assertTrue(cargo_workflow_errors("steps:\n  - run: cargo test\n", "wf"))
        self.assertFalse(cargo_workflow_errors('env:\n  CARGO_INCREMENTAL: "0"\nsteps:\n  - run: cargo test\n', "wf"))

    def test_broad_target_delete_is_rejected(self):
        self.assertTrue(shell_policy_errors("rm -rf " + "target\n", "x.sh"))

    def test_cargo_clean_requires_dry_run(self):
        self.assertTrue(shell_policy_errors("cargo " + "clean\n", "x.sh"))
        self.assertFalse(shell_policy_errors("cargo " + "clean --dry-run\n", "x.sh"))

    def test_temporary_candidate_target_requires_owned_cleanup(self):
        bad = 'work="$(mktemp -d)"\nexport CARGO_TARGET_DIR="$work/target"\n'
        good = 'work="$(mktemp -d)"; trap \'rm -rf "$work"\' EXIT\nexport CARGO_TARGET_DIR="$work/target"\n'
        self.assertTrue(shell_policy_errors(bad, "x.sh"))
        self.assertFalse(shell_policy_errors(good, "x.sh"))

    def test_repository_policy_passes(self):
        self.assertEqual(check(), [])


if __name__ == "__main__":
    unittest.main()
