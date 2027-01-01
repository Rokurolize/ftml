use super::*;
use crate::tree::{AttributeMap, ColorElement, Container, ContainerType, Element};

fn paragraph(elements: Vec<Element<'static>>) -> Element<'static> {
    Element::Container(Box::new(Container::new(
        ContainerType::Paragraph,
        elements,
        AttributeMap::new(),
    )))
}

#[test]
fn resource_disposition_preserves_mixed_inline_content() {
    let frame = Element::Iframe {
        url: Box::new(cow!("https://example.test/")),
        attributes: AttributeMap::new(),
        source: None,
    };
    let color = |elements| {
        Element::Color(Box::new(ColorElement {
            color: cow!("red"),
            background: false,
            attributes: AttributeMap::new(),
            elements,
        }))
    };
    let mixed = || vec![text!("pre"), frame.clone(), text!("post")];
    let anchor = |elements| Element::Anchor {
        target: None,
        attributes: AttributeMap::new(),
        elements: Box::new(elements),
    };
    let tree = SyntaxTree {
        elements: vec![
            paragraph(vec![anchor(mixed())]),
            paragraph(vec![color(mixed())]),
            paragraph(vec![color(vec![frame.clone()])]),
            color(vec![frame.clone()]),
            anchor(vec![frame]),
        ],
        ..SyntaxTree::default()
    };
    let info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render_tree = |outcome| {
        HtmlRender
            .render_with_handle(
                &tree,
                &info,
                &settings,
                &Policy {
                    iframe_override: Some(outcome),
                    ..Policy::default()
                },
            )
            .body
    };
    let error =
        "<span class=\"error-inline\">Sorry, no match for the embedded content.</span>";
    assert_eq!(
        render_tree(EmbedPolicyOutcome::NoMatch),
        format!(
            "<p><a href=\"\">pre{error}post</a></p><p><span style=\"color: red\">pre{error}post</span></p><p><span style=\"color: red\">{error}</span></p><span style=\"color: red\">{error}</span><a href=\"\">{error}</a>"
        ),
    );
    assert_eq!(
        render_tree(EmbedPolicyOutcome::Suppress),
        "<p><a href=\"\">prepost</a></p><p><span style=\"color: red\">prepost</span></p>",
    );
}

#[test]
fn suppressed_standalone_embed_rejoins_its_inline_run() {
    let policy = Policy {
        embed_candidate_override: Some(EmbedPolicyOutcome::Suppress),
        ..Policy::default()
    };
    for (source, expected) in [
        ("x [[embed]]z[[/embed]] y", "<p>x  y</p>"),
        ("前[[embed]]z[[/embed]]後", "<p>前後</p>"),
        ("text\n[[embed]]z[[/embed]]", "<p>text<br /></p>"),
        (
            "text\n[[embed]]z[[/embed]]\nnext",
            "<p>text<br />\n<br />\nnext</p>",
        ),
        (
            "text\n\n[[embed]]z[[/embed]] next",
            "<p>text</p><p>next</p>",
        ),
        (
            "[[embed]]z[[/embed]] next\n\nafter",
            "<p>next</p><p>after</p>",
        ),
        (
            "[[embed]]a[[/embed]] mid [[embed]]b[[/embed]] end",
            "<p>mid  end</p>",
        ),
        (
            "x [[embed]]a[[/embed]] [[embed]]b[[/embed]] y",
            "<p>x   y</p>",
        ),
        (
            "x\n\n[[embed]]a[[/embed]] [[embed]]b[[/embed]] y",
            "<p>x</p><p>y</p>",
        ),
        (
            "x\n\n[[embed]]a[[/embed]] [[embed]]b[[/embed]] [[embed]]c[[/embed]] y",
            "<p>x</p><p>y</p>",
        ),
        ("[[embed]]z[[/embed]]", ""),
    ] {
        assert_eq!(
            render(source, Layout::Wikidot, &policy).body,
            expected,
            "{source:?}"
        );
    }
}

#[test]
fn suppression_preserves_the_layout_of_neighboring_embed_errors() {
    let policy = Policy {
        approve_embeds: true,
        ..Policy::default()
    };
    let error =
        "<div class=\"error-block\">Sorry, no match for the embedded content.</div>";
    for (source, expected) in [
        (
            "x [[embed]]suppress[[/embed]] part [[embed]]reject[[/embed]] end",
            format!("<p>x  part</p>\n{error}\nend"),
        ),
        (
            "x [[embed]]reject[[/embed]] part [[embed]]suppress[[/embed]] end",
            format!("<p>x</p>\n{error}\npart  end"),
        ),
    ] {
        assert_eq!(
            render(source, Layout::Wikidot, &policy).body,
            expected,
            "{source:?}"
        );
    }
}

#[test]
fn wikijump_does_not_render_a_suppressed_cached_error_wrapper() {
    let info = PageInfo::dummy();
    let legacy = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let modern = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let tokens = crate::tokenize("**[[embed]]\nfoo\n[[/embed]]**");
    let (tree, _) = crate::parse(&tokens, &info, &legacy).into();
    let cached: SyntaxTree =
        serde_json::from_value(serde_json::to_value(&tree).unwrap()).unwrap();
    let policy = Policy {
        embed_candidate_override: Some(EmbedPolicyOutcome::Suppress),
        ..Policy::default()
    };
    assert_eq!(
        HtmlRender
            .render_with_handle(&cached, &info, &modern, &policy)
            .body,
        ""
    );
}

#[test]
fn suppressed_standalone_embed_keeps_following_inline_iframe_in_paragraph() {
    let suppressed = Policy {
        embed_candidate_override: Some(EmbedPolicyOutcome::Suppress),
        ..Policy::default()
    };
    let suppressed_and_rejected = Policy {
        embed_candidate_override: Some(EmbedPolicyOutcome::Suppress),
        iframe_override: Some(EmbedPolicyOutcome::NoMatch),
        ..Policy::default()
    };
    let standalone = "x [[embed]]z[[/embed]] before [[iframe https://example.test/ width=\"1\"]] after";
    let suppressed_inline = "x [[embed]]<iframe src=\"javascript:alert(1)\"></iframe>[[/embed]] before [[iframe https://example.test/ width=\"1\"]] after";
    let expected_standalone_default = concat!(
        "<p>x  before",
        "<iframe src=\"https://example.test/\" align=\"\" frameborder=\"\" height=\"\" scrolling=\"\" width=\"1\" class=\"\" style=\"\"></iframe>",
        " after</p>",
    );
    let expected_inline_default = concat!(
        "<p>x  before ",
        "<iframe src=\"https://example.test/\" align=\"\" frameborder=\"\" height=\"\" scrolling=\"\" width=\"1\" class=\"\" style=\"\"></iframe>",
        " after</p>",
    );
    let expected_rejected = concat!(
        "<p>x  before</p>\n",
        "<div class=\"error-block\">Sorry, no match for the embedded content.</div>\n",
        "after",
    );
    assert_eq!(
        render(standalone, Layout::Wikidot, &suppressed).body,
        expected_standalone_default,
    );
    assert_eq!(
        render(suppressed_inline, Layout::Wikidot, &suppressed).body,
        expected_inline_default,
    );
    assert_eq!(
        render(standalone, Layout::Wikidot, &suppressed_and_rejected).body,
        expected_rejected,
    );
    assert_eq!(
        render(suppressed_inline, Layout::Wikidot, &suppressed_and_rejected).body,
        expected_rejected,
    );

    let approved = Policy {
        approve_embeds: true,
        ..Policy::default()
    };
    let approved_standalone = "x [[embed]]suppress[[/embed]] before [[embed]]<iframe src=\"https://example.test/\"></iframe>[[/embed]] after";
    assert_eq!(
        render(approved_standalone, Layout::Wikidot, &approved).body,
        "<p>x  before<embed-approved></embed-approved> after</p>",
    );

    let multiline_block = "x [[embed]]z[[/embed]] before [[embed]]\n<iframe src=\"javascript:alert(1)\"></iframe>\n[[/embed]] after";
    let multiline_inline_ref = "x [[embed]]<iframe src=\"javascript:alert(1)\"></iframe>[[/embed]] before [[embed]]\n<iframe src=\"javascript:alert(1)\"></iframe>\n[[/embed]] after";
    assert_eq!(
        render(multiline_block, Layout::Wikidot, &suppressed).body,
        render(multiline_inline_ref, Layout::Wikidot, &suppressed).body,
    );
    let multiline_error_inline = "x [[embed]]\nz\n[[/embed]] y";
    let multiline_error_ref =
        "x [[embed]]\n<iframe src=\"javascript:alert(1)\"></iframe>\n[[/embed]] y";
    assert_eq!(
        render(multiline_error_inline, Layout::Wikidot, &suppressed).body,
        render(multiline_error_ref, Layout::Wikidot, &suppressed).body,
    );
    let multiline_error_newline = "x\n[[embed]]\nz\n[[/embed]]\ny";
    let multiline_error_newline_ref =
        "x\n[[embed]]\n<iframe src=\"javascript:alert(1)\"></iframe>\n[[/embed]]\ny";
    assert_eq!(
        render(multiline_error_newline, Layout::Wikidot, &suppressed).body,
        render(multiline_error_newline_ref, Layout::Wikidot, &suppressed).body,
    );
}

#[test]
fn nested_inline_containers_plan_resources_linearly() {
    let frame = Element::Iframe {
        url: Box::new(cow!("https://example.test/")),
        attributes: AttributeMap::new(),
        source: None,
    };
    let mut nested = text!("x");
    for _ in 0..200 {
        nested = Element::Container(Box::new(Container::new(
            ContainerType::Bold,
            vec![nested],
            AttributeMap::new(),
        )));
    }
    let info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let plain_tree = SyntaxTree {
        elements: vec![paragraph(vec![nested.clone()])],
        ..SyntaxTree::default()
    };
    let trailing_frame_tree = SyntaxTree {
        elements: vec![paragraph(vec![nested, frame.clone()])],
        ..SyntaxTree::default()
    };
    let mut nested_frame = frame;
    for _ in 0..200 {
        nested_frame = Element::Container(Box::new(Container::new(
            ContainerType::Bold,
            vec![nested_frame],
            AttributeMap::new(),
        )));
    }
    let nested_frame_tree = SyntaxTree {
        elements: vec![paragraph(vec![nested_frame])],
        ..SyntaxTree::default()
    };
    for (tree, policy, expected_prefix, expected_suffix) in [
        (
            &plain_tree,
            Policy::default(),
            "<p><strong>",
            "</strong></p>",
        ),
        (
            &trailing_frame_tree,
            Policy::default(),
            "<p><strong>",
            "</iframe></p>",
        ),
        (
            &nested_frame_tree,
            Policy::default(),
            "<p><strong>",
            "</strong></p>",
        ),
        (
            &nested_frame_tree,
            Policy {
                iframe_override: Some(EmbedPolicyOutcome::Suppress),
                ..Policy::default()
            },
            "",
            "",
        ),
        (
            &nested_frame_tree,
            Policy {
                iframe_override: Some(EmbedPolicyOutcome::NoMatch),
                ..Policy::default()
            },
            "<div class=\"error-block\">",
            "</div>",
        ),
    ] {
        crate::reset_work();
        crate::work::observe_input(200);
        let html = HtmlRender
            .render_with_handle(tree, &info, &settings, &policy)
            .body;
        if expected_prefix.is_empty() {
            assert!(html.is_empty(), "{html}");
        } else {
            assert!(html.starts_with(expected_prefix), "{html}");
            if expected_prefix.starts_with("<p>") {
                assert!(
                    html.contains(">x</strong>") || html.contains("<iframe"),
                    "{html}"
                );
            }
            assert!(html.ends_with(expected_suffix), "{html}");
        }
        assert!(
            crate::work_within_linear_bound(64, 4096),
            "work {} exceeded linear bound for {} input units",
            crate::work_units(),
            crate::input_bytes(),
        );
    }
}

#[test]
fn non_inline_subtree_inside_paragraph_still_enforces_iframe_policy() {
    use crate::tree::PartialElement;

    let frame = Element::Iframe {
        url: Box::new(cow!("https://example.test/")),
        attributes: AttributeMap::new(),
        source: None,
    };
    let tree = SyntaxTree {
        elements: vec![paragraph(vec![
            Element::Container(Box::new(Container::new(
                ContainerType::Div,
                vec![frame.clone()],
                AttributeMap::new(),
            ))),
            Element::Partial(PartialElement::WikidotFoster(Box::new(vec![frame]))),
        ])],
        ..SyntaxTree::default()
    };
    let info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let policy = Policy {
        iframe_override: Some(EmbedPolicyOutcome::NoMatch),
        ..Policy::default()
    };
    let html = HtmlRender
        .render_with_handle(&tree, &info, &settings, &policy)
        .body;
    assert!(!html.contains("https://example.test/"), "{html}");
    assert_eq!(
        html.matches("Sorry, no match for the embedded content.")
            .count(),
        2,
        "{html}",
    );
}
