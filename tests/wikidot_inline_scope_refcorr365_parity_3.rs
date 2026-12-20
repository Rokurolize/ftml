use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::Render;
use ftml::render::html::HtmlRender;
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

fn render_wikidot(wikitext: &str) -> String {
    let mut text = wikitext.to_owned();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    ftml::preprocess_for_layout(&mut text, settings.layout);
    let tokens = ftml::tokenize(&text);
    let page_info = PageInfo {
        page: Cow::Borrowed("inline-scope-parity"),
        category: None,
        site: Cow::Borrowed("scp-wiki"),
        title: Cow::Borrowed("Inline scope parity"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("en"),
    };
    let (tree, _errors) = ftml::parse(&tokens, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn wikidot_refcorr365_inline_scope_parity_part3() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "refcorr365-ds07",
            "[[ul]][[li]]x\n\n|| h ||\n[[/li]][[/ul]]tail\n\n[reader@example.org [[$pts$]]]",
            "<ul>\n<li>x<table class=\"wiki-content-table\">\n<tr>\n<td>h</td>\n</tr>\n</table></li>\n</ul>\ntail\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�71�</span></p>",
        ),
        (
            "refcorr365-ds08",
            "[[ul]][[li]]x\n\n|| h ||\n[[/li]][[/ul]]\ntail\n\n[reader@example.org [[$pts$]]]",
            "<ul>\n<li>x<table class=\"wiki-content-table\">\n<tr>\n<td>h</td>\n</tr>\n</table></li>\n</ul>\ntail\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�71�</span></p>",
        ),
        (
            "refcorr365-ds13",
            "[[ol_]][[li]]x\n|| h ||\n[[/li]][[/ol]]tail\n\n[reader@example.org [[$pts$]]]",
            "<ol>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>h</td>\n</tr>\n</table></li>\n</ol>\ntail\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�61�</span></p>",
        ),
        (
            "refcorr365-ds16",
            "[[ol_]][[li]]x\n\n|| h ||\n[[/li]][[/ol]]tail\n\n[reader@example.org [[$pts$]]]",
            "<ol>\n<li>x<table class=\"wiki-content-table\">\n<tr>\n<td>h</td>\n</tr>\n</table></li>\n</ol>\ntail\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�71�</span></p>",
        ),
        (
            "refcorr365-ds18",
            "[[ol_]][[li]]x\n\n|| h ||\n[[/li]][[/ol]]\n\nnext\n\n[reader@example.org [[$pts$]]]",
            "<ol>\n<li>x<table class=\"wiki-content-table\">\n<tr>\n<td>h</td>\n</tr>\n</table></li>\n</ol>\nnext<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�71�</span></p>",
        ),
        (
            "refcorr365-ds25",
            "[[ul]][[li]]x\n|| z ||\n[[/li]][[/ul]]\n[[/div]]\n\n[reader@example.org [[$pts$]]]",
            "<ul>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>z</td>\n</tr>\n</table></li>\n</ul>\n[[/div]]\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�61�</span></p>",
        ),
        (
            "refcorr365-ds26",
            "[[ul]][[li]]x\n|| z ||\n[[/li]][[/ul]]\n+ heading\n\n[reader@example.org [[$pts$]]]",
            "<ul>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>z</td>\n</tr>\n</table></li>\n</ul><br />\n<h1 id=\"toc0\"><span>heading</span></h1><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�51�</span></p>",
        ),
        (
            "refcorr365-dt07",
            "[[ol_]][[li]]0[[/li]][[li_]]lead\n|| a || b ||\nafter\n[[/li]][[/ol]]\n\n[reader@example.org [[$tli$]]]",
            "<ol>\n<li>0[[li_]]lead<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n<p>after<br />\n[[/li]]</p>\n</li>\n</ol><span class=\"wiki-email\">gro.elpmaxe|redaer#�71�</span>",
        ),
        (
            "refcorr365-dt17",
            "[[ul]][[li]]0[[/li]][[li]]text\n|| h ||\n[[/li]][[/ul]]\n\n[reader@example.org [[$tli$]]]",
            "<ul>\n<li>0</li>\n<li>text<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>h</td>\n</tr>\n</table></li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#�71�</span>",
        ),
        (
            "refcorr365-dt18",
            "[[ul]][[li]]0[[/li]][[li]]text\n|| h ||\n[[/li]][[/ul]]\nthen\n\n[reader@example.org [[$tli$]]]",
            "<ul>\n<li>0</li>\n<li>text<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>h</td>\n</tr>\n</table></li>\n</ul>\nthen\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�81�</span></p>",
        ),
        (
            "refcorr365-dt25",
            "[[ul_]][[li]]0[[/li]][[li_]]text\n|| h ||\n[[/li]][[/ul]]\n\n[reader@example.org [[$tli$]]]",
            "<ul>\n<li>0[[li_]]text<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>h</td>\n</tr>\n</table>\n<p>[[/li]]</p>\n</li>\n</ul><span class=\"wiki-email\">gro.elpmaxe|redaer#�41�</span>",
        ),
        (
            "refcorr365-dt26",
            "[[ul_]][[li]]0[[/li]][[li_]]text\n|| h ||\n[[/li]][[/ul]]\nthen\n\n[reader@example.org [[$tli$]]]",
            "<ul>\n<li>0[[li_]]text<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>h</td>\n</tr>\n</table>\n<p>[[/li]]</p>\n</li>\n</ul>\nthen\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�61�</span></p>",
        ),
        (
            "refcorr365-dt30",
            "[[ol]][[li]]0[[/li]][[li]]\n|| a ||\n[[/li]][[li]]end[[/li]][[/ol]]\n\npic\n\n[reader@example.org [[$tli$]]]",
            "<ol>\n<li>0</li>\n<li>|| a ||<br /></li>\n<li>end</li>\n</ol><br />\npic<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�51�</span></p>",
        ),
        (
            "refcorr365-du04",
            "[[ul]]\n[[li]]outer1\n[[ul]]\n[[li]]inner\n|| z ||[[/li]]\n[[/ul]]\n[[/li]]\n[[li]]outer2[[/li]]\n[[/ul]]\n\n[reader@example.org [[$tlq$]]]",
            "<ul>\n<li>outer1<br />\n\n<ul>\n<li>inner<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>z</td>\n</tr>\n</table>\n\n\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�31�</span></p>",
        ),
        (
            "refcorr365-du08",
            "[[ul]]\n[[li]]outer1\n[[ul_]]\n[[li]]inner\n|| z ||[[/li]]\n[[/ul]]\n[[/li]]\n[[li]]outer2[[/li]]\n[[/ul]]\n\n[reader@example.org [[$tlq$]]]",
            "<ul>\n<li>outer1\n<ul>\n<li>inner<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>z</td>\n</tr>\n</table>\n\n\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�31�</span></p>",
        ),
        (
            "refcorr365-dv03",
            "[[ul_]]\n[[li]]\nx\n|| v ||\n\nafter\n[[/li]]\n[[/ul]]\n\n[reader@example.org [[$lo$]]]",
            "<ul>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>v</td>\n</tr>\n</table>\n<p>after<br /></p>\n</li>\n</ul><span class=\"wiki-email\">gro.elpmaxe|redaer#�51�</span>",
        ),
        (
            "refcorr365-dw19",
            "[[ol_]][[li]]lead\n\n|| a ||\n\ntail[[/li]][[/ol]]\n\n[reader@example.org [[$st$]]]",
            "<ol>\n<li>lead<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table>\n<p>tail</p>\n</li>\n</ol><span class=\"wiki-email\">gro.elpmaxe|redaer#�51�</span>",
        ),
        (
            "refcorr365-dw22",
            "[[ol_]][[li]]lead\n\n|| a ||\n\n[*https://example.org ext2][[/li]][[/ol]]\n\n[reader@example.org [[$st$]]]",
            "<ol>\n<li>lead<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table>\n<p><a href=\"https://example.org\" target=\"_blank\">ext2</a></p>\n</li>\n</ol><span class=\"wiki-email\">gro.elpmaxe|redaer#�51�</span>",
        ),
        (
            "refcorr365-ds10",
            "[[ul]][[li]]x\n|| h ||\n|| y ||\n[[/li]][[/ul]]tail\n\n[reader@example.org [[$pts$]]]",
            "<ul>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>h</td>\n</tr>\n<tr>\n<td>y</td>\n</tr>\n</table></li>\n</ul>\ntail\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�02�</span></p>",
        ),
        (
            "refcorr365-ds11",
            "[[ul]][[li]]x\n|| h ||\n|| y ||\n[[/li]][[/ul]]\ntail\n\n[reader@example.org [[$pts$]]]",
            "<ul>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>h</td>\n</tr>\n<tr>\n<td>y</td>\n</tr>\n</table></li>\n</ul>\ntail\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�02�</span></p>",
        ),
        (
            "refcorr365-ds14",
            "[[ol_]][[li]]x\n|| h ||\n[[/li]][[/ol]]\ntail\n\n[reader@example.org [[$pts$]]]",
            "<ol>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>h</td>\n</tr>\n</table></li>\n</ol>\ntail\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�61�</span></p>",
        ),
        (
            "refcorr365-ds15",
            "[[ol_]][[li]]x\n|| h ||\n[[/li]][[/ol]]\n\nnext\n\n[reader@example.org [[$pts$]]]",
            "<ol>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>h</td>\n</tr>\n</table></li>\n</ol>\nnext<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�61�</span></p>",
        ),
        (
            "refcorr365-ds27",
            "[[ul]][[li]]x\n|| z ||\n[[/li]][[/ul]]\n[[span]]s[[/span]]\n\n[reader@example.org [[$pts$]]]",
            "<ul>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>z</td>\n</tr>\n</table></li>\n</ul><span>s</span><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�81�</span></p>",
        ),
        (
            "refcorr365-dt08",
            "[[ol_]][[li]]0[[/li]][[li_]]lead\n|| a || b ||\n\nafter\n[[/li]][[/ol]]\n\n[reader@example.org [[$tli$]]]",
            "<ol>\n<li>0[[li_]]lead<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n<p>after<br />\n[[/li]]</p>\n</li>\n</ol><span class=\"wiki-email\">gro.elpmaxe|redaer#�71�</span>",
        ),
        (
            "refcorr365-dt10",
            "[[ol_]][[li]]0[[/li]][[li_]]lead\n\n|| a || b ||\nafter\n[[/li]][[/ol]]\n\n[reader@example.org [[$tli$]]]",
            "<ol>\n<li>0[[li_]]lead<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n<p>after<br />\n[[/li]]</p>\n</li>\n</ol><span class=\"wiki-email\">gro.elpmaxe|redaer#�81�</span>",
        ),
        (
            "refcorr365-dt11",
            "[[ol_]][[li]]0[[/li]][[li_]]lead\n\n|| a || b ||\n\nafter\n[[/li]][[/ol]]\n\n[reader@example.org [[$tli$]]]",
            "<ol>\n<li>0[[li_]]lead<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n<p>after<br />\n[[/li]]</p>\n</li>\n</ol><span class=\"wiki-email\">gro.elpmaxe|redaer#�81�</span>",
        ),
        (
            "refcorr365-dw07",
            "text\n[[ul_]][[li]]x\n\ny[[/li]][[li]]z[[/li]][[/ul]]\nafter\n\n[reader@example.org [[$st$]]]",
            "<p>text</p><ul>\n<li>x\n<p>y</p>\n</li>\n<li>z</li>\n</ul>\nafter\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�31�</span></p>",
        ),
        (
            "refcorr365-dw10",
            "text\n[[ul_]][[li]]x\n\ny[[/li]][[li]][[footnote]]f[[/footnote]][[/li]][[/ul]]\nafter\n\n[reader@example.org [[$st$]]]",
            "<p>text</p><ul>\n<li>x\n<p>y</p>\n</li>\n<li><sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></li>\n</ul>\nafter\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�81�</span></p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. f</div></div>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}
