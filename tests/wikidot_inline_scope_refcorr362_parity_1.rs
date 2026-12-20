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
fn wikidot_refcorr362_inline_scope_parity_part1() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "refcorr362-cw01",
            "[[blockquote]]\n[[ul]]\n[[li]]\n[[span]]\n||[[note]]\n**[[div]]\n[[/div]]**\n[[/note]]||\n[[/span]]\n[[/li]]\n[[/ul]]\n[[/blockquote]]",
            "[[blockquote]]<br />\n<ul>\n<li><span><br /></span><table class=\"wiki-content-table\">\n<tr>\n<td></td>\n</tr>\n</table><span>**</span><span>**||<br /></span><br /></li>\n</ul>\n[[/blockquote]]",
        ),
        (
            "refcorr362-cy02",
            "[[div]]\n+ Title[[/div]]tail\n\n++ J",
            "<div><h1 id=\"toc0\"><span>Title</span>tail</h1><h2 id=\"toc1\"><span><span>J</span></span></h2>",
        ),
        (
            "refcorr362-cy07",
            "[[note]]\n+ Title[[/note]]tail\n\n++ J",
            "<div class=\"wiki-note\"><h1 id=\"toc0\"><span>Title</span>tail</h1><h2 id=\"toc1\"><span><span>J</span></span></h2>",
        ),
        (
            "refcorr362-cy13",
            "[[span class=\"t\"]]before[[div]]\n[[/div]]after[[/span]]",
            "<span class=\"t\">before</span><span class=\"t\">after</span>",
        ),
        (
            "refcorr362-cy14",
            "[[span class=\"t\"]]before[[div_]]\n[[/div]]after[[/span]]",
            "<span class=\"t\">before</span><span class=\"t\">after</span>",
        ),
        (
            "refcorr362-cy16",
            "[[span class=\"t\"]]before[[div]]\n[!-- c --]\n[[/div]]after[[/span]]",
            "<span class=\"t\">before</span><span class=\"t\">after</span>",
        ),
        (
            "refcorr362-cy19",
            "[[span class=\"t\"]]before[[div]]\n\n[[/div]]after[[/span]]",
            "<span class=\"t\">before</span><span class=\"t\">after</span>",
        ),
        (
            "refcorr362-cy21",
            "||[[note]]\nx[[div]]\n[[/div]]y\n[[/note]]||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n</tr>\n</table>\nxy||",
        ),
        (
            "refcorr362-cy22",
            "||[[note]]\na[[div]]\nx\n[[/div]]b\n[[/note]]||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n</tr>\n</table>\na\n<div><p>x</p></div>\nb||",
        ),
        (
            "refcorr362-cy23",
            "||[[note]]\n**[[div]]\n[[/div]]**\n[[/note]]||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n</tr>\n</table>\n****||",
        ),
        (
            "refcorr362-dc01",
            "[[=]]\n[[tabview]]\n[[tab A]]\n[[tabview]]\n[[tab A]]\n> **[[div]]\n> [[/div]]**\n[[/tab]]\n[[/tabview]]\n[[/tab]]\n[[/tabview]]\n[[/=]]",
            "<div style=\"text-align: center;\"><div id=\"wiki-tabview-cb1b29f812e5161287fa4c26392f9b9a\" class=\"yui-navset\"><ul class=\"yui-nav\"><li class=\"selected\"><a href=\"javascript:;\"><em>A</em></a></li></ul><div class=\"yui-content\"><div id=\"wiki-tab-0-0\"><div id=\"wiki-tabview-89f51beb776c99a310b94267346127d5\" class=\"yui-navset\"><ul class=\"yui-nav\"><li class=\"selected\"><a href=\"javascript:;\"><em>A</em></a></li></ul><div class=\"yui-content\"><div id=\"wiki-tab-0-0\"><blockquote>****</blockquote></div></div></div></div></div></div></div>",
        ),
        ("refcorr362-dc02", "x[[div]]\n[[/div]]y", "xy"),
        ("refcorr362-dc03", "x[[div]]\n[[/div]] y", "xy"),
        (
            "refcorr362-dc06",
            "[[span]]x[[div]]\n[[/div]]y[[/span]]",
            "<span>x</span><span>y</span>",
        ),
        (
            "refcorr362-dc07",
            "[[span]]x[[div]]\n[[/div]] y[[/span]]",
            "<span>x</span><span>y</span>",
        ),
        ("refcorr362-dc10", "**x[[div]]\n[[/div]]y**", "**xy**"),
        ("refcorr362-dc11", "**x[[div]]\n[[/div]] y**", "**xy**"),
        (
            "refcorr362-dc14",
            "[[note]]\nx[[div]]\n[[/div]]y\n[[/note]]",
            "<div class=\"wiki-note\">xy</div>",
        ),
        (
            "refcorr362-dc15",
            "[[note]]\nx[[div]]\n[[/div]] y\n[[/note]]",
            "<div class=\"wiki-note\">xy</div>",
        ),
        (
            "refcorr362-dc18",
            "> **[[div]]\n> [[/div]]**",
            "<blockquote>****</blockquote>",
        ),
        (
            "refcorr362-dc19",
            "> **[[div]]\n> [[/div]]**\n\ntext",
            "<blockquote>****</blockquote><p>text</p>",
        ),
        (
            "refcorr362-dc21",
            "[[div]]\n+ Head[[/div]]after",
            "<div><h1 id=\"toc0\"><span>Head</span>after</h1>",
        ),
        (
            "refcorr362-dc25",
            "[[div_]]\n+ Head[[/div]]after",
            "<div><h1 id=\"toc0\"><span>Head</span>after</h1>",
        ),
        (
            "refcorr362-de01",
            "[[span class=\"outer\"]]A[[div]]\n[[div]][[/div]]\n[[/div]]B[[/span]]\n\n[reader@example.org [[$DV$]]]",
            "<span class=\"outer\">A</span><span class=\"outer\">B</span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�9�</span></p>",
        ),
        (
            "refcorr362-de02",
            "[[span class=\"outer\"]]A[[div_]]\n[[div_]]\n[[/div]]\n[[/div]]B[[/span]]\n\n[reader@example.org [[$DV$]]]",
            "<span class=\"outer\">A</span><span class=\"outer\">B</span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�31�</span></p>",
        ),
        (
            "refcorr362-de16",
            "[[span id=\"item\"]]x[[div]]\n[[div]]\n[[/div]]\n[[/div]]y[[/span]]",
            "<span id=\"u-item\">x</span><div><span id=\"u-item\"></span><div><span id=\"u-item\"></span></div></div><span id=\"u-item\">y</span>",
        ),
        (
            "refcorr362-de17",
            "[[span id=\"item\"]]x[[div]]\n[[div_]]\n\n[[/div]]\n[[/div]]y[[/span]]",
            "<span id=\"u-item\">x</span><div><span id=\"u-item\"></span><div><span id=\"u-item\"></span></div></div><span id=\"u-item\">y</span>",
        ),
        (
            "refcorr362-df01",
            "[[span id=\"nest\"]]x[[div]]\n[[/div]]z[[/span]]\n\n[reader@example.org [[$DV2$]]]",
            "<span id=\"u-nest\">x</span><div><span id=\"u-nest\"></span></div><span id=\"u-nest\">z</span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�7�</span></p>",
        ),
        (
            "refcorr362-df02",
            "[[span id=\"nest\"]]x[[div]]\n[[div]]\n[[/div]]\n[[/div]]z[[/span]]\n\n[reader@example.org [[$DV2$]]]",
            "<span id=\"u-nest\">x</span><div><span id=\"u-nest\"></span><div><span id=\"u-nest\"></span></div></div><span id=\"u-nest\">z</span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�9�</span></p>",
        ),
        (
            "refcorr362-df03",
            "[[span id=\"nest\"]]x[[div]]\n[[div]]\n[[div]]\n[[/div]]\n[[/div]]\n[[/div]]z[[/span]]\n\n[reader@example.org [[$DV2$]]]",
            "<span id=\"u-nest\">x</span><div><span id=\"u-nest\"></span><div><span id=\"u-nest\"></span><div><span id=\"u-nest\"></span></div></div></div><span id=\"u-nest\">z</span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�11�</span></p>",
        ),
        (
            "refcorr362-df04",
            "[[span id=\"nest\"]]x[[div]]\n[[div]]\n[[div]]\n[[div]]\n[[/div]]\n[[/div]]\n[[/div]]\n[[/div]]z[[/span]]\n\n[reader@example.org [[$DV2$]]]",
            "<span id=\"u-nest\">x</span><div><span id=\"u-nest\"></span><div><span id=\"u-nest\"></span><div><span id=\"u-nest\"></span><div><span id=\"u-nest\"></span></div></div></div></div><span id=\"u-nest\">z</span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�31�</span></p>",
        ),
        (
            "refcorr362-df05",
            "[[span class=\"item\"]]x[[div]]\n[[div]]\n[[/div]]\n[[div]]\n[[/div]]\n[[/div]]y[[/span]]\n\n[reader@example.org [[$DV2$]]]",
            "<span class=\"item\">x</span><span class=\"item\">y</span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�11�</span></p>",
        ),
        (
            "refcorr362-df06",
            "[[span class=\"item\"]]x[[div]]\n[[div_]]\n[[div]]\n[[/div]]\n[[/div]]\n[[/div]]y[[/span]]\n\n[reader@example.org [[$DV2$]]]",
            "<span class=\"item\">x</span><span class=\"item\">y</span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�11�</span></p>",
        ),
        (
            "refcorr362-df10",
            "[[span class=\"item\"]]x[[div]]\n[[div]]\n[!-- silent --]\n[[/div]]\n[[/div]]y[[/span]]\n\n[reader@example.org [[$DV2$]]]",
            "<span class=\"item\">x</span><span class=\"item\">y</span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�9�</span></p>",
        ),
        (
            "refcorr362-df11",
            "[[span id=\"v\"]]a[[div]]\n[[div]]\n[[/div]]\n[[/div]] b[[/span]]",
            "<span id=\"u-v\">a</span><div><span id=\"u-v\"></span><div><span id=\"u-v\"></span></div></div><span id=\"u-v\">b</span>",
        ),
        (
            "refcorr362-df12",
            "[[span id=\"v\"]]a[[div]]\n[[div]]\n[[/div]]\n[[/div]]  b[[/span]]",
            "<span id=\"u-v\">a</span><div><span id=\"u-v\"></span><div><span id=\"u-v\"></span></div></div><span id=\"u-v\">b</span>",
        ),
        (
            "refcorr362-df13",
            "[[span id=\"v\"]]a[[div]]\n[[div]]\n[[/div]]\n[[/div]]\nb[[/span]]",
            "<span id=\"u-v\">a</span><div><span id=\"u-v\"></span><div><span id=\"u-v\"></span></div></div><span id=\"u-v\"><br />\nb</span>",
        ),
        (
            "refcorr362-cy03",
            "[[div]]\n+ Title[[/div]] tail\n\n++ J",
            "<div><h1 id=\"toc0\"><span>Title</span> tail</h1><h2 id=\"toc1\"><span><span>J</span></span></h2>",
        ),
        (
            "refcorr362-cy04",
            "[[div]]\n+ Title[[/div]]  tail\n\n++ J",
            "<div><h1 id=\"toc0\"><span>Title</span> tail</h1><h2 id=\"toc1\"><span><span>J</span></span></h2>",
        ),
        (
            "refcorr362-cy08",
            "[[note]]\n+ Title[[/note]] tail\n\n++ J",
            "<div class=\"wiki-note\"><h1 id=\"toc0\"><span>Title</span> tail</h1><h2 id=\"toc1\"><span><span>J</span></span></h2>",
        ),
        (
            "refcorr362-cy09",
            "[[note]]\n+ Title[[/note]]  tail\n\n++ J",
            "<div class=\"wiki-note\"><h1 id=\"toc0\"><span>Title</span> tail</h1><h2 id=\"toc1\"><span><span>J</span></span></h2>",
        ),
        (
            "refcorr362-cy17",
            "[[span class=\"t\"]]before[[div]]@@@@[[/div]]after[[/span]]",
            "<p><span class=\"t\">before[[div]][[/div]]after</span></p>",
        ),
        (
            "refcorr362-cy18",
            "[[span class=\"t\"]]before[[div]]@@ @@[[/div]]after[[/span]]",
            "<p><span class=\"t\">before[[div]]<span style=\"white-space: pre-wrap;\">&#32;</span>[[/div]]after</span></p>",
        ),
        (
            "refcorr362-dc22",
            "[[div]]\n+ Head[[/div]] after",
            "<div><h1 id=\"toc0\"><span>Head</span> after</h1>",
        ),
        (
            "refcorr362-dc23",
            "[[div]]\n+ Head[[/div]]  after",
            "<div><h1 id=\"toc0\"><span>Head</span> after</h1>",
        ),
        (
            "refcorr362-dc24",
            "[[div]]\n+ Head[[/div]]\tafter",
            "<div><h1 id=\"toc0\"><span>Head</span> after</h1>",
        ),
        (
            "refcorr362-dc26",
            "[[div_]]\n+ Head[[/div]] after",
            "<div><h1 id=\"toc0\"><span>Head</span> after</h1>",
        ),
        (
            "refcorr362-dc27",
            "[[div_]]\n+ Head[[/div]]  after",
            "<div><h1 id=\"toc0\"><span>Head</span> after</h1>",
        ),
        (
            "refcorr362-dc28",
            "[[div_]]\n+ Head[[/div]]\tafter",
            "<div><h1 id=\"toc0\"><span>Head</span> after</h1>",
        ),
        (
            "refcorr362-de03",
            "[[span class=\"outer\"]]A[[div]]\n[[span]][[/span]]\n[[/div]]B[[/span]]\n\n[reader@example.org [[$DV$]]]",
            "<span class=\"outer\">A</span>B\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�11�</span></p>",
        ),
        (
            "refcorr362-de04",
            "[[span class=\"outer\"]]A[[div]]\n@@ @@\n[[/div]]B[[/span]]\n\n[reader@example.org [[$DV$]]]",
            "<span class=\"outer\">A</span><div><p><span class=\"outer\"><span style=\"white-space: pre-wrap;\">&#32;</span></span></p></div>\nB\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�01�</span></p>",
        ),
        (
            "refcorr362-de05",
            "[[span class=\"outer\"]]A[[div]]\n@@@@\n[[/div]]B[[/span]]\n\n[reader@example.org [[$DV$]]]",
            "<span class=\"outer\">A</span>B\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�01�</span></p>",
        ),
        (
            "refcorr362-de06",
            "[[span class=\"outer\"]]A[[div]]\n[[span]] [[/span]]\n[[/div]]B[[/span]]\n\n[reader@example.org [[$DV$]]]",
            "<span class=\"outer\">A</span>B\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�11�</span></p>",
        ),
        (
            "refcorr362-de10",
            "|| [[div_ class=\"l\"]]\nLine1\n[[/div]]|| [[div_ class=\"r\"]]\nRight\n[[/div]] ||\n\n[reader@example.org [[$DV$]]]",
            "<table class=\"wiki-content-table\">\n<tr>\n<td><div class=\"l\">Line1</div></td>\n<td><div class=\"r\">Right</div></td>\n</tr>\n</table><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�51�</span></p>",
        ),
        (
            "refcorr362-de11",
            "|| [[div_ class=\"l\"]]\nLine1\n[[/div]] || [[div_ class=\"r\"]]\nRight\n[[/div]] ||\n\n[reader@example.org [[$DV$]]]",
            "<table class=\"wiki-content-table\">\n<tr>\n<td><div class=\"l\">Line1</div></td>\n<td><div class=\"r\">Right</div></td>\n</tr>\n</table><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�51�</span></p>",
        ),
        (
            "refcorr362-de12",
            "|| [[div_ class=\"l\"]]\nLine1\n[[/div]]  || [[div_ class=\"r\"]]\nRight\n[[/div]] ||\n\n[reader@example.org [[$DV$]]]",
            "<table class=\"wiki-content-table\">\n<tr>\n<td><div class=\"l\">Line1</div></td>\n<td><div class=\"r\">Right</div></td>\n</tr>\n</table><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�51�</span></p>",
        ),
        (
            "refcorr362-de14",
            "|| [[div_ class=\"l\"]]\nLine1\nLine2\n[[/div]] || [[div_ class=\"r\"]]\nRight\n[[/div]] ||\n\n[reader@example.org [[$DV$]]]",
            "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n</tr>\n</table>\nLine2 ||\n<div class=\"r\">Right</div>\n||\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�41�</span></p>",
        ),
        (
            "refcorr362-de15",
            "|| [[div_ class=\"l\"]]\nLine1\nLine2\n[[/div]]  || [[div_ class=\"r\"]]\nRight\n[[/div]] ||\n\n[reader@example.org [[$DV$]]]",
            "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n</tr>\n</table>\nLine2 ||\n<div class=\"r\">Right</div>\n||\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�41�</span></p>",
        ),
        (
            "refcorr362-de18",
            "[[span id=\"item\"]]x[[div_]]\n[[span]][[/span]]\n[[/div]]y[[/span]]",
            "<span id=\"u-item\">x</span><div><span id=\"u-item\"></span></div>\ny",
        ),
        (
            "refcorr362-df07",
            "[[span class=\"item\"]]x[[div]]\n[[div class=\"kept\"]]\n[[/div]]\n[[/div]]y[[/span]]\n\n[reader@example.org [[$DV2$]]]",
            "<span class=\"item\">x</span><div><div class=\"kept\"></div></div><span class=\"item\">y</span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�9�</span></p>",
        ),
        (
            "refcorr362-df08",
            "[[span class=\"item\"]]x[[div]]\n[[div]]\n@@@@\n[[/div]]\n[[/div]]y[[/span]]\n\n[reader@example.org [[$DV2$]]]",
            "<span class=\"item\">x</span>y\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�21�</span></p>",
        ),
        (
            "refcorr362-df09",
            "[[span class=\"item\"]]x[[div]]\n[[div]]\n@@ @@\n[[/div]]\n[[/div]]y[[/span]]\n\n[reader@example.org [[$DV2$]]]",
            "<span class=\"item\">x</span><div><div><p><span class=\"item\"><span style=\"white-space: pre-wrap;\">&#32;</span></span></p></div></div>\ny\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�21�</span></p>",
        ),
        (
            "refcorr362-cy05",
            "[[div]]\n+ Title[[/div]]\ntail\n\n++ J",
            "<div><h1 id=\"toc0\"><span>Title</span></h1><p><span>tail</span></p><h2 id=\"toc1\"><span><span>J</span></span></h2>",
        ),
        (
            "refcorr362-cy06",
            "[[div]]\n+ Title[[/div]]\n\ntail\n\n++ J",
            "<div><h1 id=\"toc0\"><span>Title</span></h1><p><span>tail</span></p><h2 id=\"toc1\"><span><span>J</span></span></h2>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}
