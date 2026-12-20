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
fn wikidot_refcorr365_inline_scope_parity_part1() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "refcorr365-ds09",
            "[[ul]][[li]]x\n\n|| h ||\n[[/li]][[/ul]]\n\nnext\n\n[reader@example.org [[$pts$]]]",
            "<ul>\n<li>x<table class=\"wiki-content-table\">\n<tr>\n<td>h</td>\n</tr>\n</table></li>\n</ul><br />\nnext<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�81�</span></p>",
        ),
        (
            "refcorr365-ds29",
            "[[ul]][[li]]x\n|| z ||\n[[/li]][[/ul]]\n* x\n\n[reader@example.org [[$pts$]]]",
            "<ul>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>z</td>\n</tr>\n</table></li>\n</ul><ul>\n<li>x</li>\n</ul><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�02�</span></p>",
        ),
        (
            "refcorr365-ds30",
            "[[ul]][[li]]x\n|| z ||\n[[/li]][[/ul]]\n|| w ||\n\n[reader@example.org [[$pts$]]]",
            "<ul>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>z</td>\n</tr>\n</table></li>\n</ul>\n|| w ||\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�61�</span></p>",
        ),
        (
            "refcorr365-dt01",
            "[[ul]][[li]]0[[/li]][[li]]lead\n|| a || b ||\nafter\n[[/li]][[/ul]]\n\n[reader@example.org [[$tli$]]]",
            "<ul>\n<li>0</li>\n<li>lead<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n<p>after<br /></p>\n</li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#�02�</span>",
        ),
        (
            "refcorr365-dt02",
            "[[ul]][[li]]0[[/li]][[li]]lead\n|| a || b ||\n\nafter\n[[/li]][[/ul]]\n\n[reader@example.org [[$tli$]]]",
            "<ul>\n<li>0</li>\n<li>lead<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n<p>after<br /></p>\n</li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#�02�</span>",
        ),
        (
            "refcorr365-dt03",
            "[[ul]][[li]]0[[/li]][[li]]lead\n|| a || b ||\n\n\nafter\n[[/li]][[/ul]]\n\n[reader@example.org [[$tli$]]]",
            "<ul>\n<li>0</li>\n<li>lead<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n<p>after<br /></p>\n</li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#�02�</span>",
        ),
        (
            "refcorr365-dt04",
            "[[ul]][[li]]0[[/li]][[li]]lead\n\n|| a || b ||\nafter\n[[/li]][[/ul]]\n\n[reader@example.org [[$tli$]]]",
            "<ul>\n<li>0</li>\n<li>lead<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n<p>after<br /></p>\n</li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#�12�</span>",
        ),
        (
            "refcorr365-dt05",
            "[[ul]][[li]]0[[/li]][[li]]lead\n\n|| a || b ||\n\nafter\n[[/li]][[/ul]]\n\n[reader@example.org [[$tli$]]]",
            "<ul>\n<li>0</li>\n<li>lead<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n<p>after<br /></p>\n</li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#�12�</span>",
        ),
        (
            "refcorr365-dt06",
            "[[ul]][[li]]0[[/li]][[li]]lead\n\n|| a || b ||\n\n\nafter\n[[/li]][[/ul]]\n\n[reader@example.org [[$tli$]]]",
            "<ul>\n<li>0</li>\n<li>lead<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n<p>after<br /></p>\n</li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#�12�</span>",
        ),
        (
            "refcorr365-dt19",
            "[[ul]][[li]]0[[/li]][[li]]text\n|| h ||\n[[/li]][[/ul]]\n* y\n\n[reader@example.org [[$tli$]]]",
            "<ul>\n<li>0</li>\n<li>text<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>h</td>\n</tr>\n</table></li>\n</ul><ul>\n<li>y</li>\n</ul><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�22�</span></p>",
        ),
        (
            "refcorr365-dt20",
            "[[ul]][[li]]0[[/li]][[li]]text\n|| h ||\n[[/li]][[/ul]]\n|| second ||\n\n[reader@example.org [[$tli$]]]",
            "<ul>\n<li>0</li>\n<li>text<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>h</td>\n</tr>\n</table></li>\n</ul>\n|| second ||\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�81�</span></p>",
        ),
        (
            "refcorr365-du01",
            "[[ul]]\n[[li]]\n[[div]]\n> [[span]]\n> [[div]]\n> [[blockquote]]\n> ||c||\n> [[/blockquote]]\n> [[/div]]\n> [[/span]]\n[[/div]]\n[[/li]]\n[[/ul]]",
            "<ul>\n<li><div><blockquote><div><span>[[blockquote]]<br /></span><table class=\"wiki-content-table\">\n<tr>\n<td>c</td>\n</tr>\n</table><p><span>[[/blockquote]]</span></p></div><span><br /></span></blockquote></div><br /></li>\n</ul><br />\n",
        ),
        (
            "refcorr365-du07",
            "[[ul]]\n[[li]]outer1\n[[ul]]\n[[li]]inner\n|| z ||\ntext\n[[/li]]\n[[/ul]]\n[[/li]]\n[[li]]outer2[[/li]]\n[[/ul]]\n\n[reader@example.org [[$tlq$]]]",
            "<ul>\n<li>outer1<br />\n\n<ul>\n<li>inner<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>z</td>\n</tr>\n</table>\n<p>text<br /></p>\n</li>\n</ul>\n</li>\n<li>outer2</li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#�32�</span>",
        ),
        (
            "refcorr365-du11",
            "[[ul]]\n[[li]]outer1\n[[ul_]]\n[[li]]inner\n|| z ||\ntext\n[[/li]]\n[[/ul]]\n[[/li]]\n[[li]]outer2[[/li]]\n[[/ul]]\n\n[reader@example.org [[$tlq$]]]",
            "<ul>\n<li>outer1\n<ul>\n<li>inner<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>z</td>\n</tr>\n</table>\n<p>text<br /></p>\n</li>\n</ul>\n</li>\n<li>outer2</li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#�22�</span>",
        ),
        (
            "refcorr365-du12",
            "[[ul]]\n[[li]]\n> || A ||\n[[/li]]\n[[/ul]]\n\n[reader@example.org [[$tlq$]]]",
            "<ul>\n<li><blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>A</td>\n</tr>\n</table></blockquote></li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#�61�</span>",
        ),
        (
            "refcorr365-du13",
            "[[ul]]\n[[li]]\n> lead\n> || A ||\n[[/li]]\n[[/ul]]\n\n[reader@example.org [[$tlq$]]]",
            "<ul>\n<li><blockquote>lead<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>A</td>\n</tr>\n</table></blockquote></li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#�71�</span>",
        ),
        (
            "refcorr365-du14",
            "[[ul]]\n[[li]]\n> || A ||\n> after\n[[/li]]\n[[/ul]]\n\n[reader@example.org [[$tlq$]]]",
            "<ul>\n<li><blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>A</td>\n</tr>\n</table><p>after</p></blockquote></li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#�81�</span>",
        ),
        (
            "refcorr365-du15",
            "[[ul]]\n[[li]]\n> [[span]]\n> || A ||\n> [[/span]]\n[[/li]]\n[[/ul]]\n\n[reader@example.org [[$tlq$]]]",
            "<ul>\n<li><blockquote><span><br /></span><table class=\"wiki-content-table\">\n<tr>\n<td>A</td>\n</tr>\n</table></blockquote></li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#�12�</span>",
        ),
        (
            "refcorr365-du16",
            "[[ul]]\n[[li]]\n> [[div]]\n> || A ||\n> [[/div]]\n[[/li]]\n[[/ul]]\n\n[reader@example.org [[$tlq$]]]",
            "<ul>\n<li><blockquote><div><table class=\"wiki-content-table\">\n<tr>\n<td>A</td>\n</tr>\n</table></div></blockquote></li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#�81�</span>",
        ),
        (
            "refcorr365-du17",
            "[[ul]]\n[[li]]\n> || y ||\n\nz\n[[/li]]\n[[/ul]]\n\n[reader@example.org [[$tlq$]]]",
            "<ul>\n<li><blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>y</td>\n</tr>\n</table></blockquote>\n<p>z<br /></p>\n</li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#�71�</span>",
        ),
        (
            "refcorr365-du18",
            "[[ul]]\n[[li]]\n> || A ||\n> \n> b\n[[/li]]\n[[/ul]]\n\n[reader@example.org [[$tlq$]]]",
            "<ul>\n<li><blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>A</td>\n</tr>\n</table><p>b</p></blockquote></li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#�81�</span>",
        ),
        (
            "refcorr365-du19",
            "[[note]]\n[[ol]][[li]]lead\n\n|| c1 || c2 ||\n\ntail[[/li]][[li]]i2[[/li]][[/ol]]\n[[/note]]\n\n[reader@example.org [[$tlq$]]]",
            "<div class=\"wiki-note\"><ol>\n<li>lead<table class=\"wiki-content-table\">\n<tr>\n<td>c1</td>\n<td>c2</td>\n</tr>\n</table>\n<p>tail</p>\n</li>\n<li>i2</li>\n</ol></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�32�</span></p>",
        ),
        (
            "refcorr365-du20",
            "[[note]]\n[[ol_]][[li]]lead\n\n|| c1 || c2 ||\n\ntail1\n\ntail2[[/li]][[li]]i2[[/li]][[/ol]]\n[[/note]]\n\n[reader@example.org [[$tlq$]]]",
            "<div class=\"wiki-note\"><ol>\n<li>lead<table class=\"wiki-content-table\">\n<tr>\n<td>c1</td>\n<td>c2</td>\n</tr>\n</table>\n<p>tail1</p>\ntail2</li>\n<li>i2</li>\n</ol></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�12�</span></p>",
        ),
        (
            "refcorr365-du22",
            "[[ul_]][[li]]lead\n\n|| c1 || c2 ||\n\ntail[[/li]][[/ul]]\n[[>]]\nafter\n[[/>]]\n\n[reader@example.org [[$tlq$]]]",
            "<ul>\n<li>lead<table class=\"wiki-content-table\">\n<tr>\n<td>c1</td>\n<td>c2</td>\n</tr>\n</table>\n<p>tail</p>\n</li>\n</ul><div style=\"text-align: right;\"><p>after</p></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�52�</span></p>",
        ),
        (
            "refcorr365-du23",
            "[[ol_]][[li]]lead\n\n|| c1 || c2 ||\n\ntail[[/li]][[/ol]]\n[[=]]\nafter\n[[/=]]\n\n[reader@example.org [[$tlq$]]]",
            "<ol>\n<li>lead<table class=\"wiki-content-table\">\n<tr>\n<td>c1</td>\n<td>c2</td>\n</tr>\n</table>\n<p>tail</p>\n</li>\n</ol><div style=\"text-align: center;\"><p>after</p></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�52�</span></p>",
        ),
        (
            "refcorr365-du24",
            "[[ul_]][[li]]lead\n\n|| c1 || check ||\n\ntail[[/li]][[/ul]]\n[[>]]\nafter\n[[/>]]\n\n[reader@example.org [[$tlq$]]]",
            "<ul>\n<li>lead<table class=\"wiki-content-table\">\n<tr>\n<td>c1</td>\n<td>check</td>\n</tr>\n</table>\n<p>tail</p>\n</li>\n</ul><div style=\"text-align: right;\"><p>after</p></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�52�</span></p>",
        ),
        (
            "refcorr365-dv01",
            "[[div class=\"case-p13\"]]\n[[ul]]\n[[li]]\n|| A || B ||\n|| C || D ||\n[[/li]]\n[[/ul]]\n[[/div]]\n\n[reader@example.org [[$lo$]]]",
            "<div class=\"case-p13\"><ul>\n<li>|| A || B ||<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>C</td>\n<td>D</td>\n</tr>\n</table></li>\n</ul></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�02�</span></p>",
        ),
        (
            "refcorr365-dv02",
            "[[div]]\n[[ul]]\n[[li]]a\n|| 1 || 2 ||\n[[/li]]\n[[/ul]]\n[[/div]]\n\n[reader@example.org [[$lo$]]]",
            "<div><ul>\n<li>a<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>1</td>\n<td>2</td>\n</tr>\n</table></li>\n</ul></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�02�</span></p>",
        ),
        (
            "refcorr365-dv04",
            "[[ul]]\n[[li]]\nx\n|| v ||\n\nafter\n[[/li]]\n[[/ul]]\n\n[reader@example.org [[$lo$]]]",
            "<ul>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>v</td>\n</tr>\n</table>\n<p>after<br /></p>\n</li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#�61�</span>",
        ),
        (
            "refcorr365-dv06",
            "[[ul]]\n[[li]]\nx\n|| a ||\n* sub\n[[/li]]\n[[/ul]]\n\n[reader@example.org [[$lo$]]]",
            "<ul>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table>\n<ul>\n<li>sub</li>\n</ul>\n</li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#�91�</span>",
        ),
        (
            "refcorr365-dv07",
            "[[ol_]]\n[[li]]\nx\n|| a ||\n# sub\n[[/li]]\n[[/ol]]\n\n[reader@example.org [[$lo$]]]",
            "<ol>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table>\n<ol>\n<li>sub</li>\n</ol>\n</li>\n</ol><span class=\"wiki-email\">gro.elpmaxe|redaer#�81�</span>",
        ),
        (
            "refcorr365-dv08",
            "[[ol_]]\n[[li]]First\n\nSecond\n||~ K ||\n|| 1 ||\n\nThird[[/li]]\n[[/ol]]\nTail\n\n[reader@example.org [[$lo$]]]",
            "<ol>\n<li>FirstSecond<br />\n<table class=\"wiki-content-table\">\n<tr>\n<th>K</th>\n</tr>\n<tr>\n<td>1</td>\n</tr>\n</table>\n<p>Third</p>\n</li>\n</ol>\nTail\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�22�</span></p>",
        ),
        (
            "refcorr365-dv09",
            "[[ul_]]\n[[li]]Alpha\n\nBeta\n||~ H ||~ I ||\n|| a || b ||\n\nGamma[[/li]]\n[[/ul]]\n\n[reader@example.org [[$lo$]]]",
            "<ul>\n<li>AlphaBeta<br />\n<table class=\"wiki-content-table\">\n<tr>\n<th>H</th>\n<th>I</th>\n</tr>\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n<p>Gamma</p>\n</li>\n</ul><span class=\"wiki-email\">gro.elpmaxe|redaer#�42�</span>",
        ),
        (
            "refcorr365-dv10",
            "[[ol_ style=\"padding-left:20px\"]]\n[[li]]First para[[footnote]]Fn in scored ol_[[/footnote]]\n\nSecond para\n||~ K ||~ V ||\n|| 1 || 2 ||\n\nThird para after pipe table[[/li]]\n[[/ol]]\nTrailing line after ol_\n\n[[footnoteblock]]\n\n[reader@example.org [[$lo$]]]",
            "<ol style=\"padding-left:20px\">\n<li>First para<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup>Second para<br />\n<table class=\"wiki-content-table\">\n<tr>\n<th>K</th>\n<th>V</th>\n</tr>\n<tr>\n<td>1</td>\n<td>2</td>\n</tr>\n</table>\n<p>Third para after pipe table</p>\n</li>\n</ol>\nTrailing line after ol_\n<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. Fn in scored ol_</div></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�13�</span></p>",
        ),
        (
            "refcorr365-dv11",
            "[[div_]]\n[[ol_]][[li]]: k1 : v1\n\n|| c1 || c2 ||\n\ntail[[/li]][[li]]i2[[/li]][[/ol]]\n[[/div]]\n\npara\n\n[reader@example.org [[$lo$]]]",
            "<div><ol>\n<li>: k1 : v1<table class=\"wiki-content-table\">\n<tr>\n<td>c1</td>\n<td>c2</td>\n</tr>\n</table>tail</li>\n<li>i2</li>\n</ol></div><p>para</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�12�</span></p>",
        ),
        (
            "refcorr365-dv12",
            "[[div_]]\n[[ul_]][[li]]lead\n\n|| c1 || c2 ||\n\ntail[[/li]][[li]]i2[[/li]][[/ul]]\n[[/div]]\n\npara\n\n[reader@example.org [[$lo$]]]",
            "<div><ul>\n<li>lead<table class=\"wiki-content-table\">\n<tr>\n<td>c1</td>\n<td>c2</td>\n</tr>\n</table>tail</li>\n<li>i2</li>\n</ul></div><p>para</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�12�</span></p>",
        ),
        (
            "refcorr365-dv13",
            "[[div]]\n[[ol_]][[li]]: k1 : v1\n\n|| c1 || c2 ||\n\ntail[[/li]][[li]]i2[[/li]][[/ol]]\n[[/div]]\n\npara\n\n[reader@example.org [[$lo$]]]",
            "<div><ol>\n<li>: k1 : v1<table class=\"wiki-content-table\">\n<tr>\n<td>c1</td>\n<td>c2</td>\n</tr>\n</table>tail</li>\n<li>i2</li>\n</ol></div><p>para</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�12�</span></p>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}
