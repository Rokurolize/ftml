import unittest
from pathlib import Path
from unittest import mock

from scripts.refcorr_diff import (
    DEFAULT_MIN_MODERN_SUITE,
    REF_INCLUDE_PAGES,
    REF_PAGE_TITLES,
    _ftml_payload_case,
    _php_payload_case,
    discover_modern_suites,
    normalize_html,
    run_php_oracle,
)


class DiscoverModernSuitesTest(unittest.TestCase):
    SAMPLE_TREE = "\n".join(
        [
            "conformance/refcorr55/cases.jsonl",
            "conformance/refcorr55/expected.json",
            "conformance/refcorr123/cases.jsonl",
            "conformance/refcorr123/expected.json",
            "conformance/refcorr124/cases.jsonl",
            "conformance/refcorr124/expected.json",
            "conformance/refcorr220/cases.jsonl",
            "conformance/refcorr220/expected.json",
            "conformance/refcorr221/cases.jsonl",
        ]
    )

    def test_default_skips_legacy_suites_below_124(self):
        with mock.patch("subprocess.check_output", return_value=self.SAMPLE_TREE):
            self.assertEqual(
                discover_modern_suites(Path("/tmp/repo"), "origin/main"),
                ["refcorr124", "refcorr220"],
            )
        self.assertEqual(DEFAULT_MIN_MODERN_SUITE, 124)

    def test_custom_min_suite_and_all_suites(self):
        with mock.patch("subprocess.check_output", return_value=self.SAMPLE_TREE):
            self.assertEqual(
                discover_modern_suites(Path("/tmp/repo"), "origin/main", min_suite=0),
                ["refcorr55", "refcorr123", "refcorr124", "refcorr220"],
            )
            self.assertEqual(
                discover_modern_suites(Path("/tmp/repo"), "origin/main", min_suite=200),
                ["refcorr220"],
            )


class UserDirectoryPayloadTest(unittest.TestCase):
    def test_gallery_revision_files(self):
        case = {"id": "attached", "source": "[[gallery]]"}
        self.assertEqual(_ftml_payload_case(case)["files"], [])
        for build in (_ftml_payload_case, _php_payload_case):
            files = ["test-image.png"]
            self.assertEqual(build(dict(case, files=files))["files"], files)

    def test_both_renderers_receive_resolved_and_absent_users(self):
        case = {"id": "directory", "source": "[[user xay]] [[user xiy]]"}
        for build in (_ftml_payload_case, _php_payload_case):
            self.assertNotIn("users", build(case))
            users = {"xay": {"id": 4710858, "name": "xay"}, "xiy": None}
            self.assertEqual(build(dict(case, users=users))["users"], users)

    @mock.patch("scripts.refcorr_diff._git_rev_parse", return_value="sha")
    @mock.patch("scripts.refcorr_diff._save_php_oracle_cache")
    @mock.patch("scripts.refcorr_diff._load_php_oracle_cache")
    @mock.patch("scripts.refcorr_diff._run_php_batch_once")
    def test_user_directory_does_not_reuse_synthetic_user_cache(self, batch, load, save, rev):
        case = {"id": "user", "source": "[[user xiy]]", "users": {"xiy": None}}
        load.return_value = {"user": "synthetic"}
        batch.return_value = {"user": "absent"}
        self.assertEqual(run_php_oracle(Path("."), "main", [case], {}), {"user": "absent"})
        self.assertEqual(run_php_oracle(Path("."), "main", [case], {}), {"user": "absent"})
        batch.assert_called_once()
        self.assertEqual(load.return_value["user"], "synthetic")


