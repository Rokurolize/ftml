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
        rejected.contains("</p>\n<div class=\"error-block\">"),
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
fn iframe_policy_plans_paragraph_and_bold_wrappers() {
    let source = include_str!("../../../../../test/iframe/basic/input.ftml")
        .lines()
        .next()
        .unwrap();
    let allowed = "<iframe-approved></iframe-approved>";
    let bold = format!("**{source}**");
    const ERROR: &str =
        "<div class=\"error-block\">Sorry, no match for the embedded content.</div>";
    for (outcome, plain, formatted) in [
        (EmbedPolicyOutcome::NoMatch, ERROR, ERROR),
        (EmbedPolicyOutcome::Suppress, "", ""),
        (
            EmbedPolicyOutcome::AllowHtml(allowed.into()),
            "<p><iframe-approved></iframe-approved></p>",
            "<p><strong><iframe-approved></iframe-approved></strong></p>",
        ),
    ] {
        let policy = Policy {
            iframe_override: Some(outcome),
            ..Policy::default()
        };
        assert_eq!(render(source, Layout::Wikidot, &policy).body, plain);
        assert_eq!(render(&bold, Layout::Wikidot, &policy).body, formatted);
    }
}

#[test]
fn host_policy_resolves_a_bold_wrapped_embed_before_its_error_wrapper() {
    let source = "**[[embed]]\nfoo\n[[/embed]]**";
    for (outcome, expected) in [
        (EmbedPolicyOutcome::Suppress, ""),
        (
            EmbedPolicyOutcome::AllowHtml("<em>approved</em>".into()),
            "<strong><em>approved</em></strong>",
        ),
    ] {
        let policy = Policy {
            embed_candidate_override: Some(outcome),
            ..Policy::default()
        };
        assert_eq!(render(source, Layout::Wikidot, &policy).body, expected);
    }
}

