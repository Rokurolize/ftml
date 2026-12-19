use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

fn page_info() -> PageInfo<'static> {
    PageInfo {
        page: Cow::Borrowed("refcorr365-crossed-tail"),
        category: None,
        site: Cow::Borrowed("scp-wiki"),
        title: Cow::Borrowed("Refcorr365 Crossed Tail"),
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
    ftml::preprocess_for_layout(&mut source, Layout::Wikidot);
    let tokenization = ftml::tokenize(&source);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn crossed_unscored_list_table_tail_closer_forms_paragraph() {
    let html = render(concat!(
        "[[div]]\n",
        "[[ul]][[li]]x[[/div]]\n",
        "|| Y ||\n",
        "[[/li]][[/ul]]\n",
        "[[/div]]\n",
        "\n",
        "[reader@example.org [[$pts$]]]",
    ));
    assert!(
        html.contains("<div><ul>\n<li>x</li>\n</ul></div>"),
        "html: {html}"
    );
    assert!(
        html.contains("</table><p>[[/div]]</p>"),
        "html: {html}"
    );
    assert!(
        html.contains("<p><span class=\"wiki-email\">"),
        "html: {html}"
    );
}

#[test]
fn crossed_scored_list_table_tail_closer_forms_paragraph() {
    let html = render(concat!(
        "[[div]]\n",
        "[[ol_]][[li]]x[[/div]]\n",
        "|| Y ||\n",
        "[[/li]][[/ol]]\n",
        "[[/div]]\n",
        "\n",
        "[reader@example.org [[$pts$]]]",
    ));
    assert!(
        html.contains("<div><ol>\n<li>x</li>\n</ol></div>"),
        "html: {html}"
    );
    assert!(
        html.contains("</table><p>[[/div]]</p>"),
        "html: {html}"
    );
    assert!(
        html.contains("<p><span class=\"wiki-email\">"),
        "html: {html}"
    );
}
