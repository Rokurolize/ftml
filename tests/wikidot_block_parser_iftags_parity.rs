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
        page: Cow::Borrowed("block-parser-parity"),
        category: None,
        site: Cow::Borrowed("scp-wiki"),
        title: Cow::Borrowed("Block parser parity"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("en"),
    };
    let (tree, _errors) = ftml::parse(&tokens, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn wikidot_refcorr_iftags_body_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "refcorr344-05",
            "+ Head [[b]][[/b]]\n\n[[math]]\n[[iftags +nonexistent]]\n[[code]]\nx\n[[/code]]\n[[/iftags]]\na + b\n[[/math]]",
            "<h1 id=\"toc0\"><span>Head [[b]][[/b]]</span></h1><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} a + b \\end{equation}</div>",
        ),
        (
            "refcorr353-bl10",
            "[[iftags +none]]\n[[module M_Hold arg=\"@@x@@\"]]\n@@other@@\n[[/module]]\n[[/iftags]]\n\n[reader@example.org [[$h$]]]",
            "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�3�</span></p>",
        ),
        (
            "refcorr353-bm22",
            "[[iftags +absent]]\n[[module F_Probe]]\n[[form]]\nx: y\n[[/form]]\n[[/module]]\n[[/iftags]]\n\n[reader@example.org [[$f$]]]",
            "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�3�</span></p>",
        ),
        (
            "refcorr354-bd14",
            "[[iftags +missing]]@@left @<z>@ right@@[[/iftags]]\nkept\n\n[reader@example.org [[$q$]]]",
            "<p>kept</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�5�</span></p>",
        ),
        (
            "refcorr357-cj28",
            "[[iftags -missing]]\nA\n  [!--x--]\nB\n[[/iftags]]\n\n[reader@example.org [[$cm$]]]",
            "<p>A<br />\n<br />\nB</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�7�</span></p>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}
