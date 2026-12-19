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
        page: Cow::Borrowed("scored-anchor-parity"),
        category: None,
        site: Cow::Borrowed("scp-wiki"),
        title: Cow::Borrowed("Scored anchor parity"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("en"),
    };
    let (tree, _errors) = ftml::parse(&tokens, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn wikidot_refcorr286_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc286-01",
            "> [[a_ href=\"/b2\"]]a1\n>> a2[[/a]]",
            "<blockquote><a href=\"/b2\">a1</a><blockquote>a2</blockquote></blockquote>",
        ),
        (
            "rc286-02",
            "> [[a_ href=\"/b2\"]]a1\n>> a2[[/a]]\n> tail",
            "<blockquote><a href=\"/b2\">a1</a><blockquote>a2</blockquote><p>tail</p></blockquote>",
        ),
        (
            "rc286-03",
            ">> [[a_ href=\"/b2\"]]a1\n> a2[[/a]]",
            "<blockquote><blockquote><a href=\"/b2\">a1</a></blockquote><a href=\"/b2\">a2</a></blockquote>",
        ),
        (
            "rc286-04",
            "> [[a_ href=\"/b2\"]]a1\n>>> a2[[/a]]",
            "<blockquote><a href=\"/b2\">a1</a><blockquote><blockquote>a2</blockquote></blockquote></blockquote>",
        ),
        (
            "rc286-05",
            "> pre [[a_ href=\"/b2\"]]a1\n>> a2[[/a]]",
            "<blockquote><p>pre <a href=\"/b2\">a1</a></p><blockquote><a href=\"/b2\">a2</a></blockquote></blockquote>",
        ),
        (
            "rc286-06",
            "> [[a href=\"/b2\"]]a1\n>> a2[[/a]]",
            "<blockquote><p><a href=\"/b2\">a1</a></p><blockquote><a href=\"/b2\"></a><p>a2</p></blockquote></blockquote>",
        ),
        (
            "rc286-07",
            "> [[span_]]s1\n>> s2[[/span]]",
            "<blockquote><span>s1</span><blockquote><span>s2</span></blockquote></blockquote>",
        ),
        (
            "rc286-08",
            "[[a_ href=\"/e7\"]]pre\n> q1[[/a]]\nafter",
            "<p><a href=\"/e7\">pre</a></p><blockquote><a href=\"/e7\">q1</a></blockquote><p>after</p>",
        ),
        (
            "rc286-09",
            "[[a_ href=\"/e7\"]]pre\n> inside-q1\n> inside-q2[[/a]]\nafter",
            "<p><a href=\"/e7\">pre</a></p><blockquote><a href=\"/e7\">inside-q1<br />\ninside-q2</a></blockquote><p>after</p>",
        ),
        (
            "rc286-10",
            "[[a_ href=\"/e7\"]]pre\n>> q1[[/a]]\nafter",
            "<p><a href=\"/e7\">pre</a></p><blockquote><a href=\"/e7\"></a><blockquote>q1</blockquote></blockquote><p>after</p>",
        ),
        (
            "rc286-11",
            "[[a_ href=\"/e7\"]]pre\n> q1[[/a]]\n\nafter",
            "<p><a href=\"/e7\">pre</a></p><blockquote><a href=\"/e7\">q1</a></blockquote><p>after</p>",
        ),
        (
            "rc286-12",
            "[[a_ href=\"/e7\"]]pre\n> q1[[/a]]\n> q2\nafter",
            "<p><a href=\"/e7\">pre</a></p><blockquote><a href=\"/e7\"></a><p>q1q2</p></blockquote><p>after</p>",
        ),
        (
            "rc286-13",
            "[[a href=\"/e7\"]]pre\n> q1[[/a]]\nafter",
            "<p><a href=\"/e7\">pre</a></p><blockquote><a href=\"/e7\"></a><p>q1</p></blockquote><p>after</p>",
        ),
        (
            "rc286-14",
            "[[a_ href=\"/e7\"]]\n> q1\n[[/a]]\n\nafter",
            "<a href=\"/e7\"></a><blockquote><p>q1</p></blockquote>\nafter",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr288_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc288-01",
            ">> [[a_ href=\"/a2\"]]d2\n> d1[[/a]]\n> tail",
            "<blockquote><blockquote><a href=\"/a2\">d2</a></blockquote><a href=\"/a2\"></a><p>d1tail</p></blockquote>",
        ),
        (
            "rc288-02",
            ">>> [[a_ href=\"/a2\"]]d3\n>> d2[[/a]]\n>> tail",
            "<blockquote><blockquote><blockquote><a href=\"/a2\">d3</a></blockquote><a href=\"/a2\"></a><p>d2tail</p></blockquote></blockquote>",
        ),
        (
            "rc288-03",
            "> [[a_ href=\"/a2\"]]d1\n>> d2[[/a]]\n>> tail",
            "<blockquote><a href=\"/a2\">d1</a><blockquote><p>d2tail</p></blockquote></blockquote>",
        ),
        (
            "rc288-04",
            ">> [[a_ href=\"/a2\"]]d2\n> d1[[/a]]\n> tail\nafter",
            "<blockquote><blockquote><a href=\"/a2\">d2</a></blockquote><a href=\"/a2\"></a><p>d1tail</p></blockquote><p>after</p>",
        ),
        (
            "rc288-05",
            ">> [[a href=\"/a2\"]]d2\n> d1[[/a]]\n> tail",
            "<blockquote><blockquote><p><a href=\"/a2\">d2</a></p></blockquote><p><a href=\"/a2\">d1</a><br />\ntail</p></blockquote>",
        ),
        (
            "rc288-06",
            "> [[a_ href=\"/a7a\"]]x1[[/a]] [[a_ href=\"/a7b\"]]x2\n>> x3[[/a]]",
            "<blockquote><a href=\"/a7a\">x1</a> <a href=\"/a7b\">x2</a><blockquote>x3</blockquote></blockquote>",
        ),
        (
            "rc288-07",
            "> [[a_ href=\"/a7a\"]]x1[[/a]] [[a_ href=\"/a7b\"]]x2\n>> x3[[/a]]\n> tail",
            "<blockquote><a href=\"/a7a\">x1</a> <a href=\"/a7b\">x2</a><blockquote>x3</blockquote><p>tail</p></blockquote>",
        ),
        (
            "rc288-08",
            ">> [[a_ href=\"/a7a\"]]x1[[/a]] [[a_ href=\"/a7b\"]]x2\n> x3[[/a]]",
            "<blockquote><blockquote><a href=\"/a7a\">x1</a> <a href=\"/a7b\">x2</a></blockquote><a href=\"/a7b\">x3</a></blockquote>",
        ),
        (
            "rc288-09",
            "> [[a href=\"/a7a\"]]x1[[/a]] [[a_ href=\"/a7b\"]]x2\n>> x3[[/a]]",
            "<blockquote><p><a href=\"/a7a\">x1</a> <a href=\"/a7b\">x2</a></p><blockquote><a href=\"/a7b\">x3</a></blockquote></blockquote>",
        ),
        (
            "rc288-10",
            "* [[span_]]i1\n> q1[[/span]]\nafter",
            "<ul>\n<li><span>i1</span></li>\n</ul><blockquote><span>q1</span></blockquote><p>after</p>",
        ),
        (
            "rc288-11",
            "# [[span_]]i1\n> q1[[/span]]\nafter",
            "<ol>\n<li><span>i1</span></li>\n</ol><blockquote><span>q1</span></blockquote><p>after</p>",
        ),
        (
            "rc288-12",
            ": t1 : [[span_]]v1\n> q1[[/span]]\nafter",
            "<dl>\n<dt>t1</dt>\n<dd><span>v1</span></dd>\n</dl>\n<blockquote><span>q1</span></blockquote><p>after</p>",
        ),
        (
            "rc288-13",
            "* [[span_]]i1\n>> q1[[/span]]\nafter",
            "<ul>\n<li><span>i1</span></li>\n</ul><blockquote><blockquote><span>q1</span></blockquote></blockquote><p>after</p>",
        ),
        (
            "rc288-14",
            "* [[span]]i1\n> q1[[/span]]\nafter",
            "<ul>\n<li><span>i1</span></li>\n</ul><blockquote><p><span>q1</span></p></blockquote><p>after</p>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr293_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc293-01",
            ">>> [[a_ href=\"/m1\"]]d3\n> d1\n>> d2[[/a]]\n>> tail",
            "<blockquote><blockquote><blockquote><a href=\"/m1\">d3</a></blockquote><a href=\"/m1\"></a></blockquote><p><a href=\"/m1\">d1</a></p><blockquote><a href=\"/m1\"></a><p>d2tail</p></blockquote></blockquote>",
        ),
        (
            "rc293-02",
            ">>> [[a_ href=\"/m1\"]]d3\n>> d2\n> d1[[/a]]\n> tail",
            "<blockquote><blockquote><blockquote><a href=\"/m1\">d3</a></blockquote><a href=\"/m1\"></a><p>d2</p></blockquote><p>d1tail</p></blockquote>",
        ),
        (
            "rc293-03",
            ">>> [[a href=\"/m1\"]]d3\n> d1\n>> d2[[/a]]\n>> tail",
            "<blockquote><blockquote><blockquote><p><a href=\"/m1\">d3</a></p></blockquote></blockquote><p><a href=\"/m1\">d1</a></p><blockquote><a href=\"/m1\"></a><p>d2<br />\ntail</p></blockquote></blockquote>",
        ),
        (
            "rc293-04",
            "[[collapsible show=\"S\" hide=\"H\"]]\n[[a_ href=\"/m4\"]]c1\n> q1[[/a]]\n[[/collapsible]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">S</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></div><div class=\"collapsible-block-content\"><p><a href=\"/m4\">c1</a></p><blockquote><a href=\"/m4\">q1</a></blockquote></div></div></div>",
        ),
        (
            "rc293-05",
            "[[div]]\n[[a_ href=\"/m4\"]]c1\n> q1[[/a]]\n[[/div]]",
            "<p>[[div]]<a href=\"/m4\">c1</a></p><blockquote><a href=\"/m4\">q1</a></blockquote><p>[[/div]]</p>",
        ),
        (
            "rc293-06",
            "[[=]]\n[[a_ href=\"/m4\"]]c1\n> q1[[/a]]\n[[/=]]",
            "<p>[[=]]<a href=\"/m4\">c1</a></p><blockquote><a href=\"/m4\">q1</a></blockquote><p>[[/=]]</p>",
        ),
        (
            "rc293-07",
            "[[collapsible show=\"S\" hide=\"H\"]]\n[[a_ href=\"/m4\"]]c1[[/a]]\n[[/collapsible]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">S</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></div><div class=\"collapsible-block-content\"><p><a href=\"/m4\">c1</a></p></div></div></div>",
        ),
        (
            "rc293-08",
            ">> [[a_ href=\"/a1\"]]d2 _\n> d1[[/a]]\n> tail",
            "<blockquote><blockquote><a href=\"/a1\">d2<br /></a></blockquote><a href=\"/a1\"></a><p>d1tail</p></blockquote>",
        ),
        (
            "rc293-09",
            ">>> [[a_ href=\"/a1\"]]d3 _\n>> d2[[/a]]\n>> tail",
            "<blockquote><blockquote><blockquote><a href=\"/a1\">d3<br /></a></blockquote><a href=\"/a1\"></a><p>d2tail</p></blockquote></blockquote>",
        ),
        (
            "rc293-10",
            ">> [[a href=\"/a1\"]]d2 _\n> d1[[/a]]\n> tail",
            "<blockquote><blockquote><p><a href=\"/a1\">d2<br /></a></p><a href=\"/a1\"></a></blockquote><p><a href=\"/a1\">d1</a><br />\ntail</p></blockquote>",
        ),
        (
            "rc293-11",
            "> [[a_ href=\"/a1\"]]x1[[/a]] plain\n> tail",
            "<blockquote><a href=\"/a1\">x1</a> plain<br />\ntail</blockquote>",
        ),
        (
            "rc293-12",
            "> [[a_ href=\"/a1\"]]x1[[/a]][[/a]] [[span_]]s1[[/span]][[/span]]\n> tail",
            "<blockquote><a href=\"/a1\">x1</a>[[/a]] <span>s1</span>[[/span]]<br />\ntail</blockquote>",
        ),
        (
            "rc293-13",
            ">> [[a_ href=\"/a1\"]]x1[[/a]] plain\n>> tail",
            "<blockquote><blockquote><a href=\"/a1\">x1</a> plain<br />\ntail</blockquote></blockquote>",
        ),
        (
            "rc293-14",
            "> pre [[a_ href=\"/a1\"]]x1[[/a]] plain\n> tail",
            "<blockquote><p>pre <a href=\"/a1\">x1</a> plain<br />\ntail</p></blockquote>",
        ),
        (
            "rc293-15",
            ": t1 : [[div_]]\nbody\n[[/div]]\nafter",
            "<dl>\n<dt>t1</dt>\n<dd><div>body</div></dd>\n</dl>\n<p>after</p>",
        ),
        (
            "rc293-16",
            "[[div_]]\nbody\n[[/div]]\nafter",
            "<div>body</div><br />\nafter",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr297_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc297-01",
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]lk[[/a]]",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
        ),
        (
            "rc297-02",
            "> || a || b ||\n>\n> [[a_ href=\"https://example.com\"]]lk[[/a]]",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
        ),
        (
            "rc297-03",
            "> * q-list1\n> * q-list2\n>\n> || a || b ||\n>\n> [[span_ class=\"qs\"]]sp[[/span]]\n>\n> [[a_ href=\"https://example.com\"]]lk[[/a]]",
            "<blockquote><ul>\n<li>q-list1</li>\n<li>q-list2</li>\n</ul><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
        ),
        (
            "rc297-04",
            "> outer\n>> || a || b ||\n>> [[a_ href=\"https://example.com\"]]lk[[/a]]",
            "<blockquote><p>outer</p><blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
        ),
        (
            "rc297-05",
            "> outer\n>> || a || b ||\n>> [[a_ href=\"https://example.com\"]]lk[[/a]]\n> back",
            "<blockquote><p>outer</p><blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p>back</p></blockquote>",
        ),
        (
            "rc297-06",
            "> || a || b ||\n> [[span_]]sp[[/span]]",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
        ),
        (
            "rc297-07",
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n> after",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table></blockquote>",
        ),
        (
            "rc297-08",
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n\nPara after",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p>Para after</p>",
        ),
        (
            "rc297-09",
            "> || a || b ||\n> [[a href=\"https://example.com\"]]lk[[/a]]",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p><a href=\"https://example.com\">lk</a></p></blockquote>",
        ),
        (
            "rc297-10",
            "> plain text\n> [[a_ href=\"https://example.com\"]]lk[[/a]]",
            "<blockquote>plain text<a href=\"https://example.com\">lk</a></blockquote>",
        ),
        (
            "rc297-11",
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]lk[[/a]] tail",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table></blockquote>",
        ),
        (
            "rc297-12",
            "> || a || b ||\n> [[div_ class=\"d\"]]dv[[/div]]",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p>[[div_ class=&quot;d&quot;]]dv[[/div]]</p></blockquote>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr298_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc298-01",
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n>> deeper",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p>deeper</p></blockquote>",
        ),
        (
            "rc298-02",
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n>> deeper\n> back",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p>deeper</p></blockquote><p>back</p>",
        ),
        (
            "rc298-03",
            "> || c || d ||\n> [[a_ href=\"https://example.com\"]]lk2[[/a]]\n>",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>c</td>\n<td>d</td>\n</tr>\n</table>",
        ),
        (
            "rc298-04",
            "> || c || d ||\n> [[a_ href=\"https://example.com\"]]lk2[[/a]]\n>\n> after",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>c</td>\n<td>d</td>\n</tr>\n</table></blockquote>",
        ),
        (
            "rc298-05",
            "> || a || b ||\n> [[span_]]s1[[/span]]\n> [[div_]]d1[[/div]]\n> [[a_ href=\"https://example.com\"]]a1[[/a]]",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
        ),
        (
            "rc298-06",
            "> || a || b ||\n> [[div_]]d1[[/div]]\n> [[a_ href=\"https://example.com\"]]a1[[/a]]",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n[[div_]]d1[[/div]]<a href=\"https://example.com\">a1</a></blockquote>",
        ),
        (
            "rc298-07",
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\nAfter no-blank",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p>After no-blank</p>",
        ),
        (
            "rc298-08",
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n* item",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><ul>\n<li>item</li>\n</ul>",
        ),
        (
            "rc298-09",
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n: term : def",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><dl>\n<dt>term</dt>\n<dd>def</dd>\n</dl>\n",
        ),
        (
            "rc298-10",
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]line1\n> line2[[/a]]",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\nline2</blockquote>",
        ),
        (
            "rc298-11",
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]line1\n> line2\n> line3[[/a]]",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\nline2<br />\nline3</blockquote>",
        ),
        (
            "rc298-12",
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]line1\n> line2[[/a]]\n\n> next",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\nline2</blockquote><blockquote><p>next</p></blockquote>",
        ),
        (
            "rc298-13",
            "|| a || b ||\n[[a_ href=\"https://example.com\"]]line1\nline2[[/a]]",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\nline2",
        ),
        (
            "rc298-14",
            "> || a || b ||\n> [[a href=\"https://example.com\"]]lk[[/a]]\n>> deeper",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p><a href=\"https://example.com\">lk</a></p><blockquote><p>deeper</p></blockquote></blockquote>",
        ),
        (
            "rc298-15",
            "> || a || b ||\n> [[a href=\"https://example.com\"]]lk[[/a]]\nAfter no-blank",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p><a href=\"https://example.com\">lk</a></p></blockquote><p>After no-blank</p>",
        ),
        (
            "rc298-16",
            "> || a || b ||\n> [[span_]]s1[[/span]]\n>> deeper",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p>deeper</p></blockquote>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr300_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc300-01",
            "> : term : [[a_ href=\"https://example.com\"]]lk[[/a]]\n> next",
            "<blockquote><dl>\n<dt>term</dt>\n<dd><a href=\"https://example.com\">lk</a>next</dd>\n</dl>\n</blockquote>",
        ),
        (
            "rc300-02",
            "> : term : [[a_ href=\"https://example.com\"]]lk[[/a]]\n>\n> next",
            "<blockquote><dl>\n<dt>term</dt>\n<dd><a href=\"https://example.com\">lk</a>next</dd>\n</dl>\n</blockquote>",
        ),
        (
            "rc300-03",
            "> * item [[a_ href=\"https://example.com\"]]lk[[/a]]\n> next\n>\n> * item2",
            "<blockquote><ul>\n<li>item <a href=\"https://example.com\">lk</a>next</li>\n<li>item2</li>\n</ul></blockquote>",
        ),
        (
            "rc300-04",
            "> # item [[a_ href=\"https://example.com\"]]lk[[/a]]\n> next\n> # item2",
            "<blockquote><ol>\n<li>item <a href=\"https://example.com\">lk</a>next</li>\n<li>item2</li>\n</ol></blockquote>",
        ),
        (
            "rc300-05",
            ">> : term : [[a_ href=\"https://example.com\"]]lk[[/a]]\n>> next",
            "<blockquote><blockquote><dl>\n<dt>term</dt>\n<dd><a href=\"https://example.com\">lk</a>next</dd>\n</dl>\n</blockquote></blockquote>",
        ),
        (
            "rc300-06",
            "> plain\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\nAfter no-blank",
            "<blockquote>plain<a href=\"https://example.com\">lk</a></blockquote><p>After no-blank</p>",
        ),
        (
            "rc300-07",
            "> * item1\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\nAfter no-blank",
            "<blockquote><ul>\n<li>item1<a href=\"https://example.com\">lk</a></li>\n</ul></blockquote><p>After no-blank</p>",
        ),
        (
            "rc300-08",
            "> : t1 : d1\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\nAfter no-blank",
            "<blockquote><dl>\n<dt>t1</dt>\n<dd>d1<a href=\"https://example.com\">lk</a></dd>\n</dl>\n</blockquote><p>After no-blank</p>",
        ),
        (
            "rc300-09",
            "> plain\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n* out_item",
            "<blockquote>plain<a href=\"https://example.com\">lk</a></blockquote><ul>\n<li>out_item</li>\n</ul>",
        ),
        (
            "rc300-10",
            ">> nested\n>> [[a_ href=\"https://example.com\"]]lk[[/a]]\nAfter no-blank",
            "<blockquote><blockquote>nested<a href=\"https://example.com\">lk</a></blockquote></blockquote><p>After no-blank</p>",
        ),
        (
            "rc300-11",
            "> [[note]]\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n> [[/note]]",
            "<blockquote><p>[[note]]<a href=\"https://example.com\">lk</a>[[/note]]</p></blockquote>",
        ),
        (
            "rc300-12",
            "> [[note]]\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n> [[span_]]sp[[/span]]\n> [[/note]]\n> after",
            "<blockquote><p>[[note]]<a href=\"https://example.com\">lk</a><span>sp</span>[[/note]]<br />\nafter</p></blockquote>",
        ),
        (
            "rc300-13",
            "> [[note]]\n> [[a href=\"https://example.com\"]]lk[[/a]]\n> [[/note]]",
            "<blockquote><div class=\"wiki-note\"><p><a href=\"https://example.com\">lk</a></p></div></blockquote>",
        ),
        (
            "rc300-14",
            "> [[a_ href=\"https://example.com\"]]lk[[/a]]\n> [[table]]\n> [[row]]\n> [[cell]]x[[/cell]]\n> [[/row]]\n> [[/table]]",
            "<blockquote><a href=\"https://example.com\">lk</a><table>\n<tr>\n<td>x</td>\n</tr>\n</table></blockquote>",
        ),
        (
            "rc300-15",
            "> plain\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n> [[table]]\n> [[row]]\n> [[cell]]x[[/cell]]\n> [[/row]]\n> [[/table]]",
            "<blockquote><p>plain<a href=\"https://example.com\">lk</a></p><table>\n<tr>\n<td>x</td>\n</tr>\n</table></blockquote>",
        ),
        (
            "rc300-16",
            "[[a_ href=\"https://example.com\"]]lk[[/a]]\n[[table]]\n[[row]]\n[[cell]]x[[/cell]]\n[[/row]]\n[[/table]]",
            "<p><a href=\"https://example.com\">lk</a></p><table>\n<tr>\n<td>x</td>\n</tr>\n</table>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr301_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc301-01",
            "> [[div]]\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n> [[/div]]\n> [[a_ href=\"https://example.com\"]]after[[/a]]",
            "<blockquote>[[div]]<a href=\"https://example.com\">lk</a>[[/div]]<a href=\"https://example.com\">after</a></blockquote>",
        ),
        (
            "rc301-02",
            "> [[div_]]\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n> [[/div]]\n> [[a_ href=\"https://example.com\"]]after[[/a]]",
            "<blockquote>[[div_]]<a href=\"https://example.com\">lk</a>[[/div]]<a href=\"https://example.com\">after</a></blockquote>",
        ),
        (
            "rc301-03",
            "> [[note]]\n> body\n> [[/note]]\n> [[a_ href=\"https://example.com\"]]after[[/a]]",
            "<blockquote><div class=\"wiki-note\"><p>body</p></div><a href=\"https://example.com\">after</a></blockquote>",
        ),
        (
            "rc301-04",
            "> [[collapsible show=\"s\" hide=\"h\"]]\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n> [[/collapsible]]\n> [[a_ href=\"https://example.com\"]]after[[/a]]",
            "<blockquote><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">s</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">h</a></div><div class=\"collapsible-block-content\"><p><a href=\"https://example.com\">lk</a></p></div></div></div><a href=\"https://example.com\">after</a></blockquote>",
        ),
        (
            "rc301-05",
            "> [[tabview]]\n> [[tab T1]]\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n> [[/tab]]\n> [[/tabview]]\n> [[a_ href=\"https://example.com\"]]after[[/a]]",
            "<blockquote><div id=\"wiki-tabview-cb1b29f812e5161287fa4c26392f9b9a\" class=\"yui-navset\"><ul class=\"yui-nav\"><li class=\"selected\"><a href=\"javascript:;\"><em>T1</em></a></li></ul><div class=\"yui-content\"><div id=\"wiki-tab-0-0\"><p><a href=\"https://example.com\">lk</a></p></div></div></div><a href=\"https://example.com\">after</a></blockquote>",
        ),
        (
            "rc301-06",
            "> [[div]]\n> body\n> [[/div]]\n> [[a_ href=\"https://example.com\"]]after[[/a]]",
            "<blockquote><div><p>body</p></div><a href=\"https://example.com\">after</a></blockquote>",
        ),
        (
            "rc301-07",
            "[[collapsible show=\"s\" hide=\"h\"]]\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n[[/collapsible]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">s</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">h</a></div><div class=\"collapsible-block-content\"><blockquote><a href=\"https://example.com\">lk</a></blockquote></div></div></div>",
        ),
        (
            "rc301-08",
            "> [[div]]\n> body\n>\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n> [[/div]]",
            "<blockquote><div><p>body<a href=\"https://example.com\">lk</a></p></div></blockquote>",
        ),
        (
            "rc301-09",
            "> [[a_ href=\"https://example.com\"]]lk[[/a]]\n> [[=]]\n> c\n> [[/=]]",
            "<blockquote><a href=\"https://example.com\">lk</a>[[=]]<br />\nc<br />\n[[/=]]</blockquote>",
        ),
        (
            "rc301-10",
            "> prev\n> [[a_ href=\"https://example.com\"]]lk2[[/a]]\n> [[=]]\n> c2\n> [[/=]]",
            "<blockquote><p>prev<a href=\"https://example.com\">lk2</a>[[=]]<br />\nc2<br />\n[[/=]]</p></blockquote>",
        ),
        (
            "rc301-11",
            "> [[=]]\n> [[a_ href=\"https://example.com\"]]c[[/a]]\n> [[/=]]\n> [[a_ href=\"https://example.com\"]]after1[[/a]]\n> [[>]]\n> [[a_ href=\"https://example.com\"]]r[[/a]]\n> [[/>]]\n> [[a_ href=\"https://example.com\"]]after2[[/a]]",
            "<blockquote>[[=]]<a href=\"https://example.com\">c</a>[[/=]]<a href=\"https://example.com\">after1</a>[[&gt;]]<a href=\"https://example.com\">r</a>[[/&gt;]]<a href=\"https://example.com\">after2</a></blockquote>",
        ),
        (
            "rc301-12",
            "> [[a_ href=\"https://example.com\"]]lk[[/a]]\n> [[tabview]]\n> [[tab T1]]\n> t\n> [[/tab]]\n> [[/tabview]]",
            "<blockquote><a href=\"https://example.com\">lk</a>[[tabview]]<br />\n[[tab T1]]<br />\nt<br />\n[[/tab]]<br />\n[[/tabview]]</blockquote>",
        ),
        (
            "rc301-13",
            "> [[a_ href=\"https://example.com\"]]lk[[/a]]\n> * item",
            "<blockquote><a href=\"https://example.com\">lk</a>* item</blockquote>",
        ),
        (
            "rc301-14",
            "> prev\n> [[a_ href=\"https://example.com\"]]lk2[[/a]]\n> * item2",
            "<blockquote><p>prev<a href=\"https://example.com\">lk2</a>* item2</p></blockquote>",
        ),
        (
            "rc301-15",
            "> [[a_ href=\"https://example.com\"]]lk[[/a]]\n> : t : d",
            "<blockquote><a href=\"https://example.com\">lk</a>: t : d</blockquote>",
        ),
        (
            "rc301-16",
            "> prev\n> [[a_ href=\"https://example.com\"]]lk2[[/a]]\n> : t2 : d2",
            "<blockquote><p>prev<a href=\"https://example.com\">lk2</a>: t2 : d2</p></blockquote>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr302_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc302-01",
            "[[div]]\n[[a_ href=\"https://example.com\"]]\nbar\n[[a_ href=\"https://example.com\"]]baz[[/a]]\n[[/a]]\n[[/div]]",
            "<p>[[div]]<a href=\"https://example.com\">bar</a><a href=\"https://example.com\">baz</a>[[/div]]</p>",
        ),
        (
            "rc302-02",
            "[[a_ href=\"https://example.com\"]]\nfoo\n[[/a]]\n[[div]]\n[[a_ href=\"https://example.com\"]]\nbar\n[[a_ href=\"https://example.com\"]]baz[[/a]]\n[[/a]]\n[[/div]]",
            "<p><a href=\"https://example.com\">foo</a>[[div]]<a href=\"https://example.com\">bar</a><a href=\"https://example.com\">baz</a>[[/div]]</p>",
        ),
        (
            "rc302-03",
            "[[a_ href=\"https://example.com\"]]\n[!-- c --]\n@@raw@@\n[[/a]]\n[[div]]\n[[a_ href=\"https://example.com\"]]\n**bold**\n[[a_ href=\"https://example.com\"]]slnk[[/a]]\n[[/a]]\n[[/div]]\n[[table]][[row]][[cell]]\n[[note]]\n* **bold**\n * [[size 120%]]sz[[/size]]\n[[/note]]\n[[/cell]][[/row]][[/table]] _\n[[>]]\n~~~~<\n[[/>]]",
            "<p><a href=\"https://example.com\"><span style=\"white-space: pre-wrap;\">raw</span></a>[[div]]<a href=\"https://example.com\"><strong>bold</strong></a><a href=\"https://example.com\">slnk</a>[[/div]]</p><table>\n<tr>\n<td><div class=\"wiki-note\"><ul>\n<li><strong>bold</strong>\n<ul>\n<li><span style=\"font-size:120%;\">sz</span></li>\n</ul>\n</li>\n</ul></div></td>\n</tr>\n</table><p><br />\n[[&gt;]]</p><div style=\"clear:left; height: 0px; font-size: 1px\"></div><p>[[/&gt;]]</p>",
        ),
        (
            "rc302-04",
            "[[a_ href=\"https://example.com\"]]\nfoo\n[[/a]]\n[[div]]\nbar\n[[/div]]",
            "<a href=\"https://example.com\">foo</a><div><p>bar</p></div>",
        ),
        (
            "rc302-05",
            "# x\n[[a_ href=\"https://example.com\"]]\n[[a href=\"https://example.com\"]]lnk[[/a]]\nbar\n[[/a]]\nafter",
            "<ol>\n<li>x<a href=\"https://example.com\"></a><a href=\"https://example.com\">lnk</a>bar</li>\n</ol><p><br />\nafter</p>",
        ),
        (
            "rc302-06",
            "* x\n[[a_ href=\"https://example.com\"]]\n[[a href=\"https://example.com\"]]lnk[[/a]]\nbar\n[[/a]]\nafter",
            "<ul>\n<li>x<a href=\"https://example.com\"></a><a href=\"https://example.com\">lnk</a>bar</li>\n</ul><p><br />\nafter</p>",
        ),
        (
            "rc302-07",
            "# [[a_ href=\"https://example.com\"]]slnk[[/a]]\n# {{tt}}\\\n~~~~>\\\n[[=]]\n[[a_ href=\"https://example.com\"]]\n[[a href=\"https://example.com\"]]lnk[[/a]]\n**bold**\n[[/a]]\n[[/=]] _\n: t1 : beta\n\n[[span_]]\n[[span_]]ssp[[/span]]\n[[/span]]",
            "<ol>\n<li><a href=\"https://example.com\">slnk</a># <tt>tt</tt>~~~~&gt;[[=]]<a href=\"https://example.com\"></a><a href=\"https://example.com\">lnk</a><strong>bold</strong></li>\n</ol><br />\n[[/=]]<br />\n: t1 : beta<span><span>ssp</span></span>",
        ),
        (
            "rc302-08",
            "x\n[[a_ href=\"https://example.com\"]]\n[[a href=\"https://example.com\"]]lnk[[/a]]\nbar\n[[/a]]\nafter",
            "<p>x<a href=\"https://example.com\"></a><a href=\"https://example.com\">lnk</a>bar<br />\n<br />\nafter</p>",
        ),
        (
            "rc302-09",
            "[[a href=\"https://example.com\"]]unclosed\n[[a_ href=\"https://example.com\"]]\n[[a href=\"https://example.com\"]]lnk[[/a]]\nalpha\n[[/a]]",
            "<a href=\"https://example.com\">unclosed</a><a href=\"https://example.com\">[[a href=&quot;</a><a href=\"https://example.com\">https://example.com</a>&quot;]]lnk<br />\nalpha",
        ),
        (
            "rc302-10",
            "[[table]][[row]][[cell]]\n[[a href=\"https://example.com\"]]unclosed\n[[/cell]][[/row]][[/table]]\n[[a_ href=\"https://example.com\"]]\n[[a href=\"https://example.com\"]]lnk[[/a]]\nalpha\n[[/a]]",
            "<table>\n<tr>\n<td><a href=\"https://example.com\">unclosed</a></td>\n</tr>\n</table><a href=\"https://example.com\">[[a href=&quot;</a><a href=\"https://example.com\">https://example.com</a>&quot;]]lnk<br />\nalpha",
        ),
        (
            "rc302-11",
            "[[table]][[row]][[cell]]\n[[a href=\"https://example.com\"]]unclosed a [[span_]]ssp[[/span]]\n[[/cell]][[/row]][[/table]]\\\n[[a_ href=\"https://example.com\"]]\n[[a href=\"https://example.com\"]]lnk[[/a]]\nalpha\n[[/a]]\n[[=]]\n----\n[[/=]] _\n~~~~\nbeta[[a href=\"https://example.com\"]]lnk[[/a]]\n[!-- c --]",
            "<table>\n<tr>\n<td><a href=\"https://example.com\">unclosed a <span>ssp</span></a></td>\n</tr>\n</table><p><a href=\"https://example.com\">[[a href=&quot;</a><a href=\"https://example.com\">https://example.com</a>&quot;]]lnk<br />\nalpha[[=]]</p><hr><p>[[/=]]<br /></p><div style=\"clear:both; height: 0px; font-size: 1px\"></div><p>beta<a href=\"https://example.com\">lnk</a></p>",
        ),
        (
            "rc302-12",
            "[[a href=\"https://example.com\"]]outer\n[[a_ href=\"https://example.com\"]]\ninner[[/a]]\nalpha\n[[/a]]",
            "<a href=\"https://example.com\">outer</a><a href=\"https://example.com\">inner</a><br />\nalpha",
        ),
        (
            "rc302-13",
            "# bar\n# [[span_]]baz[[/span]]",
            "# bar<br />\n# <span>baz</span>",
        ),
        ("rc302-14", "* [[span_]]x[[/span]]", "* <span>x</span>"),
        (
            "rc302-15",
            ": **t2** : @<raw2>@\\\n[[div]]\n* {{tt}}\n# [[a_ href=\"https://example.com\"]]slnk[[/a]]\n[[/div]] _\n##red|unclosed color [[a_ href=\"https://example.com\"]]slnk[[/a]]\n\n[[=]]\n[[span_]]\n**bold**\n@@raw@@\n[[/span]]\n[[/=]]\n\n# [[span]]sp[[/span]]\n# [[span_]]ssp[[/span]]",
            "<dl>\n<dt><strong>t2</strong></dt>\n<dd><span style=\"white-space: pre-wrap;\">raw2</span></dd>\n</dl>\n<ul>\n<li><tt>tt</tt></li>\n</ul><ol>\n<li><a href=\"https://example.com\">slnk</a></li>\n</ol><br />\n##red|unclosed color <a href=\"https://example.com\">slnk</a>[[=]]<span><strong>bold</strong><br />\n<span style=\"white-space: pre-wrap;\">raw</span></span>[[/=]]# <span>sp</span><br />\n# <span>ssp</span>",
        ),
        (
            "rc302-16",
            "> # [[span_]]x[[/span]]\n\n# [[span_]]a[[/span]]\n# b",
            "<blockquote><ol>\n<li><span>x</span></li>\n</ol></blockquote><ol>\n<li><span>a</span># b</li>\n</ol>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr303_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc303-01",
            "> [[a_ href=\"https://example.com\"]]\n> [[a href=\"https://example.com\"]]lnk[[/a]] x[[/a]]\n> [[/a]]\n> end",
            "<blockquote><a href=\"https://example.com\"></a><a href=\"https://example.com\">lnk</a> x<br />\n[[/a]]<br />\nend</blockquote>",
        ),
        (
            "rc303-02",
            ">> [[a_ href=\"https://example.com\"]]\n>> [[a href=\"https://example.com\"]]lnk[[/a]] [[*a_ href=\"https://example.com\"]]star[[/a]]\n>> [[/a]]\n>> end",
            "<blockquote><blockquote><a href=\"https://example.com\"></a><a href=\"https://example.com\">lnk</a> [[*a_ href=&quot;<a href=\"https://example.com\">https://example.com</a>&quot;]]star<br />\n[[/a]]<br />\nend</blockquote></blockquote>",
        ),
        (
            "rc303-03",
            "[[note]]\n[[note]]\n~~~~<\n[[/note]]\n[[/note]]\n\n[[=]]\n>> [[a_ href=\"https://example.com\"]]\n>> [[a href=\"https://example.com\"]]lnk[[/a]] [[*a_ href=\"https://example.com\"]]star[[/a]]\n>> [[/a]]\n>> @<raw2>@\n[[/=]]\n \n[[collapsible show=\"s\" hide=\"h\"]]\n[[span_]]ssp[[/span]]//ital//\n[[/collapsible]]",
            "<div class=\"wiki-note\"><p>[[note]]</p><div style=\"clear:left; height: 0px; font-size: 1px\"></div></div><br />\n[[/note]]\n<div style=\"text-align: center;\"><blockquote><blockquote><a href=\"https://example.com\"></a><a href=\"https://example.com\">lnk</a> [[*a_ href=&quot;<a href=\"https://example.com\">https://example.com</a>&quot;]]star<br />\n[[/a]]<br />\n<span style=\"white-space: pre-wrap;\">raw2</span></blockquote></blockquote></div><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">s</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">h</a></div><div class=\"collapsible-block-content\"><p><span>ssp</span><em>ital</em></p></div></div></div>",
        ),
        (
            "rc303-04",
            "> [[a_ href=\"https://example.com\"]]\n> [[a_ href=\"https://example.com\"]]lnk[[/a]]\n> [[/a]]\n> end",
            "<blockquote><a href=\"https://example.com\"></a><a href=\"https://example.com\">lnk</a>end</blockquote>",
        ),
        (
            "rc303-05",
            "[[a_ href=\"https://example.com\"]]\n> [[a href=\"https://example.com\"]]lnk[[/a]]\n[[/a]]",
            "<a href=\"https://example.com\"></a><blockquote><a href=\"https://example.com\">lnk</a></blockquote>",
        ),
        (
            "rc303-06",
            "foo\\\n[[div]]\n[[a_ href=\"https://example.com\"]]bar[[/a]]\n[[/div]]",
            "<p>foo[[div]]<a href=\"https://example.com\">bar</a>[[/div]]</p>",
        ),
        (
            "rc303-07",
            "[[div]]\nfoo\\\n[[div]]\n[[a_ href=\"https://example.com\"]]bar[[/a]]\n[[/div]]",
            "<div><p>foo[[div]]<a href=\"https://example.com\">bar</a></p></div>",
        ),
        (
            "rc303-08",
            "> @<raw2>@\\\n> **bold**\n> [[span_]]ssp[[/span]]\n>@@raw@@\n \n[[code]]\n[[div]]\n[[/code]] _\n[[a_ href=\"https://example.com\"]]\n[[size 120%]]sz[[/size]] @<raw2>@\n[[/a]]\n \n[[div]]\n~~~~>\\\n[[div]]\n[[a_ href=\"https://example.com\"]]\n##red|col## alpha\n[[/a]]\n[[/div]]",
            "<blockquote><span style=\"white-space: pre-wrap;\">raw2</span>&gt; <strong>bold</strong><span>ssp</span></blockquote><div class=\"code\">\n<pre><code>[[div]]</code></pre></div>\n<br />\n<a href=\"https://example.com\"><span style=\"font-size:120%;\">sz</span> <span style=\"white-space: pre-wrap;\">raw2</span></a>\n<div><p>~~~~&gt;[[div]]<a href=\"https://example.com\"><span style=\"color: red\">col</span> alpha</a></p></div>",
        ),
        (
            "rc303-09",
            "foo\\\n[[div]]\n[[span_]]bar[[/span]]\n[[/div]]\n\nbaz\\\n[[div]]\nunclosed",
            "<p>foo[[div]]<span>bar</span>[[/div]]</p><p>baz[[div]]<br />\nunclosed</p>",
        ),
        (
            "rc303-10",
            "foo\\\n[[div]]\nbar\n[[/div]]",
            "foo\n<div><p>bar</p></div>",
        ),
        (
            "rc303-11",
            "[[a href=\"https://example.com\"]]unclosed [[a_ href=\"https://example.com\"]]slnk[[/a]]\n\npara\n\n[[/a]]",
            "<p><a href=\"https://example.com\">unclosed</a> <a href=\"https://example.com\">slnk</a></p>\npara",
        ),
        (
            "rc303-12",
            "~~~~>\n \n[[a href=\"https://example.com\"]]unclosed a [[a_ href=\"https://example.com\"]]slnk[[/a]]\n\n: **t2** : alpha\n\n[[table]][[row]][[cell]]\n[[span_]]\n//ital// [[# a1]]\n[[/span]]\n[[/cell]][[/row]][[/table]]\n \n[[*a_ href=\"https://example.com\"]]\n[!-- c --]\n[[span_]]ssp[[/span]]\n[[/a]]",
            "<div style=\"clear:right; height: 0px; font-size: 1px\"></div><p><a href=\"https://example.com\">unclosed a</a> <a href=\"https://example.com\">slnk</a></p><dl>\n<dt><strong>t2</strong></dt>\n<dd>alpha</dd>\n</dl>\n<table>\n<tr>\n<td><span><em>ital</em> <a name=\"a1\"></a></span></td>\n</tr>\n</table>\n[[*a_ href=&quot;<a href=\"https://example.com\">https://example.com</a>&quot;]]<span>ssp</span>",
        ),
        (
            "rc303-13",
            "[[a href=\"https://example.com\"]]unclosed [[a_ href=\"https://example.com\"]]slnk[[/a]]\n\np1\n\np2\n\n[[/a]]",
            "<p><a href=\"https://example.com\">unclosed</a> <a href=\"https://example.com\">slnk</a></p><p>p1</p>\np2",
        ),
        (
            "rc303-14",
            "[[a href=\"https://example.com\"]]unclosed [[a_ href=\"https://example.com\"]]slnk[[/a]]\n\npara",
            "<p><a href=\"https://example.com\">unclosed [[a_ href=&quot;</a><a href=\"https://example.com\">https://example.com</a>&quot;]]slnk</p><p>para</p>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr328_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc328-01",
            ": t1 : [[a_]]x[[/a]]\n+* H\n: t2 : y",
            "<dl>\n<dt>t1</dt>\n<dd><a href=\"\">x</a><h1><span>H</span></h1></dd>\n<dt>t2</dt>\n<dd>y</dd>\n</dl>\n",
        ),
        (
            "rc328-02",
            ": t1 : [[a_ href=\"#a\"]]x[[/a]]\n++* H2",
            "<dl>\n<dt>t1</dt>\n<dd><a href=\"#a\">x</a><h2><span>H2</span></h2></dd>\n</dl>\n",
        ),
        (
            "rc328-03",
            ": t1 : [[a_]]x[[/a]]\n+* H1\n++* H2\n: t2 : y",
            "<dl>\n<dt>t1</dt>\n<dd><a href=\"\">x</a><h1><span>H1</span></h1></dd>\n</dl>\n<h2><span>H2</span></h2><dl>\n<dt>t2</dt>\n<dd>y</dd>\n</dl>\n",
        ),
        (
            "rc328-04",
            ": t1 : [[a]]x[[/a]]\n+* H\n: t2 : y",
            "<dl>\n<dt>t1</dt>\n<dd><a href=\"\">x</a></dd>\n</dl>\n<h1><span>H</span></h1><dl>\n<dt>t2</dt>\n<dd>y</dd>\n</dl>\n",
        ),
        (
            "rc328-05",
            ": t1 : [[a_]]x[[/a]]\n\n+* H\n: t2 : y",
            "<dl>\n<dt>t1</dt>\n<dd><a href=\"\">x</a><h1><span>H</span></h1></dd>\n<dt>t2</dt>\n<dd>y</dd>\n</dl>\n",
        ),
        (
            "rc328-06",
            "[[collapsible show=\"S\" hide=\"H\"]]\n++* Sub [[a_ href=\"#y\"]]lk_[[/a]]\n[[/collapsible]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">S</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></div><div class=\"collapsible-block-content\"><h2><span>Sub <a href=\"#y\">lk_</a></span></h2></div></div></div>",
        ),
        (
            "rc328-07",
            "[[note]]\n++* Sub [[a_ href=\"#y\"]]lk_[[/a]]\n[[/note]]",
            "<div class=\"wiki-note\"><h2><span>Sub <a href=\"#y\">lk_</a></span></h2></div>",
        ),
        (
            "rc328-08",
            "[[div class=\"box\"]]\n+* Head [[a_ href=\"#y\"]]lk_[[/a]]\n[[/div]]",
            "<div class=\"box\"><h1><span>Head <a href=\"#y\">lk_</a></span></h1></div>",
        ),
        (
            "rc328-09",
            "[[div_]]\n+* Head [[a_ href=\"#y\"]]lk_[[/a]]\n[[/div]]",
            "<div><h1><span>Head <a href=\"#y\">lk_</a></span></h1></div>",
        ),
        (
            "rc328-10",
            "[[tabview]]\n[[tab T1]]\n+* Head [[a_ href=\"#y\"]]lk_[[/a]]\n[[/tab]]\n[[/tabview]]",
            "<div id=\"wiki-tabview-cb1b29f812e5161287fa4c26392f9b9a\" class=\"yui-navset\"><ul class=\"yui-nav\"><li class=\"selected\"><a href=\"javascript:;\"><em>T1</em></a></li></ul><div class=\"yui-content\"><div id=\"wiki-tab-0-0\"><h1><span>Head <a href=\"#y\">lk_</a></span></h1></div></div></div>",
        ),
        (
            "rc328-11",
            "[[collapsible show=\"S\" hide=\"H\"]]\n+* H [[a_]]x[[/a]]\n[[/collapsible]]\nafter",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">S</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></div><div class=\"collapsible-block-content\"><h1><span>H <a href=\"\">x</a></span></h1></div></div></div><br />\nafter",
        ),
        (
            "rc328-12",
            "[[note]]\n+* H [[a]]x[[/a]]\n[[/note]]",
            "<div class=\"wiki-note\"><h1><span>H <a href=\"\">x</a></span></h1></div>",
        ),
        (
            "rc328-13",
            ": t1 : [[a]][[a_]]x[[/a]]\n+* H[[/a]]\n: t2 : y",
            "<dl>\n<dt>t1</dt>\n<dd><a href=\"\"></a><a href=\"\">x</a></dd>\n</dl>\n<h1><span>H</span></h1><dl>\n<dt>t2</dt>\n<dd>y</dd>\n</dl>\n",
        ),
        (
            "rc328-14",
            "* item1 [[a]][[a_]]x[[/a]]\n+* H[[/a]]\n* item2",
            "<ul>\n<li>item1 <a href=\"\"></a><a href=\"\">x</a></li>\n</ul><h1><span>H</span></h1><ul>\n<li>item2</li>\n</ul>",
        ),
        (
            "rc328-15",
            ": t1 : [[a]][[a_]]x[[/a]]\n+* H[[/a]]\nplain",
            "<dl>\n<dt>t1</dt>\n<dd><a href=\"\"></a><a href=\"\">x</a></dd>\n</dl>\n<h1><span>H</span></h1><p>plain</p>",
        ),
        (
            "rc328-16",
            "[[a]]p1\n\n> [[a_ href=\"#y\"]]lk_[[/a]]\n>> ^^sup^^[[/a]]",
            "<p><a href=\"\">p1</a></p><blockquote><a href=\"\"></a><a href=\"\"></a><a href=\"#y\">lk_</a><blockquote><sup>sup</sup></blockquote></blockquote>",
        ),
        (
            "rc328-17",
            "[[a]][[tabview]]\n[[tab A]]\n[[size 120%]]big[[/size]]\n[[/tab]]\n[[tab B]]\n@@//lit//@@\n[[/tab]]\n[[/tabview]]\n\n> [[a_ href=\"#y\"]]lk_[[/a]]\n>> ^^sup^^[[/a]]",
            "<p><a href=\"\">[[tabview]]<br />\n[[tab A]]<br />\n<span style=\"font-size:120%;\">big</span><br />\n[[/tab]]<br />\n[[tab B]]<br />\n<span style=\"white-space: pre-wrap;\">//lit//</span><br />\n[[/tab]]<br />\n[[/tabview]]</a></p><blockquote><a href=\"\"></a><a href=\"\"></a><a href=\"#y\">lk_</a><blockquote><sup>sup</sup></blockquote></blockquote>",
        ),
        (
            "rc328-18",
            "[[a]]p1\n\n> [[a_]]x[[/a]]\n> q2[[/a]]",
            "<p><a href=\"\">p1</a></p><blockquote><a href=\"\"></a><a href=\"\"></a><a href=\"\">x</a><br />\nq2</blockquote>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr330_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "refcorr330-01",
            ": t1 : [[span_]]x[[/span]]\n+* H\n: t2 : y",
            "<dl>\n<dt>t1</dt>\n<dd><span>x</span><h1><span>H</span></h1></dd>\n<dt>t2</dt>\n<dd>y</dd>\n</dl>\n",
        ),
        (
            "refcorr330-02",
            "* item1 [[span_]]x[[/span]]\n+* H\n* item2",
            "<ul>\n<li>item1 <span>x</span><h1><span>H</span></h1></li>\n</ul><ul>\n<li>item2</li>\n</ul>",
        ),
        (
            "refcorr330-03",
            "# item1 [[span_ class=\"c\"]]x[[/span]]\n++* H2\n# item2",
            "<ol>\n<li>item1 <span class=\"c\">x</span><h2><span>H2</span></h2></li>\n</ol><ol>\n<li>item2</li>\n</ol>",
        ),
        (
            "refcorr330-04",
            ": t1 : [[span_]]x[[/span]]\n\n+* H\n: t2 : y",
            "<dl>\n<dt>t1</dt>\n<dd><span>x</span><h1><span>H</span></h1></dd>\n<dt>t2</dt>\n<dd>y</dd>\n</dl>\n",
        ),
        (
            "refcorr330-05",
            "* item1 [[span_]]x[[/span]]\n\n+* H\n* item2",
            "<ul>\n<li>item1 <span>x</span><h1><span>H</span></h1></li>\n</ul><ul>\n<li>item2</li>\n</ul>",
        ),
        (
            "refcorr330-06",
            ": t1 : [[span]]x[[/span]]\n+* H\n* item1 [[span]]y[[/span]]\n++* H2",
            "<dl>\n<dt>t1</dt>\n<dd><span>x</span></dd>\n</dl>\n<h1><span>H</span></h1><ul>\n<li>item1 <span>y</span></li>\n</ul><h2><span>H2</span></h2>",
        ),
        (
            "refcorr330-07",
            "[[a_]][[div class=\"b\"]]\n,,sub,,\n[[/div]]\n\n[[tabview]]\n[[tab A]]\n[[a href=\"#a\"]]lk[[/a]]\n[[/tab]]\n[[tab B]]\n[[raw]]//raw//[[/raw]]\n[[/tab]]\n[[/tabview]]\n\n[[=]]\n--strike--\n[[/=]][[/a]]",
            "<a href=\"\"></a>\n<div class=\"b\"><p><sub>sub</sub></p></div><div id=\"wiki-tabview-cb1b29f812e5161287fa4c26392f9b9a\" class=\"yui-navset\"><ul class=\"yui-nav\"><li class=\"selected\"><a href=\"javascript:;\"><em>A</em></a></li><li><a href=\"javascript:;\"><em>B</em></a></li></ul><div class=\"yui-content\"><div id=\"wiki-tab-0-0\"><p><a href=\"#a\">lk</a></p></div><div id=\"wiki-tab-0-1\" style=\"display:none\"><p>[[raw]]<em>raw</em>[[/raw]]</p></div></div></div><p>[[=]]<br />\n<span style=\"text-decoration: line-through;\">strike</span><br />\n[[/=]]</p>",
        ),
        (
            "refcorr330-08",
            "[[a_]][[tabview]]\n[[tab A]]\n[[a href=\"#a\"]]lk[[/a]]\n[[/tab]]\n[[/tabview]]\n\ntrail[[/a]]",
            "<p><a href=\"\">[[tabview]]<br />\n[[tab A]]<br /></a> <a href=\"#a\">lk</a>[[/tab]]<br />\n[[/tabview]]</p><p>trail</p>",
        ),
        (
            "refcorr330-09",
            "[[a_]][[tabview]]\n[[tab A]]\n[[a href=\"#a\"]]lk[[/a]]\n[[/tab]]\n[[/tabview]]\ntrail[[/a]]",
            "<p><a href=\"\">[[tabview]]<br />\n[[tab A]]<br /></a> <a href=\"#a\">lk</a>[[/tab]]<br />\n[[/tabview]]<br />\ntrail</p>",
        ),
        (
            "refcorr330-10",
            "[[a_]][[table]][[row]][[cell]][[a href=\"#a\"]]lk[[/a]][[/cell]][[/row]][[/table]]\n\ntrail[[/a]]",
            "<p><a href=\"\"></a></p><table>\n<tr>\n<td><a href=\"#a\">lk</a></td>\n</tr>\n</table><p>trail</p>",
        ),
        (
            "refcorr330-11",
            "[[a]][[tabview]]\n[[tab A]]\n[[a href=\"#a\"]]lk[[/a]]\n[[/tab]]\n[[/tabview]]\n\ntrail[[/a]]",
            "<p><a href=\"\">[[tabview]]<br />\n[[tab A]]<br /></a> <a href=\"#a\">lk</a><br />\n[[/tab]]<br />\n[[/tabview]]</p><p>trail</p>",
        ),
        (
            "refcorr330-12",
            "[[a]][[table]]\n[[row]]\n[[cell]]__under__[[/cell]]\n[[hcell]][[span class=\"c\"]]sp[[/span]][[/hcell]]\n[[/row]]\n[[/table]]\n\n[[a]]##blue|col##\n: k : v\n[[/a]]\n[[note]]\n**bold**\n[[/note]][[/a]]",
            "<p><a href=\"\"></a></p><table>\n<tr>\n<td><span style=\"text-decoration: underline;\">under</span></td>\n<th><span class=\"c\">sp</span></th>\n</tr>\n</table><a href=\"\"></a><a href=\"\"><span style=\"color: blue\">col</span><br /></a><dl>\n<dt>k</dt>\n<dd>v</dd>\n</dl>\n<div class=\"wiki-note\"><p><strong>bold</strong></p></div>\n",
        ),
        (
            "refcorr330-13",
            "[[a]][[table]][[row]][[cell]]c[[/cell]][[/row]][[/table]]\n\n[[a]]x\n: k : v\n[[/a]]\npost[[/a]]",
            "<p><a href=\"\"></a></p><table>\n<tr>\n<td>c</td>\n</tr>\n</table><a href=\"\"></a><a href=\"\">x<br /></a><dl>\n<dt>k</dt>\n<dd>v</dd>\n</dl>\n<p><br />\npost</p>",
        ),
        (
            "refcorr330-14",
            "[[a]][[table]][[row]][[cell]]c[[/cell]][[/row]][[/table]]\n[[a]]x\n: k : v\n[[/a]]\n[[note]]\nb\n[[/note]][[/a]]",
            "<p><a href=\"\"></a></p><table>\n<tr>\n<td>c</td>\n</tr>\n</table><a href=\"\"></a><a href=\"\">x<br /></a><dl>\n<dt>k</dt>\n<dd>v</dd>\n</dl>\n<div class=\"wiki-note\"><p>b</p></div>\n",
        ),
        (
            "refcorr330-15",
            "[[a]][[div]]\nd\n[[/div]]\n\n[[a]]x\n: k : v\n[[/a]]\n[[note]]\nb\n[[/note]][[/a]]",
            "<a href=\"\"></a><div><p>d</p></div><a href=\"\">x<br /></a><dl>\n<dt>k</dt>\n<dd>v</dd>\n</dl>\n<div class=\"wiki-note\"><p>b</p></div>\n",
        ),
        (
            "refcorr330-16",
            "[[a]][[table]][[row]][[cell]]c[[/cell]][[/row]][[/table]]\n\n[[a]]x[[/a]]\n[[note]]\nb\n[[/note]][[/a]]",
            "<p><a href=\"\"></a></p><table>\n<tr>\n<td>c</td>\n</tr>\n</table><p><a href=\"\"></a><a href=\"\">x</a></p><div class=\"wiki-note\"><p>b</p></div>\n",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}
