use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

fn page_info() -> PageInfo<'static> {
    PageInfo {
        page: Cow::Borrowed("embedvideo-evidence"),
        category: Some(Cow::Borrowed("test")),
        site: Cow::Borrowed("scp-wiki"),
        title: Cow::Borrowed("EmbedVideo evidence"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("en"),
    }
}

fn render(source: &str, layout: Layout) -> String {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
    let mut source = source.to_owned();
    ftml::preprocess_for_layout(&mut source, layout);
    let tokenization = ftml::tokenize(&source);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn wikidot_embedvideo_uses_the_embed_pipeline() {
    assert_eq!(
        render(
            "[[embedvideo]]<iframe src=\"https://example.com\"></iframe>[[/embedvideo]]",
            Layout::Wikidot,
        ),
        "<p><iframe src=\"https://example.com\"></iframe></p>",
    );
    assert_eq!(
        render("[[embedvideo]]plain[[/embedvideo]]", Layout::Wikidot),
        "<div class=\"error-block\">Sorry, no match for the embedded content.</div>",
    );
}

#[test]
fn wikidot_embed_family_cross_closes() {
    for (open, close) in [
        ("embedvideo", "embed"),
        ("embedvideo", "embedaudio"),
        ("embedvideo", "embedvideo"),
        ("embed", "embedvideo"),
        ("embedaudio", "embedvideo"),
    ] {
        let source = format!(
            "[[{open}]]<iframe src=\"https://example.com\"></iframe>[[/{close}]]"
        );
        assert_eq!(
            render(&source, Layout::Wikidot),
            "<p><iframe src=\"https://example.com\"></iframe></p>",
            "{source}",
        );
    }
}

#[test]
fn wikidot_embedvideo_case_and_lines_are_accepted() {
    assert_eq!(
        render(
            "[[EMBEDVIDEO]]\n<iframe src=\"https://example.com\"></iframe>\n[[/EmBeD]]",
            Layout::Wikidot,
        ),
        "<p><iframe src=\"https://example.com\"></iframe></p>",
    );
}

#[test]
fn wikidot_embedvideo_drops_discarded_controls_from_src() {
    assert_eq!(
        render(
            "[[embedvideo]]\n<iframe src=\"https:\u{000c}\u{000c}//www.youtube.com/embed/BkO3d-d3ZSQ\"></iframe>\n[[/embedvideo]]",
            Layout::Wikidot,
        ),
        "<p><iframe src=\"https://www.youtube.com/embed/BkO3d-d3ZSQ\"></iframe></p>",
    );
}

#[test]
fn wikidot_embedvideo_rejects_head_arguments_and_unclosed_blocks() {
    assert_eq!(
        render(
            "[[embedvideo width=\"640\"]]<iframe src=\"https://example.com\"></iframe>[[/embedvideo]]",
            Layout::Wikidot,
        ),
        "<p>[[embedvideo width=&quot;640&quot;]]&lt;iframe src=&quot;<a href=\"https://example.com\">https://example.com</a>&quot;&gt;&lt;/iframe&gt;[[/embedvideo]]</p>",
    );
    assert_eq!(
        render("[[embedvideo]]\nX", Layout::Wikidot),
        "<p>[[embedvideo]]<br />\nX</p>",
    );
}

#[test]
fn wikijump_layout_still_rejects_embedvideo() {
    assert_eq!(
        render("[[embedvideo]]X[[/embedvideo]]", Layout::Wikijump),
        "<p>[[embedvideo]]X[[/embedvideo]]</p>",
    );
}
