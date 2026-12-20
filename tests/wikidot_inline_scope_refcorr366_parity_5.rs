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
fn wikidot_refcorr366_inline_scope_parity_part5() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "refcorr366-ea12",
            "[[size 105%]]\n[[collapsible show=\"Open\" hide=\"Close\" hideLocation=\"both\"]]\n* alpha\n[[/collapsible]]\n[[/size]]\n\n[reader@example.org [[$ac$]]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Open</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></span></div><div class=\"collapsible-block-content\"><ul>\n<li><span style=\"font-size:105%;\">alpha</span></li>\n</ul></div><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></span></div></div></div><span style=\"font-size:105%;\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�41�</span></p>",
        ),
        (
            "refcorr366-ea15",
            "[[size 105%]][[collapsible show=\"Open\" hide=\"Close\" hideLocation=\"both\"]]\nprefix[[/size]]\nbody\n[[/collapsible]]\n\n[reader@example.org [[$ac$]]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Open</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></span></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:105%;\">prefix</span><br />\nbody</p></div><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></div></div></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�01�</span></p>",
        ),
        (
            "refcorr366-ea16",
            "[[size 105%]]\n[[collapsible show=\"Open\" hide=\"Close\" hideLocation=\"both\"]]\nprefix[[/size]]\nbody\n[[/collapsible]]\n\n[reader@example.org [[$ac$]]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Open</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></span></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:105%;\">prefix</span><br />\nbody</p></div><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></div></div></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�21�</span></p>",
        ),
        (
            "refcorr366-ea18",
            "[[size 105%]]\n[[collapsible show=\"Open\" hide=\"Close\" hideLocation=\"both\"]]\n[[size 80%]]word[[/size]]\n[[/collapsible]]\ntail\n[[/size]]\n\n[reader@example.org [[$ac$]]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Open</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></span></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:105%;\"><span style=\"font-size:80%;\">word</span></span></p></div><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></div></div></div><br />\ntail<br />\n\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�51�</span></p>",
        ),
        (
            "refcorr366-ea20",
            "[[size 105%]]\n[[size 105%]]\n[[collapsible show=\"Open\" hide=\"Close\" hideLocation=\"both\"]]\nbold **text**\n[[/collapsible]]\n[[/size]]\n[[/size]]\n\n[reader@example.org [[$ac$]]]",
            "<p><span style=\"font-size:105%;\"><br /></span></p><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Open</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></span></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:105%;\">bold <strong>text</strong></span></p></div><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></span></div></div></div><span style=\"font-size:105%;\"><br /></span><br />\n\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�61�</span></p>",
        ),
        (
            "refcorr366-ec13",
            "[[=]]\nX\n[[/=]]\n[[size 90%]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/size]]\n\n[reader@example.org [[$asm$]]]",
            "<div style=\"text-align: center;\"><p>X</p></div><br />\n<span style=\"font-size:90%;\"><br />\n<br /></span><div class=\"bibitems\"><div class=\"title\"><span style=\"font-size:90%;\">Bibliography</span></div><div class=\"bibitem\" id=\"bibitem-1\"><span style=\"font-size:90%;\">1. Ref</span></div></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�02�</span></p>",
        ),
        (
            "refcorr366-dq01",
            "[[=]]\ninside\n[[/=]]\n\n[reader@example.org [[$dc$]]]",
            "<div style=\"text-align: center;\"><p>inside</p></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�11�</span></p>",
        ),
        (
            "refcorr366-dq02",
            "[[==]]\ninside\n[[/==]]\n\n[reader@example.org [[$dc$]]]",
            "<div style=\"text-align: justify;\"><p>inside</p></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�11�</span></p>",
        ),
        (
            "refcorr366-dq03",
            "[[>]]\ninside\n[[/>]]\n\n[reader@example.org [[$dc$]]]",
            "<div style=\"text-align: right;\"><p>inside</p></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�11�</span></p>",
        ),
        (
            "refcorr366-dq04",
            "[[<]]\ninside\n[[/<]]\n\n[reader@example.org [[$dc$]]]",
            "<div style=\"text-align: left;\"><p>inside</p></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�11�</span></p>",
        ),
        (
            "refcorr366-dx27",
            "[[=]]\nbody\n[[/=]]\n[[div]]\nnext\n[[/div]]\n\n[reader@example.org [[$align$]]]",
            "<div style=\"text-align: center;\"><p>body</p></div><div><p>next</p></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�51�</span></p>",
        ),
        (
            "refcorr366-dx28",
            "[[=]]\nbody\n[[/=]]\n> q\n\n[reader@example.org [[$align$]]]",
            "<div style=\"text-align: center;\"><p>body</p></div><blockquote><p>q</p></blockquote><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�51�</span></p>",
        ),
        (
            "refcorr366-dx29",
            "[[=]]\nbody\n[[/=]]\n* x\n\n[reader@example.org [[$align$]]]",
            "<div style=\"text-align: center;\"><p>body</p></div><ul>\n<li>x</li>\n</ul><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�51�</span></p>",
        ),
        (
            "refcorr366-dx30",
            "[[=]]\nbody\n[[/=]]\n----\n\n[reader@example.org [[$align$]]]",
            "<div style=\"text-align: center;\"><p>body</p></div><hr><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�21�</span></p>",
        ),
        (
            "refcorr366-dx31",
            "[[=]]\nbody\n[[/=]]\n[[note]]\nend\n[[/note]]\n\n[reader@example.org [[$align$]]]",
            "<div style=\"text-align: center;\"><p>body</p></div><div class=\"wiki-note\"><p>end</p></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�51�</span></p>",
        ),
        (
            "refcorr366-ea19",
            "[[size 105%]]\n[[size 105%]][[collapsible show=\"Open\" hide=\"Close\" hideLocation=\"both\"]]\nbold **text**\n[[/collapsible]][[/size]]\n[[/size]]\n\n[reader@example.org [[$ac$]]]",
            "<span style=\"font-size:105%;\"><br /></span><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Open</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></span></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:105%;\">bold <strong>text</strong></span></p></div><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></span></div></div></div><br />\n\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�31�</span></p>",
        ),
        (
            "refcorr366-eb08",
            "[[div]]\n[[span]]x[[/span]]\n[[/div]]\n\n[[=]]\nA\n[[/=]]\n\n[[=]]\n> B\n[[/=]]\n\n[reader@example.org [[$bl$]]]",
            "<div><p><span>x</span></p></div><div style=\"text-align: center;\"><p>A</p></div><div style=\"text-align: center;\"><blockquote><p>B</p></blockquote></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�72�</span></p>",
        ),
        (
            "refcorr366-eb20",
            "[[div]]\n[[=]]\n[[span]]A\n[[/=]]\n[[/div]]\n[[=]]\n> B\n[[/=]]\n[[/span]]\n\n[reader@example.org [[$bl$]]]",
            "<div><div style=\"text-align: center;\"><p><span>A</span></p></div></div><span><br /></span><div style=\"text-align: center;\"><blockquote><p><span>B</span></p></blockquote></div><span><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�52�</span></p>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}
