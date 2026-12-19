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
