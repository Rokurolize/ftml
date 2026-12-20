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
fn wikidot_refcorr366_inline_scope_parity_part4() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "refcorr366-ec06",
            "[[span]]\n[[=]]\nX[[footnote]]f1[[/footnote]]\n[[/=]]\n[[/span]]\n[[span_]]\n[[footnoteblock]]\n[[/span]]\n\n[reader@example.org [[$asm$]]]",
            "<p><span><br /></span></p><div style=\"text-align: center;\"><span><br />\n<br /></span><p><span>X<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></span></p></div><span><br /></span><br />\n<div class=\"footnotes-footer\"><div class=\"title\"><span>Footnotes</span></div><div class=\"footnote-footer\" id=\"footnote-1\"><span><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. f1</span></div></div><span class=\"wiki-email\">gro.elpmaxe|redaer#�91�</span>",
        ),
        (
            "refcorr366-ec07",
            "[[span]]\n[[=]]\nX[[footnote]]f1[[/footnote]]\n[[/=]]\n[[/span]]\n[[span]]\n[[footnoteblock]]\n[[/span]]\n\n[reader@example.org [[$asm$]]]",
            "<p><span><br /></span></p><div style=\"text-align: center;\"><span><br />\n<br /></span><p><span>X<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></span></p></div><span><br /></span><br />\n<span><br />\n<br /></span><div class=\"footnotes-footer\"><div class=\"title\"><span>Footnotes</span></div><div class=\"footnote-footer\" id=\"footnote-1\"><span><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. f1</span></div></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�52�</span></p>",
        ),
        (
            "refcorr366-ec08",
            "[[size 120%]]\n[[=]]\nX[[footnote]]f1[[/footnote]]\n[[/=]]\n[[/size]]\n[[span_]]\n[[footnoteblock]]\n[[/span]]\n\n[reader@example.org [[$asm$]]]",
            "<p><span style=\"font-size:120%;\"><br /></span></p><div style=\"text-align: center;\"><span style=\"font-size:120%;\"><br />\n<br /></span><p><span style=\"font-size:120%;\">X<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></span></p></div><span style=\"font-size:120%;\"><br /></span><div class=\"footnotes-footer\"><div class=\"title\"><span>Footnotes</span></div><div class=\"footnote-footer\" id=\"footnote-1\"><span><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. f1</span></div></div><span class=\"wiki-email\">gro.elpmaxe|redaer#�91�</span>",
        ),
        (
            "refcorr366-ec09",
            "[[span class=\"x\" style=\"color:red\"]]\n[[=]]\n**[[footnote]]fn21a[[/footnote]]** //[[footnote]]fn21b[[/footnote]]// __[[footnote]]fn21c[[/footnote]]__\n[[/=]]\n[[/span]]\n[[span_ class=\"y\"]]\n[[footnoteblock]]\n[[/span]]\n\n[reader@example.org [[$asm$]]]",
            "<p><span class=\"x\" style=\"color:red\"><br /></span></p><div style=\"text-align: center;\"><span class=\"x\" style=\"color:red\"><br />\n<br /></span><p><span class=\"x\" style=\"color:red\"><strong><sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></strong> <em><sup class=\"footnoteref\"><a id=\"footnoteref-2\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-2')\">2</a></sup></em> <span style=\"text-decoration: underline;\"><sup class=\"footnoteref\"><a id=\"footnoteref-3\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-3')\">3</a></sup></span></span></p></div><br />\n<br />\n<div class=\"footnotes-footer\"><div class=\"title\"><span class=\"y\">Footnotes</span></div><div class=\"footnote-footer\" id=\"footnote-1\"><span class=\"y\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. fn21a</span></div><div class=\"footnote-footer\" id=\"footnote-2\"><span class=\"y\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-2')\">2</a>. fn21b</span></div><div class=\"footnote-footer\" id=\"footnote-3\"><span class=\"y\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-3')\">3</a>. fn21c</span></div></div><span class=\"wiki-email\">gro.elpmaxe|redaer#�52�</span>",
        ),
        (
            "refcorr366-ec10",
            "[[span]]\n[[=]]\nX\n[[/=]]\n[[/span]]\n[[size 90%]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/size]]\n\n[reader@example.org [[$asm$]]]",
            "<p><span><br /></span></p><div style=\"text-align: center;\"><span><br />\n<br /></span><p><span>X</span></p></div><span><br /></span><br />\n<span style=\"font-size:90%;\"><br />\n<br /></span><div class=\"bibitems\"><div class=\"title\"><span style=\"font-size:90%;\">Bibliography</span></div><div class=\"bibitem\" id=\"bibitem-1\"><span style=\"font-size:90%;\">1. Ref</span></div></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�42�</span></p>",
        ),
        (
            "refcorr366-ec11",
            "[[span]]\n[[=]]\nX\n[[/=]]\n[[/span]]\n[[span]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/span]]\n\n[reader@example.org [[$asm$]]]",
            "<p><span><br /></span></p><div style=\"text-align: center;\"><span><br />\n<br /></span><p><span>X</span></p></div><span><br /></span><br />\n<span><br />\n<br /></span><div class=\"bibitems\"><div class=\"title\"><span>Bibliography</span></div><div class=\"bibitem\" id=\"bibitem-1\"><span>1. Ref</span></div></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�42�</span></p>",
        ),
        (
            "refcorr366-ec12",
            "[[span]]\n[[=]]\nX\n[[/=]]\n[[/span]]\n[[span_]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/span]]\n\n[reader@example.org [[$asm$]]]",
            "<p><span><br /></span></p><div style=\"text-align: center;\"><span><br />\n<br /></span><p><span>X</span></p></div><span><br /></span><br />\n<div class=\"bibitems\"><div class=\"title\"><span>Bibliography</span></div><div class=\"bibitem\" id=\"bibitem-1\"><span>1. Ref</span></div></div><span class=\"wiki-email\">gro.elpmaxe|redaer#�81�</span>",
        ),
        (
            "refcorr366-dq05",
            "before\n[[=]]\ninside\n[[/=]]\n\n[reader@example.org [[$dc$]]]",
            "<p>before<br /></p><div style=\"text-align: center;\"><p>inside</p></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�21�</span></p>",
        ),
        (
            "refcorr366-dq06",
            "before\n\n[[=]]\ninside\n[[/=]]\n\n[reader@example.org [[$dc$]]]",
            "<p>before</p><div style=\"text-align: center;\"><p>inside</p></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�31�</span></p>",
        ),
        (
            "refcorr366-dq08",
            "[[=]]\ninside\n[[/=]]\n\nafter\n\n[reader@example.org [[$dc$]]]",
            "<div style=\"text-align: center;\"><p>inside</p></div><p>after</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�31�</span></p>",
        ),
        (
            "refcorr366-dq10",
            "before\n\n[[=]]\ninside\n[[/=]]\n\nafter\n\n[reader@example.org [[$dc$]]]",
            "<p>before</p><div style=\"text-align: center;\"><p>inside</p></div><p>after</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�51�</span></p>",
        ),
        (
            "refcorr366-dq11",
            "[[div]]\n[[=]]\ninside\n[[/=]]\n[[/div]]\n\n[reader@example.org [[$dc$]]]",
            "<div><div style=\"text-align: center;\"><p>inside</p></div></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�31�</span></p>",
        ),
        (
            "refcorr366-dq13",
            "[[note]]\n[[=]]\ninside\n[[/=]]\n[[/note]]\n\n[reader@example.org [[$dc$]]]",
            "<div class=\"wiki-note\"><div style=\"text-align: center;\"><p>inside</p></div></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�31�</span></p>",
        ),
        (
            "refcorr366-dx15",
            "[[size 110%]]\n[[=]]\nbody\n[[/=]]\n\n[[=]]\nbody\n[[/=]]\n[[/size]]\n\n[reader@example.org [[$align$]]]",
            "<p><span style=\"font-size:110%;\"><br /></span></p><div style=\"text-align: center;\"><span style=\"font-size:110%;\"><br />\n<br /></span><p><span style=\"font-size:110%;\">body</span></p></div><div style=\"text-align: center;\"><span style=\"font-size:110%;\"><br />\n<br /></span><p><span style=\"font-size:110%;\">body</span></p></div><span style=\"font-size:110%;\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�32�</span></p>",
        ),
        (
            "refcorr366-dx19",
            "[[a href=\"#x\"]]\n[[=]]\nbody\n[[/=]]\n\ntail\n[[/a]]\n\n[reader@example.org [[$align$]]]",
            "<p><a href=\"#x\"><br /></a></p><div style=\"text-align: center;\"><p>body</p></div><p>tail<br /></p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�71�</span></p>",
        ),
        (
            "refcorr366-dx32",
            "[[=]]\nbody\n[[/=]]\n: a : b\n\n[reader@example.org [[$align$]]]",
            "<div style=\"text-align: center;\"><p>body</p></div><br />\n<dl>\n<dt>a</dt>\n<dd>b</dd>\n</dl>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�61�</span></p>",
        ),
        (
            "refcorr366-dx33",
            "[[=]]\nbody\n[[/=]]\n|| c ||\n\n[reader@example.org [[$align$]]]",
            "<div style=\"text-align: center;\"><p>body</p></div><br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>c</td>\n</tr>\n</table><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�81�</span></p>",
        ),
        (
            "refcorr366-dy04",
            "[[=]]\nX\n[[/=]]\n[[size 90%]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/size]]\n\n[reader@example.org [[$alin$]]]",
            "<div style=\"text-align: center;\"><p>X</p></div><br />\n<span style=\"font-size:90%;\"><br />\n<br /></span><div class=\"bibitems\"><div class=\"title\"><span style=\"font-size:90%;\">Bibliography</span></div><div class=\"bibitem\" id=\"bibitem-1\"><span style=\"font-size:90%;\">1. Ref</span></div></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�02�</span></p>",
        ),
        (
            "refcorr366-dy12",
            "[[==]]\n[[/==]]\n[[size 120%]]\n[[div]]\nin div\n[[/div]]\n[[/size]]\n\n[reader@example.org [[$alin$]]]",
            "<div style=\"text-align: justify;\"></div><br />\n<span style=\"font-size:120%;\"><br />\n<br /></span><div><p><span style=\"font-size:120%;\">in div</span></p></div><span style=\"font-size:120%;\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�71�</span></p>",
        ),
        (
            "refcorr366-dy30",
            "[[=]]\n[[div]]\ntext\n[[/div]]\n[[/=]]\n\n[reader@example.org [[$alin$]]]",
            "<div style=\"text-align: center;\"><div><p>text</p></div></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�31�</span></p>",
        ),
        (
            "refcorr366-dz09",
            "[[>]]\nX\n[[/>]]\n\n[reader@example.org [[$als$]]]",
            "<div style=\"text-align: right;\"><p>X</p></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�11�</span></p>",
        ),
        (
            "refcorr366-dz15",
            "[[>]]\n[[module Unknown]]\n[[/>]]\n\n[reader@example.org [[$als$]]]",
            "<div style=\"text-align: right;\"><div class=\"error-block\">[[module <em>Unknown</em>]] No such module, please <a href=\"https://www.wikidot.com/doc:modules\" target=\"_blank\">check available modules</a> and fix this page.</div></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�01�</span></p>",
        ),
        (
            "refcorr366-dz18",
            "[[>]]\n@@@@\n[[/>]]\n\n[reader@example.org [[$als$]]]",
            "<div style=\"text-align: right;\"></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�21�</span></p>",
        ),
        (
            "refcorr366-dz21",
            "[[>]]\n[[div]]\nx\n[[/div]]\n[[/>]]\n\n[reader@example.org [[$als$]]]",
            "<div style=\"text-align: right;\"><div><p>x</p></div></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�31�</span></p>",
        ),
        (
            "refcorr366-ea03",
            "[[size 105%]][[collapsible show=\"Open\" hide=\"Close\" hideLocation=\"both\"]]\nfirst\n\nsecond\n[[/collapsible]][[/size]]\n\n[reader@example.org [[$ac$]]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Open</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></span></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:105%;\">first</span></p><p><span style=\"font-size:105%;\">second</span></p></div><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></span></div></div></div>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�11�</span></p>",
        ),
        (
            "refcorr366-ea04",
            "[[size 105%]]\n[[collapsible show=\"Open\" hide=\"Close\" hideLocation=\"both\"]]\nfirst\n\nsecond\n[[/collapsible]]\n[[/size]]\n\n[reader@example.org [[$ac$]]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Open</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></span></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:105%;\">first</span></p><p><span style=\"font-size:105%;\">second</span></p></div><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:105%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a></span></div></div></div><span style=\"font-size:105%;\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�41�</span></p>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}
