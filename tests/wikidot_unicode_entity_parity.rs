use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

fn render_wikidot(source: &str) -> String {
    let page_info = PageInfo {
        page: Cow::Borrowed("unicode-entity-parity"),
        category: Some(Cow::Borrowed("test")),
        site: Cow::Borrowed("coverage"),
        title: Cow::Borrowed("Unicode Entity Parity"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("en"),
    };
    let mut text = source.to_string();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    ftml::preprocess_for_layout(&mut text, settings.layout);
    let tokens = ftml::tokenize(&text);
    let (tree, _errors) = ftml::parse(&tokens, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn issue_2729_literal_fffd_parity() {
    assert_eq!(
        render_wikidot("https://example.com/a\u{fffd}b"),
        "<p><a href=\"https://example.com/a%EF%BF%BDb\">https://example.com/a\u{fffd}b</a></p>"
    );
    assert_eq!(
        render_wikidot("[https://example.com/a\u{fffd}b Label\u{fffd}X]"),
        "<p><a href=\"https://example.com/a%EF%BF%BDb\">Label\u{fffd}X</a></p>"
    );
    assert_eq!(
        render_wikidot("[[[page\u{fffd}name | label\u{fffd}text]]]"),
        "<p><a href=\"/page-name\">label\u{fffd}text</a></p>"
    );
    assert_eq!(
        render_wikidot(
            "[[image https://example.com/a\u{fffd}b.png alt=\"alt\u{fffd}x\"]]"
        ),
        "<img src=\"https://example.com/a%EF%BF%BDb.png\" alt=\"alt\u{fffd}x\" class=\"image\">"
    );
    assert_eq!(
        render_wikidot("[[# anc\u{fffd}x]]"),
        "<p>[<a href=\"javascript:;\">anc\u{fffd}x</a>]</p>"
    );
    assert_eq!(
        render_wikidot("[[a href=\"https://example.com/\u{fffd}\"]]x\u{fffd}y[[/a]]"),
        "<p><a href=\"https://example.com/%EF%BF%BD\">xy</a></p>"
    );
    assert_eq!(
        render_wikidot(
            "See ((bibcite a\u{fffd}b)).\n\n[[bibliography]]\n: a\u{fffd}b : Entry A.\n[[/bibliography]]"
        ),
        "<p>See ((bibcite ab)).</p><div class=\"bibitems\"><div class=\"title\">Bibliography</div>\n: ab : Entry A.</div>"
    );
}

#[test]
fn issue_2730_c0_controls_and_del_parity() {
    assert_eq!(
        render_wikidot("https://example.com/a\x7fb"),
        "<p><a href=\"https://example.com/a%7Fb\">https://example.com/a\x7fb</a></p>"
    );
    assert_eq!(
        render_wikidot("[https://example.com/a\x0bb Label\x0bX]"),
        "<p><a href=\"https://example.com/ab\">LabelX</a></p>"
    );
    assert_eq!(
        render_wikidot("[https://example.com/a\x0cb Label\x0cX]"),
        "<p><a href=\"https://example.com/ab\">LabelX</a></p>"
    );
    assert_eq!(
        render_wikidot("[https://example.com/a\x7fb Label\x7fX]"),
        "<p><a href=\"https://example.com/a%7Fb\">Label\x7fX</a></p>"
    );
    assert_eq!(
        render_wikidot("[[image https://example.com/a\x7fb.png alt=\"alt\x7fx\"]]"),
        "<img src=\"https://example.com/a%7Fb.png\" alt=\"alt\x7fx\" class=\"image\">"
    );
    for ctrl in ['\x01', '\x0b', '\x0c', '\x1f'] {
        assert_eq!(
            render_wikidot(&format!("[[# anc{ctrl}x]]")),
            "<p>[<a href=\"javascript:;\">ancx</a>]</p>"
        );
    }
}

#[test]
fn issue_2732_entity_encoding_parity() {
    assert_eq!(
        render_wikidot("+ 見出し「テスト」— 100% & <tag>"),
        "<h1 id=\"toc0\"><span>見出し「テスト」— 100% &amp; &lt;tag&gt;</span></h1>"
    );
    assert_eq!(render_wikidot("a--b"), "<p>a&#8212;b</p>");
    assert_eq!(render_wikidot("a\u{a0}b"), "<p>a&nbsp;b</p>");
    assert_eq!(
        render_wikidot("1 000 and 12 kg"),
        "<p>1&#160;000 and 12&#160;kg</p>"
    );
    assert_eq!(
        render_wikidot(
            "[[image https://example.com/x.png alt=\"it's\" title=\"a 'b'\" style=\"font-family: 'sans'\"]]"
        ),
        "<img src=\"https://example.com/x.png\" title=\"a 'b'\" style=\"font-family: 'sans'\" alt=\"it's\" class=\"image\">"
    );
}
