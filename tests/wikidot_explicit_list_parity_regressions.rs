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
        page: Cow::Borrowed("explicit-list-parity"),
        category: None,
        site: Cow::Borrowed("scp-wiki"),
        title: Cow::Borrowed("Explicit list parity"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("en"),
    };
    let (tree, _errors) = ftml::parse(&tokens, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn issue_2718_definition_lists_inside_and_adjacent_to_explicit_lists() {
    assert_eq!(
        render_wikidot("[[ul]]\n: term : def\n[[/ul]]"),
        "<ul>\n<li style=\"list-style: none\">: term : def</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a[[/li]]\n: term : def\n[[li]]b[[/li]]\n[[/ul]]"),
        "<ul>\n<li>a: term : def</li>\n<li>b</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n: term : def"),
        "<ul>\n<li>a</li>\n</ul>\n: term : def",
    );
    assert_eq!(
        render_wikidot(": term : [[ul]]\n: t2 : [[li]]a[[/li]]\n[[/ul]]"),
        "<dl>\n<dt>term</dt>\n<dd><ul>\n<li style=\"list-style: none\">: t2 :</li>\n<li>a</li>\n</ul></dd>\n</dl>\n",
    );
}

#[test]
fn issue_2719_explicit_lists_in_native_lists_and_paragraph_wrapping() {
    assert_eq!(
        render_wikidot("* [[ul]][[li]]a[[/li]][[/ul]]"),
        "<ul>\n<li>\n<ul>\n<li>a</li>\n</ul>\n</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot("[[ul]][[li]]a\n* b\nc[[/li]][[/ul]]"),
        "<ul>\n<li>a\n<ul>\n<li>b</li>\n</ul>\n\n<p>c</p>\n</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a\n----\nb[[/li]]\n[[/ul]]"),
        "<ul>\n<li>a<hr>\n<p>b</p>\n</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("lead[[ul]][[li]]a[[/li]][[/ul]]"),
        "<p>lead</p><ul>\n<li>a</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("lead\n[[ul]][[li]]a[[/li]][[/ul]]"),
        "<p>lead<br /></p><ul>\n<li>a</li>\n</ul><br />\n",
    );
}

#[test]
fn issue_2717_uppercase_unclosed_and_nested_same_kind_explicit_lists() {
    assert_eq!(
        render_wikidot("[[UL]][[li]]a[[/li]]"),
        "<p>[[UL]][[li]]a[[/li]]</p>",
    );
    assert_eq!(render_wikidot("[[UL]][[li]]a"), "<p>[[UL]][[li]]a</p>",);
    assert_eq!(render_wikidot("[[UL]]A[[ul]]B[[/ul]]"), "A[[ul]]B<br />\n",);
    assert_eq!(
        render_wikidot("[[ul]]A[[UL]]B[[/ul]]"),
        "<ul>\n<li style=\"list-style: none\">A[[UL]]B</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul]][[ul]][[li]]a[[/li]][[/ul]]"),
        "<ul>\n<li style=\"list-style: none\">[[ul]]</li>\n<li>a</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul]][[li]]a[[/li]]][[/ul]]"),
        "<ul>\n<li>a]</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul]][[li]]a[[UL]][[li]]b[[/li]][[/UL]][[/li]][[/ul]]"),
        "<ul>\n<li>a</li>\n<li>b</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul]][[ol]]A[[/ul]][[/ol]]"),
        "<ul>\n<li style=\"list-style: none; display: inline\">\n<ol>\n<li style=\"list-style: none\">A</li>\n</ol>\n</li>\n</ul><br />\n",
    );
}

#[test]
fn issue_2720_crossed_div_and_unclosed_uppercase_in_collapsible() {
    assert_eq!(
        render_wikidot("[[ul]][[div]][[li]]a[[/li]][[/ul]][[/div]]"),
        "<ul>\n<li style=\"list-style: none\">[[div]]</li>\n<li>a</li>\n</ul>\n[[/div]]",
    );
    let html = render_wikidot("[[collapsible]][[UL]][[li]]a[[/li]][[/collapsible]]");
    assert!(
        html.contains(
            "<div class=\"collapsible-block-content\"><p>[[UL]][[li]]a[[/li]]</p></div>"
        ),
        "unexpected collapsible HTML: {html}",
    );
}

#[test]
fn issue_2720_2_crossed_collapsible_ul_trailing_break() {
    let html_2 =
        render_wikidot("[[collapsible]][[ul]][[li]]a[[/collapsible]][[/li]][[/ul]]");
    assert!(
        html_2.ends_with("</div><br />\n") || html_2.ends_with("</div>\n<br />\n"),
        "2720-2 unexpected HTML: {html_2:?}",
    );
}

#[test]
fn issue_2720_3_crossed_ul_collapsible_literal_li() {
    let html_3 =
        render_wikidot("[[ul]][[collapsible]][[li]]a[[/ul]][[/li]][[/collapsible]]");
    assert!(
        html_3.contains("<div class=\"collapsible-block-content\"><p>[[li]]a</p></div>")
            && html_3.contains("[[/li]]"),
        "2720-3 unexpected HTML: {html_3:?}",
    );
}

#[test]
fn issue_2720_5_blockquote_li_inside_ul() {
    assert_eq!(
        render_wikidot("[[ul]]\n> [[li]]a[[/li]]\n[[/ul]]"),
        "<ul>\n<li style=\"list-style: none; display: inline\"><blockquote><ul>\n<li>a</li>\n</ul></blockquote></li>\n</ul><br />\n",
    );
}

#[test]
fn issue_2720_6_crossed_blockquote_ul_trailing_break() {
    assert_eq!(
        render_wikidot("> [[ul]][[li]]a\n> [[/li]][[li]]b\n[[/li]][[/ul]]"),
        "<blockquote><ul>\n<li>a<br /></li>\n<li>b</li>\n</ul></blockquote><br />\n",
    );
}
