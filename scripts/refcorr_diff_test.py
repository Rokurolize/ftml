import unittest

from scripts.refcorr_diff import emit_rust_test, normalize_html


class RefcorrDiffTest(unittest.TestCase):
    def test_normalize_html_collapses_benign_intertag_whitespace_and_bibcite_id(self):
        php = (
            '<p>x</p>\n<div class="footnotes-footer">\n'
            '<div class="title">Footnotes</div>\n</div>'
        )
        ftml = '<p>x</p><div class="footnotes-footer"><div class="title">Footnotes</div></div>'
        self.assertEqual(normalize_html(php), normalize_html(ftml))

        bib_a = '<a id="bibcite-1-abcdef1234">1</a>'
        bib_b = '<a id="bibcite-1-9999999999">1</a>'
        self.assertEqual(normalize_html(bib_a), normalize_html(bib_b))

    def test_normalize_html_preserves_structural_diffs(self):
        self.assertNotEqual(
            normalize_html("<td>lead<br />\n<ul><li>a</li></ul></td>"),
            normalize_html("<td>lead\n<ul><li>a</li></ul></td>"),
        )
        self.assertNotEqual(
            normalize_html("<td><p>lead</p><ul><li>a</li></ul></td>"),
            normalize_html("<td>lead<ul><li>a</li></ul></td>"),
        )

    def test_emit_rust_test_formats_compact_table(self):
        snippet = emit_rust_test(
            "refcorr214",
            [{"id": "case-1", "source": "a\nb"}],
            {"case-1": "<p>a<br />\nb</p>"},
        )
        self.assertIn("fn wikidot_refcorr214_parity()", snippet)
        self.assertIn('"case-1"', snippet)
        self.assertIn('assert_eq!(render_wikidot(source), *expected, "case {id}");', snippet)


if __name__ == "__main__":
    unittest.main()
