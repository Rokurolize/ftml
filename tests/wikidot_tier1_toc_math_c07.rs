use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

fn page_info() -> PageInfo<'static> {
    PageInfo {
        page: Cow::Borrowed("wikidot-tier1-toc-math-c07"),
        category: None,
        site: Cow::Borrowed("syntax-differential"),
        title: Cow::Borrowed("Tier-1 math raw and quoted tabview nested list"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("en"),
    }
}

fn render(source: &str) -> String {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = source.to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokenization = ftml::tokenize(&source);
    let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn math_block_with_raw_or_rawold_emits_empty_equation_div_and_keeps_numbering() {
    assert_eq!(
        render("[[math]]\nx + @@y@@\n[[/math]]"),
        "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\"></div>",
    );
    assert_eq!(
        render("[[math]]\nx + ``y``\n[[/math]]"),
        "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\"></div>",
    );
    assert_eq!(
        render("[[math]]@@@@\n[[/math]]"),
        "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\"></div>",
    );
    assert_eq!(
        render("[[math eq1]]\n@@x@@\n[[/math]]\n[[eref eq1]]"),
        "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\"></div><p><a class=\"eref\" href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('equation-1')\">1</a></p>",
    );
}

#[test]
fn math_block_without_raw_escapes_keeps_latex_envelope() {
    assert_eq!(
        render("[[math]]\nx + y\n[[/math]]"),
        "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x + y \\end{equation}</div>",
    );
    assert_eq!(
        render("[[math]]\na @ b\n[[/math]]"),
        "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} a @ b \\end{equation}</div>",
    );
}

#[test]
fn quoted_tabview_merges_nested_and_adjacent_native_lists() {
    let html =
        render("> [[tabview]]\n> [[tab t]]\n> * a\n>  * b\n> [[/tab]]\n> [[/tabview]]");
    assert!(
        html.contains("<ul>\n<li>a<ul>\n<li>b</li>\n</ul></li>\n</ul>")
            || html.contains("<ul>\n<li>a\n<ul>\n<li>b</li>\n</ul>\n</li>\n</ul>"),
        "{html}"
    );
    assert!(!html.contains("</ul><ul>"), "{html}");

    let deep = render(
        "> [[tabview]]\n> [[tab t]]\n> * a\n>  * b\n>   * c\n>  * d\n> * e\n> [[/tab]]\n> [[/tabview]]",
    );
    assert!(!deep.contains("</ul><ul>"), "{deep}");
    assert!(deep.contains("<li>c</li>"), "{deep}");
    assert!(deep.contains("<li>d</li>"), "{deep}");
    assert!(deep.contains("<li>e</li>"), "{deep}");

    let mixed =
        render("> [[tabview]]\n> [[tab t]]\n> * a\n>  # b\n> [[/tab]]\n> [[/tabview]]");
    assert!(mixed.contains("<ol>\n<li>b</li>\n</ol>"), "{mixed}");
    assert!(!mixed.contains("</ul><ol>"), "{mixed}");
}

#[test]
fn quoted_tabview_keeps_lists_split_across_blank_quote_line() {
    let html =
        render("> [[tabview]]\n> [[tab t]]\n> * a\n>\n> * b\n> [[/tab]]\n> [[/tabview]]");
    assert!(html.contains("</ul><ul>"), "{html}");
}
