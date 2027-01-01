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