#[test]
fn authored_error_class_keeps_wrapping_embeds_without_error_fallbacks() {
    let page = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = crate::tokenize(
        r#"[[embed]]<iframe src="https://example.test/"></iframe>[[/embed]]"#,
    );
    let (parsed, _) = crate::parse(&source, &page, &settings).into();
    let error_div = |embed| {
        let mut attributes = AttributeMap::new();
        attributes.insert("class", cow!("error-block"));
        Element::Container(Box::new(Container::new(
            ContainerType::Div,
            vec![Element::Embed(Box::new(embed))],
            attributes,
        )))
    };
    let tree = SyntaxTree {
        elements: vec![
            error_div(parsed.embeds()[0].to_owned()),
            error_div(Embed::Youtube {
                video_id: cow!("approved"),
            }),
        ],
        ..SyntaxTree::default()
    };
    let body = HtmlRender.render(&tree, &page, &settings).body;
    assert!(body.contains(r#"<div class="error-block"><iframe src="https://example.test/"></iframe></div>"#), "{body}");
    assert!(
        body.contains(r#"<div class="error-block"><div class="wj-embed">"#),
        "{body}"
    );
}

#[test]
fn default_host_policy_requires_approval_for_embed_srcdoc() {
    let source = r#"[[embed]]<iframe src="https://example.test/" srcdoc="unapproved"></iframe>[[/embed]]"#;
    let info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokens = crate::tokenize(source);
    let (tree, _) = crate::parse(&tokens, &info, &settings).into();
    let standalone = HtmlRender.render(&tree, &info, &settings).body;
    assert!(standalone.contains("srcdoc=\"unapproved\""), "{standalone}");
    let standalone = HtmlRender
        .render_with_user_info(&tree, &info, &settings, &Policy::default())
        .body;
    assert!(standalone.contains("srcdoc=\"unapproved\""), "{standalone}");
    assert_eq!(render(source, Layout::Wikidot, &Policy::default()).body, "");
    let approved = Policy {
        approve_embeds: true,
        ..Policy::default()
    };
    assert_eq!(
        render(source, Layout::Wikidot, &approved).body,
        "<p><embed-approved></embed-approved></p>"
    );
}

#[test]
fn legacy_iframe_embed_rejects_html_with_a_different_url() {
    let info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let frame: Element = serde_json::from_value(serde_json::json!({
        "element": "embed",
        "data": {"embed": "iframe", "data": {"url": "https://example.test/checked", "html": "<iframe src=\"https://example.test/unapproved\"></iframe>"}}
    })).unwrap();
    let tree = SyntaxTree {
        elements: vec![frame],
        ..SyntaxTree::default()
    };
    for policy in [
        Policy::default(),
        Policy {
            approve_embeds: true,
            ..Policy::default()
        },
    ] {
        let body = HtmlRender
            .render_with_handle(&tree, &info, &settings, &policy)
            .body;
        assert!(body.is_empty(), "{body}");
    }
}

#[test]
fn iframe_html_policy_preserves_block_index_and_native_frame_tails() {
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
fn embed_block_errors_preserve_preceding_breaks_and_keep_other_embeds() {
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
        body.contains("<p><audio-approved></audio-approved><br /></p>\n<div"),
        "{body}"
    );
    assert!(body.ends_with("</div><br />\nafter"), "{body}");
    let rejected =
        "[[embed]]<iframe src=\"https://example.test/error\"></iframe>[[/embed]]";
    for source in [
        format!("x {rejected} y\nmore"),
        format!("text\n{rejected} trailing"),
        format!("text\n{rejected}\nafter"),
        format!("{rejected} mid {rejected} end"),
    ] {
        let standalone = source.replace(rejected, "[[embed]]x[[/embed]]");
        assert_eq!(
            render(&source, Layout::Wikidot, &policy).body,
            render(&standalone, Layout::Wikidot, &Policy::default()).body
        );
    }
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
fn iframe_policy_preserves_anchor_and_inline_tails() {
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

#[test]
fn iframe_html_blocks_render_through_root_inline_heading_and_anchor_paths() {
    use crate::tree::{AnchorTarget, Heading, HeadingLevel};

    let html_block = || Element::Html {
        contents: Box::new(cow!("<b>inline</b>")),
        attributes: AttributeMap::new(),
        index: NonZeroUsize::new(1),
    };
    let iframe = || Element::Iframe {
        url: Box::new(cow!("https://example.test/frame")),
        attributes: AttributeMap::new(),
        source: None,
    };
    let info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let policy = Policy {
        html: true,
        ..Policy::default()
    };
    let tree = SyntaxTree {
        elements: vec![
            html_block(),
            Element::Container(Box::new(Container::new(
                ContainerType::Span,
                vec![html_block(), Element::Text(cow!("tail"))],
                AttributeMap::new(),
            ))),
            Element::Container(Box::new(Container::new(
                ContainerType::Header(Heading {
                    level: HeadingLevel::Two,
                    has_toc: false,
                }),
                vec![iframe()],
                AttributeMap::new(),
            ))),
            Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                vec![Element::Anchor {
                    target: Some(AnchorTarget::NewTab),
                    attributes: AttributeMap::new(),
                    elements: Box::new(vec![html_block(), Element::Text(cow!("tail"))]),
                }],
                AttributeMap::new(),
            ))),
        ],
        ..SyntaxTree::default()
    };

    let html = HtmlRender
        .render_with_handle(&tree, &info, &settings, &policy)
        .body;
    assert!(html.contains("/owned/html/1"), "{html}");
    assert!(html.contains("<h2><span><iframe"), "{html}");
    assert!(html.contains("target=\"_blank\""), "{html}");
    assert!(html.contains("tail"), "{html}");

    let default_tree = SyntaxTree {
        elements: vec![html_block()],
        ..SyntaxTree::default()
    };
    let default = HtmlRender.render(&default_tree, &info, &settings).body;
    assert!(default.contains("html-block-iframe"), "{default}");
}
