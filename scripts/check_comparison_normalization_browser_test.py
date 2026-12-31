import json
import subprocess
import unittest
from pathlib import Path
from unittest import mock

from scripts.check_comparison_normalization_browser import (
    browser_document,
    current_normalization_inputs,
    extract_browser_results,
    render_ftml,
)


class ComparisonNormalizationBrowserTest(unittest.TestCase):
    def test_contracts_resolve_to_current_cases_and_references(self):
        rows = current_normalization_inputs()
        self.assertEqual(len(rows), 43)
        self.assertEqual(len({row["case_id"] for row in rows}), 43)
        self.assertTrue(all(row["source"] for row in rows))
        self.assertTrue(all("wikidot_html" in row for row in rows))
        self.assertTrue(all("difference_class" in row for row in rows))

    def test_browser_document_embeds_only_base64_fragment_payloads(self):
        document = browser_document(
            [
                {
                    "case_id": "example",
                    "difference_class": "page-preview-root-whitespace",
                    "wikidot_html": "<p>A</p>",
                    "ftml_html": "<p>A</p>",
                }
            ]
        )
        self.assertIn('"case_id":"example"', document)
        self.assertNotIn("<p>A</p>", document)
        self.assertIn("trimRootWhitespace", document)

    def test_extract_browser_results_decodes_dumped_pre_text(self):
        dumped = '<html><body><pre id="result">[{&quot;case_id&quot;:&quot;x&quot;,&quot;equal&quot;:true}]</pre></body></html>'
        self.assertEqual(
            extract_browser_results(dumped),
            [{"case_id": "x", "equal": True}],
        )

    def test_render_ftml_keeps_unicode_line_separators_and_handles_crlf(self):
        rows = [
            {
                "case_id": "line-separator",
                "source": "A\u2028B",
                "wikidot_html": "<p>A\u2028B</p>",
                "difference_class": "example",
            },
            {
                "case_id": "paragraph-separator",
                "source": "A\u2029B",
                "wikidot_html": "<p>A\u2029B</p>",
                "difference_class": "example",
            },
        ]
        results = [
            {"status": "rendered", "case_id": row["case_id"], "html": f"<p>{row['source']}</p>"}
            for row in rows
        ]
        stdout = (
            "\r\n".join(json.dumps(result, ensure_ascii=False) for result in results) + "\r\n"
        )
        completed = subprocess.CompletedProcess(
            args=["renderer"], returncode=0, stdout=stdout, stderr=""
        )
        with mock.patch(
            "scripts.check_comparison_normalization_browser.subprocess.run",
            return_value=completed,
        ):
            rendered = render_ftml(Path("renderer"), rows)
        self.assertEqual(
            rendered,
            {row["case_id"]: f"<p>{row['source']}</p>" for row in rows},
        )


if __name__ == "__main__":
    unittest.main()
