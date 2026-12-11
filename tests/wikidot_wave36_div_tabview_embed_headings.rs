use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

fn page_info() -> PageInfo<'static> {
    PageInfo {
        page: Cow::Borrowed("wave36-s7"),
        category: None,
        site: Cow::Borrowed("scp-wiki"),
        title: Cow::Borrowed("Wave 36 Slot 7"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("en"),
    }
}

fn render_wikidot(source: &str) -> String {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = source.to_owned();
    ftml::preprocess_for_layout(&mut source, Layout::Wikidot);
    let tokenization = ftml::tokenize(&source);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

// #2737: [[tabview]] with [[div]] opened in Tab A and closed in Tab B
#[test]
fn issue_2737_tabview_div_across_tabs_preserves_paragraph_in_first_tab() {
    let html = render_wikidot(concat!(
        "[[tabview]]\n",
        "[[tab A]]\n",
        "[[div]]hello\n",
        "[[/tab]]\n",
        "[[tab B]]\n",
        "world[[/div]]\n",
        "[[/tab]]\n",
        "[[/tabview]]",
    ));
    assert!(
        html.contains("<div id=\"wiki-tab-0-0\"><p>[[div]]hello</p></div>")
            || html.contains("<div id=\"wiki-tab-0-0\">\n<p>[[div]]hello</p>\n</div>"),
        "unexpected html: {html}"
    );
    assert!(
        html.contains("<div id=\"wiki-tab-0-1\" style=\"display:none\"><p>world[[/div]]</p></div>")
            || html.contains("<div id=\"wiki-tab-0-1\" style=\"display:none\">\n<p>world[[/div]]</p>\n</div>"),
        "unexpected html: {html}"
    );
}

#[test]
fn issue_2737_tabview_valid_div_inside_tab_still_renders_normally() {
    let html = render_wikidot(concat!(
        "[[tabview]]\n",
        "[[tab A]]\n",
        "[[div class=\"inner\"]]\n",
        "hello\n",
        "[[/div]]\n",
        "[[/tab]]\n",
        "[[/tabview]]",
    ));
    assert!(
        html.contains(
            "<div id=\"wiki-tab-0-0\"><div class=\"inner\"><p>hello</p></div></div>"
        ),
        "unexpected html: {html}"
    );
}

// #2743: Nested empty [[div]][[/div]] inside [[div]]
#[test]
fn issue_2743_nested_empty_div_bare() {
    let html = render_wikidot("[[div]]\n[[div]][[/div]]\n[[/div]]");
    assert_eq!(html, "");
}

#[test]
fn issue_2743_nested_empty_div_with_attrs() {
    let html = render_wikidot(concat!(
        "[[div class=\"a\"]]\n",
        "[[div class=\"b\"]][[/div]]\n",
        "[[/div]]",
    ));
    assert_eq!(html, "<div class=\"a\"><div class=\"b\"></div></div>");
}

#[test]
fn issue_2743_nested_empty_div_between_text() {
    let html = render_wikidot(concat!(
        "[[div]]\n",
        "hello\n",
        "[[div]][[/div]]\n",
        "world\n",
        "[[/div]]",
    ));
    assert_eq!(html, "<div><p>hello</p><br />\nworld</div>");
}

// #2746: **[[embed]]...[[/embed]]** wraps <strong> inside .error-block
#[test]
fn issue_2746_bold_wrapped_embed_error_block() {
    let html = render_wikidot("**[[embed]]\nfoo\n[[/embed]]**");
    assert_eq!(
        html,
        "<div class=\"error-block\"><strong>Sorry, no match for the embedded content.</strong></div>"
    );
}

#[test]
fn issue_2746_bold_crossing_regular_div_still_stays_literal() {
    let html = render_wikidot("**[[div class=\"x\"]]\nfoo\n[[/div]]**");
    assert!(html.contains("**"), "expected literal bold markers: {html}");
    assert!(
        !html.contains("<div class=\"x\"><strong>"),
        "regular div must not hoist bold: {html}"
    );
}
