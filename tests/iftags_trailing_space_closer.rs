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
        title: Cow::Borrowed("Iftags trailing space closer"),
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
fn hidden_iftags_trailing_space_closers_keep_line_breaks() {
    let spaced = "[[iftags +x]]\nbody\n[[/iftags]] ";
    let bare = "[[iftags +x]]\nbody\n[[/iftags]]";
    let cases: Vec<(&str, String, &str)> = vec![
        (
            "successive-hidden-gates-trailing-space-closers",
            "**Keywords:** alpha; beta\n[[iftags +contagion]]\ncontagion; \n[[/iftags]] \n[[iftags +fungus]]\nfungus; \n[[/iftags]] \n[[iftags +fungal]]\nfungal; \n[[/iftags]]\n[[iftags +biohazard;]]\nbiohazard; \n[[/iftags]]\n\n------\nnext".to_owned(),
            "<p><strong>Keywords:</strong> alpha; beta<br />\n<br /></p><hr><p>next</p>",
        ),
        (
            "spaced-closer-text-follows",
            format!("a\n{spaced}\nb\n"),
            "<p>a<br />\n<br />\nb</p>",
        ),
        (
            "bare-closer-text-follows",
            format!("a\n{bare}\nb\n"),
            "<p>a</p><p>b</p>",
        ),
        (
            "spaced-closer-blank-follows",
            format!("a\n{spaced}\n\n------\nnext"),
            "<p>a<br /></p><hr><p>next</p>",
        ),
        (
            "spaced-closer-eof",
            format!("a\n{spaced}\n"),
            "<p>a<br /></p>",
        ),
        ("spaced-closer-no-newline-eof", format!("a\n{spaced}"), "<p>a<br /></p>"),
        (
            "two-spaced-closers-text-follows",
            format!("a\n{spaced}\n{spaced}\nb\n"),
            "<p>a<br />\n<br />\n<br />\nb</p>",
        ),
        (
            "spaced-then-bare-text-follows",
            format!("a\n{spaced}\n{bare}\nb\n"),
            "<p>a<br /></p><p>b</p>",
        ),
        (
            "bare-then-spaced-text-follows",
            format!("a\n{bare}\n{spaced}\nb\n"),
            "<p>a</p><p><br />\nb</p>",
        ),
        (
            "spaced-closer-at-start-text-follows",
            format!("{spaced}\nb\n"),
            "<p><br />\nb</p>",
        ),
        (
            "spaced-closer-blank-line-text-follows",
            format!("a\n{spaced}\n\nb\n"),
            "<p>a<br /></p><p>b</p>",
        ),
        (
            "tab-after-closer-text-follows",
            "a\n[[iftags +x]]\nbody\n[[/iftags]]\t\nb\n".to_owned(),
            "<p>a<br />\n<br />\nb</p>",
        ),
    ];
    let mut failures = Vec::new();
    for (name, source, expected) in cases {
        let actual = render_wikidot(&source);
        if actual != expected {
            failures.push(format!("{name}: actual={actual:?} expected={expected:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
