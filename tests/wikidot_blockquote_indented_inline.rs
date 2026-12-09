use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

fn render(source: &str) -> String {
    let page_info = PageInfo {
        page: Cow::Borrowed("blockquote-indented-inline"),
        category: None,
        site: Cow::Borrowed("syntax-differential"),
        title: Cow::Borrowed("Blockquote indented inline"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("en"),
    };
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = source.to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokenization = ftml::tokenize(&source);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn demoted_indented_row_keeps_link_markup() {
    let html = render(">  * [https://example.com a (b)]");
    assert!(
        html.contains(r#"<a href="https://example.com">a (b)</a>"#),
        "{html}"
    );
    assert!(!html.contains("[https://example.com"), "{html}");
    assert!(html.contains("* "), "{html}");
}

#[test]
fn demoted_indented_row_keeps_bold_markup() {
    let html = render(">  * **bold** tail");
    assert!(html.contains("<strong>bold</strong>"), "{html}");
    assert!(html.contains("* "), "{html}");
}

#[test]
fn demoted_indented_plain_rows_stay_literal() {
    let html = render(">  * Banana\n> * Apple");
    assert!(html.contains("* Banana"), "{html}");
    assert!(html.contains("<li>Apple</li>"), "{html}");
    let after_text = render("> foo\n>  * item");
    assert!(after_text.contains("* item"), "{after_text}");
}
