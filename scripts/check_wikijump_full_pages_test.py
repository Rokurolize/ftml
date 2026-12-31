import hashlib
import json
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from scripts.check_wikijump_full_pages import load_cases, run_renderer


class WikijumpFullPagesTest(unittest.TestCase):
    def test_manifest_requires_exact_sources_and_expands_both_layouts(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = "[[collapsible]]é[[/collapsible]]\n"
            page = root / "deepwell/seeder/example.ftml"
            page.parent.mkdir(parents=True)
            page.write_text(source, encoding="utf-8")
            digest = hashlib.sha256(source.encode()).hexdigest()
            manifest = root / "manifest.json"
            manifest.write_text(
                json.dumps(
                    {
                        "pages": [
                            {
                                "id": "example",
                                "path": "deepwell/seeder/example.ftml",
                                "sha256": digest,
                                "site": "scp-wiki",
                                "page": "example",
                                "title": "Example",
                            }
                        ]
                    }
                ),
                encoding="utf-8",
            )
            cases = load_cases(root, manifest)
            self.assertEqual([case["layout"] for case in cases], ["wikidot", "wikijump"])
            self.assertTrue(all(case["source"] == source for case in cases))

            page.write_text(source + "drift", encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "source drift"):
                load_cases(root, manifest)

    def test_run_renderer_keeps_unicode_line_separators_and_handles_crlf(self):
        cases = [
            {"case_id": "line-separator", "source": "A\u2028B"},
            {"case_id": "paragraph-separator", "source": "A\u2029B"},
        ]
        rows = [
            {
                "status": "rendered",
                "case_id": case["case_id"],
                "html": f"<p>{case['source']}</p>",
            }
            for case in cases
        ]
        stdout = "\r\n".join(json.dumps(row, ensure_ascii=False) for row in rows) + "\r\n"
        completed = subprocess.CompletedProcess(
            args=["renderer"], returncode=0, stdout=stdout, stderr=""
        )
        with mock.patch(
            "scripts.check_wikijump_full_pages.subprocess.run",
            return_value=completed,
        ):
            rendered = run_renderer(Path("renderer"), cases)
        self.assertEqual(rendered, rows)


if __name__ == "__main__":
    unittest.main()
