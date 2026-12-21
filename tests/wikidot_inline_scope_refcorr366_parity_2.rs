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
fn wikidot_refcorr366_inline_scope_parity_part2() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "refcorr366-dy05",
            "[[span]]\n[[table]]\n[[row]]\n[[cell]]\n[[=]]\nX\n[[/=]]\n|| a || b ||\n[[/cell]]\n[[/row]]\n[[/table]]\n[[/span]]\n\n[reader@example.org [[$alin$]]]",
            "<table>\n<tr>\n<td><div style=\"text-align: center;\"><p>X</p></div><br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table></td>\n</tr>\n</table><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�03�</span></p>",
        ),
        (
            "refcorr366-dy06",
            "[[size 110%]]\n[[table]]\n[[row]]\n[[cell]]\n[[=]]\nX\n[[/=]]\n|| a || b ||\n[[/cell]]\n[[/row]]\n[[/table]]\n[[/size]]\n\n[reader@example.org [[$alin$]]]",
            "<table>\n<tr>\n<td><div style=\"text-align: center;\"><p>X</p></div><br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table></td>\n</tr>\n</table><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�03�</span></p>",
        ),
        (
            "refcorr366-dy07",
            "[[size 110%]]\n[[=]]\nX\n[[/=]]\n[[/size]]\n[[span]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/span]]\n\n[reader@example.org [[$alin$]]]",
            "<p><span style=\"font-size:110%;\"><br /></span></p><div style=\"text-align: center;\"><span style=\"font-size:110%;\"><br />\n<br /></span><p><span style=\"font-size:110%;\">X</span></p></div><span style=\"font-size:110%;\"><br /></span><br />\n<span><br />\n<br /></span><div class=\"bibitems\"><div class=\"title\"><span>Bibliography</span></div><div class=\"bibitem\" id=\"bibitem-1\"><span>1. Ref</span></div></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�42�</span></p>",
        ),
        (
            "refcorr366-dy08",
            "[[==]]\n[[/==]]\n[[size 120%]]\n[[=]]\nsized center\n[[/=]]\n[[/size]]\n\n[reader@example.org [[$alin$]]]",
            "<div style=\"text-align: justify;\"></div><br />\n<span style=\"font-size:120%;\"><br /></span><div style=\"text-align: center;\"><span style=\"font-size:120%;\"><br />\n<br /></span><p><span style=\"font-size:120%;\">sized center</span></p></div><span style=\"font-size:120%;\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�02�</span></p>",
        ),
        (
            "refcorr366-dy09",
            "[[==]]\nbody\n[[/==]]\n[[size 120%]]\n[[=]]\nsized center\n[[/=]]\n[[/size]]\n\n[reader@example.org [[$alin$]]]",
            "<div style=\"text-align: justify;\"><p>body</p></div><br />\n<span style=\"font-size:120%;\"><br /></span><div style=\"text-align: center;\"><span style=\"font-size:120%;\"><br />\n<br /></span><p><span style=\"font-size:120%;\">sized center</span></p></div><span style=\"font-size:120%;\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�22�</span></p>",
        ),
        (
            "refcorr366-dy10",
            "[[=]]\nfirst\n[[/=]]\n[[size 120%]]\n[[=]]\nsecond\n[[/=]]\n[[/size]]\n\n[reader@example.org [[$alin$]]]",
            "<div style=\"text-align: center;\"><p>first</p></div><br />\n<span style=\"font-size:120%;\"><br /></span><div style=\"text-align: center;\"><span style=\"font-size:120%;\"><br />\n<br /></span><p><span style=\"font-size:120%;\">second</span></p></div><span style=\"font-size:120%;\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�22�</span></p>",
        ),
        (
            "refcorr366-dy11",
            "[[>]]\nright\n[[/>]]\n[[size 150%]]\n[[==]]\njust\n[[/==]]\n[[/size]]\n\n[reader@example.org [[$alin$]]]",
            "<div style=\"text-align: right;\"><p>right</p></div><br />\n<span style=\"font-size:150%;\"><br /></span><div style=\"text-align: justify;\"><span style=\"font-size:150%;\"><br />\n<br /></span><p><span style=\"font-size:150%;\">just</span></p></div><span style=\"font-size:150%;\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�22�</span></p>",
        ),
        (
            "refcorr366-dy14",
            "[[==]]\njustified text\n[[=]]\nnested center\n[[/=]]\n[[/==]]\n[[==]]\n[[/==]]\n[[size 120%]]\n[[=]]\nsized center\n[[/=]]\n[[/size]]\n> [[>]]\n> right in bq\n[[/>]]\n\n[reader@example.org [[$alin$]]]",
            "<div style=\"text-align: justify;\"><p>justified text<br /></p><div style=\"text-align: center;\"><p>nested center</p></div></div><br />\n<div style=\"text-align: justify;\"></div><br />\n<span style=\"font-size:120%;\"><br /></span><div style=\"text-align: center;\"><span style=\"font-size:120%;\"><br />\n<br /></span><p><span style=\"font-size:120%;\">sized center</span></p></div><span style=\"font-size:120%;\"><br /></span><blockquote><div style=\"text-align: right;\"><p>right in bq</p></div></blockquote><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�44�</span></p>",
        ),
        (
            "refcorr366-dy19",
            "[[==]]\n[[/==]]\n[[size 120%]]\n[[span class=\"s\"]]\n[[=]]\nnested\n[[/=]]\n[[/span]]\n[[/size]]\n\n[reader@example.org [[$alin$]]]",
            "<div style=\"text-align: justify;\"></div><br />\n<span style=\"font-size:120%;\"><br />\n<span class=\"s\"><br /></span></span><div style=\"text-align: center;\"><span style=\"font-size:120%;\"><br />\n<br /></span><p><span style=\"font-size:120%;\">nested</span></p></div><span style=\"font-size:120%;\"><br /></span><br />\n\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�42�</span></p>",
        ),
        (
            "refcorr366-dy20",
            "[[<]]\nl\n[[/<]]\n[[span class=\"s\"]]\n[[size 120%]]\n[[>]]\nnested right\n[[/>]]\n[[/size]]\n[[/span]]\n\n[reader@example.org [[$alin$]]]",
            "<div style=\"text-align: left;\"><p>l</p></div><br />\n<span class=\"s\"><br />\n<span style=\"font-size:120%;\"><br /></span></span><div style=\"text-align: right;\"><span class=\"s\"><br />\n<br /></span><p><span class=\"s\">nested right</span></p></div><span class=\"s\"><br /></span><br />\n\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�62�</span></p>",
        ),
        (
            "refcorr366-dy23",
            "[[size 110%]]\n[[=]]\nX\n[[/=]]\n[[/size]]\n[[span class=\"s\"]]\n[[div]]\nd\n[[/div]]\n[[/span]]\n\n[reader@example.org [[$alin$]]]",
            "<p><span style=\"font-size:110%;\"><br /></span></p><div style=\"text-align: center;\"><span style=\"font-size:110%;\"><br />\n<br /></span><p><span style=\"font-size:110%;\">X</span></p></div><span style=\"font-size:110%;\"><br /></span><br />\n<span class=\"s\"><br />\n<br /></span><div><p><span class=\"s\">d</span></p></div><span class=\"s\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�32�</span></p>",
        ),
        (
            "refcorr366-dy24",
            "[[size 110%]]\n[[=]]\nZ\n[[/=]]\n[[/size]]\n[[size 90%]]\n[[table]][[row]][[cell]]\nt\n[[/cell]][[/row]][[/table]]\n[[/size]]\n\n[reader@example.org [[$alin$]]]",
            "<p><span style=\"font-size:110%;\"><br /></span></p><div style=\"text-align: center;\"><span style=\"font-size:110%;\"><br />\n<br /></span><p><span style=\"font-size:110%;\">Z</span></p></div><span style=\"font-size:110%;\"><br /></span><br />\n<span style=\"font-size:90%;\"><br />\n<br /></span><table>\n<tr>\n<td>t</td>\n</tr>\n</table><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�62�</span></p>",
        ),
        (
            "refcorr366-dy26",
            "[[=]]\nfirst\n[[/=]]\n[[=]]\nsecond\n[[/=]]\n\n[reader@example.org [[$alin$]]]",
            "<div style=\"text-align: center;\"><p>first</p></div><br />\n<div style=\"text-align: center;\"><p>second</p></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�81�</span></p>",
        ),
        (
            "refcorr366-dy27",
            "[[>]]\nfirst\n[[/>]]\n[[=]]\nsecond\n[[/=]]\n\n[reader@example.org [[$alin$]]]",
            "<div style=\"text-align: right;\"><p>first</p></div><br />\n<div style=\"text-align: center;\"><p>second</p></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�81�</span></p>",
        ),
        (
            "refcorr366-dy28",
            "[[=]]\nfirst\n[[/=]]\n[[>]]\nsecond\n[[/>]]\n\n[reader@example.org [[$alin$]]]",
            "<div style=\"text-align: center;\"><p>first</p></div><br />\n<div style=\"text-align: right;\"><p>second</p></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�81�</span></p>",
        ),
        (
            "refcorr366-dy29",
            "[[<]]\nfirst\n[[/<]]\n[[==]]\nsecond\n[[/==]]\n\n[reader@example.org [[$alin$]]]",
            "<div style=\"text-align: left;\"><p>first</p></div><br />\n<div style=\"text-align: justify;\"><p>second</p></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�81�</span></p>",
        ),
        (
            "refcorr366-dz01",
            "[[==]]\n[[/==]]\n[[size 120%]]\n[[collapsible show=\"S\" hide=\"H\"]]\nin col\n[[/collapsible]]\n[[/size]]\n\n[reader@example.org [[$als$]]]",
            "<div style=\"text-align: justify;\"></div><br />\n<span style=\"font-size:120%;\"><br />\n<br /></span><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">S</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></span></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:120%;\">in col</span></p></div></div></div><span style=\"font-size:120%;\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�71�</span></p>",
        ),
        (
            "refcorr366-dz02",
            "[[size 120%]]\n[[=]]\nY\n[[/=]]\n[[/size]]\n[[size 90%]]\n[[collapsible show=\"S\" hide=\"H\"]]\nc\n[[/collapsible]]\n[[/size]]\n\n[reader@example.org [[$als$]]]",
            "<p><span style=\"font-size:120%;\"><br /></span></p><div style=\"text-align: center;\"><span style=\"font-size:120%;\"><br />\n<br /></span><p><span style=\"font-size:120%;\">Y</span></p></div><span style=\"font-size:120%;\"><br /></span><br />\n<span style=\"font-size:90%;\"><br />\n<br /></span><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:90%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">S</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:90%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></span></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:90%;\">c</span></p></div></div></div><span style=\"font-size:90%;\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�32�</span></p>",
        ),
        (
            "refcorr366-dz03",
            "[[=]]\nok\n[[/=]]\n[[size 120%]]\n[[collapsible show=\"S\" hide=\"H\"]]\nin col\n[[/collapsible]]\n[[/size]]\n\n[reader@example.org [[$als$]]]",
            "<div style=\"text-align: center;\"><p>ok</p></div><br />\n<span style=\"font-size:120%;\"><br />\n<br /></span><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">S</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></span></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:120%;\">in col</span></p></div></div></div><span style=\"font-size:120%;\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�91�</span></p>",
        ),
        (
            "refcorr366-dz04",
            "[[>]]\nok\n[[/>]]\n[[size 120%]]\n[[collapsible show=\"S\" hide=\"H\"]]\nin col\n[[/collapsible]]\n[[/size]]\n\n[reader@example.org [[$als$]]]",
            "<div style=\"text-align: right;\"><p>ok</p></div><br />\n<span style=\"font-size:120%;\"><br />\n<br /></span><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">S</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></span></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:120%;\">in col</span></p></div></div></div><span style=\"font-size:120%;\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�91�</span></p>",
        ),
        (
            "refcorr366-dz05",
            "before\n[[size 120%]]\n[[collapsible show=\"S\" hide=\"H\"]]\nin col\n[[/collapsible]]\n[[/size]]\n\n[reader@example.org [[$als$]]]",
            "<p>before<br /></p><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">S</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></span></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:120%;\">in col</span></p></div></div></div><span style=\"font-size:120%;\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�31�</span></p>",
        ),
        (
            "refcorr366-dz06",
            "> before\n[[size 120%]]\n[[collapsible show=\"S\" hide=\"H\"]]\nin col\n[[/collapsible]]\n[[/size]]\n\n[reader@example.org [[$als$]]]",
            "<blockquote><p>before</p></blockquote><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">S</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></span></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:120%;\">in col</span></p></div></div></div><span style=\"font-size:120%;\"><br /></span>\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�61�</span></p>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}
