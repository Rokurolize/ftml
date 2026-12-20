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
fn wikidot_refcorr366_inline_scope_parity_part3() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "refcorr366-dz08",
            "[[=]]\n[[/=]]\n\n[[size 120%]]\n[[collapsible show=\"S\" hide=\"H\"]]\nin col\n[[/collapsible]]\n[[/size]]\n\n[reader@example.org [[$als$]]]",
            "<div style=\"text-align: center;\"></div><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">S</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></span></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:120%;\">in col</span></p></div></div></div><span style=\"font-size:120%;\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�81�</span></p>",
        ),
        (
            "refcorr366-dz10",
            "[[>]]\nX\n[[/>]]\n@@@@\n@@@@\n@@@@\n\n[reader@example.org [[$als$]]]",
            "<div style=\"text-align: right;\"><p>X</p></div><br />\n<br />\n<br />\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�71�</span></p>",
        ),
        (
            "refcorr366-dz11",
            "[[>]]\nX\n[[/>]]\n@@@@\n@@@@\n@@@@\n\n**A**\n\n[reader@example.org [[$als$]]]",
            "<div style=\"text-align: right;\"><p>X</p></div><br />\n<br />\n<br />\n<p><strong>A</strong></p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�91�</span></p>",
        ),
        (
            "refcorr366-dz16",
            "[[>]]\n[[module Unknown]]\n[[/>]]\n@@@@\n@@@@\n@@@@\n\n[reader@example.org [[$als$]]]",
            "<div style=\"text-align: right;\"><div class=\"error-block\">[[module <em>Unknown</em>]] No such module, please <a href=\"https://www.wikidot.com/doc:modules\" target=\"_blank\">check available modules</a> and fix this page.</div></div><br />\n<br />\n<br />\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�71�</span></p>",
        ),
        (
            "refcorr366-dz17",
            "[[>]]\n[[module Unknown]]\n[[/>]]\n@@@@\n@@@@\n@@@@\n\n**A**\n\n[reader@example.org [[$als$]]]",
            "<div style=\"text-align: right;\"><div class=\"error-block\">[[module <em>Unknown</em>]] No such module, please <a href=\"https://www.wikidot.com/doc:modules\" target=\"_blank\">check available modules</a> and fix this page.</div></div><br />\n<br />\n<br />\n<p><strong>A</strong></p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�91�</span></p>",
        ),
        (
            "refcorr366-ea01",
            "[[size 105%]][[collapsible show=\"Open\" hide=\"Close\" hideLocation=\"both\"]]\nbody\n[[/collapsible]][[/size]]\n\n[reader@example.org [[$ac$]]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Open</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></span></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:105%;\">body</span></p></div><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></span></div></div></div>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�9�</span></p>",
        ),
        (
            "refcorr366-ea02",
            "[[size 105%]]\n[[collapsible show=\"Open\" hide=\"Close\" hideLocation=\"both\"]]\nbody\n[[/collapsible]]\n[[/size]]\n\n[reader@example.org [[$ac$]]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Open</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></span></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:105%;\">body</span></p></div><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></span></div></div></div><span style=\"font-size:105%;\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�21�</span></p>",
        ),
        (
            "refcorr366-ea21",
            "[[size 105%]]\n[[collapsible show=\"Open\" hide=\"Close\" hideLocation=\"both\"]]\nbody\n[[/collapsible]] post\n[[/size]]\n\n[reader@example.org [[$ac$]]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Open</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></span></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:105%;\">body</span></p></div><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></span></div></div></div><span style=\"font-size:105%;\">post<br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�21�</span></p>",
        ),
        (
            "refcorr366-ea22",
            "[[size 105%]]\n[[collapsible show=\"Open\" hide=\"Close\" hideLocation=\"both\"]]\nbody\n[[/collapsible]]\npost\n[[/size]]\n\n[reader@example.org [[$ac$]]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Open</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></span></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:105%;\">body</span></p></div><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></span></div></div></div><span style=\"font-size:105%;\"><br />\npost<br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�31�</span></p>",
        ),
        (
            "refcorr366-ea23",
            "[[size 105%]]\n[[collapsible show=\"Open\" hide=\"Close\" hideLocation=\"both\"]]\nbody\n[[/collapsible]]\n\npost\n[[/size]]\n\n[reader@example.org [[$ac$]]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Open</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></span></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:105%;\">body</span></p></div><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></span></div></div></div><p><span style=\"font-size:105%;\">post<br /></span></p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�41�</span></p>",
        ),
        (
            "refcorr366-ea24",
            "[[=]]\naa\n[[/=]]\n@@@@\n@@@@\n\n[reader@example.org [[$ac$]]]",
            "<div style=\"text-align: center;\"><p>aa</p></div><br />\n<br />\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�51�</span></p>",
        ),
        (
            "refcorr366-ea27",
            "[[==]]\n> B\n[[/==]]\n@@@@\n@@@@\n\n[reader@example.org [[$ac$]]]",
            "<div style=\"text-align: justify;\"><blockquote><p>B</p></blockquote></div><br />\n<br />\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�71�</span></p>",
        ),
        (
            "refcorr366-eb06",
            "[[=]]\n[[size 85%]]\nlead\n[[/=]]\n* item\n[[=]]\nmid\n[[/=]]\n[[/size]]\n[[/=]]\n\n[reader@example.org [[$bl$]]]",
            "<div style=\"text-align: center;\"><p><span style=\"font-size:85%;\"><br />\nlead</span></p></div><ul>\n<li><span style=\"font-size:85%;\">item</span></li>\n</ul><div style=\"text-align: center;\"><span style=\"font-size:85%;\"><br />\n<br /></span><p><span style=\"font-size:85%;\">mid</span></p></div><span style=\"font-size:85%;\"><br /></span><br />\n[[/=]]\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�82�</span></p>",
        ),
        (
            "refcorr366-eb07",
            "[[>]]\npub\n[[/>]]\n[[size 150%]]before\n[[=]]\nfirst\n[[/=]]\n* item\n[[=]]\nsecond\n[[/=]]\n[[/size]]\nafter\n\n[reader@example.org [[$bl$]]]",
            "<div style=\"text-align: right;\"><p>pub</p></div><br />\n<span style=\"font-size:150%;\">before<br /></span><div style=\"text-align: center;\"><span style=\"font-size:150%;\"><br />\n<br /></span><p><span style=\"font-size:150%;\">first</span></p></div><ul>\n<li><span style=\"font-size:150%;\">item</span></li>\n</ul><div style=\"text-align: center;\"><span style=\"font-size:150%;\"><br />\n<br /></span><p><span style=\"font-size:150%;\">second</span></p></div><span style=\"font-size:150%;\"><br /></span><br />\nafter\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�53�</span></p>",
        ),
        (
            "refcorr366-eb14",
            "[[div]]\n[[span]]x\n[[/div]]\n\n[[>]]\nA\n[[/>]]\n\n[[>]]\n> B\n[[/>]]\n\n[[/span]]\n\n[reader@example.org [[$bl$]]]",
            "<div><p><span>x</span></p></div><div style=\"text-align: right;\"><span><br />\n<br /></span><p><span>A</span></p></div><div style=\"text-align: right;\"><span><br />\n<br /></span><blockquote><p><span>B</span></p></blockquote></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�92�</span></p>",
        ),
        (
            "refcorr366-eb15",
            "[[collapsible show=\"s\" hide=\"h\"]]\n[[size 120%]]x\n[[/collapsible]]\n\n[[>]]\nA\n[[/>]]\n\n[[>]]\n> B\n[[/>]]\n\n[[/size]]\n\n[reader@example.org [[$bl$]]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">s</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">h</a></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:120%;\">x</span></p></div></div></div><div style=\"text-align: right;\"><span style=\"font-size:120%;\"><br />\n<br /></span><p><span style=\"font-size:120%;\">A</span></p></div><div style=\"text-align: right;\"><span style=\"font-size:120%;\"><br />\n<br /></span><blockquote><p><span style=\"font-size:120%;\">B</span></p></blockquote></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�92�</span></p>",
        ),
        (
            "refcorr366-eb16",
            "[[div]]\n[[>]]\n[[span]]A\n[[/>]]\n[[/div]]\n\n[[>]]\n> B\n[[/>]]\n\n[[/span]]\n\n[reader@example.org [[$bl$]]]",
            "<div><div style=\"text-align: right;\"><p><span>A</span></p></div></div><div style=\"text-align: right;\"><span><br />\n<br /></span><blockquote><p><span>B</span></p></blockquote></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�72�</span></p>",
        ),
        (
            "refcorr366-ec01",
            "[[span]]\n[[=]]\n[[>]]\nA\n[[/=]]\nB\n[[/>]]\n[[/span]]\n\n[reader@example.org [[$asm$]]]",
            "<p><span><br /></span></p><div style=\"text-align: center;\"><span><br />\n<br /></span><div style=\"text-align: right;\"><span><br />\n<br /></span><p><span>A</span></p></div><span><br />\nB<br />\n<br /></span></div><span><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�22�</span></p>",
        ),
        (
            "refcorr366-ec02",
            "[[size 120%]]\n[[=]]\n[[>]]\nA\n[[/=]]\nB\n[[/>]]\n[[/size]]\n\n[reader@example.org [[$asm$]]]",
            "<p><span style=\"font-size:120%;\"><br /></span></p><div style=\"text-align: center;\"><span style=\"font-size:120%;\"><br />\n<br /></span><div style=\"text-align: right;\"><span style=\"font-size:120%;\"><br />\n<br /></span><p><span style=\"font-size:120%;\">A</span></p></div><span style=\"font-size:120%;\"><br />\nB<br />\n<br /></span></div><span style=\"font-size:120%;\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�22�</span></p>",
        ),
        (
            "refcorr366-ec03",
            "[[span]]\n[[<]]\n[[==]]\nA\n[[/<]]\nB\n[[/==]]\n[[/span]]\n\n[reader@example.org [[$asm$]]]",
            "<p><span><br /></span></p><div style=\"text-align: left;\"><span><br />\n<br /></span><div style=\"text-align: justify;\"><span><br />\n<br /></span><p><span>A</span></p></div><span><br />\nB<br />\n<br /></span></div><span><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�22�</span></p>",
        ),
        (
            "refcorr366-ec04",
            "[[span]]\n[[# n10a]]\n[[=]]\n**cross\n[[# n10b]]\n[[>]]\ninner** //overlap\n[[/=]]\nmid//\n[[/>]]\n[[/span]]\n\n[reader@example.org [[$asm$]]]",
            "<p><span><br />\n<a name=\"n10a\"></a><br /></span></p><div style=\"text-align: center;\"><span><br />\n<br /></span><p><span>**cross<br />\n<a name=\"n10b\"></a><br /></span></p><div style=\"text-align: right;\"><span><br />\n<br /></span><p><span>inner** //overlap</span></p></div><span><br />\nmid//<br />\n<br /></span></div><span><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�52�</span></p>",
        ),
        (
            "refcorr366-ec05",
            "[[=]]\n[[>]]\nA\n[[/=]]\nB\n[[/>]]\n\n[reader@example.org [[$asm$]]]",
            "<div style=\"text-align: center;\"><div style=\"text-align: right;\"><p>A</p></div><br />\nB</div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�81�</span></p>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}
