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
    assert_eq!(
        render("[[math type=\"foo\"]]\n@@x@@\n[[/math]]"),
        "<div class=\"error-block\">Unsupported math environment \"foo\"</div>",
    );
}

#[test]
fn quoted_tabview_merges_nested_and_adjacent_native_lists() {
    fn tab_panel_inner(html: &str) -> &str {
        let start = html
            .find("<div id=\"wiki-tab-0-0\">")
            .expect("missing tab panel")
            + "<div id=\"wiki-tab-0-0\">".len();
        let end = html[start..]
            .find("</div></div></div></blockquote>")
            .expect("missing tab panel close");
        &html[start..start + end]
    }

    let ak033 =
        render("> [[tabview]]\n> [[tab t]]\n> * a\n>  * b\n> [[/tab]]\n> [[/tabview]]");
    assert_eq!(
        tab_panel_inner(&ak033),
        "<ul>\n<li>a\n<ul>\n<li>b</li>\n</ul>\n</li>\n</ul>",
    );

    let deep = render(
        "> [[tabview]]\n> [[tab t]]\n> * a\n>  * b\n>   * c\n>  * d\n> * e\n> [[/tab]]\n> [[/tabview]]",
    );
    assert_eq!(
        tab_panel_inner(&deep),
        "<ul>\n<li>a\n<ul>\n<li>b\n<ul>\n<li>c</li>\n</ul>\n</li>\n<li>d</li>\n</ul>\n</li>\n<li>e</li>\n</ul>",
    );

    let mixed =
        render("> [[tabview]]\n> [[tab t]]\n> * a\n>  # b\n> [[/tab]]\n> [[/tabview]]");
    assert_eq!(
        tab_panel_inner(&mixed),
        "<ul>\n<li>a\n<ol>\n<li>b</li>\n</ol>\n</li>\n</ul>",
    );

    let non_ascii = render(
        "> [[tabview]]\n> [[tab タブ]]\n> * 日本語a\n>  * 日本語b\n> [[/tab]]\n> [[/tabview]]",
    );
    assert_eq!(
        tab_panel_inner(&non_ascii),
        "<ul>\n<li>日本語a\n<ul>\n<li>日本語b</li>\n</ul>\n</li>\n</ul>",
    );
}

#[test]
fn quoted_tabview_merges_lists_across_bare_quote_line_and_splits_across_spaced_quote_line()
 {
    let bare =
        render("> [[tabview]]\n> [[tab t]]\n> * a\n>\n> * b\n> [[/tab]]\n> [[/tabview]]");
    assert!(
        bare.contains("<ul>\n<li>a</li>\n<li>b</li>\n</ul>"),
        "{bare}"
    );
    assert!(!bare.contains("</ul><ul>"), "{bare}");

    let spaced = render(
        "> [[tabview]]\n> [[tab t]]\n> * a\n> \n> * b\n> [[/tab]]\n> [[/tabview]]",
    );
    assert!(spaced.contains("</ul><ul>"), "{spaced}");
}