class NormalizeHtmlHarnessNoiseTest(unittest.TestCase):
    def test_self_closing_hr_and_img(self):
        self.assertEqual(
            normalize_html('<div><hr><img src="a.png" alt="a" class="image"></div>'),
            normalize_html('<div>\n<hr />\n<img src="a.png" alt="a" class="image" /></div>'),
        )

    def test_newpage_class_and_apostrophe_entity(self):
        self.assertEqual(
            normalize_html('<p><a href="/foo:bar">bar</a></p>'),
            normalize_html('<p><a class="newpage" href="/foo:bar">bar</a></p>'),
        )
        self.assertEqual(
            normalize_html("<p><a onclick=\"fn(event, &#39;+a&#39;)\">T</a></p>"),
            normalize_html("<p><a onclick=\"fn(event, '+a')\">T</a></p>"),
        )
        self.assertEqual(
            normalize_html('<p><a href="/x" target="_blank">t</a></p>'),
            normalize_html('<p><a target="_blank" href="/x">t</a></p>'),
        )
        self.assertEqual(
            normalize_html(
                '<p>Included page &quot;&quot; does not exist (<a href="//edit/true">create it now</a>)</p>'
            ),
            normalize_html(
                '<p>Included page &quot;&quot; does not exist (<a href="/edit/true">create it now</a>)</p>'
            ),
        )
        self.assertNotEqual(
            normalize_html('<p><a href="//edit/true">edit</a></p>'),
            normalize_html('<p><a href="/edit/true">edit</a></p>'),
        )

    def test_gallery_box_id_and_cdn_script(self):
        ftml = (
            '<div class="gallery-box" id="gallery-box-813496"></div>\n'
            '<script type="text/javascript" src="https://d3g0gp89917ko0.cloudfront.net/v--1e049c54eb7c/common--javascript/lightbox-jquery.js"></script>\n'
            '<script type="text/javascript">\njQuery(\'#gallery-box-813496 a.with-lb\').lightBox();\n</script>'
        )
        php = (
            '<div class="gallery-box" id="gallery-box-0"></div>\n'
            '<script type="text/javascript" src="/common--javascript/lightbox-jquery.js"></script>\n'
            '<script type="text/javascript">\njQuery(\'#gallery-box-0 a.with-lb\').lightBox();\n</script>'
        )
        self.assertEqual(normalize_html(ftml), normalize_html(php))

    def test_tabview_hash_and_yui_scripts(self):
        ftml = (
            '<ul>\n<li>x</li>\n</ul><br />\n'
            '<div id="wiki-tabview-cb1b29f812e5161287fa4c26392f9b9a" class="yui-navset"></div>'
        )
        php = (
            '<ul>\n<li>x</li>\n</ul>\n<br />\n'
            '<script type="text/javascript" src="/common--javascript/yahooui/tabview-min.js"></script>\n'
            '<div id="wiki-tabview-0" class="yui-navset"></div>\n'
            '<script type="text/javascript">\n//<![CDATA[\n'
            'OZONE.dom.onDomReady(function(){\n'
            'var tabView0 = new YAHOO.widget.TabView(\'wiki-tabview-0\');\n'
            '}, "dummy-ondomready-block");\n//]]>\n</script>'
        )
        self.assertEqual(normalize_html(ftml), normalize_html(php))

    def test_printuser_offline_url_and_uid(self):
        ftml = (
            '<span class="printuser"><a href="/user:info/lubomir" '
            'onclick="WIKIDOT.page.listeners.userInfo(0); return false;">lubomir</a></span>'
        )
        php = (
            '<span class="printuser"><a href="https://www.wikidot.com/user:info/lubomir" '
            'onclick="WIKIDOT.page.listeners.userInfo(4496200); return false;">lubomir</a></span>'
        )
        self.assertEqual(normalize_html(ftml), normalize_html(php))
        self.assertNotEqual(
            normalize_html(ftml, normalize_user_ids=False),
            normalize_html(php, normalize_user_ids=False),
        )
        wrong = (
            '<span class="printuser"><a href="https://www.wikidot.com/user:info/lubomir" '
            'onclick="WIKIDOT.page.listeners.userInfo(176895); return false;">lubomir</a></span>'
        )
        recorded = (
            '<span class="printuser"><a href="https://www.wikidot.com/user:info/lubomir" '
            'onclick="WIKIDOT.page.listeners.userInfo(4496200); return false;">lubomir</a></span>'
        )
        self.assertEqual(normalize_html(wrong), normalize_html(recorded))
        self.assertNotEqual(
            normalize_html(wrong, normalize_user_ids=False),
            normalize_html(recorded, normalize_user_ids=False),
        )

    def test_heading_and_hr_newlines_without_hiding_structural_diffs(self):
        self.assertEqual(
            normalize_html('<h1><span>A</span></h1><p>b</p>'),
            normalize_html('<h1><span>A</span></h1>\n<p>b</p>'),
        )
        self.assertNotEqual(
            normalize_html('<div class="inner"><p>hello</p><hr></div>'),
            normalize_html('<div class="inner">hello\n<hr /></div>'),
        )


    def test_wiki_email_probe_counter_normalization_and_opt_out(self):
        ftml = '<p>x</p><p><span class="wiki-email">gro.elpmaxe|redaer#\ufffd5\ufffd</span></p>'
        php = '<p>x</p>\n<p><span class="wiki-email">gro.elpmaxe|redaer#\ufffd31\ufffd</span></p>'
        self.assertEqual(normalize_html(ftml), normalize_html(php))
        self.assertNotEqual(
            normalize_html(ftml, normalize_email_probe_counter=False),
            normalize_html(php, normalize_email_probe_counter=False),
        )

    def test_wiki_email_preserves_structural_diffs(self):
        # Multi-token or malformed email payloads must remain distinct.
        self.assertNotEqual(
            normalize_html('<p><span class="wiki-email">gro.elpmaxe|redaer#|\ufffd1\ufffd|\ufffd2\ufffd</span></p>'),
            normalize_html('<p><span class="wiki-email">gro.elpmaxe|redaer#\ufffd1\ufffd</span></p>'),
        )
        self.assertNotEqual(
            normalize_html('<p><span class="wiki-email">gro.elpmaxe|redaer#\ufffd5\ufffd</span></p>'),
            normalize_html('<p><span class="wiki-email">gro.elpmaxe|rehto#\ufffd5\ufffd</span></p>'),
        )

    def test_live_capture_seed_ids(self):
        # Live captures seed footnote/footnoteref/bibitem/equation IDs with a
        # random per-page number and bibcite IDs with seed + hash; both must
        # collapse to the reference's unseeded form without merging items.
        live = (
            '<a id="footnoteref-621479-1" '
            'onclick="WIKIDOT.page.utils.scrollToReference(\'footnote-621479-1\')">1</a>'
            '<div id="footnote-621479-1"></div>'
            '<div id="bibitem-876121-1"></div>'
            '<div class="math-equation" id="equation-650241-1"></div>'
            '<a id="bibcite-876121-1-63699a">1</a>'
        )
        reference = (
            '<a id="footnoteref-SEED-1" '
            'onclick="WIKIDOT.page.utils.scrollToReference(\'footnote-SEED-1\')">1</a>'
            '<div id="footnote-SEED-1"></div>'
            '<div id="bibitem-1"></div>'
            '<div class="math-equation" id="equation-1"></div>'
            '<a id="bibcite-1-83621a">1</a>'
        )
        self.assertEqual(normalize_html(live), normalize_html(reference))
        self.assertNotEqual(
            normalize_html('<div id="footnote-621479-1"></div>'),
            normalize_html('<div id="footnote-621479-2"></div>'),
        )

    def test_refcorr356_fixture_titles_and_includes_in_payload(self):
        self.assertEqual(REF_PAGE_TITLES["muse-probe-r2link-free-exists"], "probe exists")
        self.assertEqual(REF_PAGE_TITLES["muse-probe-r2link-free-exists2"], "probe exists2")
        self.assertEqual(
            REF_PAGE_TITLES["muse-probe-agy-hunt-title-target"],
            'Hunt\'s "Title" & <Test>',
        )
        plain = _ftml_payload_case({"id": "c1", "source": "[[[muse-probe-r2link-free-exists|]]]"})
        self.assertEqual(plain["page_titles"], REF_PAGE_TITLES)
        self.assertNotIn("include_pages", plain)
        with_inc = _ftml_payload_case(
            {"id": "c2", "source": "[[include muse-probe-r2link-free-exists]]"}
        )
        self.assertEqual(with_inc["include_pages"], REF_INCLUDE_PAGES)
        self.assertEqual(REF_INCLUDE_PAGES["wpr-p7r32-02"], "[[gallery]]")
        self.assertNotIn("page_context", plain)
        with_page = _ftml_payload_case(
            {"id": "c3", "source": "[[image a.png]]", "page": "wpr-p7r32-05"}
        )
        self.assertEqual(
            with_page["page_context"],
            {"site": "syntax-differential", "page": "wpr-p7r32-05"},
        )
        with_empty_page = _ftml_payload_case(
            {"id": "c4", "source": "[[image a.png]]", "page": ""}
        )
        self.assertEqual(
            with_empty_page["page_context"],
            {"site": "syntax-differential", "page": ""},
        )
        self.assertNotIn("tags", plain)
        with_tags = _ftml_payload_case(
            {"id": "c5", "source": "[[iftags a]]yes[[/iftags]]", "tags": ["a"]}
        )
        self.assertEqual(with_tags["tags"], ["a"])


if __name__ == "__main__":
    unittest.main()
