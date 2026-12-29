use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

fn render_wikidot(source: &str) -> String {
    let page_info = PageInfo {
        page: Cow::Borrowed("inlines-spans-tables"),
        category: Some(Cow::Borrowed("test")),
        site: Cow::Borrowed("coverage"),
        title: Cow::Borrowed("Inlines Spans Tables"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("en"),
    };
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = source.to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokens = ftml::tokenize(&source);
    let (tree, errors) = ftml::parse(&tokens, &page_info, &settings).into();
    assert!(errors.is_empty(), "{source:?}: {errors:#?}");
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn advanced_table_preserves_empty_data_attributes() {
    let source = concat!(
        "[[table data-t=\"\"]]\n",
        "[[row data-r=\"\"]]\n",
        "[[hcell data-h=\"\"]]H[[/hcell]]\n",
        "[[cell data-c=\"\"]]C[[/cell]]\n",
        "[[/row]]\n",
        "[[/table]]",
    );
    assert_eq!(
        render_wikidot(source),
        "<table data-t=\"\">\n<tr data-r=\"\">\n<th data-h=\"\">H</th>\n<td data-c=\"\">C</td>\n</tr>\n</table>",
    );
}

#[test]
fn empty_spans_pruned_and_id_spans_preserved() {
    let cases = [
        ("[[span class=\"c\"]][[/span]]", ""),
        (
            "before [[span class=\"c\"]][[/span]] after",
            "<p>before after</p>",
        ),
        ("[[span class=\"c\"]][!-- x --][[/span]]", ""),
        (
            "[[span class=\"c\"]][[iftags +nonexistent]]g[[/iftags]][[/span]]",
            "",
        ),
        ("x[[span class=\"x\"]][[/span]]y", "<p>xy</p>"),
        ("a [[span class=\"c\"]][[/span]] b", "<p>a b</p>"),
        (
            "a [[span id=\"i\"]][[/span]] b",
            "<p>a <span id=\"u-i\"></span> b</p>",
        ),
        ("a [[span data-x=\"1\"]][[/span]] b", "<p>a b</p>"),
        (
            "[[span class=\"a\"]][[span id=\"i\"]][[/span]][[/span]]",
            "<p><span class=\"a\"><span id=\"u-i\"></span></span></p>",
        ),
        ("[[span class=\"x\"]][!-- c --][[/span]]", ""),
        (
            "[[span class=\"a\"]][[span class=\"b\"]][[/span]][[/span]]",
            "",
        ),
    ];
    for (source, expected) in cases {
        assert_eq!(render_wikidot(source), expected, "{source:?}");
    }
}

#[test]
fn heading_footnoteblock_keeps_toc_heading_and_omits_notoc() {
    let source = "a[[footnote]]b[[/footnote]]\n+ [[footnoteblock]]";
    assert_eq!(
        render_wikidot(source),
        concat!(
            "<p>a<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p>",
            "<h1 id=\"toc0\"></h1>",
            "<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div>",
            "<div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. b</div>",
            "</div>",
        ),
    );
    let notoc = "a[[footnote]]b[[/footnote]]\n+* [[footnoteblock]]";
    assert_eq!(
        render_wikidot(notoc),
        concat!(
            "<p>a<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p>",
            "<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div>",
            "<div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. b</div>",
            "</div>",
        ),
    );
}

#[test]
fn scored_anchor_with_trailing_space_stays_unwrapped() {
    assert_eq!(
        render_wikidot("[[a_ href=\"/x\"]]y[[/a]] "),
        "<a href=\"/x\">y</a>",
    );
}

#[test]
fn inline_containers_hoist_spaces_across_breaks_and_crossed_bold_anchor() {
    let cases = [
        (
            "x[[size 120%]]a\n[[/size]]y",
            "<p>x<span style=\"font-size:120%;\">a<br /></span> y</p>",
        ),
        (
            "x[[size 120%]] \n [[/size]]y",
            "<p>x <span style=\"font-size:120%;\"><br /></span> y</p>",
        ),
        (
            "x[[size 120%]]a _\n[[/size]]y",
            "<p>x<span style=\"font-size:120%;\">a<br /></span> y</p>",
        ),
        (
            "x[[span class=\"x\"]] \n [[/span]]y",
            "<p>x <span class=\"x\"><br /></span> y</p>",
        ),
        (
            "x[[a href=\"http://example.com\"]]a\n[[/a]]y",
            "<p>x<a href=\"http://example.com\">a<br /></a> y</p>",
        ),
        (
            "x[[a href=\"http://example.com\"]] \n [[/a]]y",
            "<p>x <a href=\"http://example.com\"><br /></a> y</p>",
        ),
        (
            "**a [[a href=\"http://example.com\"]]b\n** c[[/a]]",
            "<p><strong>a <a href=\"http://example.com\">b<br />\nc</a></strong></p>",
        ),
    ];
    for (source, expected) in cases {
        assert_eq!(render_wikidot(source), expected, "{source:?}");
    }
}

#[test]
fn bare_empty_subscript_raw_and_raw_only_rawold_emit_nothing() {
    assert_eq!(render_wikidot(",,,,"), "");
    assert_eq!(render_wikidot("@@@@"), "");
    assert_eq!(render_wikidot("``@@x@@``"), "");
    assert_eq!(render_wikidot("``@<x>@``"), "");
    assert_eq!(render_wikidot("``@@x@@@@y@@``"), "");
}
