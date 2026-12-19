import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
WORKFLOWS = ROOT / ".github" / "workflows"


def top_level_block(text, key):
    match = re.search(rf"(?ms)^{re.escape(key)}:[ \t]*(.*?)(?=^\S|\Z)", text)
    return match.group(1) if match else ""


def pull_request_triggered(text):
    trigger = top_level_block(text, "on")
    inline, _, block = trigger.partition("\n")
    if re.search(r"(?<![A-Za-z0-9_-])pull_request(?![A-Za-z0-9_-])", inline):
        return True
    return re.search(r"(?m)^  pull_request:", block) is not None


class WorkflowConcurrencyTest(unittest.TestCase):
    def test_pull_request_workflows_use_pr_numbered_cancellation(self):
        triggered = []
        workflow_paths = sorted(path for path in WORKFLOWS.iterdir() if path.suffix in {".yml", ".yaml"})
        for path in workflow_paths:
            text = path.read_text(encoding="utf-8")
            if not pull_request_triggered(text):
                continue
            triggered.append(path.name)

            concurrency = top_level_block(text, "concurrency")
            trigger = top_level_block(text, "on")
            if re.search(r"(?m)^  merge_group:", trigger):
                allowed_groups = ["group: " + path.stem + "-${{ github.event.pull_request.number || github.event.merge_group.head_sha }}"]
            else:
                allowed_groups = ["group: " + path.stem + "-${{ github.event.pull_request.number }}"]
                if re.search(r"(?m)^  (schedule|workflow_dispatch|push):", trigger):
                    allowed_groups.append("group: " + path.stem + "-${{ github.event.pull_request.number || github.ref }}")
            allowed = "|".join(re.escape(group) for group in allowed_groups)
            self.assertRegex(concurrency, rf"(?m)^  (?:{allowed})\s*$", path.name)
            self.assertRegex(concurrency, r"(?m)^  cancel-in-progress: true\s*$", path.name)
            self.assertNotIn("head.sha", concurrency, path.name)

        self.assertIn("fmt.yml", triggered)


if __name__ == "__main__":
    unittest.main()
