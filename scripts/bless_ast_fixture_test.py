import json
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from scripts.bless_ast_fixture import run_php_batch


class BlessAstFixtureTest(unittest.TestCase):
    def test_run_php_batch_keeps_unicode_line_separators_and_handles_crlf(self):
        with tempfile.TemporaryDirectory() as directory:
            php_repo = Path(directory)
            batch_php = php_repo / "harness" / "batch.php"
            batch_php.parent.mkdir(parents=True)
            batch_php.write_text("<?php\n", encoding="utf-8")
            rows = [
                {"id": "nel", "output": "A\u0085B"},
                {"id": "line-separator", "output": "A\u2028B"},
                {"id": "paragraph-separator", "output": "A\u2029B"},
            ]
            stdout = (
                "\r\n".join(json.dumps(row, ensure_ascii=False) for row in rows)
                + "\r\n\r\n"
            )
            completed = subprocess.CompletedProcess(
                args=["php"], returncode=0, stdout=stdout, stderr=""
            )
            with mock.patch(
                "scripts.bless_ast_fixture.subprocess.run",
                return_value=completed,
            ):
                rendered = run_php_batch(
                    php_repo,
                    [(row["id"], row["output"]) for row in rows],
                    {},
                )
        self.assertEqual(
            rendered,
            {row["id"]: row["output"] for row in rows},
        )


if __name__ == "__main__":
    unittest.main()
