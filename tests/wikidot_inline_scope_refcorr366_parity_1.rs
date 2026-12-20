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
fn wikidot_refcorr366_inline_scope_parity_part1() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "refcorr366-dm02",
            "[[ul]]\n[[li]]\n[[=]]\ninside\n[[/=]]\n[[/li]]\n[[/ul]]\n\n[reader@example.org [[$nc$]]]",
            "<ul>\n<li><div style=\"text-align: center;\"><p>inside</p></div><br /></li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#�51�</span>",
        ),
        (
            "refcorr366-dm03",
            "[[ul]]\n[[li]]\n[[>]]\nright\n[[/>]]\n[[/li]]\n[[/ul]]\n\n[reader@example.org [[$nc$]]]",
            "<ul>\n<li><div style=\"text-align: right;\"><p>right</p></div><br /></li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#�51�</span>",
        ),
        (
            "refcorr366-dm09",
            "[[ol_]]\n[[li]]\n[[=]]\ninside\n[[/=]]\n[[/li]]\n[[/ol]]\n\n[reader@example.org [[$nc$]]]",
            "<ol>\n<li><div style=\"text-align: center;\"><p>inside</p></div><br /></li>\n</ol><span class=\"wiki-email\">gro.elpmaxe|redaer#�41�</span>",
        ),
        (
            "refcorr366-dm10",
            "[[ol_]]\n[[li]]\n[[>]]\nright\n[[/>]]\n[[/li]]\n[[/ol]]\n\n[reader@example.org [[$nc$]]]",
            "<ol>\n<li><div style=\"text-align: right;\"><p>right</p></div><br /></li>\n</ol><span class=\"wiki-email\">gro.elpmaxe|redaer#�41�</span>",
        ),
        (
            "refcorr366-dq07",
            "[[=]]\ninside\n[[/=]]\nafter\n\n[reader@example.org [[$dc$]]]",
            "<div style=\"text-align: center;\"><p>inside</p></div><br />\nafter\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�21�</span></p>",
        ),
        (
            "refcorr366-dq09",
            "before\n[[=]]\ninside\n[[/=]]\nafter\n\n[reader@example.org [[$dc$]]]",
            "<p>before<br /></p><div style=\"text-align: center;\"><p>inside</p></div><br />\nafter\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�31�</span></p>",
        ),
        (
            "refcorr366-dq15",
            "[[span]]\n[[=]]\ninside\n[[/=]]\n[[/span]]\n\n[reader@example.org [[$dc$]]]",
            "<p><span><br /></span></p><div style=\"text-align: center;\"><span><br />\n<br /></span><p><span>inside</span></p></div><span><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�51�</span></p>",
        ),
        (
            "refcorr366-dq16",
            "[[ul]]\n[[li]]\n[[=]]\ninside\n[[/=]]\n[[/li]]\n[[/ul]]\n\n[reader@example.org [[$dc$]]]",
            "<ul>\n<li><div style=\"text-align: center;\"><p>inside</p></div><br /></li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#�51�</span>",
        ),
        (
            "refcorr366-dq17",
            "[[ul_]]\n[[li]]\n[[=]]\ninside\n[[/=]]\n[[/li]]\n[[/ul]]\n\n[reader@example.org [[$dc$]]]",
            "<ul>\n<li><div style=\"text-align: center;\"><p>inside</p></div><br /></li>\n</ul><span class=\"wiki-email\">gro.elpmaxe|redaer#�41�</span>",
        ),
        (
            "refcorr366-dq19",
            "[[=]]\ninside\n[[/=]]\n[[>]]\ninside\n[[/>]]\n\n[reader@example.org [[$dc$]]]",
            "<div style=\"text-align: center;\"><p>inside</p></div><br />\n<div style=\"text-align: right;\"><p>inside</p></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�81�</span></p>",
        ),
        (
            "refcorr366-dx01",
            "[[span class=\"ok\"]]\n[[=]]\nbody\n[[/=]]\n[[/span]]\n\n[reader@example.org [[$align$]]]",
            "<p><span class=\"ok\"><br /></span></p><div style=\"text-align: center;\"><span class=\"ok\"><br />\n<br /></span><p><span class=\"ok\">body</span></p></div><span class=\"ok\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�51�</span></p>",
        ),
        (
            "refcorr366-dx02",
            "[[span class=\"ok\"]]\nA\n\n[[=]]\nbody\n[[/=]]\n[[/span]]\n\n[reader@example.org [[$align$]]]",
            "<p><span class=\"ok\"><br />\nA</span></p><div style=\"text-align: center;\"><span class=\"ok\"><br />\n<br /></span><p><span class=\"ok\">body</span></p></div><span class=\"ok\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�71�</span></p>",
        ),
        (
            "refcorr366-dx03",
            "[[span class=\"ok\"]]\n[[=]]\nbody\n[[/=]]\n\ntail\n[[/span]]\n\n[reader@example.org [[$align$]]]",
            "<p><span class=\"ok\"><br /></span></p><div style=\"text-align: center;\"><span class=\"ok\"><br />\n<br /></span><p><span class=\"ok\">body</span></p></div><p><span class=\"ok\">tail<br /></span></p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�71�</span></p>",
        ),
        (
            "refcorr366-dx04",
            "[[span class=\"ok\"]]\nA\n\n[[=]]\nbody\n[[/=]]\n\ntail\n[[/span]]\n\n[reader@example.org [[$align$]]]",
            "<p><span class=\"ok\"><br />\nA</span></p><div style=\"text-align: center;\"><span class=\"ok\"><br />\n<br /></span><p><span class=\"ok\">body</span></p></div><p><span class=\"ok\">tail<br /></span></p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�91�</span></p>",
        ),
        (
            "refcorr366-dx05",
            "[[span class=\"ok\"]]\n[[=]]\nbody\n[[/=]]\ntail\n[[/span]]\n\n[reader@example.org [[$align$]]]",
            "<p><span class=\"ok\"><br /></span></p><div style=\"text-align: center;\"><span class=\"ok\"><br />\n<br /></span><p><span class=\"ok\">body</span></p></div><span class=\"ok\"><br />\ntail<br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�61�</span></p>",
        ),
        (
            "refcorr366-dx06",
            "[[span class=\"ok\"]]\n[[=]]\nbody\n[[/=]]\n[[=]]\nbody\n[[/=]]\n[[/span]]\n\n[reader@example.org [[$align$]]]",
            "<p><span class=\"ok\"><br /></span></p><div style=\"text-align: center;\"><span class=\"ok\"><br />\n<br /></span><p><span class=\"ok\">body</span></p></div><span class=\"ok\"><br /></span><div style=\"text-align: center;\"><span class=\"ok\"><br />\n<br /></span><p><span class=\"ok\">body</span></p></div><span class=\"ok\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�22�</span></p>",
        ),
        (
            "refcorr366-dx07",
            "[[span class=\"ok\"]]\n[[=]]\nbody\n[[/=]]\n\n[[=]]\nbody\n[[/=]]\n[[/span]]\n\n[reader@example.org [[$align$]]]",
            "<p><span class=\"ok\"><br /></span></p><div style=\"text-align: center;\"><span class=\"ok\"><br />\n<br /></span><p><span class=\"ok\">body</span></p></div><div style=\"text-align: center;\"><span class=\"ok\"><br />\n<br /></span><p><span class=\"ok\">body</span></p></div><span class=\"ok\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�32�</span></p>",
        ),
        (
            "refcorr366-dx08",
            "[[span class=\"ok\"]]\n[[=]]\nbody\n[[/=]]\n[[>]]\nright\n[[/>]]\n[[/span]]\n\n[reader@example.org [[$align$]]]",
            "<p><span class=\"ok\"><br /></span></p><div style=\"text-align: center;\"><span class=\"ok\"><br />\n<br /></span><p><span class=\"ok\">body</span></p></div><span class=\"ok\"><br /></span><div style=\"text-align: right;\"><span class=\"ok\"><br />\n<br /></span><p><span class=\"ok\">right</span></p></div><span class=\"ok\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�22�</span></p>",
        ),
        (
            "refcorr366-dx09",
            "[[size 110%]]\n[[=]]\nbody\n[[/=]]\n[[/size]]\n\n[reader@example.org [[$align$]]]",
            "<p><span style=\"font-size:110%;\"><br /></span></p><div style=\"text-align: center;\"><span style=\"font-size:110%;\"><br />\n<br /></span><p><span style=\"font-size:110%;\">body</span></p></div><span style=\"font-size:110%;\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�51�</span></p>",
        ),
        (
            "refcorr366-dx10",
            "[[size 110%]]\nA\n\n[[=]]\nbody\n[[/=]]\n[[/size]]\n\n[reader@example.org [[$align$]]]",
            "<p><span style=\"font-size:110%;\"><br />\nA</span></p><div style=\"text-align: center;\"><span style=\"font-size:110%;\"><br />\n<br /></span><p><span style=\"font-size:110%;\">body</span></p></div><span style=\"font-size:110%;\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�71�</span></p>",
        ),
        (
            "refcorr366-dx11",
            "[[size 110%]]\n[[=]]\nbody\n[[/=]]\n\ntail\n[[/size]]\n\n[reader@example.org [[$align$]]]",
            "<p><span style=\"font-size:110%;\"><br /></span></p><div style=\"text-align: center;\"><span style=\"font-size:110%;\"><br />\n<br /></span><p><span style=\"font-size:110%;\">body</span></p></div><p><span style=\"font-size:110%;\">tail<br /></span></p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�71�</span></p>",
        ),
        (
            "refcorr366-dx12",
            "[[size 110%]]\nA\n\n[[=]]\nbody\n[[/=]]\n\ntail\n[[/size]]\n\n[reader@example.org [[$align$]]]",
            "<p><span style=\"font-size:110%;\"><br />\nA</span></p><div style=\"text-align: center;\"><span style=\"font-size:110%;\"><br />\n<br /></span><p><span style=\"font-size:110%;\">body</span></p></div><p><span style=\"font-size:110%;\">tail<br /></span></p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�91�</span></p>",
        ),
        (
            "refcorr366-dx13",
            "[[size 110%]]\n[[=]]\nbody\n[[/=]]\ntail\n[[/size]]\n\n[reader@example.org [[$align$]]]",
            "<p><span style=\"font-size:110%;\"><br /></span></p><div style=\"text-align: center;\"><span style=\"font-size:110%;\"><br />\n<br /></span><p><span style=\"font-size:110%;\">body</span></p></div><span style=\"font-size:110%;\"><br />\ntail<br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�61�</span></p>",
        ),
        (
            "refcorr366-dx14",
            "[[size 110%]]\n[[=]]\nbody\n[[/=]]\n[[=]]\nbody\n[[/=]]\n[[/size]]\n\n[reader@example.org [[$align$]]]",
            "<p><span style=\"font-size:110%;\"><br /></span></p><div style=\"text-align: center;\"><span style=\"font-size:110%;\"><br />\n<br /></span><p><span style=\"font-size:110%;\">body</span></p></div><span style=\"font-size:110%;\"><br /></span><div style=\"text-align: center;\"><span style=\"font-size:110%;\"><br />\n<br /></span><p><span style=\"font-size:110%;\">body</span></p></div><span style=\"font-size:110%;\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�22�</span></p>",
        ),
        (
            "refcorr366-dx16",
            "[[size 110%]]\n[[=]]\nbody\n[[/=]]\n[[>]]\nright\n[[/>]]\n[[/size]]\n\n[reader@example.org [[$align$]]]",
            "<p><span style=\"font-size:110%;\"><br /></span></p><div style=\"text-align: center;\"><span style=\"font-size:110%;\"><br />\n<br /></span><p><span style=\"font-size:110%;\">body</span></p></div><span style=\"font-size:110%;\"><br /></span><div style=\"text-align: right;\"><span style=\"font-size:110%;\"><br />\n<br /></span><p><span style=\"font-size:110%;\">right</span></p></div><span style=\"font-size:110%;\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�22�</span></p>",
        ),
        (
            "refcorr366-dx17",
            "[[a href=\"#x\"]]\n[[=]]\nbody\n[[/=]]\n[[/a]]\n\n[reader@example.org [[$align$]]]",
            "<p><a href=\"#x\"><br /></a></p><div style=\"text-align: center;\"><p>body</p></div><br />\n\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�51�</span></p>",
        ),
        (
            "refcorr366-dx21",
            "[[a href=\"#x\"]]\n[[=]]\nbody\n[[/=]]\ntail\n[[/a]]\n\n[reader@example.org [[$align$]]]",
            "<p><a href=\"#x\"><br /></a></p><div style=\"text-align: center;\"><p>body</p></div><br />\ntail<br />\n\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�61�</span></p>",
        ),
        (
            "refcorr366-dx22",
            "[[a href=\"#x\"]]\n[[=]]\nbody\n[[/=]]\n[[=]]\nbody\n[[/=]]\n[[/a]]\n\n[reader@example.org [[$align$]]]",
            "<p><a href=\"#x\"><br /></a></p><div style=\"text-align: center;\"><p>body</p></div><br />\n<div style=\"text-align: center;\"><p>body</p></div><br />\n\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�22�</span></p>",
        ),
        (
            "refcorr366-dx23",
            "[[a href=\"#x\"]]\n[[=]]\nbody\n[[/=]]\n\n[[=]]\nbody\n[[/=]]\n[[/a]]\n\n[reader@example.org [[$align$]]]",
            "<p><a href=\"#x\"><br /></a></p><div style=\"text-align: center;\"><p>body</p></div><div style=\"text-align: center;\"><p>body</p></div><br />\n\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�32�</span></p>",
        ),
        (
            "refcorr366-dx24",
            "[[a href=\"#x\"]]\n[[=]]\nbody\n[[/=]]\n[[>]]\nright\n[[/>]]\n[[/a]]\n\n[reader@example.org [[$align$]]]",
            "<p><a href=\"#x\"><br /></a></p><div style=\"text-align: center;\"><p>body</p></div><br />\n<div style=\"text-align: right;\"><p>right</p></div><br />\n\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�22�</span></p>",
        ),
        (
            "refcorr366-dx25",
            "[[=]]\nbody\n[[/=]]\ntail\n\n[reader@example.org [[$align$]]]",
            "<div style=\"text-align: center;\"><p>body</p></div><br />\ntail\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�21�</span></p>",
        ),
        (
            "refcorr366-dx34",
            "[[=]]\nbody\n[[/=]]\n[[ul]][[li]]one[[/li]][[/ul]]\n\n[reader@example.org [[$align$]]]",
            "<div style=\"text-align: center;\"><p>body</p></div><br />\n<ul>\n<li>one</li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#�51�</span>",
        ),
        (
            "refcorr366-dy01",
            "[[>]]\nRight\n[[/>]]\n[[size 110%]]Start\n[[=]]\nCenter\n[[/=]]\nEnd[[/size]]\n\n[reader@example.org [[$alin$]]]",
            "<div style=\"text-align: right;\"><p>Right</p></div><br />\n<span style=\"font-size:110%;\">Start<br /></span><div style=\"text-align: center;\"><span style=\"font-size:110%;\"><br />\n<br /></span><p><span style=\"font-size:110%;\">Center</span></p></div><span style=\"font-size:110%;\"><br />\nEnd</span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�22�</span></p>",
        ),
        (
            "refcorr366-dy02",
            "[[size 1.5em]]\n[[<]]\n[[=]]\nInner center\n[[/=]]\nAfter center\n[[/<]]\n[[/size]]\n\n[reader@example.org [[$alin$]]]",
            "<p><span style=\"font-size:1.5em;\"><br /></span></p><div style=\"text-align: left;\"><span style=\"font-size:1.5em;\"><br />\n<br /></span><div style=\"text-align: center;\"><span style=\"font-size:1.5em;\"><br />\n<br /></span><p><span style=\"font-size:1.5em;\">Inner center</span></p></div><span style=\"font-size:1.5em;\"><br />\nAfter center<br />\n<br /></span></div><span style=\"font-size:1.5em;\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�22�</span></p>",
        ),
        (
            "refcorr366-dy03",
            "[[span]]\n[[=]]\n[[=]]\nInner center\n[[/=]]\nAfter inner center\n[[/=]]\n[[/span]]\n\n[reader@example.org [[$alin$]]]",
            "<p><span><br /></span></p><div style=\"text-align: center;\"><span><br />\n<br /></span><div style=\"text-align: center;\"><span><br />\n<br /></span><p><span>Inner center</span></p></div><span><br />\nAfter inner center<br />\n<br /></span></div><span><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�22�</span></p>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}
