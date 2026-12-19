use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

fn page_info() -> PageInfo<'static> {
    PageInfo {
        page: Cow::Borrowed("syntax-differential"),
        category: None,
        site: Cow::Borrowed("scp-wiki"),
        title: Cow::Borrowed("Div crossed list prose tail"),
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
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokens = ftml::tokenize(&source);
    let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn crossed_div_list_close_followed_by_prose_keeps_continuation_item() {
    let source = "[[div]]\n[[ul]][[li]][[div]]lead[[/div]][[/li]][[li]]two[[/li]][[/ul]]\nprose between\n[[/div]]\n\npost\n";
    let body = render_wikidot(source);
    assert!(
        body.contains("<li>two</li>"),
        "continuation item must survive as a list item: {body}"
    );
    assert!(
        body.contains("prose between"),
        "prose after the list close must survive: {body}"
    );
}

#[test]
fn crossed_div_list_close_with_tail_text_folds_tail_into_last_item() {
    let source = "[[div]]\n[[ul]][[li]][[div]]lead[[/div]][[/li]][[li]]two[[/li]] tail [[/ul]]\n[[/div]]\n\npost\n";
    let body = render_wikidot(source);
    let two = body.find("two").expect("continuation item text present");
    let tail = body.find("tail").expect("tail text present");
    assert!(
        two < tail,
        "tail text must stay with the continuation list: {body}"
    );
}

#[test]
fn crossed_div_tabbed_item_after_siblings_keeps_source_order() {
    let source = "[[div]]\n[[ul]][[li]][[div]]lead[[/div]][[/li]][[li]]two[[/li]][[li\tclass=\"marked\"]]three[[/li]][[li]]four[[/li]][[/ul]]\n[[/div]]\n\npost\n";
    let body = render_wikidot(source);
    let three = body.find("three").expect("tabbed item text present");
    let four = body.find("four").expect("later sibling text present");
    assert!(
        three < four,
        "tabbed item text must not be reordered after the later sibling: {body}"
    );
}

#[test]
fn crossed_div_attributed_item_after_siblings_keeps_source_order() {
    let source = "[[div]]\n[[ul]][[li]][[div]]lead[[/div]][[/li]][[li]]two[[/li]][[li class=\"marked\"]]three[[/li]][[li]]four[[/li]][[/ul]]\n[[/div]]\n\npost\n";
    let body = render_wikidot(source);
    let three = body.find("three").expect("attributed item text present");
    let four = body.find("four").expect("later sibling text present");
    assert!(
        three < four,
        "attributed item text must not be reordered after the later sibling: {body}"
    );
}
