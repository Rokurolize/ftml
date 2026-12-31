use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

fn render(source: &str) -> String {
    let page_info = PageInfo {
        page: Cow::Borrowed("mutation-survivors-3387"),
        category: None,
        site: Cow::Borrowed("test"),
        title: Cow::Borrowed("Mutation survivors 3387"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: vec![],
        language: Cow::Borrowed("en"),
    };
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = source.to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokenization = ftml::tokenize(&source);
    let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

fn assert_render(source: &str, expected: &str) {
    assert_eq!(render(source), expected, "source: {source:?}");
}

#[test]
fn i1_owned_iftags_attribute_key_is_trimmed() {
    assert_render(
        "[[div [[iftags -zzz]] class=\"a\"[[/iftags]]]]\nbody\n[[/div]]",
        "<div class=\"a\"><p>body</p></div>",
    );
}

#[test]
fn i2_literal_marker_scopes_survive_table_segments() {
    assert_render(
        "[[table]]\n[[row]]\n[[cell]]\n* **open\n* close**\n[[/cell]]\n[[/row]]\n[[/table]]",
        "<table>\n<tr>\n<td>\n<ul>\n<li><strong>open</strong></li>\n<li><strong>close</strong></li>\n</ul>\n</td>\n</tr>\n</table>",
    );
}

#[test]
fn i3_fostered_table_segments_keep_literal_marker_scopes() {
    assert_render(
        "[[table]]\n[[row]]\n[[cell]]\n[[ul]]\n[[li]]\n* **open\n[[/cell]]\n**close\n[[/li]]\n[[/ul]]\n[[/cell]]\n[[/row]]\n[[/table]]",
        "close<br />\n[[/cell]]\n<table>\n<tr>\n<td>\n<ul>\n<li><strong>open</strong></li>\n</ul>\n</td>\n</tr>\n</table>",
    );
}

#[test]
fn i5_bibliography_span_closes_across_entries() {
    assert_render(
        "((bibcite key1)) ((bibcite key2))\n\n[[bibliography]]\n: key1 : aa [[size 150%]]bb\n: key2 : cc[[/size]] dd\n[[/bibliography]]",
        "<p><a href=\"javascript:;\" class=\"bibcite\" id=\"bibcite-1-81349a\" onclick=\"WIKIDOT.page.utils.scrollToReference('bibitem-1')\">1</a> <a href=\"javascript:;\" class=\"bibcite\" id=\"bibcite-2-74963a\" onclick=\"WIKIDOT.page.utils.scrollToReference('bibitem-2')\">2</a></p><div class=\"bibitems\"><div class=\"title\">Bibliography</div><div class=\"bibitem\" id=\"bibitem-1\">1. aa <span style=\"font-size:150%;\">bb</span></div><div class=\"bibitem\" id=\"bibitem-2\"><span style=\"font-size:150%;\">2. cc</span> dd</div></div>",
    );
}

#[test]
fn i6_cell_local_span_pairs_are_preserved() {
    assert_render(
        "[[span]]A1\n\n[[table]]\n[[row]]\n[[cell]]\nB2[[/span]]C3\n[[/cell]]\n[[/row]]\n[[/table]]\nD4",
        "<p><span>A1</span></p><table>\n<tr>\n<td>B2C3</td>\n</tr>\n</table><p>D4</p>",
    );
}

#[test]
fn i7_tabview_render_cut_is_consumed_per_tab() {
    let html = render(
        "[[tabview]]\n[[tab A]]\none\n[[/tab]]\n[[tab B]]\n||[[collapsible]]\n+ h\n[[/collapsible]]||\n[[/tab]]\n[[tab C]]\n||plain||\n[[/tab]]\n[[/tabview]]",
    );
    assert!(html.contains("<div id=\"wiki-tab-0-1\" style=\"display:none\"><table class=\"wiki-content-table\">"));
    assert!(html.contains("</table><h1 id=\"toc0\"><span>h</span></h1></div>"));
    assert!(html.contains("<div id=\"wiki-tab-0-2\" style=\"display:none\"><table class=\"wiki-content-table\">"));
    assert!(!html.contains("<div id=\"wiki-tab-0-1\" style=\"display:none\"><br />"));
}

#[test]
fn i10_quoted_list_tail_keeps_trailing_break_metadata() {
    assert_render(
        ">> [[ul]]\n>> [[li]]x[[/li]]\n> [[/ul]]\n> mid\nafter",
        "<blockquote><blockquote><ul>\n<li>x</li>\n</ul></blockquote><p>mid</p></blockquote><p>after</p>",
    );
}

#[test]
fn i11_flat_split_quote_preserves_row_kind() {
    assert_render(
        "[[=]]\n> + H\n> [[/=]]\n>  \n> //x//",
        "<div style=\"text-align: center;\"><blockquote><h1 id=\"toc0\"><span>H</span></h1></blockquote></div><p><em>x</em></p>",
    );
}

#[test]
fn i12_flat_split_quote_preserves_source_line() {
    assert_render(
        "[[=]]\n> + H\n> [[/=]]\n>  //x//",
        "<div style=\"text-align: center;\"><blockquote><h1 id=\"toc0\"><span>H</span></h1></blockquote></div><p><em>x</em></p>",
    );
}

#[test]
fn i13_flat_split_quote_preserves_cut_boundary() {
    assert_render(
        "[[=]]\n> ||x||\n> [[/=]]\ny",
        "<div style=\"text-align: center;\"><blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>x</td>\n</tr>\n</table></blockquote></div><p>y</p>",
    );
}

#[test]
fn i14_flat_split_quote_preserves_indentation() {
    assert_render(
        "[[=]]\n>  + H\n>  [[/=]]\n>  x",
        "<div style=\"text-align: center;\"><blockquote><p>+ H</p></blockquote></div><p>x</p>",
    );
}

#[test]
fn i16_scored_anchor_quote_row_preserves_indentation() {
    assert_render(
        ">  [[note]]\n> [[a_ href=\"http://example.com\"]]x[[/a]]",
        "<blockquote>[[note]]<a href=\"http://example.com\">x</a></blockquote>",
    );
}

#[test]
fn i17_lost_owner_quote_row_preserves_indentation() {
    assert_render(
        ">  [[ul]]\n[[li]]a[[/li]]\n[[/ul]]",
        "<ul>\n<li>a</li>\n</ul><br />\n",
    );
}

#[test]
fn i18_midline_lost_owner_quote_row_preserves_indentation() {
    assert_render(
        ">  x [[ul]]\n[[li]]a[[/li]]\n[[/ul]]",
        "<blockquote> x</blockquote><ul>\n<li>a</li>\n</ul><br />\n",
    );
}

#[test]
fn i19_borrowed_list_closer_starts_a_fresh_item() {
    assert_render(
        "[[ul]]\n[[li]]\n[[collapsible show=\"S\" hide=\"H\"]]\n[[ol_]]\n[[li_]]x[[/li_]]\n[[/ol_]]\n[[/collapsible]]\n[[/li]]\n[[/ul]]\n[[ul]]\n[[li]]y[[/li]]\n[[/ul]]",
        "<ul>\n<li>\n<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">S</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></div><div class=\"collapsible-block-content\"><ol>\n<li style=\"list-style: none\">[[li_]]x[[/li_]]<br />\n[[/ol_]]</li>\n</ol></div></div></div><br /></li>\n<li style=\"list-style: none\">[[ul]]</li>\n<li>y</li>\n</ul><br />\n",
    );
}

#[test]
fn i20_nested_tabview_tail_is_filtered() {
    let html = render(
        "[[tabview]]\n[[tab Outer]]\nouter text\n[[tabview]]\n[[tab In1]]\n||[[collapsible]]\n+ h\n[[/collapsible]]||\n[[/tab]]\n[[/tab]]\n[[tab In2]]\nbody 2\n[[/tab]]\n[[/tabview]]\n[[/tab]]\n[[tab Second]]\nsecond body\n[[/tab]]\n[[/tabview]]",
    );
    assert!(html.contains("outer text<br />\n<div id=\"wiki-tabview-"));
    assert!(html.contains("</div>||</div></div><div id=\"wiki-tab-0-1\" style=\"display:none\"><p>body 2</p>"));
    assert!(html.contains("</div><br>[[/tab]]<br><div id=\"wiki-tab-0-2\""));
    assert!(!html.contains("</script><br />\n[[/tab]]"));
}

#[test]
fn i21_cached_success_preserves_center_depth() {
    assert_render(
        "[[=]]\n[[=]]\n[[div]]x[[/div]]\n[[/=]]\ny\n[[/=]]\nz",
        "<div style=\"text-align: center;\"><div style=\"text-align: center;\">\n[[div]]x[[/div]]</div><br />\ny</div><br />\nz",
    );
}

#[test]
fn i22_cached_success_preserves_div_depth() {
    assert_render(
        "[[div]]\n[[div]]\n[[span]]x[[/span]]\n[[/div]]\ny\n[[/div]]\nz",
        "<div><div><p><span>x</span></p></div><br />\ny</div><br />\nz",
    );
}

#[test]
fn i23_cached_success_preserves_scored_div_depth() {
    assert_render(
        "[[div_]]\n[[div_]]\n[[a_ href=\"http://example.com\"]]x[[/a]]\n[[/div]]\ny\n[[/div]]\nz",
        "<div>[[div_]]<a href=\"http://example.com\">x</a></div><br />\ny<br />\n[[/div]]<br />\nz",
    );
}

#[test]
fn i24_code_comment_literal_is_preserved() {
    assert_render("[[code]]\nA[!--x--]B", "<p>[[code]]<br />\nAB</p>");
}

#[test]
fn i25_tabview_rejects_tab_indented_head_after_preprocessing() {
    assert_render(
        "[[tabview]]\n\t[[tab One]]\nalpha\n\t[[/tab]]\n[[/tabview]]",
        "<div id=\"wiki-tabview-cb1b29f812e5161287fa4c26392f9b9a\" class=\"yui-navset\"><ul class=\"yui-nav\"><li class=\"selected\"><a href=\"javascript:;\"><em>One</em></a></li></ul><div class=\"yui-content\"><div id=\"wiki-tab-0-0\"><p>alpha<br /></p></div></div></div>",
    );
}
