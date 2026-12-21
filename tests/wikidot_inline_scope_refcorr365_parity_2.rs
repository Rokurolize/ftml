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
fn wikidot_refcorr365_inline_scope_parity_part2() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "refcorr365-dv14",
            "[[div_]]\n[[ul]][[li]]: k1 : v1\n\n|| c1 || c2 ||\n\ntail[[/li]][[li]]i2[[/li]][[/ul]]\n[[/div]]\n\npara\n\n[reader@example.org [[$lo$]]]",
            "<div><ul>\n<li>: k1 : v1<table class=\"wiki-content-table\">\n<tr>\n<td>c1</td>\n<td>c2</td>\n</tr>\n</table>tail</li>\n<li>i2</li>\n</ul></div><p>para</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�12�</span></p>",
        ),
        (
            "refcorr365-dv15",
            "[[ol_]][[li]]: k1 : v1\n\n|| c1 || c2 ||\n\ntail[[/li]][[li]]i2[[/li]][[/ol]]\n\npara\n\n[reader@example.org [[$lo$]]]",
            "<ol>\n<li>: k1 : v1<table class=\"wiki-content-table\">\n<tr>\n<td>c1</td>\n<td>c2</td>\n</tr>\n</table>\n<p>tail</p>\n</li>\n<li>i2</li>\n</ol>\npara<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�12�</span></p>",
        ),
        (
            "refcorr365-dv16",
            "[[note]]\n[[ol_]][[li]]lead\n\n|| c1 || c2 ||\n\ntail[[/li]][[li]]i2[[/li]][[/ol]]\n[[/note]]\n\npara\n\n[reader@example.org [[$lo$]]]",
            "<div class=\"wiki-note\"><ol>\n<li>lead<table class=\"wiki-content-table\">\n<tr>\n<td>c1</td>\n<td>c2</td>\n</tr>\n</table>tail</li>\n<li>i2</li>\n</ol></div><p>para</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�12�</span></p>",
        ),
        (
            "refcorr365-dv17",
            "[[note]]\n[[ul_]][[li]]lead\n\n|| c1 || c2 ||\n\ntail[[/li]][[/ul]]\n[[/note]]\n\n[reader@example.org [[$lo$]]]",
            "<div class=\"wiki-note\"><ul>\n<li>lead<table class=\"wiki-content-table\">\n<tr>\n<td>c1</td>\n<td>c2</td>\n</tr>\n</table>tail</li>\n</ul></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�71�</span></p>",
        ),
        (
            "refcorr365-dv18",
            "[[collapsible show=\"Open\" hide=\"Close\"]]\n[[ol_]][[li]]lead\n\n|| c1 || c2 ||\n\ntail[[/li]][[li]]i2[[/li]][[/ol]]\n[[/collapsible]]\n\n[reader@example.org [[$lo$]]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Open</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></div><div class=\"collapsible-block-content\"><ol>\n<li>lead<table class=\"wiki-content-table\">\n<tr>\n<td>c1</td>\n<td>c2</td>\n</tr>\n</table>tail</li>\n<li>i2</li>\n</ol></div></div></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�91�</span></p>",
        ),
        (
            "refcorr365-dv19",
            "[[note]]\nleadtxt\n[[ol_]][[li]]lead\n\n|| c1 || c2 ||\n\ntail[[/li]][[li]]i2[[/li]][[/ol]]\n[[/note]]\n\npara\n\n[reader@example.org [[$lo$]]]",
            "<div class=\"wiki-note\"><p>leadtxt</p><ol>\n<li>lead<table class=\"wiki-content-table\">\n<tr>\n<td>c1</td>\n<td>c2</td>\n</tr>\n</table>tail</li>\n<li>i2</li>\n</ol></div><p>para</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�32�</span></p>",
        ),
        (
            "refcorr365-dv20",
            "[[collapsible show=\"Open\" hide=\"Close\"]]\nleadtxt\n[[ol_]][[li]]lead\n\n|| c1 || c2 ||\n\ntail[[/li]][[li]]i2[[/li]][[/ol]]\n[[/collapsible]]\n\n[reader@example.org [[$lo$]]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Open</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></div><div class=\"collapsible-block-content\"><p>leadtxt</p><ol>\n<li>lead<table class=\"wiki-content-table\">\n<tr>\n<td>c1</td>\n<td>c2</td>\n</tr>\n</table>tail</li>\n<li>i2</li>\n</ol></div></div></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�12�</span></p>",
        ),
        (
            "refcorr365-dv21",
            "[[ol_]][[li]]lead\n\n|| a || b ||\n\ntail[[footnote]]f1[[/footnote]][[/li]][[li]]i2[[/li]][[/ol]]\n\n[[footnoteblock]]\n\n[reader@example.org [[$lo$]]]",
            "<ol>\n<li>lead<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>tail<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></li>\n<li>i2</li>\n</ol><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. f1</div></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�42�</span></p>",
        ),
        (
            "refcorr365-dv22",
            "||~ H1 ||~ H2 ||\n||< ^^sup^^ ||> ,,sub,, ||\n|||| {{mono}} ||\n\n[[ul_]][[li]][[size 115%]]big[[/size]] [https://example.com ext]\n\n^^sup^^[[/li]][[li]][[footnote]]fn[[/footnote]][[/li]][[/ul]]\n[[ul_]][[li]]@@raw@@\n\n|| a || b ||\n\n[[size 115%]]big[[/size]][[/li]][[/ul]]\n\n[[ol]][[li]][[size 115%]]big[[/size]] ##green|emerald## _\n^^sup^^[[/li]][[li]]__under__ --strike--[[/li]][[/ol]]\n\n[[f>image https://example.com/i.png alt=\"i\"]]\n\n[reader@example.org [[$lo$]]]",
            "<table class=\"wiki-content-table\">\n<tr>\n<th>H1</th>\n<th>H2</th>\n</tr>\n<tr>\n<td style=\"text-align: left;\"><sup>sup</sup></td>\n<td style=\"text-align: right;\"><sub>sub</sub></td>\n</tr>\n<tr>\n<td colspan=\"2\"><tt>mono</tt></td>\n</tr>\n</table><p><sup>sup</sup></p><ul>\n<li><sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></li>\n</ul><ul>\n<li><span style=\"white-space: pre-wrap;\">raw</span><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n<p><span style=\"font-size:115%;\">big</span></p>\n</li>\n</ul><ol>\n<li><span style=\"font-size:115%;\">big</span> <span style=\"color: green\">emerald</span><br />\n<sup>sup</sup></li>\n<li><span style=\"text-decoration: underline;\">under</span> <span style=\"text-decoration: line-through;\">strike</span></li>\n</ol><div class=\"image-container floatright\"><img src=\"https://example.com/i.png\" alt=\"i\" class=\"image\"></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�36�</span></p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. fn</div></div>",
        ),
        (
            "refcorr365-dv23",
            "|| a || b ||\n\n[[ul_]][[li]]x\n\ny[[/li]][[li]]z[[/li]][[/ul]]\n[[ul_]][[li]]p\n\n|| c || d ||\n\nq[[/li]][[/ul]]\n\n[reader@example.org [[$lo$]]]",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p>y</p><ul>\n<li>z</li>\n</ul><ul>\n<li>p<table class=\"wiki-content-table\">\n<tr>\n<td>c</td>\n<td>d</td>\n</tr>\n</table>\n<p>q</p>\n</li>\n</ul><span class=\"wiki-email\">gro.elpmaxe|redaer#�13�</span>",
        ),
        (
            "refcorr365-dv26",
            "|| bracket ||\n[[ul_]][[li]]text\n\n|| h ||\n\ntail[[/li]][[/ul]]\n[[div]]\nend\n[[/div]]\n\n[reader@example.org [[$lo$]]]",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>bracket</td>\n</tr>\n</table><table class=\"wiki-content-table\">\n<tr>\n<td>h</td>\n</tr>\n</table>\ntail<div><p>end</p></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�32�</span></p>",
        ),
        (
            "refcorr365-dv28",
            "|| bracket ||\n\n[[ul_]][[li]]text\n\n|| h ||\n\ntail[[/li]][[/ul]]\n[[div]]\nend\n[[/div]]\n\n[reader@example.org [[$lo$]]]",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>bracket</td>\n</tr>\n</table><table class=\"wiki-content-table\">\n<tr>\n<td>h</td>\n</tr>\n</table>\ntail<div><p>end</p></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�32�</span></p>",
        ),
        (
            "refcorr365-dw01",
            "|| a ||\n[[ul_]][[li]]x\n\ny[[/li]][[li]]z[[/li]][[/ul]]\nafter\n\n[reader@example.org [[$st$]]]",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><p>y</p><ul>\n<li>z</li>\n</ul>\nafter\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�71�</span></p>",
        ),
        (
            "refcorr365-dw02",
            "|| a ||\n[[ul_]][[li]]x\n\ny[[/li]][[li]]z[[/li]][[/ul]]\n[[ul_]][[li]]p\n\n|| a ||\n\nend[[/li]][[/ul]]\n\n[reader@example.org [[$st$]]]",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><p>y</p><ul>\n<li>z</li>\n</ul><ul>\n<li>p<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table>\n<p>end</p>\n</li>\n</ul><span class=\"wiki-email\">gro.elpmaxe|redaer#�72�</span>",
        ),
        (
            "refcorr365-dw03",
            "|| a ||\n[[ul_]][[li]]x\n\ny[[/li]][[li]]z[[/li]][[/ul]]\n[[ul_]][[li]]@@raw@@\n\n|| a ||\n\nend[[/li]][[/ul]]\n\n[reader@example.org [[$st$]]]",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><p>y</p><ul>\n<li>z</li>\n</ul><ul>\n<li><span style=\"white-space: pre-wrap;\">raw</span><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table>\n<p>end</p>\n</li>\n</ul><span class=\"wiki-email\">gro.elpmaxe|redaer#�82�</span>",
        ),
        (
            "refcorr365-dw04",
            "|| a ||\n[[ul_]][[li]]x\n\ny[[/li]][[li]][[footnote]]f[[/footnote]][[/li]][[/ul]]\nafter\n\n[reader@example.org [[$st$]]]",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><p>y</p><ul>\n<li><sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></li>\n</ul>\nafter\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�22�</span></p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. f</div></div>",
        ),
        (
            "refcorr365-dw05",
            "|| a ||\n[[ul_]][[li]]x\n\ny[[/li]][[li]][[footnote]]f[[/footnote]][[/li]][[/ul]]\n[[ul_]][[li]]p\n\n|| a ||\n\nend[[/li]][[/ul]]\n\n[reader@example.org [[$st$]]]",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><p>y</p><ul>\n<li><sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></li>\n</ul><ul>\n<li>p<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table>\n<p>end</p>\n</li>\n</ul><span class=\"wiki-email\">gro.elpmaxe|redaer#�23�</span><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. f</div></div>",
        ),
        (
            "refcorr365-dw06",
            "|| a ||\n[[ul_]][[li]]x\n\ny[[/li]][[li]][[footnote]]f[[/footnote]][[/li]][[/ul]]\n[[ul_]][[li]]@@raw@@\n\n|| a ||\n\nend[[/li]][[/ul]]\n\n[reader@example.org [[$st$]]]",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><p>y</p><ul>\n<li><sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></li>\n</ul><ul>\n<li><span style=\"white-space: pre-wrap;\">raw</span><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table>\n<p>end</p>\n</li>\n</ul><span class=\"wiki-email\">gro.elpmaxe|redaer#�33�</span><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. f</div></div>",
        ),
        (
            "refcorr365-dw20",
            "[[ol_]][[li]]lead\n\n|| a ||\n\ntail[[/li]][[/ol]]\n[[>]]\nright\n[[/>]]\n\n[reader@example.org [[$st$]]]",
            "<ol>\n<li>lead<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table>\n<p>tail</p>\n</li>\n</ol><div style=\"text-align: right;\"><p>right</p></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�32�</span></p>",
        ),
        (
            "refcorr365-dw21",
            "[[ol_]][[li]]lead\n\n|| a ||\n\ntail[[/li]][[/ol]]\n[[=]]\ncenter\n[[/=]]\n\n[reader@example.org [[$st$]]]",
            "<ol>\n<li>lead<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table>\n<p>tail</p>\n</li>\n</ol><div style=\"text-align: center;\"><p>center</p></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�32�</span></p>",
        ),
        (
            "refcorr365-dw23",
            "[[ol_]][[li]]lead\n\n|| a ||\n\n[*https://example.org ext2][[/li]][[/ol]]\n[[>]]\nright\n[[/>]]\n\n[reader@example.org [[$st$]]]",
            "<ol>\n<li>lead<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table>\n<p><a href=\"https://example.org\" target=\"_blank\">ext2</a></p>\n</li>\n</ol><div style=\"text-align: right;\"><p>right</p></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�32�</span></p>",
        ),
        (
            "refcorr365-dw24",
            "[[ol_]][[li]]lead\n\n|| a ||\n\n[*https://example.org ext2][[/li]][[/ol]]\n[[=]]\ncenter\n[[/=]]\n\n[reader@example.org [[$st$]]]",
            "<ol>\n<li>lead<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table>\n<p><a href=\"https://example.org\" target=\"_blank\">ext2</a></p>\n</li>\n</ol><div style=\"text-align: center;\"><p>center</p></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�32�</span></p>",
        ),
        (
            "refcorr365-ds04",
            "[[ul]][[li]]x\n|| h ||\n[[/li]][[/ul]]tail\n\n[reader@example.org [[$pts$]]]",
            "<ul>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>h</td>\n</tr>\n</table></li>\n</ul>\ntail\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�61�</span></p>",
        ),
        (
            "refcorr365-ds06",
            "[[ul]][[li]]x\n|| h ||\n[[/li]][[/ul]]\n\nnext\n\n[reader@example.org [[$pts$]]]",
            "<ul>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>h</td>\n</tr>\n</table></li>\n</ul><br />\nnext<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�71�</span></p>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}
