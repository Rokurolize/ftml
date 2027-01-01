use super::*;
use crate::tree::{AttributeMap, Container, ContainerType, Element, SourceSha256};

#[test]
fn embed_policy_preserves_kind_and_fails_closed_at_paragraph_seams() {
    let source = concat!(
        "A [[embedaudio]]<iframe src=\"javascript:void(0)\"></iframe>[[/embedaudio]] B\n\n",
        "[[embedvideo]]\n<iframe src=\"vbscript:void(0)\"></iframe>\n[[/embedvideo]]\n\n",
        "[[embed]]<iframe src=\"https://example.test/\"></iframe>[[/embed]]",
    );
    let standalone = render(source, Layout::Wikidot, &Policy::default()).body;
    assert!(!standalone.contains("script:"), "{standalone}");
    assert!(standalone.contains("<p>A  B</p>"), "{standalone}");

    let policy = Policy {
        approve_embeds: true,
        ..Policy::default()
    };
    let custom = render(source, Layout::Wikidot, &policy).body;
    for tag in ["audio-approved", "video-approved", "embed-approved"] {
        assert_eq!(custom.matches(&format!("<{tag}>")).count(), 1, "{custom}");
    }

    let rejected = render(concat!(
        "before [[embed]]<iframe src=\"https://example.test/error\"></iframe>[[/embed]] after\n\n",
        "**before [[embed]]<iframe src=\"https://example.test/error\"></iframe>[[/embed]] after**\n\n",
        "[[embed]]<iframe src=\"https://example.test/suppress\"></iframe>[[/embed]]",
    ), Layout::Wikidot, &policy).body;
    assert!(
        rejected.contains("</p><div class=\"error-block\">"),
        "{rejected}"
    );
    assert!(
        rejected.contains("<strong>before <span class=\"error-inline\">"),
        "{rejected}"
    );
    assert!(!rejected.contains("suppress"), "{rejected}");
    assert!(!rejected.contains("<p></p>"), "{rejected}");
}

#[test]
fn html_policy_preserves_block_index_and_native_frame_tails() {
    let source = concat!(
        "[[html]]\n<x>&\n[[/html]]\n",
        "[[html]]\n<x>&\n[[/html]]\n",
        "[[html class=\"local\"]]\n<x>&\n[[/html]]\n",
        "[[html]]\nFourth\n[[/html]]\n",
        "[[html]]\nFifth\n[[/html]]",
    );
    let policy = Policy {
        html: true,
        ..Policy::default()
    };
    for layout in [Layout::Wikidot, Layout::Wikijump] {
        let html = render(source, layout, &policy).body;
        assert!(html.contains("src=\"/owned/html/1?a=1&amp;b=2\""), "{html}");
        assert!(html.contains("<iframe src=\"/direct\" src=\"/second&amp;third\" allowfullscreen title=\"a&quot;b\"></iframe>"), "{html}");
        assert!(html.contains("<iframe sandbox=\"\" srcdoc=\""), "{html}");
        assert!(html.contains("&lt;x&gt;&amp;"), "{html}");
        assert!(html.contains("<iframe allowfullscreen></iframe>"), "{html}");
        assert_eq!(html.matches("<iframe").count(), 4, "{html}");
    }

    let iframe_source = "[[iframe javAScript:void(0) width=\"420\"]]";
    let default = render(iframe_source, Layout::Wikidot, &Policy::default()).body;
    assert!(!default.contains("<iframe"), "{default}");
    let custom = render(
        iframe_source,
        Layout::Wikidot,
        &Policy {
            approve_iframe: true,
            ..Policy::default()
        },
    )
    .body;
    assert!(custom.contains("<iframe-approved>"), "{custom}");
}

