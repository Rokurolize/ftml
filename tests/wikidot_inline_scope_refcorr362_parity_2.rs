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
fn wikidot_refcorr362_inline_scope_parity_part2() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "refcorr362-cy10",
            "[[note]]\n+ Title[[/note]]\ntail\n\n++ J",
            "<div class=\"wiki-note\"><h1 id=\"toc0\"><span>Title</span></h1><p><span>tail</span></p><h2 id=\"toc1\"><span><span>J</span></span></h2>",
        ),
        (
            "refcorr362-cy11",
            "[[note]]\n+ Title[[/note]]\n\ntail\n\n++ J",
            "<div class=\"wiki-note\"><h1 id=\"toc0\"><span>Title</span></h1><p><span>tail</span></p><h2 id=\"toc1\"><span><span>J</span></span></h2>",
        ),
        (
            "refcorr362-cy12",
            "[[span class=\"t\"]]before[[div]][[/div]]after[[/span]]",
            "<p><span class=\"t\">before[[div]][[/div]]after</span></p>",
        ),
        (
            "refcorr362-cy15",
            "[[span class=\"t\"]]before[[div class=\"x\"]][[/div]]after[[/span]]",
            "<p><span class=\"t\">before[[div class=&quot;x&quot;]][[/div]]after</span></p>",
        ),
        (
            "refcorr362-cy20",
            "[[span class=\"t\"]]before[[div]]\nhello\n[[/div]]after[[/span]]",
            "<span class=\"t\">before</span><div><p><span class=\"t\">hello</span></p></div><span class=\"t\">after</span>",
        ),
        (
            "refcorr362-cy24",
            "||[[note]]\nx\n[[/note]]||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n</tr>\n</table><p>x</p>\n||",
        ),
        (
            "refcorr362-dc04",
            "x[[div]]\nitem\n[[/div]]y",
            "x\n<div><p>item</p></div>\ny",
        ),
        (
            "refcorr362-dc05",
            "x[[div]]\nitem\n[[/div]] y",
            "x\n<div><p>item</p></div>\ny",
        ),
        (
            "refcorr362-dc08",
            "[[span]]x[[div]]\nitem\n[[/div]]y[[/span]]",
            "<span>x</span><div><p><span>item</span></p></div><span>y</span>",
        ),
        (
            "refcorr362-dc09",
            "[[span]]x[[div]]\nitem\n[[/div]] y[[/span]]",
            "<span>x</span><div><p><span>item</span></p></div><span>y</span>",
        ),
        (
            "refcorr362-dc12",
            "**x[[div]]\nitem\n[[/div]]y**",
            "**x\n<div><p>item</p></div>\ny**",
        ),
        (
            "refcorr362-dc13",
            "**x[[div]]\nitem\n[[/div]] y**",
            "**x\n<div><p>item</p></div>\ny**",
        ),
        (
            "refcorr362-dc16",
            "[[note]]\nx[[div]]\nitem\n[[/div]]y\n[[/note]]",
            "<div class=\"wiki-note\">x\n<div><p>item</p></div>\ny</div>",
        ),
        (
            "refcorr362-dc17",
            "[[note]]\nx[[div]]\nitem\n[[/div]] y\n[[/note]]",
            "<div class=\"wiki-note\">x\n<div><p>item</p></div>\ny</div>",
        ),
        (
            "refcorr362-de07",
            "[[div]]\n[[span]] [[/span]]x\n[[/div]]tail\n\n[reader@example.org [[$DV$]]]",
            "<div><p>x</p></div>\ntail\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�9�</span></p>",
        ),
        (
            "refcorr362-de08",
            "[[div]]\n[[span]]y [[/span]]x\n[[/div]]tail\n\n[reader@example.org [[$DV$]]]",
            "<div><p><span>y</span> x</p></div>\ntail\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�9�</span></p>",
        ),
        (
            "refcorr362-de09",
            "[[div]]\nx [[span]] [[/span]]\n[[/div]]tail\n\n[reader@example.org [[$DV$]]]",
            "<div><p>x</p></div>\ntail\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�9�</span></p>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}
