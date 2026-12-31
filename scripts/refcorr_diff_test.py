import json
import unittest

from scripts.refcorr_diff import _parse_cases, emit_rust_test, normalize_html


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

    def test_normalize_html_live_capture_seed_ids(self):
        # Live Wikidot captures carry a random per-page numeric seed in
        # footnote, footnoteref, bibitem, equation, and bibcite IDs; the
        # reference emits the SEED placeholder or the unseeded form.
        seeded = (
            '<a id="footnoteref-288729-1">1</a>'
            '<div id="footnote-288729-1"></div>'
            '<div id="bibitem-84821-1"></div>'
            '<div id="equation-58096-1"></div>'
            '<a id="bibcite-876121-1-63699a">1</a>'
        )
        unseeded = (
            '<a id="footnoteref-1">1</a>'
            '<div id="footnote-1"></div>'
            '<div id="bibitem-1"></div>'
            '<div id="equation-1"></div>'
            '<a id="bibcite-1-83621a">1</a>'
        )
        placeholder = (
            '<a id="footnoteref-SEED-1">1</a>'
            '<div id="footnote-SEED-1"></div>'
            '<div id="bibitem-SEED-1"></div>'
            '<div id="equation-1"></div>'
            '<a id="bibcite-1-SEED">1</a>'
        )
        self.assertEqual(normalize_html(seeded), normalize_html(unseeded))
        self.assertEqual(normalize_html(seeded), normalize_html(placeholder))

    def test_normalize_html_seed_ids_preserve_item_numbers(self):
        self.assertNotEqual(
            normalize_html('<div id="footnote-123456-1"></div>'),
            normalize_html('<div id="footnote-123456-2"></div>'),
        )
        self.assertNotEqual(
            normalize_html('<div id="equation-999873-1"></div>'),
            normalize_html('<div id="equation-999873-2"></div>'),
        )
        self.assertNotEqual(
            normalize_html('<a id="bibcite-876121-1-63699a">1</a>'),
            normalize_html('<a id="bibcite-2-83621a">1</a>'),
        )

    def test_parse_cases_keeps_unicode_line_separators_and_handles_crlf(self):
        values = [
            {"id": "line-separator", "source": "A\u2028B"},
            {"id": "paragraph-separator", "source": "A\u2029B"},
        ]
        cases_raw = (
            "\r\n".join(json.dumps(value, ensure_ascii=False) for value in values) + "\r\n"
        )
        self.assertEqual(_parse_cases(cases_raw), values)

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