fn legacy_paragraph(elements: Vec<Element<'static>>) -> Element<'static> {
    Element::Container(Box::new(Container::new(
        ContainerType::Paragraph,
        elements,
        AttributeMap::new(),
    )))
}

#[test]
fn legacy_serialized_resource_nodes_keep_safe_fallbacks() {
    let source = "[[embedvideo]]payload[[/embedvideo]]";
    let video = serde_json::from_value(serde_json::json!({
        "source": source,
        "payload": "payload",
        "source-sha256": SourceSha256::digest(source).to_hex(),
    }))
    .unwrap();
    let tree = SyntaxTree {
        elements: vec![
            legacy_paragraph(vec![Element::Embed(Box::new(Embed::Iframe {
                url: cow!(""),
                html: cow!(""),
            }))]),
            legacy_paragraph(vec![Element::Embed(Box::new(Embed::Iframe {
                url: cow!("https://example.test/"),
                html: cow!("<iframe src=\"https://example.test/\"></iframe>"),
            }))]),
            Element::Embed(Box::new(Embed::Iframe {
                url: cow!("https://example.test/"),
                html: cow!("<iframe src=\"vbscript:void(0)\"></iframe>"),
            })),
            Element::Iframe {
                url: Box::new(cow!("vbscript:void(0)")),
                attributes: AttributeMap::new(),
                source: None,
            },
            Element::EmbedVideo(Box::new(video)),
            legacy_paragraph(vec![Element::Embed(Box::new(Embed::Youtube {
                video_id: cow!("approved"),
            }))]),
        ],
        ..SyntaxTree::default()
    };
    let info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let body = HtmlRender.render(&tree, &info, &settings).body;
    assert!(
        body.contains("<iframe src=\"https://example.test/\"></iframe>"),
        "{body}"
    );
    assert!(body.contains("youtube.com"), "{body}");
    assert!(
        !body.contains("vbscript:") && !body.contains("<p></p>"),
        "{body}"
    );
    assert!(
        tree.resources()
            .iter()
            .any(|resource| matches!(resource, ResourceRef::EmbedVideo(_)))
    );

    let policy = Policy {
        approve_embeds: true,
        ..Policy::default()
    };
    let output = HtmlRender.render_with_handle(&tree, &info, &settings, &policy);
    assert!(output.resource_requirements.is_empty());
    assert!(
        output.body.contains("class=\"error-block\""),
        "{}",
        output.body
    );
    assert!(!output.body.contains("youtube.com"), "{}", output.body);
}

#[test]
fn embed_block_errors_trim_adjacent_breaks_and_keep_other_embeds() {
    let source = concat!(
        "[[embedaudio]]<iframe src=\"https://example.test/keep\"></iframe>[[/embedaudio]]\n",
        "[[embed]]<iframe src=\"https://example.test/error\"></iframe>[[/embed]]\n",
        "after",
    );
    let policy = Policy {
        approve_embeds: true,
        ..Policy::default()
    };
    let body = render(source, Layout::Wikidot, &policy).body;
    assert!(
        body.contains("<p><audio-approved></audio-approved></p><div"),
        "{body}"
    );
    assert!(body.ends_with("</div><p>after</p>"), "{body}");
    let tokens = crate::tokenize(
        "[[embedaudio]]<iframe src=\"vbscript:void(0)\"></iframe>[[/embedaudio]]",
    );
    let (tree, _) = crate::parse(
        &tokens,
        &PageInfo::dummy(),
        &WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot),
    )
    .into();
    let embeds = tree.embeds();
    assert_eq!(embeds[0].name(), "EmbedAudio");
    assert_eq!(embeds[0].direct_url(), "");
}

#[test]
fn frame_policy_preserves_anchor_and_inline_tails() {
    let policy = Policy {
        html: true,
        approve_iframe: true,
        ..Policy::default()
    };
    let info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = "[[iframe https://example.test/ width=\"420\"]]";
    let tokens = crate::tokenize(source);
    let (parsed, _) = crate::parse(&tokens, &info, &settings).into();
    let iframe = parsed
        .resources()
        .into_iter()
        .find_map(|resource| match resource {
            ResourceRef::Iframe {
                url,
                source,
                attributes,
            } => Some(Element::Iframe {
                url: Box::new(url.to_owned().into()),
                source: source.map(|source| Box::new(source.to_owned().into())),
                attributes: attributes.to_owned(),
            }),
            _ => None,
        })
        .unwrap();
    let frames = SyntaxTree {
        elements: vec![
            legacy_paragraph(vec![Element::Anchor {
                target: None,
                attributes: AttributeMap::new(),
                elements: Box::new(vec![iframe.clone()]),
            }]),
            legacy_paragraph(vec![Element::Container(Box::new(Container::new(
                ContainerType::Span,
                vec![iframe, Element::LineBreak],
                AttributeMap::new(),
            )))]),
        ],
        ..SyntaxTree::default()
    };
    let html = HtmlRender
        .render_with_handle(&frames, &info, &settings, &policy)
        .body;
    assert_eq!(html.matches("<iframe-approved>").count(), 2, "{html}");
    assert!(html.contains("<br />"), "{html}");

    let html = render(
        "[[a href=\"/a\"]]\npre\n[[html]]blocked html[[/html]]\npost[[/a]]",
        Layout::Wikidot,
        &policy,
    )
    .body;
    assert!(html.contains("pre") && html.contains("post"), "{html}");
    assert!(
        !html.contains("<iframe") && !html.contains("blocked html"),
        "{html}"
    );
}
