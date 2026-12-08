//! Live-pinned regression tests for ftml#2511: a native list or
//! definition list starting on the same line as a collapsible or tab
//! opener renders as a real list on live Wikidot, not as literal
//! paragraph text.
//!
//! Live pin: https://sandbox-for-codex.wikidot.com/ftml-batch-verify-20261208-145145-543d2828
//! revision 0 / 1548882410 (saved 2026-12-08, stable across double fetch).

use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

fn render(source: &str) -> String {
    let page_info = PageInfo {
        page: Cow::Borrowed("mw01-t5-same-line-lists"),
        category: None,
        site: Cow::Borrowed("sandbox-for-codex"),
        title: Cow::Borrowed("mw01-t5 same-line lists"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("en"),
    };
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = source.to_owned();
    ftml::preprocess_for_layout(&mut source, Layout::Wikidot);
    let tokenization = ftml::tokenize(&source);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn collapsible_same_line_bullet_list() {
    let html = render("[[collapsible]]* item[[/collapsible]]");
    assert!(
        html.contains(
            "<div class=\"collapsible-block-content\"><ul>\n<li>item</li>\n</ul></div>"
        ),
        "{html}"
    );
}

#[test]
fn collapsible_same_line_numbered_list() {
    let html = render("[[collapsible]]# item[[/collapsible]]");
    assert!(
        html.contains(
            "<div class=\"collapsible-block-content\"><ol>\n<li>item</li>\n</ol></div>"
        ),
        "{html}"
    );
}

#[test]
fn collapsible_same_line_definition_list() {
    let html = render("[[collapsible]]: term : def[[/collapsible]]");
    assert!(
        html.contains("<dl>\n<dt>term</dt>\n<dd>def</dd>\n</dl>"),
        "{html}"
    );
}

#[test]
fn collapsible_same_line_list_continues_on_next_line() {
    let html = render("[[collapsible]]* item\n* item2[[/collapsible]]");
    assert!(
        html.contains("<ul>\n<li>item</li>\n<li>item2</li>\n</ul>"),
        "{html}"
    );
}

#[test]
fn collapsible_same_line_plain_text_stays_paragraph() {
    let html = render("[[collapsible]]Banana[[/collapsible]]");
    assert!(
        html.contains("<div class=\"collapsible-block-content\"><p>Banana</p></div>"),
        "{html}"
    );
}

#[test]
fn tab_same_line_bullet_list() {
    let html = render("[[tabview]]\n[[tab T1]]* item[[/tab]]\n[[/tabview]]");
    assert!(
        html.contains("<div id=\"wiki-tab-0-0\"><ul>\n<li>item</li>\n</ul></div>"),
        "{html}"
    );
}

#[test]
fn tab_same_line_definition_list() {
    let html = render("[[tabview]]\n[[tab T1]]: term : def[[/tab]]\n[[/tabview]]");
    assert!(
        html.contains("<dl>\n<dt>term</dt>\n<dd>def</dd>\n</dl>"),
        "{html}"
    );
}

#[test]
fn tab_same_line_plain_text_stays_paragraph() {
    let html = render("[[tabview]]\n[[tab T1]]Banana[[/tab]]\n[[/tabview]]");
    assert!(
        html.contains("<div id=\"wiki-tab-0-0\"><p>Banana</p></div>"),
        "{html}"
    );
}
