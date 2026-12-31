use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::parsing::{ParseError, ParseErrorKind};
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use ftml::tree::{ContainerType, Element, ListItem, ListType};
use std::borrow::Cow;

fn dummy_page_info() -> PageInfo<'static> {
    PageInfo {
        page: Cow::Borrowed("some-page"),
        category: None,
        site: Cow::Borrowed("sandbox"),
        title: Cow::Borrowed("A page for the age"),
        alt_title: None,
        score: ScoreValue::Float(69.0),
        tags: vec![Cow::Borrowed("tale"), Cow::Borrowed("_cc")],
        language: Cow::Borrowed("default"),
    }
}

fn with_parse<R>(
    source: &str,
    check: impl for<'t> FnOnce(Vec<Element<'t>>, Vec<ParseError>) -> R,
) -> R {
    with_parse_layout(source, Layout::Wikidot, check)
}

fn with_parse_layout<R>(
    source: &str,
    layout: Layout,
    check: impl for<'t> FnOnce(Vec<Element<'t>>, Vec<ParseError>) -> R,
) -> R {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
    let tokenization = ftml::tokenize(source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    check(tree.elements, errors)
}

fn element_text(elements: &[Element]) -> String {
    elements
        .iter()
        .filter_map(|element| match element {
            Element::Text(text) => Some(text.as_ref()),
            _ => None,
        })
        .collect()
}

#[test]
fn wikidot_top_level_list_item_remains_literal_in_its_paragraph() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize("[[li]]\nBaz\n[[/li]]");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(
        errors
            .iter()
            .any(|error| error.kind() == ParseErrorKind::ListItemOutsideList),
        "{errors:?}",
    );
    assert_eq!(html, "<p>[[li]]<br />\nBaz<br />\n[[/li]]</p>");
}

#[test]
fn unordered_block_list_preserves_attributes_and_items() {
    with_parse(
        r#"[[ul class="menu"]]
[[li class="first"]]Alpha[[/li]]
[[li]]Beta[[/li]]
[[/ul]]"#,
        |tree, errors| {
            assert!(errors.is_empty(), "{errors:?}");
            let [
                Element::List {
                    ltype,
                    attributes,
                    items,
                    ..
                },
                Element::LineBreak,
            ] = tree.as_slice()
            else {
                panic!("expected one unordered list, got {tree:?}");
            };

            assert_eq!(*ltype, ListType::Bullet);
            assert_eq!(
                attributes.get().get("class").map(|value| value.as_ref()),
                Some("menu")
            );
            assert_eq!(items.len(), 2);

            let ListItem::Elements {
                attributes,
                elements,
            } = &items[0]
            else {
                panic!("expected first list item, got {:?}", items[0]);
            };
            assert_eq!(
                attributes.get().get("class").map(|value| value.as_ref()),
                Some("first")
            );
            assert_eq!(element_text(elements), "Alpha");

            let ListItem::Elements { elements, .. } = &items[1] else {
                panic!("expected second list item, got {:?}", items[1]);
            };
            assert_eq!(element_text(elements), "Beta");
        },
    );
}

#[test]
fn wikidot_list_item_drops_blank_line_between_adjacent_blocks() {
    let source = "[[ul]]\n[[li]]\n[[div class=\"a\"]]\nA\n[[/div]]\n\n[[div class=\"b\"]]\nB\n[[/div]]\n[[/li]]\n[[/ul]]";
    with_parse(source, |tree, errors| {
        assert!(errors.is_empty(), "{errors:?}");
        let [Element::List { items, .. }, Element::LineBreak] = tree.as_slice() else {
            panic!("expected Wikidot list and trailing break, got {tree:?}");
        };
        let [ListItem::Elements { elements, .. }] = items.as_slice() else {
            panic!("expected one list item, got {items:?}");
        };
        let [
            Element::Container(first),
            Element::Container(second),
            Element::LineBreak,
        ] = elements.as_slice()
        else {
            panic!(
                "expected adjacent block elements and a terminal break, got {elements:?}"
            );
        };
        assert_eq!(first.ctype(), ContainerType::Div);
        assert_eq!(second.ctype(), ContainerType::Div);
    });

    with_parse_layout(source, Layout::Wikijump, |tree, errors| {
        assert!(errors.is_empty(), "{errors:?}");
        let [Element::List { items, .. }] = tree.as_slice() else {
            panic!("expected Wikijump list, got {tree:?}");
        };
        let [ListItem::Elements { elements, .. }] = items.as_slice() else {
            panic!("expected one Wikijump list item, got {items:?}");
        };
        assert!(matches!(
            elements.as_slice(),
            [
                Element::Container(_),
                Element::LineBreak,
                Element::Container(_),
                ..
            ]
        ));
    });
}

#[test]
fn ordered_block_list_accepts_nested_sublist() {
    with_parse(
        r#"[[ol]]
[[li]]Parent[[/li]]
[[ul]]
[[li]]Child[[/li]]
[[/ul]]
[[/ol]]"#,
        |tree, errors| {
            assert!(errors.is_empty(), "{errors:?}");
            let [Element::List { ltype, items, .. }, Element::LineBreak] =
                tree.as_slice()
            else {
                panic!("expected one ordered list, got {tree:?}");
            };

            assert_eq!(*ltype, ListType::Numbered);
            assert_eq!(items.len(), 1);
            let ListItem::Elements { elements, .. } = &items[0] else {
                panic!("expected parent item, got {:?}", items[0]);
            };
            assert_eq!(element_text(elements), "Parent");

            let Some(element @ Element::List { .. }) = elements.last() else {
                panic!("expected nested sublist in parent item, got {elements:?}");
            };
            let Element::List {
                ltype,
                attributes,
                items,
                ..
            } = element
            else {
                panic!("expected nested list element, got {element:?}");
            };

            assert_eq!(*ltype, ListType::Bullet);
            assert!(attributes.get().is_empty());
            let [ListItem::Elements { elements, .. }] = items.as_slice() else {
                panic!("expected one nested list item, got {items:?}");
            };
            assert_eq!(element_text(elements), "Child");
        },
    );
}

#[test]
fn scored_list_keeps_nested_list_attached_after_literal_recovery() {
    with_parse(
        concat!(
            "[[ul_]]\n",
            "[[li_]]\n",
            "Parent\n",
            "[[/li]]\n",
            "[[ul]]\n",
            "[[li]]Child[[/li]]\n",
            "[[/ul]]\n",
            "[[/ul_]]",
        ),
        |tree, errors| {
            assert!(!errors.is_empty());
            let [Element::List { items, .. }] = tree.as_slice() else {
                panic!("expected one list, got {tree:?}");
            };
            let [ListItem::Elements { elements, .. }] = items.as_slice() else {
                panic!("expected one synthetic parent item, got {items:?}");
            };
            assert!(!elements.iter().any(|element| {
                matches!(
                    element,
                    Element::Container(container)
                        if container.ctype() == ContainerType::Paragraph
                )
            }));
            let Some(items) = elements.iter().find_map(|element| match element {
                Element::List { items, .. } => Some(items),
                _ => None,
            }) else {
                panic!("expected nested list attached to parent item, got {elements:?}");
            };
            let [ListItem::Elements { elements, .. }] = items.as_slice() else {
                panic!("expected one nested list item, got {items:?}");
            };
            assert_eq!(element_text(elements), "Child");
        },
    );
}

#[test]
fn scored_block_keeps_terminal_line_break() {
    with_parse(
        r#"[[ul_]]
[[li]]
Alpha
[[/li]]
[[/ul]]"#,
        |tree, errors| {
            assert!(errors.is_empty(), "{errors:?}");
            let [Element::List { items, .. }] = tree.as_slice() else {
                panic!("expected one list, got {tree:?}");
            };
            let [ListItem::Elements { elements, .. }] = items.as_slice() else {
                panic!("expected one list item, got {items:?}");
            };

            assert_eq!(element_text(elements), "Alpha");
            assert_eq!(
                elements
                    .iter()
                    .filter(|element| matches!(element, Element::LineBreak))
                    .count(),
                1,
            );
            assert!(matches!(elements.last(), Some(Element::LineBreak)));
        },
    );
}

#[test]
fn wikidot_scored_item_preserves_a_terminal_inline_raw_line_break() {
    let source = concat!(
        "[[ul_]]\n",
        "[[li]]\n",
        "Alpha\n",
        "@@ @@\n",
        "[[/li]]\n",
        "[[/ul]]",
    );
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize(source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(
        html,
        concat!(
            "<ul>\n",
            "<li>Alpha<br />\n",
            r#"<span style="white-space: pre-wrap;">&#32;</span><br />"#,
            "</li>\n",
            "</ul>",
        ),
    );
}

#[test]
fn empty_block_list_becomes_a_trailing_line_break_like_wikidot() {
    for input in [
        "[[ul]][[/ul]]",
        "[[ul]]\n[[/ul]]",
        "[[ul]]   [[/ul]]",
        "[[ul]]\n \n[[/ul]]",
    ] {
        with_parse(input, |tree, errors| {
            assert!(errors.is_empty(), "{input:?}: {errors:?}");
            assert_eq!(tree, [Element::LineBreak], "{input:?}");
        });
    }
}

#[test]
fn block_list_wraps_bare_body_like_wikidot() {
    with_parse("[[ul]]_[[/ul]]", |tree, errors| {
        assert!(errors.is_empty(), "{errors:#?}");
        let [Element::List { items, .. }, Element::LineBreak] = tree.as_slice() else {
            panic!("expected one list, got {tree:?}");
        };
        let [
            ListItem::Elements {
                elements,
                attributes,
            },
        ] = items.as_slice()
        else {
            panic!("expected one synthetic item, got {items:?}");
        };
        assert_eq!(element_text(elements), "_");
        assert_eq!(
            attributes.get().get("style").map(|value| value.as_ref()),
            Some("list-style: none"),
        );
    });
}

#[test]
fn wikidot_rejects_spaced_and_scored_list_closers() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    for input in [
        "[[ul]]\n[[li]]spaced[[/li ]]\n[[/ul ]]",
        "[[ul_]]\n[[li_]]\ntext\n[[/li_]]\n[[/ul_]]",
    ] {
        let tokenization = ftml::tokenize(input);
        let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(!html.contains("<ul>"), "{input:?}: {html}");
        assert!(html.contains("[[ul"), "{input:?}: {html}");
    }
}

fn render_wikidot(input: &str) -> String {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut input = input.to_owned();
    ftml::preprocess_for_layout(&mut input, settings.layout);
    let tokenization = ftml::tokenize(&input);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn blank_separated_item_runs_are_paragraphs_at_document_end() {
    let html = render_wikidot("[[ul]]\n[[li]]\nfirst\n\nsecond\n[[/li]]\n[[/ul]]");
    // Superseded by REFCORR352 (z07): ordinary root item blank runs collapse.
    assert!(html.contains("<li>firstsecond<br /></li>"), "{html}");
}

#[test]
fn uppercase_ordered_list_renders_unordered_and_stays_unclosed() {
    let html = render_wikidot("[[OL]]\n[[li]]a[[/li]]\n[[/OL]]");
    assert!(html.starts_with("<ul>"), "{html}");
    assert!(!html.contains("</ul>"), "{html}");
    assert!(html.contains("<li>a"), "{html}");
}

#[test]
fn uppercase_cross_type_closer_closes_lowercase_list() {
    let html = render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/OL]]");
    assert_eq!(html, "<ul>\n<li>a</li>\n</ul><br />\n");

    let html = render_wikidot("[[ol]]\n[[li]]a[[/li]]\n[[/UL]]");
    assert_eq!(html, "<ol>\n<li>a</li>\n</ol><br />\n");

    let html = render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ol]]");
    assert_eq!(html, "<ul>\n<li>a</li>\n</ul><br />\n");

    let html = render_wikidot("[[ol]]\n[[li]]a[[/li]]\n[[/ul]]");
    assert_eq!(html, "<ol>\n<li>a</li>\n</ol><br />\n");
}

#[test]
fn uppercase_list_opener_stays_unclosed_with_trailing_break() {
    let absorbed =
        render_wikidot("[[UL]]\n[[LI]]A[[/LI]]\n[[LI]]B[[/LI]]\n[[/UL]]\n\nAFTER");
    assert_eq!(absorbed, "<ul>\n<li>A</li>\n<li>B<br />\nAFTER</li>\n</ul>");

    let ol_eof = render_wikidot("[[OL]]\n[[LI]]Case[[/LI]]\n[[/OL]]");
    assert_eq!(ol_eof, "<ul>\n<li>Case<br />\n");

    let ul_lower_close = render_wikidot("[[UL]]\n[[LI]]Case[[/LI]]\n[[/ul]]");
    assert_eq!(ul_lower_close, "<ul>\n<li>Case<br />\n");
}

#[test]
fn wikidot_li_blank_line_before_crossed_anchor_heading_keeps_paragraph() {
    let html = render_wikidot(concat!(
        "[[div]]\n",
        "[[ul]]\n",
        "[[li]]\n",
        "x\n",
        "[[a href=\"http://example.org\"]]\n",
        "\n",
        "[[a href=\"http://example.org\"]]\n",
        "+ h[[/div]]\n",
        "[[/a]]\n",
        "[[/a]]\n",
        "[[/li]]\n",
        "[[/ul]]\n",
        "[[/div]]",
    ));
    assert!(
        html.contains(
            "<p><a href=\"http://example.org\"></a></p>\n\
             <h1 id=\"toc0\"><a href=\"http://example.org\"><span>h</span></a></h1>"
        ),
        "{html}",
    );
}

#[test]
fn wikidot_li_blank_line_before_literal_inner_li_joins_with_break() {
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a\n\n[[li]]b[[/li]]\n[[/ul]]"),
        "<ul>\n<li>a<br />\n[[li]]b</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a\n\n[[li]]b\n\nc[[/li]]\n[[/ul]]"),
        "<ul>\n<li>a<br />\n[[li]]b\n<p>c</p>\n</li>\n</ul><br />\n",
    );
    // Superseded by REFCORR352 (w05): ordinary root item blank runs collapse.
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a\n\n[[div]]b[[/li]]\n[[/ul]]"),
        "<ul>\n<li>a[[div]]b</li>\n</ul><br />\n",
    );
}

#[test]
fn raw_case_list_without_closer_or_with_cross_type_closer_forms_unclosed_list() {
    assert_eq!(
        render_wikidot("[[UL]]\n[[li]]x[[/li]]"),
        "<p>[[UL]]<br />\n[[li]]x[[/li]]</p>"
    );
    assert_eq!(
        render_wikidot("[[OL]]\n[[li]]x[[/li]]"),
        "<p>[[OL]]<br />\n[[li]]x[[/li]]</p>"
    );
    assert_eq!(
        render_wikidot("[[Ul]]\n[[li]]x[[/li]]"),
        "<p>[[Ul]]<br />\n[[li]]x[[/li]]</p>"
    );
    assert_eq!(
        render_wikidot("[[UL]]\n[[li]]x[[/li]]\n[[/ol]]"),
        "<ul>\n<li>x<br />\n"
    );
    assert_eq!(
        render_wikidot("[[UL]]\n[[li]]x[[/li]]\n[[/ol]]\n\nAFTER"),
        "<ul>\n<li>x<br />\nAFTER</li>\n</ul>"
    );
    assert_eq!(
        render_wikidot("[[UL]]\n[[li]]x[[/li]]\nAFTER"),
        "<p>[[UL]]<br />\n[[li]]x[[/li]]<br />\nAFTER</p>"
    );
}

#[test]
fn raw_case_multi_item_list_matches_php_reference() {
    assert_eq!(
        render_wikidot("[[UL]]\n[[li]]a[[/li]]\n[[li]]b[[/li]]\n[[/UL]]"),
        "<ul>\n<li>a</li>\n<li>b<br />\n"
    );
    assert_eq!(
        render_wikidot("[[OL]]\n[[li]]a[[/li]]\n[[li]]b[[/li]]\n[[/OL]]"),
        "<ul>\n<li>a</li>\n<li>b<br />\n"
    );
    assert_eq!(
        render_wikidot("[[Ul]]\n[[li]]a[[/li]]\n[[li]]b[[/li]]\n[[/Ul]]"),
        "<ul>\n<li>a</li>\n<li>b<br />\n"
    );
    assert_eq!(
        render_wikidot("[[UL]]\n[[li]]a[[/li]]\n[[li]]b[[/li]]"),
        "<p>[[UL]]<br />\n[[li]]a[[/li]]<br />\n[[li]]b[[/li]]</p>"
    );
}

#[test]
fn malformed_scored_items_are_literal_only_in_wikidot_layout() {
    let source = concat!(
        "[[ul]]\n\n",
        "[[li_]]\nALPHA\n[[/li]]\n\n",
        "[[li_]]\n\nBETA\n\n[[/li]]\n",
        "[[li]]GAMMA[[/li]]\n\n",
        "[[li_]] DELTA [[/li]]\n\n",
        "[[/ul]]",
    );

    with_parse_layout(source, Layout::Wikidot, |tree, errors| {
        assert!(!errors.is_empty());
        let [Element::List { items, .. }, Element::LineBreak] = tree.as_slice() else {
            panic!("expected Wikidot list and trailing break, got {tree:?}");
        };
        let [
            ListItem::Elements {
                elements: malformed,
                attributes,
            },
            ListItem::Elements {
                elements: gamma, ..
            },
        ] = items.as_slice()
        else {
            panic!("expected two Wikidot items, got {items:?}");
        };
        assert_eq!(
            attributes.get().get("style").map(|value| value.as_ref()),
            Some("list-style: none"),
        );
        assert_eq!(
            malformed
                .iter()
                .filter(|element| {
                    matches!(
                        element,
                        Element::Container(container)
                            if container.ctype() == ContainerType::Paragraph
                    )
                })
                .count(),
            2,
        );
        assert_eq!(element_text(gamma), "GAMMA[[li_]] DELTA [[/li]]");
    });

    with_parse_layout(source, Layout::Wikijump, |tree, errors| {
        assert!(errors.is_empty(), "{errors:?}");
        let [Element::List { items, .. }] = tree.as_slice() else {
            panic!("expected one Wikijump list, got {tree:?}");
        };
        assert_eq!(items.len(), 4);
        let text: Vec<_> = items
            .iter()
            .map(|item| match item {
                ListItem::Elements { elements, .. } => element_text(elements),
                ListItem::SubList { .. } => panic!("unexpected sublist"),
            })
            .collect();
        assert_eq!(text, ["ALPHA", "BETA", "GAMMA", "DELTA "]);
    });
}

#[test]
fn multiline_item_newline_policy_is_wikidot_only() {
    let source = concat!(
        "[[ol]]\n",
        "[[li]]\nALPHA\n[[/li]]\n",
        "[[li]]\n\nBETA\n\n[[/li]]\n",
        "[[/ol]]",
    );

    with_parse_layout(source, Layout::Wikidot, |tree, errors| {
        assert!(errors.is_empty(), "{errors:?}");
        let [Element::List { items, .. }, Element::LineBreak] = tree.as_slice() else {
            panic!("expected Wikidot list and trailing break, got {tree:?}");
        };
        let [
            ListItem::Elements {
                elements: alpha, ..
            },
            ListItem::Elements { elements: beta, .. },
        ] = items.as_slice()
        else {
            panic!("expected two Wikidot items, got {items:?}");
        };
        assert_eq!(
            alpha.as_slice(),
            &[Element::Text(Cow::Borrowed("ALPHA")), Element::LineBreak]
        );
        assert_eq!(beta.as_slice(), &[Element::Text(Cow::Borrowed("BETA"))]);
    });

    with_parse_layout(source, Layout::Wikijump, |tree, errors| {
        assert!(errors.is_empty(), "{errors:?}");
        let [Element::List { items, .. }] = tree.as_slice() else {
            panic!("expected one Wikijump list, got {tree:?}");
        };
        let [
            ListItem::Elements {
                elements: alpha, ..
            },
            ListItem::Elements { elements: beta, .. },
        ] = items.as_slice()
        else {
            panic!("expected two Wikijump items, got {items:?}");
        };
        assert_eq!(alpha.as_slice(), &[Element::Text(Cow::Borrowed("ALPHA"))]);
        assert_eq!(
            beta.as_slice(),
            &[
                Element::LineBreak,
                Element::Text(Cow::Borrowed("BETA")),
                Element::LineBreak
            ],
        );
    });
}

#[test]
fn nested_list_attachment_is_wikidot_only() {
    let source = "[[ol]][[li]]Parent[[/li]][[ul]][[li]]Child[[/li]][[/ul]][[/ol]]";

    with_parse_layout(source, Layout::Wikidot, |tree, errors| {
        assert!(errors.is_empty(), "{errors:?}");
        let [Element::List { items, .. }, Element::LineBreak] = tree.as_slice() else {
            panic!("expected Wikidot list and trailing break, got {tree:?}");
        };
        let [ListItem::Elements { elements, .. }] = items.as_slice() else {
            panic!("expected one Wikidot parent item, got {items:?}");
        };
        assert!(matches!(elements.last(), Some(Element::List { .. })));
    });

    with_parse_layout(source, Layout::Wikijump, |tree, errors| {
        assert!(errors.is_empty(), "{errors:?}");
        let [Element::List { items, .. }] = tree.as_slice() else {
            panic!("expected one Wikijump list, got {tree:?}");
        };
        assert!(matches!(
            items.as_slice(),
            [ListItem::Elements { .. }, ListItem::SubList { .. }]
        ));
    });
}

#[test]
fn iftags_wrapping_explicit_list_item_emits_no_phantom_li() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization =
        ftml::tokenize("[[ul]]\n[[iftags -foo]]\n[[li]]hi[[/li]]\n[[/iftags]]\n[[/ul]]");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(html, "<ul>\n<li>hi</li>\n</ul><br />\n");
}

#[test]
fn wikidot_underclosed_nested_explicit_list_pairs_outer_and_keeps_inner_literal() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let tokenization = ftml::tokenize(source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let repro = concat!(
        "[[div_ class=\"a\"]]\n",
        "[[ul]][[li class=\"b\"]][[ul]]_[[/ul]][[div class=\"c\"]]\n",
        "x[[/div]][[/div]][[div class=\"d\"]]",
    );
    assert_eq!(
        render(repro),
        concat!(
            "<div class=\"a\"><ul>\n",
            "<li style=\"list-style: none\">[[li class=&quot;b&quot;]][[ul]]_</li>\n",
            "</ul>\n",
            "<div class=\"c\"><p>x</p></div></div>\n",
            "[[div class=&quot;d&quot;]]",
        ),
    );
    assert_eq!(
        render("[[ul]][[ul]]_[[/ul]]"),
        "<ul>\n<li style=\"list-style: none\">[[ul]]_</li>\n</ul><br />\n",
    );
    assert_eq!(
        render("[[ol]][[ol]]_[[/ol]]"),
        "<ol>\n<li style=\"list-style: none\">[[ol]]_</li>\n</ol><br />\n",
    );
    assert_eq!(
        render("[[ul]][[li]]a[[/li]][[ul]]_[[/ul]][[/ul]]"),
        "<ul>\n<li>a\n<ul>\n<li style=\"list-style: none\">_</li>\n</ul>\n</li>\n</ul><br />\n",
    );
}

#[test]
fn wikidot_simple_table_immediately_in_explicit_list_keeps_first_row_literal() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let tokenization = ftml::tokenize(source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    assert_eq!(
        render("[[ul]]\n|| a || b ||\n|| c || d ||\n[[/ul]]"),
        concat!(
            "<ul>\n",
            "<li style=\"list-style: none\">|| a || b ||<br />\n",
            "<table class=\"wiki-content-table\">\n",
            "<tr>\n<td>c</td>\n<td>d</td>\n</tr>\n",
            "</table></li>\n",
            "</ul>",
        ),
    );
    assert_eq!(
        render("[[ol]]\n|| a || b ||\n|| c || d ||\n[[/ol]]"),
        concat!(
            "<ol>\n",
            "<li style=\"list-style: none\">|| a || b ||<br />\n",
            "<table class=\"wiki-content-table\">\n",
            "<tr>\n<td>c</td>\n<td>d</td>\n</tr>\n",
            "</table></li>\n",
            "</ol>",
        ),
    );
    assert_eq!(
        render("[[ul]]\n|| a || b ||\n[[/ul]]"),
        "<ul>\n<li style=\"list-style: none\">|| a || b ||</li>\n</ul><br />\n",
    );
    assert_eq!(
        render("[[ul]]\n\n|| a || b ||\n|| c || d ||\n[[/ul]]"),
        concat!(
            "<ul>\n",
            "<li style=\"list-style: none\">|| a || b ||<br />\n",
            "<table class=\"wiki-content-table\">\n",
            "<tr>\n<td>c</td>\n<td>d</td>\n</tr>\n",
            "</table></li>\n",
            "</ul>",
        ),
    );
    assert_eq!(
        render("[[ul]]\nfoo\n|| a || b ||\n|| c || d ||\n[[/ul]]"),
        concat!(
            "<ul>\n",
            "<li style=\"list-style: none\">foo<br />\n",
            "<table class=\"wiki-content-table\">\n",
            "<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n",
            "<tr>\n<td>c</td>\n<td>d</td>\n</tr>\n",
            "</table></li>\n",
            "</ul>",
        ),
    );
}

#[test]
fn wikidot_explicit_list_blank_line_followers_match_php_reference() {
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[div]]\nx\n[[/div]]"),
        "<ul>\n<li>a</li>\n</ul><div><p>x</p></div>",
    );
    assert_eq!(
        render_wikidot("[[ol]]\n[[li]]a[[/li]]\n[[/ol]]\n\n[[div]]\nx\n[[/div]]"),
        "<ol>\n<li>a</li>\n</ol><div><p>x</p></div>",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n\n[[div]]\nx\n[[/div]]"),
        "<ul>\n<li>a</li>\n</ul><div><p>x</p></div>",
    );
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[div class=\"x\"]]\nx\n[[/div]]",
        ),
        "<ul>\n<li>a</li>\n</ul><div class=\"x\"><p>x</p></div>",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[div]]\n+ h\n[[/div]]"),
        "<ul>\n<li>a</li>\n</ul><div><h1 id=\"toc0\"><span>h</span></h1></div>",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[div]]\n[[/div]]"),
        "<ul>\n<li>a</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[div_]]\nx\n[[/div]]"),
        "<ul>\n<li>a</li>\n</ul><div>x</div>",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[div_]]\n+ h\n[[/div]]"),
        "<ul>\n<li>a</li>\n</ul><div><h1 id=\"toc0\"><span>h</span></h1></div>",
    );
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[table]]\n[[row]][[cell]]x[[/cell]][[/row]]\n[[/table]]",
        ),
        "<ul>\n<li>a</li>\n</ul><table>\n<tr>\n<td>x</td>\n</tr>\n</table>",
    );
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n[[table]]\n[[row]][[cell]]x[[/cell]][[/row]]\n[[/table]]",
        ),
        "<ul>\n<li>a</li>\n</ul><table>\n<tr>\n<td>x</td>\n</tr>\n</table>",
    );
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[ul]]\n[[li]]b[[/li]]\n[[/ul]]",
        ),
        "<ul>\n<li>a</li>\n</ul><br />\n<ul>\n<li>b</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n[[div]]\nx\n[[/div]]"),
        "<ul>\n<li>a</li>\n</ul><br />\n<div><p>x</p></div>",
    );
}

#[test]
fn wikidot_explicit_list_no_li_blank_runs_match_php_reference() {
    // Scored `[[ul_]]`/`[[ol_]]` and nested list-free `[[ul]]` follow the same
    // blank-run assembly as root `[[ul]]`/`[[ol]]` (matching PHP snapshot-133).
    assert_eq!(
        render_wikidot("[[ul]]\nfirst\n\nsecond\n[[/ul]]"),
        "<ul>\n<li style=\"list-style: none\">firstsecond</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul_]]\nfirst\n\nsecond\n[[/ul]]"),
        "<ul>\n<li style=\"list-style: none\">firstsecond</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot("[[ol_]]\nfirst\n\nsecond\n[[/ol]]"),
        "<ol>\n<li style=\"list-style: none\">firstsecond</li>\n</ol>",
    );
    assert_eq!(
        render_wikidot("[[ul_]]\na\n\nb\n\nc\n[[/ul]]"),
        "<ul>\n<li style=\"list-style: none\">a\n<p>b</p>\nc</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot("[[ol_]]\na\n\nb\n\nc\n[[/ol]]"),
        "<ol>\n<li style=\"list-style: none\">a\n<p>b</p>\nc</li>\n</ol>",
    );
    assert_eq!(
        render_wikidot("[[ul_]]\n* x\n\nfirst\n\nsecond\n[[/ul]]"),
        "<ul>\n<li style=\"list-style: none; display: inline\">\n<ul>\n<li>x</li>\n</ul>\n\n<p>first</p>\nsecond</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot("[[ul_]]\nfirst\n\nsecond\n\n* x\n[[/ul]]"),
        "<ul>\n<li style=\"list-style: none\">first\n<p>second</p>\n\n<ul>\n<li>x</li>\n</ul>\n</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot("[[ol]]\n[[ul]]\nfirst\n\nsecond\n[[/ul]]\n[[/ol]]"),
        "<ol>\n<li style=\"list-style: none; display: inline\">\n<ul>\n<li style=\"list-style: none\">firstsecond</li>\n</ul>\n</li>\n</ol><br />\n",
    );
}

#[test]
fn wikidot_uppercase_explicit_list_trailing_whitespace_matches_php_reference() {
    assert_eq!(
        render_wikidot("[[UL]]\n[[LI]]x[[/LI]]\n[[/UL]]"),
        "<ul>\n<li>x<br />\n",
    );
    assert_eq!(
        render_wikidot("[[OL]]\n[[LI]]x[[/LI]]\n[[/OL]]"),
        "<ul>\n<li>x<br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[LI]]x[[/LI]]\n[[/ul]]"),
        "<ul>\n<li>x</li>\n</ul><br />\n",
    );
}

#[test]
fn wikidot_explicit_list_closer_on_native_item_line_omits_post_break() {
    assert_eq!(
        render_wikidot("[[ul]][[li]]//a\n* b//[[/li]][[/ul]]"),
        "<ul>\n<li>//a\n<ul>\n<li>b//</li>\n</ul>\n</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot("[[ul]][[li]]//a//[[/li]][[/ul]]"),
        "<ul>\n<li><em>a</em></li>\n</ul><br />\n",
    );
}

#[test]
fn wikidot_scored_explicit_list_li_blankline_and_nested_scored_list() {
    assert_eq!(
        render_wikidot("[[ul_]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]"),
        "<ul>\n<li>ab</li>\n</ul>",
    );
    // Superseded by REFCORR352 (w05): ordinary root item blank runs collapse.
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]"),
        "<ul>\n<li>ab</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot(
            "[[ul_]]\n[[li]]\nouter\n[[ol_]]\n[[li]]inner[[/li]]\n[[/ol]]\n[[/li]]\n[[/ul]]",
        ),
        "<ul>\n<li>outer\n<ol>\n<li>inner</li>\n</ol>\n</li>\n</ul>",
    );
    let unscored = render_wikidot(
        "[[ul]]\n[[li]]\nouter\n[[ol]]\n[[li]]inner[[/li]]\n[[/ol]]\n[[/li]]\n[[/ul]]",
    );
    assert!(unscored.contains("outer<br />"), "{unscored}");
    assert!(
        unscored.contains("<ol>\n<li>inner</li>\n</ol>"),
        "{unscored}"
    );
}

#[test]
fn wikidot_nested_scored_list_with_literal_li_closes_enclosing_li_before_blockquote() {
    assert_eq!(
        render_wikidot(
            "[[ul]][[li]]\n[[ul_]][[li_]]a[[/li]]\n[[li_]]b[[/li]][[/ul]]\n> q[[/li]][[/ul]]",
        ),
        "<ul>\n<li>\n<ul>\n<li style=\"list-style: none\">[[li_]]a[[li_]]b[[/li]]</li>\n</ul>\n<blockquote>q[[/li]]</blockquote></li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot(
            "[[ol]][[li]]\n[[ol_]][[li_]]a[[/li]]\n[[li_]]b[[/li]][[/ol]]\n> q[[/li]][[/ol]]",
        ),
        "<ol>\n<li>\n<ol>\n<li style=\"list-style: none\">[[li_]]a[[li_]]b[[/li]]</li>\n</ol>\n<blockquote>q[[/li]]</blockquote></li>\n</ol><br />\n",
    );
}

#[test]
fn wikidot_explicit_li_leading_space_break_and_pipe_row_parity() {
    // #292: `[[li]] \n` preserves leading `<br />` inside `<li>`; direct `\n` and
    // leading blank lines still strip it.
    assert_eq!(
        render_wikidot("[[ol_]]\n[[li]] \n//x//[[/li]]\n[[/ol]]"),
        "<ol>\n<li><br />\n<em>x</em></li>\n</ol>",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]] \n//x//[[/li]]\n[[/ul]]"),
        "<ul>\n<li><br />\n<em>x</em></li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ol_]]\n[[li]]\n//x//[[/li]]\n[[/ol]]"),
        "<ol>\n<li><em>x</em></li>\n</ol>",
    );
    assert_eq!(
        render_wikidot("[[div]]\n[[ul]]\n[[li]]\n\nx[[/li]]\n[[/ul]]\n[[/div]]"),
        "<div><ul>\n<li>x</li>\n</ul></div>",
    );

    // #294: literal `||a||b||` glued after scored `[[a_]]` stays literal and keeps
    // its trailing `<br />`; line-anchored `||a||b||` in a root `[[li]]` drops it.
    assert_eq!(
        render_wikidot(
            "[[ol]]\n[[li]]\n[[a_ href=\"#x\"]]\t\ntheta[[/a]]\n||a||b||\n[[/li]][[/ol]]",
        ),
        "<ol>\n<li><a href=\"#x\">theta</a>||a||b||<br /></li>\n</ol><br />\n",
    );
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]\n[[a_ href=\"#x\"]]\t\ntheta[[/a]]\n||a||b||\n[[/li]][[/ul]]",
        ),
        "<ul>\n<li><a href=\"#x\">theta</a>||a||b||<br /></li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ol]]\n[[li]]\n||a||b||\n[[/li]][[/ol]]"),
        "<ol>\n<li>||a||b||<br /></li>\n</ol><br />\n",
    );

    // #295 control + live-verified REFCORR256 #695: unscored `[[ul]]` keeps
    // `<p>` around rejected `[[table]]`; valid table cell with scored
    // `[[ul_]]` after plain prose omits `<br />`.
    assert_eq!(
        render_wikidot(
            "[[table]]\n[[row]][[cell]]lead[[/row]]\n[[/table]]  \n\n[[ul]]\n[[li]]x[[/li]]\n[[/ul]]",
        ),
        "<p>[[table]]<br />\n[[row]][[cell]]lead[[/row]]<br />\n[[/table]]</p><ul>\n<li>x</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot(
            "[[table]]\n[[row]][[cell]]\nlead\n[[ul_]]\n[[li]]x[[/li]]\n[[/ul]]\n[[/cell]][[/row]]\n[[/table]]",
        ),
        "<table>\n<tr>\n<td>lead<ul>\n<li>x</li>\n</ul></td>\n</tr>\n</table>",
    );
}

#[test]
fn wikidot_refcorr157_pipe_table_literal_li_nested_close_and_blank_parity() {
    // #305: literal unclosed `[[li]]`/`[[li_]]` after pipe-table `[[/li]]`
    // inside scored `[[ol_]]`/`[[ul_]]` stays bare at EOF and wraps in `<p>`
    // when prose follows the list.
    assert_eq!(
        render_wikidot("[[ol_]]\n[[li]]a\n||b||c||\n[[/li]]\n\n[[li]] \nd\n[[/ol]]"),
        "<ol>\n<li>a<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>b</td>\n<td>c</td>\n</tr>\n</table>[[li]]<br />\nd</li>\n</ol>",
    );
    assert_eq!(
        render_wikidot("[[ol_]]\n[[li]]a\n||b||c||\n[[/li]]\n[[li]] \nd\n[[/ol]]"),
        "<ol>\n<li>a<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>b</td>\n<td>c</td>\n</tr>\n</table>[[li]]<br />\nd</li>\n</ol>",
    );
    assert_eq!(
        render_wikidot("[[ul_]]\n[[li]]a\n||b||c||\n[[/li]]\n[[li_]] x\n[[/ul]]\ntail"),
        "<ul>\n<li>a<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>b</td>\n<td>c</td>\n</tr>\n</table>\n<p>[[li_]] x</p>\n</li>\n</ul>\ntail",
    );
    assert_eq!(
        render_wikidot("[[ul_]]\n[[li]]a\n||b||c||\n[[/li]]\n\n[[li_]] x\n[[/ul]]\ntail"),
        "<ul>\n<li>a<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>b</td>\n<td>c</td>\n</tr>\n</table>\n<p>[[li_]] x</p>\n</li>\n</ul>\ntail",
    );
    assert_eq!(
        render_wikidot("[[ul_]]\n[[li]]a\n||b||c||\n[[/li]]\n[[li_]] x\n[[/ul]]"),
        "<ul>\n<li>a<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>b</td>\n<td>c</td>\n</tr>\n</table>[[li_]] x</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a\n||b||c||\n[[/li]]\n[[/ul]]"),
        "<ul>\n<li>a<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>b</td>\n<td>c</td>\n</tr>\n</table></li>\n</ul><br />\n",
    );

    // #310: nested unscored `[[ul]]` with literal `[[li_]]b[[/li]]` closes
    // the enclosing `[[li]]`, leaving the outer `[[/li]]` literal after `</ul>`.
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]\n[[ul]]\n[[li_]]b[[/li]]\n[[/ul]][[/li]]\n[[/ul]]"
        ),
        "<ul>\n<li>\n<ul>\n<li style=\"list-style: none\">[[li_]]b</li>\n</ul>\n[[/li]]</li>\n</ul><br />\n",
    );

    // #312: blank line after literal `[[/li]]` before unclosed `[[li]]` is consumed
    // without emitting a spurious `<br />`.
    assert_eq!(
        render_wikidot(
            "[[ol]]\n[[li]]a[[/li]]\n\n[[li_]]b[[/li]]\n\n[[li]] \nx\n[[/ol]]"
        ),
        "<ol>\n<li>a[[li_]]b[[/li]][[li]]<br />\nx</li>\n</ol><br />\n",
    );
    assert_eq!(
        render_wikidot(
            "[[ol]]\n[[li]]a[[/li]]\n\n[[li_]]b[[/li]]\n\n[[li]]c[[/li]]\n[[/ol]]"
        ),
        "<ol>\n<li>a[[li_]]b[[/li]]</li>\n<li>c</li>\n</ol><br />\n",
    );
}

#[test]
fn wikidot_refcorr159_scored_inline_lead_and_size_span_nested_li_parity() {
    // #303: scored root `[[ol_]]` joins preceding inline Size/Span/Anchor bare.
    assert_eq!(
        render_wikidot(
            "@@ @<lead>@ @@  \n\n[[size 1.2em]]b[[/size]]  \n\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]"
        ),
        "<span style=\"font-size:1.2em;\">b</span><ol>\n<li>a</li>\n</ol>",
    );
    assert_eq!(
        render_wikidot("[[span]]b[[/span]]\n\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]"),
        "<span>b</span><ol>\n<li>a</li>\n</ol>",
    );
    assert_eq!(
        render_wikidot("[[a href=\"#x\"]]b[[/a]]\n\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]"),
        "<a href=\"#x\">b</a><ol>\n<li>a</li>\n</ol>",
    );
    assert_eq!(
        render_wikidot("[[size 1.2em]]b[[/size]]\n[[ol]]\n[[li]]a[[/li]]\n[[/ol]]"),
        "<span style=\"font-size:1.2em;\">b</span><br />\n<ol>\n<li>a</li>\n</ol><br />\n",
    );

    // #311: `[[size]]`/`[[span]]` wrapping `[[ol]]` with `[[li]] \ny\n\n[[li]]a[[/li]]`
    // keeps `<br /><br />` before `<p>`, while plain scored `[[ol_]]` glues `y[[li]]a`.
    assert_eq!(
        render_wikidot(
            "[[size 120%]]\n\n[[ol]]\n[[li]] \ny\n\n[[li]]a[[/li]]\n[[/ol]] [[/size]]"
        ),
        "<ol>\n<li><span style=\"font-size:120%;\"><br />\ny<br />\n<br /></span>\n<p><span style=\"font-size:120%;\">[[li]]a</span></p>\n</li>\n</ol>",
    );
    assert_eq!(
        render_wikidot(
            "[[span]]\n\n[[ol]]\n[[li]] \ny\n\n[[li]]a[[/li]]\n[[/ol]] [[/span]]"
        ),
        "<ol>\n<li><span><br />\ny<br />\n<br /></span>\n<p><span>[[li]]a</span></p>\n</li>\n</ol>",
    );
    assert_eq!(
        render_wikidot(
            "[[size 120%]]\n\n[[ol]]\n[[li]] \ny\n\na[[/li]]\n[[/ol]] [[/size]]"
        ),
        "<ol>\n<li><span style=\"font-size:120%;\"><br />\ny<br />\n<br /></span>\n<p><span style=\"font-size:120%;\">a</span></p>\n</li>\n</ol>",
    );
    assert_eq!(
        render_wikidot("[[ol_]]\n[[li]] \ny\n\n[[li]]a[[/li]]\n[[/ol]]"),
        "<ol>\n<li><br />\ny[[li]]a</li>\n</ol>",
    );
}

#[test]
fn wikidot_refcorr161_and_163_explicit_list_parity() {
    // refcorr161 #321: pre-first-[[li]] [[li_]] prefix wrapping and pipe-table truncation
    assert_eq!(
        render_wikidot("[[ul]]\n[[li_]]a\n\nb\n\n[[li]]c[[/li]]\n[[/ul]]"),
        "<ul>\n<li style=\"list-style: none\">[[li_]]ab</li>\n<li>c</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li_]]\n||a||b||\n[[li]]c[[/li]]\n[[/ul]]"),
        "<ul>\n<li style=\"list-style: none\">[[li_]]<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n",
    );

    // refcorr161 #322: unscored `[[ul]] ` keeps leading `<br />` inside none-styled item,
    // while scored `[[ul_]] ` omits it.
    assert_eq!(
        render_wikidot("[[ul]] \n[[li_]]\nx\n[[/li]]\n[[/ul]]"),
        "<ul>\n<li style=\"list-style: none\"><br />\n[[li_]]<br />\nx<br />\n[[/li]]</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul_]] \n[[li_]]\nx\n[[/li]]\n[[/ul]]"),
        "<ul>\n<li style=\"list-style: none\">[[li_]]<br />\nx<br />\n[[/li]]</li>\n</ul>",
    );

    // refcorr161 #324: scored `[[ul_]]` neutralizes mid-list `[[li_]]` pipe tables and
    // preserves `<br />` between neutralized lines; unscored `[[ul]]` truncates.
    assert_eq!(
        render_wikidot(
            "[[ul_]]\n[[li]]\na\n[[/li]]\n\n[[li_]] ||x||y||\n||a||b||\n||c|| [[/li]]\n\n[[li]] d[[/li]]\n[[/ul]]"
        ),
        "<ul>\n<li>a<br />\n[[li_]] ||x||y||<br />\n||a||b||<br />\n||c|| [[/li]]</li>\n<li>d</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot(
            "[[ul_]]\n[[li]]\na\n[[/li]]\n\n[[li_]] ||x||y||\n||a||b||\n||c||\n\n[[li]] d[[/li]]\n[[/ul]]"
        ),
        "<ul>\n<li>a<br />\n[[li_]] ||x||y||<br />\n||a||b||<br />\n||c||</li>\n<li>d</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot("[[ul_]]\n[[li]]\na\n[[/li]]\n\n[[li_]]\n||a||b||\n[[/ul]]"),
        "<ul>\n<li>a<br />\n[[li_]]<br />\n||a||b||</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]\na\n[[/li]]\n\n[[li_]] ||x||y||\n||a||b||\n||c|| [[/li]]\n\n[[li]] d[[/li]]\n[[/ul]]"
        ),
        "<ul>\n<li>a<br />\n[[li_]] ||x||y||<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n<tr>\n<td>c</td>\n</tr>\n</table>\n",
    );

    // refcorr161 #325: pipe table directly after `[[li]] \n` forms a table with leading `<br />`
    assert_eq!(
        render_wikidot("[[ol]]\n[[li]] \n||a||b||\ny\n[[/li]]\n[[/ol]]"),
        "<ol>\n<li><br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>y<br /></li>\n</ol><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ol]]\n[[li]] \n||a||b @@ @<x\ny>@ @@|| [[/li]]\n[[/ol]]"),
        "<ol>\n<li><br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table>y&gt;@ @@||</li>\n</ol><br />\n",
    );

    // refcorr163 #318: unscored `[[ul]]`/`[[ol]]` before `[[/footnote]]` keeps trailing `<br />`,
    // while scored `[[ul_]]` omits it.
    assert!(
        render_wikidot("a[[footnote]]\n[[ul]]\n[[li]]fi[[/li]]\n[[/ul]]\n[[/footnote]]")
            .contains("<ul>\n<li>fi</li>\n</ul><br />\n</div>")
    );
    assert!(
        render_wikidot("a[[footnote]]\n[[ol]]\n[[li]]fi[[/li]]\n[[/ol]]\n[[/footnote]]")
            .contains("<ol>\n<li>fi</li>\n</ol><br />\n</div>")
    );
    assert!(
        render_wikidot("a[[footnote]]\n[[ul_]]\n[[li]]fi[[/li]]\n[[/ul]]\n[[/footnote]]")
            .contains("<ul>\n<li>fi</li>\n</ul></div>")
    );

    // refcorr163 #320: blank line after literal `[[/li]]` before `[[li_ ...]]` stays literal
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li_ class=\"i\"]]a\n[[/li]]\n\n[[li_ class=\"i\"]]b\n[[/li]]\n[[/ul]]"
        ),
        "<ul>\n<li style=\"list-style: none\">[[li_ class=&quot;i&quot;]]a<br />\n[[/li]][[li_ class=&quot;i&quot;]]b<br />\n[[/li]]</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot(
            "[[ol]]\n[[li_ class=\"i\"]]a\n[[/li]]  \n\n[[li_ class=\"i\"]]b\n[[/li]]\n[[/ol]]"
        ),
        "<ol>\n<li style=\"list-style: none\">[[li_ class=&quot;i&quot;]]a<br />\n[[/li]][[li_ class=&quot;i&quot;]]b<br />\n[[/li]]</li>\n</ol><br />\n",
    );
}

#[test]
fn wikidot_refcorr165_explicit_list_parity() {
    // refcorr165 #337: blank line after explicit `[[/ul]]`/`[[/ol]]` before
    // early-tokenized inline constructs (`@<raw>@`, `@@raw@@`, `[[span]]`, `[[a]]`)
    // emits `<br />` for unscored lists and stays bare for scored lists without `<p>`.
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n@<raw>@"),
        "<ul>\n<li>a</li>\n</ul><br />\n<span style=\"white-space: pre-wrap;\">raw</span>",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n@@raw@@"),
        "<ul>\n<li>a</li>\n</ul><br />\n<span style=\"white-space: pre-wrap;\">raw</span>",
    );
    assert_eq!(
        render_wikidot("[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\n@<raw>@"),
        "<ul>\n<li>a</li>\n</ul><span style=\"white-space: pre-wrap;\">raw</span>",
    );
    assert_eq!(
        render_wikidot("[[ol]]\n[[li]]a[[/li]]\n[[/ol]]\n\n@<raw>@"),
        "<ol>\n<li>a</li>\n</ol><br />\n<span style=\"white-space: pre-wrap;\">raw</span>",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[span]]s[[/span]]"),
        "<ul>\n<li>a</li>\n</ul><br />\n<span>s</span>",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[a href=\"#x\"]]lnk[[/a]]"),
        "<ul>\n<li>a</li>\n</ul><br />\n<a href=\"#x\">lnk</a>",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n@<raw>@"),
        "<ul>\n<li>a</li>\n</ul><span style=\"white-space: pre-wrap;\">raw</span>",
    );

    // refcorr165 #338: blank line inside same-line root `[[li]]` collapses the
    // final inline segment when no enclosing container or trailing blank line +
    // content follows, while keeping middle segments wrapped in `<p>...</p>`.
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]**b**\n\nbeta\n[[/li]]\n[[/ul]]"),
        "<ul>\n<li><strong>b</strong>beta<br /></li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a\n\nbeta\n[[/li]]\n[[/ul]]"),
        "<ul>\n<li>abeta<br /></li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a\n\nbeta\n\ngamma\n[[/li]]\n[[/ul]]"),
        "<ul>\n<li>a\n<p>beta</p>\ngamma<br /></li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]**b**\n\nbeta[[/li]]\n[[/ul]]"),
        "<ul>\n<li><strong>b</strong>beta</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot(
            "[[div]]\n[[ul]]\n[[li]]**b**\n\nbeta\n[[/li]]\n[[/ul]]\n[[/div]]"
        ),
        "<div><ul>\n<li><strong>b</strong>\n<p>beta<br /></p>\n</li>\n</ul></div>",
    );
    assert_eq!(
        render_wikidot("[[ul_]]\n[[li]]**b**\n\nbeta\n[[/li]]\n[[/ul]]"),
        "<ul>\n<li><strong>b</strong>beta<br /></li>\n</ul>",
    );
    // Controls: enclosing containers (`[[note]]`, `[[collapsible]]`, `[[span]]`,
    // `[[size]]`), leading newline after `[[li]]`, and trailing blank line + content
    // keep the final segment wrapped in `<p>...</p>`.
    assert!(
        render_wikidot(
            "[[note]]\n[[ul]]\n[[li]]**b**\n\nbeta\n[[/li]]\n[[/ul]]\n[[/note]]"
        )
        .contains("<li><strong>b</strong>\n<p>beta<br /></p>\n</li>")
    );
    assert!(
        render_wikidot(
            "[[collapsible]]\n[[ul]]\n[[li]]**b**\n\nbeta\n[[/li]]\n[[/ul]]\n[[/collapsible]]"
        )
        .contains("<li><strong>b</strong>\n<p>beta<br /></p>\n</li>")
    );
    assert!(
        render_wikidot(
            "[[span]]\n[[ul]]\n[[li]]**b**\n\nbeta\n[[/li]]\n[[/ul]]\n[[/span]]"
        )
        .contains("<p><span>beta<br /></span></p>")
    );
    assert!(
        render_wikidot(
            "[[size 120%]]\n[[ul]]\n[[li]]**b**\n\nbeta\n[[/li]]\n[[/ul]]\n[[/size]]"
        )
        .contains("<p><span style=\"font-size:120%;\">beta<br /></span></p>")
    );
    // Superseded by REFCORR352 (z07): ordinary root item blank runs collapse.
    assert!(
        render_wikidot("[[ul]]\n[[li]]\n**b**\n\nbeta\n[[/li]]\n[[/ul]]")
            .contains("<li><strong>b</strong>beta<br /></li>")
    );
    assert!(
        render_wikidot("[[ul]]\n[[li]]**b**\n\nbeta\n[[/li]]\n[[/ul]]\n\nafter")
            .contains("<li><strong>b</strong>\n<p>beta<br /></p>\n</li>")
    );
}

#[test]
fn wikidot_refcorr168_explicit_list_and_pipe_table_parity() {
    // refcorr168 #343: preserve <br /> after non-empty loose text before unscored nested list.
    assert_eq!(
        render_wikidot(
            "[[ul_]]\n[[li]]a\n[[code]]\nx\n[[/code]]\n\nb[[/li]]\n[[li_]]c\n[[ol]]\n[[li]]d[[/li]]\n[[/ol]]\n[[/li]]\n[[/ul]]"
        ),
        "<ul>\n<li>a<div class=\"code\">\n<pre><code>x</code></pre></div>b[[li_]]c<br />\n\n<ol>\n<li>d</li>\n</ol>\n[[/li]]</li>\n</ul>",
    );

    // refcorr168 #345: terminated pipe tables inside scored [[ol_]]/[[ul_]] loose text parse
    // as <table> without injecting <br /> before trailing loose text.
    assert_eq!(
        render_wikidot(
            "[[ol_]]\n[[li]]a[[/li]]\n[[li_]]\n|| x || @<y\nz>@ ||\n[[/li]]\n[[/ol]]"
        ),
        "<ol>\n<li>a[[li_]]<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>x</td>\n</tr>\n</table>z&gt;@ ||<br />\n[[/li]]</li>\n</ol>",
    );
    assert_eq!(
        render_wikidot(
            "[[ul_]]\n[[li]]a[[/li]]\n[[li_]]\n|| x || @<y\nz>@ ||\n[[/li]]\n[[/ul]]"
        ),
        "<ul>\n<li>a[[li_]]<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>x</td>\n</tr>\n</table>z&gt;@ ||<br />\n[[/li]]</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot(
            "[[ol_]]\n[[li]]a[[/li]]\n[[li_]]\n|| x || y ||\n[[/li]]\n[[/ol]]"
        ),
        "<ol>\n<li>a[[li_]]<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>x</td>\n<td>y</td>\n</tr>\n</table>[[/li]]</li>\n</ol>",
    );
    assert_eq!(
        render_wikidot(
            "[[ul_]]\n[[li]]a[[/li]]\n[[li_]]\n|| x || y ||\nz\n[[/li]]\n[[/ul]]"
        ),
        "<ul>\n<li>a[[li_]]<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>x</td>\n<td>y</td>\n</tr>\n</table>z<br />\n[[/li]]</li>\n</ul>",
    );

    // refcorr168 #346: unscored [[/ul]] immediately before [[collapsible]] keeps <br />,
    // while blank-separated and scored [[ul_]] omit it.
    assert!(
        render_wikidot(
            "[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n[[collapsible show=\"+ M\"]]\nb\n[[/collapsible]]"
        )
        .starts_with("<ul>\n<li>a</li>\n</ul><br />\n<div class=\"collapsible-block\">")
    );
    assert!(
        render_wikidot(
            "[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[collapsible show=\"+ M\"]]\nb\n[[/collapsible]]"
        )
        .starts_with("<ul>\n<li>a</li>\n</ul><div class=\"collapsible-block\">")
    );
    assert!(
        render_wikidot(
            "[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n[[collapsible show=\"+ M\"]]\nb\n[[/collapsible]]"
        )
        .starts_with("<ul>\n<li>a</li>\n</ul><div class=\"collapsible-block\">")
    );

    // refcorr168 #349: blank-line paragraph crossing [[/li]] joins the first loose run
    // into <p>...</p> and leaves the trailing run after the blank line bare.
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]**bold**\n\n//italic//[[/li]]\n[[li_]]x\n\ny[[/li]]\n[[/ul]]"
        ),
        "<ul>\n<li><strong>bold</strong>\n<p><em>italic</em>[[li_]]x</p>\ny[[/li]]</li>\n</ul><br />\n",
    );

    // refcorr168 #354: mid-line `x [[ol]] y` before unmatched [[ol]] keeps bare lead + <br />.
    // The mid-line `before [[ul]]...[[/ul]]` lead also dissolves, per the
    // refcorr352-z04 live capture (the older refcorr168/170 control records
    // that wrapped it were never live captures), and the terminal <br />
    // after the mid-line [[/ul]] matches that capture as well.
    assert_eq!(
        render_wikidot("x [[ol]] y\n[[ol]]\n[[li]]a[[/li]]\n[[/ol]]"),
        "x<ol>\n<li style=\"list-style: none\">y<br />\n[[ol]]</li>\n<li>a</li>\n</ol><br />\n",
    );
    assert_eq!(
        render_wikidot("before [[ul]][[li]]a[[/li]][[/ul]]"),
        "before<ul>\n<li>a</li>\n</ul><br />\n",
    );

    // refcorr168 #355: unmatched nested [[ol]] inside outer [[ul]][[li]] stays literal
    // instead of consuming the enclosing [[ol]] closer.
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]\nx [[ol]] y\n[[ol]]\n[[li]]a[[/li]]\n[[/ol]]\n[[/li]]\n[[/ul]]"
        ),
        "<ul>\n<li>x\n<ol>\n<li style=\"list-style: none\">y<br />\n[[ol]]</li>\n<li>a</li>\n</ol>\n</li>\n</ul><br />\n",
    );

    // refcorr168 #356: trailing same-line text after blockquote inside [[li]] stays bare
    // without <p>, while leading-newline multi-paragraph [[li]] control keeps <p>b<br /></p>.
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]\n> a [[li]] b\n[[/li]]\n[[li]]c[[/li]]\n[[/ul]]"),
        "<ul>\n<li><blockquote><p>a [[li]] b</p></blockquote>[[/li]]<br />\n[[li]]c</li>\n</ul><br />\n",
    );
    // Superseded by REFCORR360 (cu19): ordinary root item blank runs collapse.
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]\na\n\nb\n[[/li]]\n[[/ul]]"),
        "<ul>\n<li>ab<br /></li>\n</ul><br />\n",
    );
}

#[test]
fn wikidot_historical_explicit_list_and_crossed_collapsible_parity() {
    // refcorr123 #178 and REFCORR428: a [[collapsible]] directly inside [[ul]]/[[ol]]
    // uses `list-style: none; display: inline`, whether or not it closes in the list.
    let crossed_ul =
        render_wikidot("[[ul]][[collapsible]][[li]]a[[/ul]][[/li]][[/collapsible]]");
    assert!(
        crossed_ul.starts_with(
            "<ul>\n<li style=\"list-style: none; display: inline\">\n<div class=\"collapsible-block\">"
        ),
        "unexpected crossed ul+collapsible HTML: {crossed_ul:?}",
    );
    assert!(
        crossed_ul.contains("<p>[[li]]a</p>") && crossed_ul.ends_with("</ul>\n[[/li]]"),
        "unexpected crossed ul+collapsible tail: {crossed_ul:?}",
    );

    let crossed_ol =
        render_wikidot("[[ol]][[collapsible]][[li]]a[[/ol]][[/li]][[/collapsible]]");
    assert!(
        crossed_ol.starts_with(
            "<ol>\n<li style=\"list-style: none; display: inline\">\n<div class=\"collapsible-block\">"
        ),
        "unexpected crossed ol+collapsible HTML: {crossed_ol:?}",
    );

    let crossed_no_li = render_wikidot("[[ul]][[collapsible]]a[[/ul]][[/collapsible]]");
    assert!(
        crossed_no_li.starts_with(
            "<ul>\n<li style=\"list-style: none; display: inline\">\n<div class=\"collapsible-block\">"
        ),
        "unexpected crossed ul+collapsible without li HTML: {crossed_no_li:?}",
    );

    let uncrossed_ul = render_wikidot("[[ul]][[collapsible]]a[[/collapsible]][[/ul]]");
    assert!(
        uncrossed_ul.starts_with(
            "<ul>\n<li style=\"list-style: none; display: inline\">\n<div class=\"collapsible-block\">"
        ),
        "unexpected uncrossed ul+collapsible HTML: {uncrossed_ul:?}",
    );

    // refcorr86 (superseded by refcorr87/refcorr100) live-verified controls:
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a[[/li]]\ntail\n[[/ul]]"),
        "<ul>\n<li>atail</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul]]\nfirst\n\nsecond\n[[/ul]]"),
        "<ul>\n<li style=\"list-style: none\">firstsecond</li>\n</ul><br />\n",
    );

    // refcorr94/refcorr95 controls; the mid-line [[ul]] lead expectation
    // follows the refcorr352-z04 live capture (see the #354 note above),
    // including its terminal <br />:
    assert_eq!(
        render_wikidot("before [[ul]][[li]]a[[/li]][[/ul]]"),
        "before<ul>\n<li>a</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot(
            "before [[ul]]\n[[li]]\n[[code]]\nx\n[[/code]]\n[[/li]]\n[[/ul]] after"
        ),
        "before<ul>\n<li><div class=\"code\">\n<pre><code>x</code></pre></div><br /></li>\n</ul>\nafter",
    );
}

#[test]
fn wikidot_refcorr170_explicit_list_parity() {
    // refcorr170 #360: mid-line prose before scored [[ul_]] at EOF stays bare;
    // the unscored [[ul]] lead dissolves too, per the refcorr352-z04 live
    // capture (the refcorr170 control record that wrapped it was not a
    // live capture), with the capture's terminal <br /> after [[/ul]].
    assert_eq!(
        render_wikidot("pre [[ul_]]\n[[li]]a[[/li]]\n[[/ul]]"),
        "pre<ul>\n<li>a</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot("before [[ul]][[li]]a[[/li]][[/ul]]"),
        "before<ul>\n<li>a</li>\n</ul><br />\n",
    );

    // refcorr170 #361: blockquote pipe table inside scored [[ul_]] omits spurious <br />.
    assert_eq!(
        render_wikidot("[[ul_]]\n[[li_]]a\n> || x || y ||\n[[/li]]\n[[/ul]]"),
        "<ul>\n<li style=\"list-style: none\">[[li_]]a<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>x</td>\n<td>y</td>\n</tr>\n</table></blockquote>[[/li]]</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot("> || x || y ||"),
        "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>x</td>\n<td>y</td>\n</tr>\n</table></blockquote>",
    );

    // refcorr170 #362: [[/li]] inside a nested explicit list after a prior closed [[li]]
    // closes the enclosing [[li]], collapses blank breaks under scored outer [[ul_]],
    // trims trailing space before nested <ol>, and leaves the outer [[/li]] literal.
    assert_eq!(
        render_wikidot(
            "[[ul_]]\n[[li]]a [[ol]][[li]]sub1[[/li]][[li_]]sub2\n\nafter[[/li]][[/ol]][[/li]]\n[[/ul]]"
        ),
        "<ul>\n<li>a\n<ol>\n<li>sub1[[li_]]sub2after</li>\n</ol>\n[[/li]]</li>\n</ul>",
    );

    // refcorr170 #366: valid [[table]]...[[/table]] before [[ul]] and [[span]] after [[/ul]],
    // plus rejected-table blank-line control before [[ul_]].
    assert_eq!(
        render_wikidot(
            "[[table]][[row]][[cell]]a[[/cell]][[/row]][[/table]]\n[[ul]][[li]]b[[/li]][[/ul]]\n[[span]]c[[/span]]"
        ),
        "<table>\n<tr>\n<td>a</td>\n</tr>\n</table><ul>\n<li>b</li>\n</ul><span>c</span>",
    );
    assert_eq!(
        render_wikidot(
            "[[table]]\n[[row]][[cell]]lead[[/row]]\n[[/table]]   \n\n[[ul_]]\n[[li]]x[[/li]]\n[[/ul]]"
        ),
        "[[table]]<br />\n[[row]][[cell]]lead[[/row]]<br />\n[[/table]]<ul>\n<li>x</li>\n</ul>",
    );

    // refcorr170 #368: [[li]] ending in a native list followed by a loose tail before
    // [[collapsible]] wraps the loose lead in <p>.
    let i368 = render_wikidot(
        "[[ul]]\n[[li]]\n* a\n[[/li]]\n[[li_]]second\n[[collapsible show=\"x\" hide=\"y\"]]col[[/collapsible]]\n[[/li]]\n[[/ul]]",
    );
    assert!(
        i368.starts_with(
            "<ul>\n<li>\n<ul>\n<li>a</li>\n</ul>\n\n<p>[[li_]]second</p>\n<div class=\"collapsible-block\">"
        ),
        "unexpected #368 HTML head: {i368:?}",
    );
    assert!(
        i368.ends_with("</div><br />\n[[/li]]</li>\n</ul><br />\n"),
        "unexpected #368 HTML tail: {i368:?}",
    );

    // refcorr170 #371: scored [[ul_]] followed by trailing horizontal whitespace + blank line
    // preserves the final blank-separated paragraph inside [[li]] and wraps trailing prose in <p>.
    assert_eq!(
        render_wikidot(
            "[[ul_]][[li]]**b**\n\n//i//[[/li]][[li_]]l2[[/li]][[/ul]]\t\n\nx"
        ),
        "<ul>\n<li><strong>b</strong>\n<p><em>i</em>[[li_]]l2[[/li]]</p>\n</li>\n</ul><p>x</p>",
    );
    assert_eq!(
        render_wikidot("[[ul_]]\n[[li]]\np1\n\np2\n[[/li]]\n[[/ul]]"),
        "<ul>\n<li>p1p2<br /></li>\n</ul>",
    );

    // refcorr170 #372: unmatched block closers after [[/ul]]/[[/ol]] join without spurious <br />,
    // while matched [[cell]]...[[/cell]] control stays intact.
    assert_eq!(
        render_wikidot("[[ul_]]\nitem\n[[/ul]]\n[[/cell]]"),
        "<ul>\n<li style=\"list-style: none\">item</li>\n</ul>\n[[/cell]]",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]item[[/li]]\n[[/ul]]\n[[/cell]]"),
        "<ul>\n<li>item</li>\n</ul>\n[[/cell]]",
    );
    assert_eq!(
        render_wikidot("[[ul_]]\nitem\n[[/ul]]\n[[/div]]"),
        "<ul>\n<li style=\"list-style: none\">item</li>\n</ul>\n[[/div]]",
    );
    assert_eq!(
        render_wikidot("[[ol_]]\nitem\n[[/ol]]\n[[/table]]"),
        "<ol>\n<li style=\"list-style: none\">item</li>\n</ol>\n[[/table]]",
    );
    assert_eq!(
        render_wikidot(
            "[[table]][[row]][[cell]]\n[[ul]][[li]]item[[/li]][[/ul]]\n[[/cell]][[/row]][[/table]]"
        ),
        "<table>\n<tr>\n<td>\n<ul>\n<li>item</li>\n</ul>\n</td>\n</tr>\n</table>",
    );
}

#[test]
fn wikidot_refcorr175_explicit_list_and_paragraph_parity() {
    // refcorr175 #377: prose before scored [[ul_]]/[[ol_]] with an internal blank line
    // inside [[li]] or loose [[li_]] wraps in <p>, and blank lines inside loose [[li_]]
    // text collapse without emitting <br />.
    assert_eq!(
        render_wikidot(
            "After:\n[[ul_]]\n[[li]]a[[/li]]\n[[li_]]b\n\nc[[/li]]\n[[/ul]]\n"
        ),
        "<p>After:</p><ul>\n<li>a[[li_]]bc[[/li]]</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot(
            "After:\n[[ol_]]\n[[li]]a[[/li]]\n[[li_]]b\n\nc[[/li]]\n[[/ol]]\n"
        ),
        "<p>After:</p><ol>\n<li>a[[li_]]bc[[/li]]</li>\n</ol>",
    );
    assert_eq!(
        render_wikidot("After:\n[[ul_]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n"),
        "<p>After:</p><ul>\n<li>ab</li>\n</ul>",
    );

    // refcorr175 #378: [[li]] ending in [[math]] followed by loose [[li_]] + [[code]]
    // wraps [[li_]] in <p> in both scored [[ul_]] and unscored [[ul]], while [[code]]-ended
    // [[li]] control stays unwrapped.
    assert_eq!(
        render_wikidot(
            "[[ul_]]\n[[li]]\n[[math lm]]\ny + 2\n[[/math]]\n[[/li]]\n[[li_]]\n[[code]]\nb = 2\n[[/code]]\n[[/li]]\n[[/ul]]\n",
        ),
        "<ul>\n<li><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} y + 2 \\end{equation}</div>\n<p>[[li_]]</p>\n<div class=\"code\">\n<pre><code>b = 2</code></pre></div><br />\n[[/li]]</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]\n[[math lm]]\ny + 2\n[[/math]]\n[[/li]]\n[[li_]]\n[[code]]\nb = 2\n[[/code]]\n[[/li]]\n[[/ul]]\n",
        ),
        "<ul>\n<li><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} y + 2 \\end{equation}</div>\n<p>[[li_]]</p>\n<div class=\"code\">\n<pre><code>b = 2</code></pre></div><br />\n[[/li]]</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot(
            "[[ul_]]\n[[li]]\n[[code]]\na = 1\n[[/code]]\n[[/li]]\n[[li_]]\n[[code]]\nb = 2\n[[/code]]\n[[/li]]\n[[/ul]]\n",
        ),
        "<ul>\n<li><div class=\"code\">\n<pre><code>a = 1</code></pre></div><br />\n[[li_]]<div class=\"code\">\n<pre><code>b = 2</code></pre></div><br />\n[[/li]]</li>\n</ul>",
    );

    // refcorr175 #379: pipe table before scored [[ul_]] interacts with the glued list
    // line (swallowing math-prefixed list prefix or trailing line, or rejecting the
    // pipe table at EOF), while unscored [[ul]] keeps table and list separate.
    assert_eq!(
        render_wikidot(
            "|| c1 || c2 ||\n\n[[ul_]]\n[[li]]\n[[math lm]]\ny + 2\n[[/math]]\n[[/li]]\n[[li_]]\n[[code]]\nb = 2\n[[/code]]\n[[/li]]\n[[/ul]]\n",
        ),
        "<table class=\"wiki-content-table\">\n<tr>\n<td>c1</td>\n<td>c2</td>\n</tr>\n</table><p>[[li_]]</p><div class=\"code\">\n<pre><code>b = 2</code></pre></div><br />\n[[/li]]",
    );
    assert_eq!(
        render_wikidot("|| c1 || c2 ||\n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n"),
        "|| c1 || c2 ||<ul>\n<li>a</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot(
            "|| c1 || c2 ||\n\n[[ul]]\n[[li]]\n[[math lm]]\ny + 2\n[[/math]]\n[[/li]]\n[[li_]]\n[[code]]\nb = 2\n[[/code]]\n[[/li]]\n[[/ul]]\n",
        ),
        "<table class=\"wiki-content-table\">\n<tr>\n<td>c1</td>\n<td>c2</td>\n</tr>\n</table><ul>\n<li><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} y + 2 \\end{equation}</div>\n<p>[[li_]]</p>\n<div class=\"code\">\n<pre><code>b = 2</code></pre></div><br />\n[[/li]]</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("|| c1 || c2 ||\n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\nafter\n"),
        "<table class=\"wiki-content-table\">\n<tr>\n<td>c1</td>\n<td>c2</td>\n</tr>\n</table>",
    );

    // refcorr175 #380: mid-line prose before [[ul]] with an internal blank line inside
    // loose [[li_]] wraps the prefix in <p> and emits the EOF trailing <br />.
    assert_eq!(
        render_wikidot(
            "prefix [[ul]]\n[[li]]a[[/li]]\n[[li_]]\n> quote\n\nsecond para\n[[/li]]\n[[/ul]]\n",
        ),
        "<p>prefix</p><ul>\n<li>a[[li_]]<blockquote><p>quote</p></blockquote>second para<br />\n[[/li]]</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("prefix [[ul]]\n[[li]]a[[/li]]\n[[li_]]b\n\nc[[/li]]\n[[/ul]]\n"),
        "<p>prefix</p><ul>\n<li>a[[li_]]bc[[/li]]</li>\n</ul><br />\n",
    );

    // refcorr175 #381: [[ul]] with native-list [[li]] + loose [[li_]] blockquote keeps
    // trailing loose text bare at EOF and wraps it in <p> (without spurious <br /> after
    // the inner native list) when content follows after a blank line.
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]\n* native 1\n[[/li]]\n[[li_]]\n> quote\n\nsecond para\n[[/li]]\n[[/ul]]\n",
        ),
        "<ul>\n<li>\n<ul>\n<li>native 1</li>\n</ul>\n\n<p>[[li_]]</p>\n<blockquote><p>quote</p></blockquote>second para<br />\n[[/li]]</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]\n* native 1\n[[/li]]\n[[li_]]\n> quote\n\nsecond para\n[[/li]]\n[[/ul]]\n\nafter\n",
        ),
        "<ul>\n<li>\n<ul>\n<li>native 1</li>\n</ul>\n\n<p>[[li_]]</p>\n<blockquote><p>quote</p></blockquote>\n<p>second para<br />\n[[/li]]</p>\n</li>\n</ul><br />\nafter",
    );
}

#[test]
fn wikidot_refcorr177_explicit_list_table_and_tabview_parity() {
    // refcorr177 #385: trailing horizontal whitespace before blank lines in loose [[li_]]
    // text collapses bare at EOF, and wraps the post-blank tail in <p> when content follows.
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[li_]]b\t\n\nc[[/li]]\n[[/ol]]\n"),
        "<ul>\n<li>a[[li_]]bc[[/li]]</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[li_]]b  \n\nc[[/li]]\n[[/ul]]\n"),
        "<ul>\n<li>a[[li_]]bc[[/li]]</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]a[[/li]]\n[[li_]]b\t\n\nc[[/li]]\n[[/ol]]\n[[ol]]\n[[li]]d[[/li]]\n[[/li]]\n[[/ul]]\nAfter\n",
        ),
        "<ul>\n<li>a[[li_]]b\n<p>c[[/li]]</p>\n</li>\n</ul><ol>\n<li>d[[/li]]</li>\n</ol>\nAfter",
    );

    // refcorr177 #386: nested scored [[ol_]] with [[li]] + [[li_]] + blank line pairs the
    // inner [[li]] cleanly, collapses at EOF, and wraps the final blank-line segment in <p>
    // when trailing prose follows the closing tags.
    assert_eq!(
        render_wikidot(
            "Lead\n[[ul_]]\n[[li]]outer1\n[[ol_]]\n[[li]]inner1\n[[li_]]inner2\n\ninner3[[/li]]\n[[/ol]]\n[[/li]]\n[[/ul]]\n",
        ),
        "<p>Lead</p><ul>\n<li>outer1\n<ol>\n<li>inner1<br />\n[[li_]]inner2inner3</li>\n</ol>\n</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot(
            "Lead\n[[ul_]]\n[[li]]outer1\n[[ol_]]\n[[li]]inner1\n[[li_]]inner2\n\ninner3[[/li]]\n[[/ol]]\n[[/li]]\n[[/ul]]\nTail\n",
        ),
        "<p>Lead</p><ul>\n<li>outer1\n<ol>\n<li>inner1<br />\n[[li_]]inner2\n<p>inner3</p>\n</li>\n</ol>\n</li>\n</ul>\nTail",
    );
    assert_eq!(
        render_wikidot(
            "[[ul_]]\n[[li]]outer1\n[[ol_]]\n[[li]]inner1\n[[li_]]inner2\n\ninner3[[/li]]\n[[/ol]]\n[[/li]]\n[[/ul]]\nTail\n",
        ),
        "<ul>\n<li>outer1\n<ol>\n<li>inner1<br />\n[[li_]]inner2\n<p>inner3</p>\n</li>\n</ol>\n</li>\n</ul>\nTail",
    );

    // refcorr177 #390: pipe table inside an explicit list consumes immediately following
    // blank-line newlines so no spurious <br /> is emitted after </table>.
    assert_eq!(
        render_wikidot(
            "[[ul_]]\n[[li]]a[[/li]]\n[[li_]]\n|| p1 || p2 ||\n\nafter\n[[/li]]\n[[/ul]]\n",
        ),
        "<ul>\n<li>a[[li_]]<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>p1</td>\n<td>p2</td>\n</tr>\n</table>after<br />\n[[/li]]</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]a[[/li]]\n[[li_]]\n|| p1 || p2 ||\n\nafter\n[[/li]]\n[[/ul]]\n",
        ),
        "<ul>\n<li>a[[li_]]<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>p1</td>\n<td>p2</td>\n</tr>\n</table>after<br />\n[[/li]]</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot(
            "[[ul_]]\n[[li]]a[[/li]]\n[[li_]]\n|| p1 || p2 ||\nafter\n[[/li]]\n[[/ul]]\n",
        ),
        "<ul>\n<li>a[[li_]]<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>p1</td>\n<td>p2</td>\n</tr>\n</table>after<br />\n[[/li]]</li>\n</ul>",
    );

    // refcorr177 #391: single newline between [[/ul]]/[[/ol]] and [[tabview]] omits
    // spurious <br />, while a blank line keeps <br />.
    for input in [
        "[[ul]]\n[[li]]item[[/li]]\n[[/ul]]\n[[tabview]]\n[[tab T]]\nbody\n[[/tab]]\n[[/tabview]]\n",
        "[[ul]]\n[[li]]item[[/li]]\n[[/ul]]\n[[tabview]][[tab T]]body[[/tab]][[/tabview]]\n",
        "[[ul]][[li]]item[[/li]][[/ul]]\n[[tabview]]\n[[tab T]]\nbody\n[[/tab]]\n[[/tabview]]\n",
        "[[ul_]]\n[[li]]item[[/li]]\n[[/ul]]\n[[tabview]]\n[[tab T]]\nbody\n[[/tab]]\n[[/tabview]]\n",
    ] {
        let html = render_wikidot(input);
        assert!(
            html.starts_with("<ul>\n<li>item</li>\n</ul><div id=\"wiki-tabview-"),
            "expected no <br /> before tabview for {input:?}, got {html:?}",
        );
    }
    let bq_html = render_wikidot(
        "> [[ul]]\n> [[li]]item[[/li]]\n> [[/ul]]\n> [[tabview]]\n> [[tab T]]\n> body\n> [[/tab]]\n> [[/tabview]]\n",
    );
    assert!(
        bq_html
            .starts_with("<blockquote><ul>\n<li>item</li>\n</ul><div id=\"wiki-tabview-"),
        "{bq_html}",
    );
    let single_line = render_wikidot(
        "[[ul]][[li]]x[[/li]][[/ul]]\n[[tabview]][[tab A]]hi[[/tab]][[/tabview]]",
    );
    assert!(
        single_line.starts_with("<ul>\n<li>x</li>\n</ul><div id=\"wiki-tabview-"),
        "{single_line}",
    );
    let blank_line = render_wikidot(
        "[[ul]][[li]]x[[/li]][[/ul]]\n\n[[tabview]][[tab A]]hi[[/tab]][[/tabview]]",
    );
    assert!(
        blank_line.starts_with("<ul>\n<li>x</li>\n</ul><br />\n<div id=\"wiki-tabview-"),
        "{blank_line}",
    );
}

#[test]
fn wikidot_refcorr177_i393_collapsible_ol_underscore_in_li_parity() {
    // i393-min-collapsible-ol-underscore-in-li: [[/li_]] and [[/ol_]] are literal
    // text, not list/item closers, and nested [[ol_]] stays literal when the single
    // remaining [[/ul]] is already needed by the enclosing [[ul]].
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]\n[[collapsible show=\"S\" hide=\"H\"]]\n[[ol_]]\n[[li_]]x[[/li_]]\n[[/ol_]]\n[[/collapsible]]\n[[/li]]\n[[/ul]]\n",
        ),
        "<ul>\n<li>\n<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">S</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></div><div class=\"collapsible-block-content\"><p>[[ol_]]<br />\n[[li_]]x[[/li_]]<br />\n[[/ol_]]</p></div></div></div><br /></li>\n</ul><br />\n",
    );

    // i393-two-li-underscore-in-collapsible: multiple [[li_]]...[[/li_]] lines inside
    // [[collapsible]] stay inside the collapsible paragraph without closing it early.
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]\n[[collapsible show=\"S\" hide=\"H\"]]\n[[ol_]]\n[[li_]]a[[/li_]]\n[[li_]]b[[/li_]]\n[[/ol_]]\n[[/collapsible]]\n[[/li]]\n[[/ul]]\n",
        ),
        "<ul>\n<li>\n<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">S</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></div><div class=\"collapsible-block-content\"><p>[[ol_]]<br />\n[[li_]]a[[/li_]]<br />\n[[li_]]b[[/li_]]<br />\n[[/ol_]]</p></div></div></div><br /></li>\n</ul><br />\n",
    );

    // i393-var-collapsible-ol-underscore-with-second-ul: with a second [[/ul]] ahead,
    // [[ol_]] opens inside [[collapsible]], borrows the first [[/ul]], emits an explicit
    // </li> on the outer [[li]], and keeps the trailing [[ul]] literal inside the outer list.
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]\n[[collapsible show=\"S\" hide=\"H\"]]\n[[ol_]]\n[[li_]]x[[/li_]]\n[[/ol_]]\n[[/collapsible]]\n[[/li]]\n[[/ul]]\n[[ul]]\n[[li]]y[[/li]]\n[[/ul]]\n",
        ),
        "<ul>\n<li>\n<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">S</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></div><div class=\"collapsible-block-content\"><ol>\n<li style=\"list-style: none\">[[li_]]x[[/li_]]<br />\n[[/ol_]]</li>\n</ol></div></div></div><br /></li>\n<li style=\"list-style: none\">[[ul]]</li>\n<li>y</li>\n</ul><br />\n",
    );
}

#[test]
fn wikidot_refcorr179_explicit_list_table_and_blockquote_parity() {
    // #397: pipe table inside an explicit list followed by literal [[/li]][[/ul]]
    // wraps the post-table tail in <p> when trailing content follows, while keeping
    // the EOF control bare.
    assert_eq!(
        render_wikidot(
            "[[ul_]][[li]]u1[[/li]][[li_]]u2\n\n|| a || b ||\n[[/li]][[/ul]]\ngamma",
        ),
        "<ul>\n<li>u1[[li_]]u2<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n<p>[[/li]]</p>\n</li>\n</ul>\ngamma",
    );
    assert_eq!(
        render_wikidot("[[ul_]][[li]]u1[[/li]][[li_]]u2\n\n|| a || b ||\n[[/li]][[/ul]]",),
        "<ul>\n<li>u1[[li_]]u2<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>[[/li]]</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot(
            "[[ul]][[li]]u1[[/li]][[li_]]u2\n\n|| a || b ||\n[[/li]][[/ul]]\ngamma",
        ),
        "<ul>\n<li>u1[[li_]]u2<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n<p>[[/li]]</p>\n</li>\n</ul>\ngamma",
    );
    assert_eq!(
        render_wikidot(
            "[[ul_]][[li]]u1[[/li]][[li_]]u2\n\n|| a || b ||\n[[/li]][[/ul]]\n\ngamma",
        ),
        "<ul>\n<li>u1[[li_]]u2<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n<p>[[/li]]</p>\n</li>\n</ul>\ngamma",
    );
    assert_eq!(
        render_wikidot(
            "[[ul_]][[li]]u1[[/li]][[li]]u2\n\n|| a || b ||\nafter\n[[/li]][[/ul]]\ngamma",
        ),
        "<ul>\n<li>u1</li>\n<li>u2<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n<p>after<br /></p>\n</li>\n</ul>\ngamma",
    );

    // #398: outer [[li]] across crossed [[ul_]]/[[ol_]] with literal [[li_]] collapses
    // at EOF and wraps the blank-separated tail in <p> when trailing prose follows.
    assert_eq!(
        render_wikidot(
            "[[ul_]]\n[[li]]one\n[[ol_]]\n[[li_]]sub1\n\nsub2[[/li]]\n[[/ul]]\n[[/ol]]",
        ),
        "<ul>\n<li>one\n<ol>\n<li style=\"list-style: none\">[[li_]]sub1sub2</li>\n</ol>\n</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot(
            "Intro\n[[ul_]]\n[[li]]one\n[[ol_]]\n[[li_]]sub1\t\n\nsub2[[/li]]\n[[/ul]]\n[[/ol]]\nAfter",
        ),
        "<p>Intro</p><ul>\n<li>one\n<ol>\n<li style=\"list-style: none\">[[li_]]sub1\n<p>sub2</p>\n</li>\n</ol>\n</li>\n</ul>\nAfter",
    );
    assert_eq!(
        render_wikidot(
            "[[ol_]]\n[[li]]one\n[[ul_]]\n[[li_]]sub1\n\nsub2[[/li]]\n[[/ol]]\n[[/ul]]",
        ),
        "<ol>\n<li>one\n<ul>\n<li style=\"list-style: none\">[[li_]]sub1sub2</li>\n</ul>\n</li>\n</ol>",
    );
    assert_eq!(
        render_wikidot(
            "Intro\n[[ul_]]\n[[li]]one\n[[ol_]]\n[[li_]]sub1\n\nsub2[[/li]]\n[[/ul]]\n[[/ol]]\nAfter",
        ),
        "<p>Intro</p><ul>\n<li>one\n<ol>\n<li style=\"list-style: none\">[[li_]]sub1\n<p>sub2</p>\n</li>\n</ol>\n</li>\n</ul>\nAfter",
    );
    assert_eq!(
        render_wikidot(
            "[[ul_]]\n[[li]]one\n[[ol_]]\n[[li]]sub1[[/li]]\n[[/ul]]\n[[/ol]]",
        ),
        "<ul>\n<li>one\n<ol>\n<li style=\"list-style: none\">[[li]]sub1</li>\n</ol>\n</li>\n</ul>",
    );

    // #399: unclosed > [[ol_]]/[[ol]] cross-paired with later [[/ul]] outside the
    // blockquote hoists shallow text out of the blockquote and merges trailing text
    // into <p>t5 t6</p>, while keeping the EOF control bare before unclosed <ul>.
    assert_eq!(
        render_wikidot("> [[ol_]]t3\n\nt5\n[[/ul]]t6"),
        "<blockquote><ol>\n<li style=\"list-style: none\">t3</li>\n</ol></blockquote><p>t5 t6</p>",
    );
    assert_eq!(
        render_wikidot("> [[ol_]]t3\n\nt5\n[[/ul]]"),
        "<blockquote><ol>\n<li style=\"list-style: none\">t3</li>\n</ol></blockquote>\nt5\n<ul>\n",
    );
    assert_eq!(
        render_wikidot("> [[ol_]]t3\n\nt5\n[[/ul]]\nt6"),
        "<blockquote><ol>\n<li style=\"list-style: none\">t3</li>\n</ol></blockquote><p>t5 t6</p>",
    );
    assert_eq!(
        render_wikidot("> [[ol]]t3\n\nt5\n[[/ul]]t6"),
        "<blockquote><ol>\n<li style=\"list-style: none\">t3</li>\n</ol></blockquote><p>t5 t6</p>",
    );
    assert_eq!(
        render_wikidot("> [[ol_]]t3\n\nt5[[/ul]]t6"),
        "<blockquote><ol>\n<li style=\"list-style: none\">t3</li>\n</ol></blockquote><p>t5 t6</p>",
    );
}

#[test]
fn wikidot_refcorr100_to_110_explicit_list_parity() {
    let render = |source: &str| {
        let page_info = dummy_page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut preprocessed = source.to_owned();
        ftml::preprocess_for_layout(&mut preprocessed, settings.layout);
        let tokens = ftml::tokenize(&preprocessed);
        let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    // refcorr100::p04_sameline_space_tail
    assert_eq!(
        render("[[ul]]\n[[li]]a[[/li]] tail\n[[/ul]]"),
        "<ul>\n<li>a tail</li>\n</ul><br />\n"
    );
    // control: newline-separated tail still glues without leading space
    assert_eq!(
        render("[[ul]]\n[[li]]a[[/li]]\ntail\n[[/ul]]"),
        "<ul>\n<li>atail</li>\n</ul><br />\n"
    );
    // refcorr102::lead_then_code_block
    assert_eq!(
        render("**[[ul]]\n[[li]]\na\n\n[[code]]\nk\n[[/code]]\n[[/li]]\n[[/ul]]**"),
        "<p>**</p><ul>\n<li>a<div class=\"code\">\n<pre><code>k</code></pre></div><br /></li>\n</ul>\n**"
    );
    // refcorr102::p04_explist_unified_normalizer_quirks
    assert_eq!(
        render(
            "[[ul id=\" u-list\" class=\"a\x1bb\x7fc\" data-Empty=\"\"]]\n[[li class=\"\" data-Item=\"x\x7fy\"]]A[[/li]]\n[[/ul]]"
        ),
        "<ul id=\"u-list\" class=\"abc\" data-empty=\"\">\n<li data-item=\"xy\">A</li>\n</ul><br />\n"
    );
    // refcorr106::c04_ul_li_table_crossed
    assert_eq!(
        render(
            "[[ul]][[li]][[table]][[row]][[cell]]x[[/li]][[/ul]][[/cell]][[/row]][[/table]]"
        ),
        "<ul>\n<li><table>\n<tr>\n<td>x</td>\n</tr>\n</table>\n"
    );
    // control: uncrossed table inside explicit list still closes cleanly
    assert_eq!(
        render(
            "[[ul]][[li]][[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]][[/li]][[/ul]]"
        ),
        "<ul>\n<li><table>\n<tr>\n<td>x</td>\n</tr>\n</table></li>\n</ul><br />\n"
    );
    // refcorr108::ak-004 (div-wrapped live capture; standalone root retains `<br />` per pinned live fixtures)
    assert_eq!(
        render(
            "[[div class=\"case-ak-004\"]]\n* [[ul]]\n[[li]]x[[/li]]\n[[/ul]]\n[[/div]]"
        ),
        "<div class=\"case-ak-004\"><ul>\n<li>x</li>\n</ul></div>"
    );
    // refcorr108::ak-069 (REFCORR123 standalone root keeps EOF <br />; div-wrapped / space-led drop it)
    for (src, want) in [
        ("__[[ul]][[li]]////[[/li]][[/ul]]", "<p>__</p><br />\n"),
        ("a[[ul]][[li]]////[[/li]][[/ul]]", "<p>a</p><br />\n"),
        ("__ [[ul]][[li]]////[[/li]][[/ul]]", "<p>__</p>"),
        (
            "[[div class=\"case-ak-069\"]]\n__[[ul]][[li]]////[[/li]][[/ul]]\n[[/div]]",
            "<div class=\"case-ak-069\"><p>__</p></div>",
        ),
    ] {
        assert_eq!(render(src), want, "{src:?}");
    }
    // refcorr110::deg-cross-bq
    assert_eq!(
        render("> [[OL]]`c`[[/ul]]tail"),
        "<blockquote><p>`c`tail</p></blockquote>"
    );
}

#[test]
fn wikidot_refcorr182_mdlist_prose_before_split_li() {
    let render = |source: &str| {
        let page_info = dummy_page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut preprocessed = source.to_owned();
        ftml::preprocess_for_layout(&mut preprocessed, settings.layout);
        let tokens = ftml::tokenize(&preprocessed);
        let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    // Corrections: prose after inner markdown list before split [[li]] wraps in <p>
    // inside the same `<li style="list-style: none; display: inline">`
    assert_eq!(
        render("[[ul_]]\n# b\nx\n[[li]]c\n----\nd\n[[/li]]\n[[/ul]]"),
        "<ul>\n<li style=\"list-style: none; display: inline\">\n<ol>\n<li>b</li>\n</ol>\n\n<p>x</p>\n</li>\n<li>c<hr>d<br /></li>\n</ul>"
    );
    assert_eq!(
        render("[[ul]]\n# b\nx\n[[li]]c\n----\nd\n[[/li]]\n[[/ul]]"),
        "<ul>\n<li style=\"list-style: none; display: inline\">\n<ol>\n<li>b</li>\n</ol>\n\n<p>x</p>\n</li>\n<li>c<hr>d<br /></li>\n</ul><br />\n"
    );
    // Variations: scored [[ol_]], blank-line split, blockquote split, hr-end
    assert_eq!(
        render("[[ol_]]\n* b\nx\n[[li]]c\n----\nd\n[[/li]]\n[[/ol]]"),
        "<ol>\n<li style=\"list-style: none; display: inline\">\n<ul>\n<li>b</li>\n</ul>\n\n<p>x</p>\n</li>\n<li>c<hr>d<br /></li>\n</ol>"
    );
    assert_eq!(
        render("[[ul_]]\n# b\nx\n[[li]]c\n\nd\n[[/li]]\n[[/ul]]"),
        "<ul>\n<li style=\"list-style: none; display: inline\">\n<ol>\n<li>b</li>\n</ol>\n\n<p>x</p>\n</li>\n<li>cd<br /></li>\n</ul>"
    );
    assert_eq!(
        render("[[ul]]\n# b\nx\n[[li]]c\n\nd\n[[/li]]\n[[/ul]]"),
        "<ul>\n<li style=\"list-style: none; display: inline\">\n<ol>\n<li>b</li>\n</ol>\n\n<p>x</p>\n</li>\n<li>cd<br /></li>\n</ul><br />\n"
    );
    assert_eq!(
        render("[[ul_]]\n# b\nx\n[[li]]c\n> q\nd\n[[/li]]\n[[/ul]]"),
        "<ul>\n<li style=\"list-style: none; display: inline\">\n<ol>\n<li>b</li>\n</ol>\n\n<p>x</p>\n</li>\n<li>c<blockquote><p>q</p></blockquote>d<br /></li>\n</ul>"
    );
    assert_eq!(
        render("[[ul_]]\n# b\nx\n[[li]]c\n----\n[[/li]]\n[[/ul]]"),
        "<ul>\n<li style=\"list-style: none; display: inline\">\n<ol>\n<li>b</li>\n</ol>\n\n<p>x</p>\n</li>\n<li>c<hr></li>\n</ul>"
    );
    // Variations without split literal lead keep bare `x` inside the inline <li>
    assert_eq!(
        render("[[ul_]]\n# b\nx\n[[li]]c\nd\n[[/li]]\n[[/ul]]"),
        "<ul>\n<li style=\"list-style: none; display: inline\">\n<ol>\n<li>b</li>\n</ol>\nx</li>\n<li>c<br />\nd<br /></li>\n</ul>"
    );
    assert_eq!(
        render("[[ul_]]\n# b\nx\n[[li]]\n----\nd\n[[/li]]\n[[/ul]]"),
        "<ul>\n<li style=\"list-style: none; display: inline\">\n<ol>\n<li>b</li>\n</ol>\nx</li>\n<li><hr>d<br /></li>\n</ul>"
    );
    // Controls
    assert_eq!(
        render("[[ul_]]\nx\n[[li]]c\n----\nd\n[[/li]]\n[[/ul]]"),
        "<ul>\n<li style=\"list-style: none\">x</li>\n<li>c<hr>d<br /></li>\n</ul>"
    );
    assert_eq!(
        render("[[ul_]]\n[[li_]]a\n# b\n# b2\n[[/li]]\n[[li]]c\nd\n[[/li]]\n[[/ul]]"),
        "<ul>\n<li style=\"list-style: none\">[[li_]]a\n<ol>\n<li>b</li>\n<li>b2</li>\n</ol>\n[[/li]]</li>\n<li>c<br />\nd<br /></li>\n</ul>"
    );
}

#[test]
fn wikidot_refcorr108_112_ak071_empty_list_fused_close() {
    let render = |source: &str| {
        let page_info = dummy_page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut preprocessed = source.to_owned();
        ftml::preprocess_for_layout(&mut preprocessed, settings.layout);
        let tokens = ftml::tokenize(&preprocessed);
        let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let cases = [
        (
            "[[#ifexpr 1 == 1 | [[span]][[/span]] | [[ul]][[/ul]]]]",
            "<p>[[span[[/span]] |</p>\n]]",
        ),
        ("[[ul]][[/ul]]\nx", "x"),
        (
            "[[ul]]\n[[li]]fused[[/li]]]\n[[/ul]]]",
            "<ul>\n<li>fused]</li>\n</ul>\n]",
        ),
        ("[[ul]][[/ul]]]", "]"),
        ("foo [[ul]][[/ul]]]", "<p>foo</p>\n]"),
        ("foo [[ul]][[/ul]]]]", "<p>foo</p>\n]]"),
        ("foo [[ol]][[/ol]]]]", "<p>foo</p>\n]]"),
        ("foo [[ul]]\n[[/ul]]]]", "<p>foo</p>\n]]"),
        ("foo [[ul]][[li]][[/li]][[/ul]]]]", "<p>foo</p>\n]]"),
        (
            "[[ul]]\n[[li]]a [[ul]][[/ul]]][[/li]]\n[[/ul]]",
            "<ul>\n<li>a ]</li>\n</ul><br />\n",
        ),
    ];
    for (source, expected) in cases {
        assert_eq!(render(source), expected, "source: {source:?}");
    }
}

#[test]
fn wikidot_refcorr189_explist_para_and_math_between_li() {
    let render = |source: &str| {
        let page_info = dummy_page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut preprocessed = source.to_owned();
        ftml::preprocess_for_layout(&mut preprocessed, settings.layout);
        let tokens = ftml::tokenize(&preprocessed);
        let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    // All 15 live-verified cases from conformance/refcorr189 (#424 & #427).
    let math_eq = "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} a=b \\end{equation}</div>";
    let ul_math_between = format!("<ul>\n<li>A{math_eq}</li>\n<li>B</li>\n</ul><br />\n");
    let ol_math_between = format!("<ol>\n<li>A{math_eq}</li>\n<li>B</li>\n</ol><br />\n");
    let ul_math_first = format!(
        "<ul>\n<li style=\"list-style: none\">{math_eq}</li>\n<li>A</li>\n</ul><br />\n"
    );

    let cases: [(&str, &str, &str); 15] = [
        (
            "i424-live-witness-root-two-lines",
            "line1\nline2\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]",
            "line1<br />\nline2<br />\n<ul>\n<li>a</li>\n</ul><br />\n",
        ),
        (
            "i424-live-witness-after-heading",
            "+ H\nline1\nline2\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]",
            "<h1 id=\"toc0\"><span>H</span></h1>\nline1<br />\nline2<br />\n<ul>\n<li>a</li>\n</ul><br />\n",
        ),
        (
            "i424-var-two-lines-ol",
            "line1\nline2\n[[ol]]\n[[li]]a[[/li]]\n[[/ol]]",
            "line1<br />\nline2<br />\n<ol>\n<li>a</li>\n</ol><br />\n",
        ),
        (
            "i424-var-three-lines-ul",
            "line1\nline2\nline3\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]",
            "line1<br />\nline2<br />\nline3<br />\n<ul>\n<li>a</li>\n</ul><br />\n",
        ),
        (
            "i424-var-one-line-after-heading",
            "+ H\nlead\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]",
            "<h1 id=\"toc0\"><span>H</span></h1>\nlead<br />\n<ul>\n<li>a</li>\n</ul><br />\n",
        ),
        (
            "i424-var-before-heading",
            "line1\nline2\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n+ H2",
            "line1<br />\nline2<br />\n<ul>\n<li>a</li>\n</ul><br />\n<h1 id=\"toc0\"><span>H2</span></h1>",
        ),
        (
            "ctrl-i424-blank-line-before-ul",
            "line1\nline2\n\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]",
            "<p>line1<br />\nline2</p><ul>\n<li>a</li>\n</ul><br />\n",
        ),
        (
            "ctrl-i424-followed-by-blank-prose",
            "line1\nline2\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\nafter",
            "<p>line1<br />\nline2<br /></p><ul>\n<li>a</li>\n</ul><br />\nafter",
        ),
        (
            "ctrl-i424-followed-by-1nl-prose",
            "line1\nline2\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\nafter",
            "<p>line1<br />\nline2<br /></p><ul>\n<li>a</li>\n</ul>\nafter",
        ),
        (
            "ctrl-i424-inside-div",
            "[[div]]\nline1\nline2\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n[[/div]]",
            "<div><p>line1<br />\nline2<br /></p><ul>\n<li>a</li>\n</ul></div>",
        ),
        (
            "ctrl-i424-inside-blockquote",
            "> line1\n> line2\n> [[ul]]\n> [[li]]a[[/li]]\n> [[/ul]]",
            "<blockquote>line1<br />\nline2<br />\n<ul>\n<li>a</li>\n</ul><br /></blockquote>",
        ),
        (
            "i427-live-witness-ul-math-between-li",
            "[[ul]]\n[[li]]A[[/li]]\n[[math]]\na=b\n[[/math]]\n[[li]]B[[/li]]\n[[/ul]]",
            &ul_math_between,
        ),
        (
            "i427-var-ol-math-between-li",
            "[[ol]]\n[[li]]A[[/li]]\n[[math]]\na=b\n[[/math]]\n[[li]]B[[/li]]\n[[/ol]]",
            &ol_math_between,
        ),
        (
            "ctrl-i427-math-blank-before-next-li",
            "[[ul]]\n[[li]]A[[/li]]\n[[math]]\na=b\n[[/math]]\n\n[[li]]B[[/li]]\n[[/ul]]",
            &ul_math_between,
        ),
        (
            "ctrl-i427-math-before-first-li",
            "[[ul]]\n[[math]]\na=b\n[[/math]]\n[[li]]A[[/li]]\n[[/ul]]",
            &ul_math_first,
        ),
    ];

    for (id, source, expected) in cases {
        assert_eq!(render(source), expected, "refcorr189 case {id}");
    }
}

#[test]
fn wikidot_refcorr193_deflist_and_explist_parity() {
    let render = |source: &str| {
        let page_info = dummy_page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut preprocessed = source.to_owned();
        ftml::preprocess_for_layout(&mut preprocessed, settings.layout);
        let tokens = ftml::tokenize(&preprocessed);
        let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let clear_both = "<div style=\"clear:both; height: 0px; font-size: 1px\"></div>";
    let clear_left = "<div style=\"clear:left; height: 0px; font-size: 1px\"></div>";
    let clear_right = "<div style=\"clear:right; height: 0px; font-size: 1px\"></div>";

    let i433_v1 = format!(
        "<ul>\n<li>{clear_right}<dl>\n<dt>T1</dt>\n<dd>D1</dd>\n<dt>T2</dt>\n<dd>D2</dd>\n</dl>\n</li>\n<li>b</li>\n</ul><br />\n"
    );
    let i434_w2 = format!(
        "<ul>\n<li style=\"list-style: none\">a{clear_both}\n<p>b</p>\n</li>\n</ul>{clear_left}"
    );
    let i434_v4 = format!(
        "<ul>\n<li style=\"list-style: none\">a<hr>\n<p>b</p>\n</li>\n</ul>{clear_both}"
    );
    let i434_v2 = format!("<ul>\n<li>a{clear_both}\n<p>b</p>\n</li>\n</ul>\nafter");
    let i434_c2 = format!(
        "<ul>\n<li style=\"list-style: none\">a{clear_both}b</li>\n</ul><br />\n"
    );

    // All 16 live-verified cases from conformance/refcorr193 (#432, #433, #434).
    let cases: [(&str, &str, &str); 16] = [
        (
            "i432-live-witness-ul",
            ": term : def\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]",
            "<dl>\n<dt>term</dt>\n<dd>def</dd>\n</dl>\n<ul>\n<li>a</li>\n</ul><br />\n",
        ),
        (
            "i432-live-witness-hr-singleline-ul",
            "----\n: term : def\n[[ul]][[li]]a[[/li]][[/ul]]",
            "<hr><dl>\n<dt>term</dt>\n<dd>def</dd>\n</dl>\n<ul>\n<li>a</li>\n</ul><br />\n",
        ),
        (
            "i432-var-multi-item-ol",
            ": t1 : d1\n: t2 : d2\n[[ol]][[li]]a[[/li]][[/ol]]",
            "<dl>\n<dt>t1</dt>\n<dd>d1</dd>\n<dt>t2</dt>\n<dd>d2</dd>\n</dl>\n<ol>\n<li>a</li>\n</ol><br />\n",
        ),
        (
            "i432-var-scored-ul",
            ": term : def\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]",
            ": term : def<ul>\n<li>a</li>\n</ul>",
        ),
        (
            "ctrl-i432-colon-prose-before-ul",
            "lead : text\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\nafter",
            "<p>lead : text<br /></p><ul>\n<li>a</li>\n</ul><br />\nafter",
        ),
        (
            "i433-live-witness-li-hr-deflist",
            "[[ul]]\n[[li]]\n----\n: T : D\n[[/li]]\n----\n[[li]]b[[/li]]\n[[/ul]]",
            "<ul>\n<li><hr><dl>\n<dt>T</dt>\n<dd>D</dd>\n</dl>\n<hr></li>\n<li>b</li>\n</ul><br />\n",
        ),
        (
            "i433-var-li-clearfloat-multi-deflist",
            "[[ul]]\n[[li]]\n~~~~>\n: T1 : D1\n: T2 : D2\n[[/li]]\n[[li]]b[[/li]]\n[[/ul]]",
            &i433_v1,
        ),
        (
            "i433-var-scored-ul-li-hr-deflist",
            "[[ul_]]\n[[li]]\n----\n: T : D\n[[/li]]\n[[li]]b[[/li]]\n[[/ul]]",
            "<ul>\n<li><hr><dl>\n<dt>T</dt>\n<dd>D</dd>\n</dl>\n</li>\n<li>b</li>\n</ul>",
        ),
        (
            "ctrl-i433-li-prose-with-colon",
            "[[ul]]\n[[li]]a\n----\nT : D\n[[/li]]\n[[li]]b[[/li]]\n[[/ul]]",
            "<ul>\n<li>a<hr>T : D<br /></li>\n<li>b</li>\n</ul><br />\n",
        ),
        (
            "i434-live-witness-li-hr-blank-loose-after",
            "[[ul]]\n[[li]]a\n----\n[[/li]]\n\nb[[/li]] [[/ul]]\nafter",
            "<ul>\n<li>a<hr>\n<p>b[[/li]]</p>\n</li>\n</ul>\nafter",
        ),
        (
            "i434-live-witness-noli-clearfloat-mismatch",
            "[[ul]]a\n~~~~\nb[[/ol]]\n~~~~<",
            &i434_w2,
        ),
        (
            "i434-var-noli-hr-before-clearfloat",
            "[[ul]]a\n----\nb[[/ul]]\n~~~~",
            &i434_v4,
        ),
        (
            "i434-var-li-clearfloat-blank-loose-after",
            "[[ul]]\n[[li]]a\n~~~~\n[[/li]]\n\nb[[/ul]]\nafter",
            &i434_v2,
        ),
        (
            "ctrl-i434-li-hr-blank-loose-eof",
            "[[ul]]\n[[li]]a\n----\n[[/li]]\n\nb[[/li]] [[/ul]]",
            "<ul>\n<li>a<hr>b[[/li]]</li>\n</ul><br />\n",
        ),
        (
            "ctrl-i434-noli-clearfloat-eof",
            "[[ul]]a\n~~~~\nb[[/ol]]",
            &i434_c2,
        ),
        (
            "ctrl-i434-noli-hr-before-hr",
            "[[ul]]a\n----\nb[[/ul]]\n----",
            "<ul>\n<li style=\"list-style: none\">a<hr>b</li>\n</ul><br />\n<hr>",
        ),
    ];

    for (id, source, expected) in cases {
        assert_eq!(render(source), expected, "refcorr193 case {id}");
    }
}

#[test]
fn wikidot_refcorr196_explist_para_ifexpr_parity() {
    let render = |source: &str| {
        let page_info = dummy_page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut preprocessed = source.to_owned();
        ftml::preprocess_for_layout(&mut preprocessed, settings.layout);
        let tokens = ftml::tokenize(&preprocessed);
        let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    // All 16 live-verified cases from conformance/refcorr196 (#453-#456).
    // #453 (4/4), #454 (4/4), and #456 (4/4) plus i455-ctrl-no-ifexpr match live Wikidot.
    // Deferred (out-of-ownership):
    // - #455 (3 ifexpr cases): preproc/mod.rs runs parser_functions before
    //   whitespace collapse, erasing the post-ifexpr 3rd newline.
    let cases: [(&str, &str, &str); 16] = [
        (
            "i453-live-witness",
            "[[ul]]\n[[li]]\n: dt1 : dd1\n[[/li]]\n[[li]]\n----\n: dt2 : dd2\ntrailing prose\n[[/li]]\n[[li_]]\n: dt3 : dd3\n[[/li]]\n[[/ul]]\n[[ol]]\n[[li]]\n: dt4 : dd4\n+ Heading in li\n: dt5 : dd5\n[[/li]]\n[[/ol]]",
            "<ul>\n<li>: dt1 : dd1<br /></li>\n<li><hr><dl>\n<dt>dt2</dt>\n<dd>dd2</dd>\n</dl>\ntrailing prose<br />\n[[li_]]<br />\n<dl>\n<dt>dt3</dt>\n<dd>dd3</dd>\n</dl>\n\n<p>[[/li]]</p>\n</li>\n</ul><ol>\n<li>: dt4 : dd4<h1 id=\"toc0\"><span>Heading in li</span></h1><dl>\n<dt>dt5</dt>\n<dd>dd5</dd>\n</dl>\n</li>\n</ol><br />\n",
        ),
        (
            "i453-var-min-heading",
            "[[ul]]\n[[li]]\n: dt1 : dd1\n[[/li]]\n[[li_]]\n: dt2 : dd2\n[[/li]]\n[[/ul]]\n[[ol]]\n[[li]]\nlead\n+ H\n[[/li]]\n[[/ol]]",
            "<ul>\n<li>: dt1 : dd1<br />\n[[li_]]<br />\n<dl>\n<dt>dt2</dt>\n<dd>dd2</dd>\n</dl>\n\n<p>[[/li]]</p>\n</li>\n</ul><ol>\n<li>lead<h1 id=\"toc0\"><span>H</span></h1></li>\n</ol><br />\n",
        ),
        (
            "i453-var-horiz-in-ol",
            "[[ul]]\n[[li]]\n: dt1 : dd1\n[[/li]]\n[[li_]]\n: dt2 : dd2\n[[/li]]\n[[/ul]]\n[[ol]]\n[[li]]\nlead\n----\nafter\n[[/li]]\n[[/ol]]",
            "<ul>\n<li>: dt1 : dd1<br />\n[[li_]]<br />\n<dl>\n<dt>dt2</dt>\n<dd>dd2</dd>\n</dl>\n\n<p>[[/li]]</p>\n</li>\n</ul><ol>\n<li>lead<hr>after<br /></li>\n</ol><br />\n",
        ),
        (
            "i453-ctrl-no-split-ol",
            "[[ul]]\n[[li]]\n: dt1 : dd1\n[[/li]]\n[[li_]]\n: dt2 : dd2\n[[/li]]\n[[/ul]]\n[[ol]]\n[[li]]\nplain item\n[[/li]]\n[[/ol]]",
            "<ul>\n<li>: dt1 : dd1<br />\n[[li_]]<br />\n<dl>\n<dt>dt2</dt>\n<dd>dd2</dd>\n</dl>\n[[/li]]</li>\n</ul><ol>\n<li>plain item<br /></li>\n</ol><br />\n",
        ),
        (
            "i454-live-witness",
            "[[ul]]\n[[li]] four [[/li]]\n: midt : midd\n[[li]] five [[/li]]\n[[/ul]]",
            "<ul>\n<li>four : midt : midd</li>\n<li>five</li>\n</ul><br />\n",
        ),
        (
            "i454-var-plain-prose",
            "[[ul]]\n[[li]] four [[/li]]\nloose text\n[[li]] five [[/li]]\n[[/ul]]",
            "<ul>\n<li>four loose text</li>\n<li>five</li>\n</ul><br />\n",
        ),
        (
            "i454-var-no-trailing-space",
            "[[ul]]\n[[li]]four[[/li]]\n: midt : midd\n[[li]]five[[/li]]\n[[/ul]]",
            "<ul>\n<li>four: midt : midd</li>\n<li>five</li>\n</ul><br />\n",
        ),
        (
            "i454-ctrl-normal-li",
            "[[ul]]\n[[li]] four [[/li]]\n[[li]] five [[/li]]\n[[/ul]]",
            "<ul>\n<li>four</li>\n<li>five</li>\n</ul><br />\n",
        ),
        (
            "i455-live-witness",
            "[[ul]]\n[[li]] a [[/li]]\n[[/ul]]\n\n\n\n[[#ifexpr 1]]\n: t : d\n[[/ifexpr]]",
            "<ul>\n<li>a</li>\n</ul><dl>\n<dt>t</dt>\n<dd>d</dd>\n</dl>\n<p>[[/ifexpr]]</p>",
        ),
        (
            "i455-var-ifexpr-table",
            "[[ul]]\n[[li]] a [[/li]]\n[[/ul]]\n\n\n\n[[#ifexpr 1]]\n|| a || b ||\n[[/ifexpr]]",
            "<ul>\n<li>a</li>\n</ul><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p>[[/ifexpr]]</p>",
        ),
        (
            "i455-var-ifexpr-prose",
            "[[ul]]\n[[li]] a [[/li]]\n[[/ul]]\n\n\n\n[[#ifexpr 1]]\nhello\n[[/ifexpr]]",
            "<ul>\n<li>a</li>\n</ul><p>hello<br />\n[[/ifexpr]]</p>",
        ),
        (
            "i455-ctrl-no-ifexpr",
            "[[ul]]\n[[li]] a [[/li]]\n[[/ul]]\n\n\n\n: t : d",
            "<ul>\n<li>a</li>\n</ul><br />\n<dl>\n<dt>t</dt>\n<dd>d</dd>\n</dl>\n",
        ),
        (
            "i456-live-witness",
            "[[ol]]\n+ H\n[[/ol]]",
            "<ol>\n<li style=\"list-style: none; display: inline\"><h1 id=\"toc0\"><span>H</span></h1></li>\n</ol><br />\n",
        ),
        (
            "i456-var-ul-heading",
            "[[ul]]\n+ H\n[[/ul]]",
            "<ul>\n<li style=\"list-style: none; display: inline\"><h1 id=\"toc0\"><span>H</span></h1></li>\n</ul><br />\n",
        ),
        (
            "i456-var-ol-div",
            "[[ol]]\n[[div]]\nhello\n[[/div]]\n[[/ol]]",
            "<ol>\n<li style=\"list-style: none; display: inline\"><div><p>hello</p></div></li>\n</ol><br />\n",
        ),
        (
            "i456-ctrl-crossed-div",
            "[[div]]\n[[ol]]\n[[/div]]\n[[/ol]]",
            "<ul>\n<li style=\"list-style: none\"><br />\n\n",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render(source), expected, "refcorr196 case {id}");
    }
}

#[test]
fn wikidot_refcorr201_explist_deflist_clearfloat_ifexpr_parity() {
    let render = |source: &str| {
        let page_info = dummy_page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut preprocessed = source.to_owned();
        ftml::preprocess_for_layout(&mut preprocessed, settings.layout);
        let tokens = ftml::tokenize(&preprocessed);
        let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let cases: [(&str, &str, &str); 28] = [
        (
            "rc201-463-witness",
            "[[ul]]\n[[li]]\n+ Heading in li\n: dt : dd in li\n> quote in li\n[[/li]]\n[[/ul]]",
            "<ul>\n<li><h1 id=\"toc0\"><span>Heading in li</span></h1><dl>\n<dt>dt</dt>\n<dd>dd in li</dd>\n</dl>\n<blockquote><p>quote in li</p></blockquote></li>\n</ul><br />\n",
        ),
        (
            "rc201-463-var-before-horiz",
            "[[ul]]\n[[li]]\n+ Heading in li\n: dt : dd in li\n----\n[[/li]]\n[[/ul]]",
            "<ul>\n<li><h1 id=\"toc0\"><span>Heading in li</span></h1><dl>\n<dt>dt</dt>\n<dd>dd in li</dd>\n</dl>\n<hr></li>\n</ul><br />\n",
        ),
        (
            "rc201-463-var-before-blank-prose",
            "[[ul]]\n[[li]]\n+ Heading in li\n: dt : dd in li\n\nafter text\n[[/li]]\n[[/ul]]",
            "<ul>\n<li><h1 id=\"toc0\"><span>Heading in li</span></h1><dl>\n<dt>dt</dt>\n<dd>dd in li</dd>\n</dl>\nafter text<br /></li>\n</ul><br />\n",
        ),
        (
            "rc201-463-ctrl-first-in-li",
            "[[ul]]\n[[li]]\n: dt : dd in li\n> quote in li\n[[/li]]\n[[/ul]]",
            "<ul>\n<li>: dt : dd in li<blockquote><p>quote in li</p></blockquote></li>\n</ul><br />\n",
        ),
        (
            "rc201-464-witness",
            "[[ul]]\n[[li]]\n~~~~\n[[/li]]\nTrailing text\n[[/ul]]\n\nAfter",
            "<ul>\n<li><div style=\"clear:both; height: 0px; font-size: 1px\"></div>\n<p>Trailing text</p>\n</li>\n</ul><br />\nAfter",
        ),
        (
            "rc201-464-var-horiz",
            "[[ul]]\n[[li]]\n----\n[[/li]]\nTrailing text\n[[/ul]]\n\nAfter",
            "<ul>\n<li><hr>\n<p>Trailing text</p>\n</li>\n</ul><br />\nAfter",
        ),
        (
            "rc201-464-var-ol",
            "[[ol]]\n[[li]]\n~~~~\n[[/li]]\nTrailing text\n[[/ol]]\n\nAfter",
            "<ol>\n<li><div style=\"clear:both; height: 0px; font-size: 1px\"></div>\n<p>Trailing text</p>\n</li>\n</ol><br />\nAfter",
        ),
        (
            "rc201-464-var-single-nl-after",
            "[[ul]]\n[[li]]\n~~~~\n[[/li]]\nTrailing text\n[[/ul]]\nAfter",
            "<ul>\n<li><div style=\"clear:both; height: 0px; font-size: 1px\"></div>\n<p>Trailing text</p>\n</li>\n</ul>\nAfter",
        ),
        (
            "rc201-464-ctrl-eof",
            "[[ul]]\n[[li]]\n~~~~\n[[/li]]\nTrailing text\n[[/ul]]",
            "<ul>\n<li><div style=\"clear:both; height: 0px; font-size: 1px\"></div>Trailing text</li>\n</ul><br />\n",
        ),
        (
            "rc201-465-witness",
            "[[ul]]\n[[li]]A[[/li]]\nTail\n[[#ifexpr 0]]\n[[li]]B[[/li]]\n[[/ul]]",
            "<ul>\n<li>ATail</li>\n<li>B</li>\n</ul><br />\n",
        ),
        (
            "rc201-465-var-authored-blank",
            "[[ul]]\n[[li]]A[[/li]]\nTail\n\n[[li]]B[[/li]]\n[[/ul]]",
            "<ul>\n<li>ATail</li>\n<li>B</li>\n</ul><br />\n",
        ),
        (
            "rc201-465-var-if-empty",
            "[[ul]]\n[[li]]A[[/li]]\nTail\n[[#if 0 | yes | ]]\n[[li]]B[[/li]]\n[[/ul]]",
            "<ul>\n<li>ATail</li>\n<li>B</li>\n</ul><br />\n",
        ),
        (
            "rc201-465-var-ol-ifexpr",
            "[[ol]]\n[[li]]A[[/li]]\nTail\n[[#ifexpr 0]]\n[[li]]B[[/li]]\n[[/ol]]",
            "<ol>\n<li>ATail</li>\n<li>B</li>\n</ol><br />\n",
        ),
        (
            "rc201-465-ctrl-ifexpr-nonempty",
            "[[ul]]\n[[li]]A[[/li]]\nTail\n[[#ifexpr 1 | Mid]]\n[[li]]B[[/li]]\n[[/ul]]",
            "<ul>\n<li>ATail<br />\nMid</li>\n<li>B</li>\n</ul><br />\n",
        ),
        (
            "rc206-i481-witness",
            "|| a ||\n\n[[ol_]]\n[[li]]x[[/li]]\n[[/ol]]\n\n|| c ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>\n<ol>\n<li>x</li>\n</ol>\n</td>\n<td>c</td>\n</tr>\n</table>",
        ),
        (
            "rc206-i481-var-ul-two-cols",
            "|| a || b ||\n\n[[ul_]]\n[[li]]x[[/li]]\n[[/ul]]\n\n|| c || d ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n<td>\n<ul>\n<li>x</li>\n</ul>\n</td>\n<td>c</td>\n<td>d</td>\n</tr>\n</table>",
        ),
        (
            "rc206-i481-var-ol-header-row",
            "||~ H ||\n\n[[ol_]]\n[[li]]x[[/li]]\n[[/ol]]\n\n||~ H2 ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<th>H</th>\n<td>\n<ol>\n<li>x</li>\n</ol>\n</td>\n<th>H2</th>\n</tr>\n</table>",
        ),
        (
            "rc206-i481-var-no-lead-pipe",
            "[[ol_]]\n[[li]]x[[/li]]\n[[/ol]]\n\n|| c ||",
            "<ol>\n<li>x</li>\n</ol>\n|| c ||",
        ),
        (
            "rc206-i481-ctrl-unscored-ol-blank-pipe",
            "[[ol]]\n[[li]]x[[/li]]\n[[/ol]]\n\n|| c ||",
            "<ol>\n<li>x</li>\n</ol><br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>c</td>\n</tr>\n</table>",
        ),
        (
            "rc206-i482-witness",
            "Lead\n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]   \n\nAfter",
            "<p>Lead</p><ul>\n<li>a</li>\n</ul><p>After</p>",
        ),
        (
            "rc206-i482-var-ol-trail-tab",
            "Lead\n\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]\t\n\nAfter",
            "<p>Lead</p><ol>\n<li>a</li>\n</ol><p>After</p>",
        ),
        (
            "rc206-i482-var-single-nl-after",
            "Lead\n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]   \nAfter",
            "<p>Lead</p><ul>\n<li>a</li>\n</ul>\n<br />\nAfter",
        ),
        (
            "rc206-i482-ctrl-no-after-eof",
            "Lead\n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]",
            "Lead<ul>\n<li>a</li>\n</ul>",
        ),
        (
            "rc206-i483-witness",
            "[[ul]]\n[[li]]\n* nat\n|| t1 || t2 ||\n[[/li]]\n[[/ul]]",
            "<ul>\n<li>\n<ul>\n<li>nat</li>\n</ul>\n<table class=\"wiki-content-table\">\n<tr>\n<td>t1</td>\n<td>t2</td>\n</tr>\n</table></li>\n</ul><br />\n",
        ),
        (
            "rc206-i483-var-ol-numbered-table",
            "[[ol]]\n[[li]]\n# num\n||~ H1 ||~ H2 ||\n|| a || b ||\n[[/li]]\n[[/ol]]",
            "<ol>\n<li>\n<ol>\n<li>num</li>\n</ol>\n<table class=\"wiki-content-table\">\n<tr>\n<th>H1</th>\n<th>H2</th>\n</tr>\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table></li>\n</ol><br />\n",
        ),
        (
            "rc206-i483-var-nested-ol-ul",
            "[[ol_]]\n[[li]]outer\n[[ul]]\n[[li]]\n* nat\n|| t1 || t2 ||\n[[/li]]\n[[/ul]]\n[[/li]]\n[[/ol]]",
            "<ol>\n<li>outer<br />\n\n<ul>\n<li>\n<ul>\n<li>nat</li>\n</ul>\n<table class=\"wiki-content-table\">\n<tr>\n<td>t1</td>\n<td>t2</td>\n</tr>\n</table></li>\n</ul>\n</li>\n</ol>",
        ),
        (
            "rc206-i478-ctrl-blank-line",
            "[[size 120%]]\n\n[[ul_]]\n[[li]]one[[/li]]\n[[/ul]]\n[[/size]]",
            "<ul>\n<li><span style=\"font-size:120%;\">one</span></li>\n</ul>",
        ),
        (
            "rc206-i478-ctrl-unscored-ul",
            "[[size 120%]]\n[[ul]]\n[[li]]one[[/li]]\n[[/ul]]\n[[/size]]",
            "<p><span style=\"font-size:120%;\"><br /></span></p><ul>\n<li><span style=\"font-size:120%;\">one</span></li>\n</ul>",
        ),
    ];

    let mut failures = Vec::new();
    for (id, source, expected) in cases {
        let actual = render(source);
        if actual != expected {
            failures.push(format!(
                "CASE {id}:\n  expected: {expected:?}\n  actual:   {actual:?}"
            ));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn wikidot_refcorr208_and_210_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "i488-witness",
            "[[ul]]\n[[li]]\n* nat\nplain after nat\n[[/li]]\n[[/ul]]",
            "<ul>\n<li>\n<ul>\n<li>nat</li>\n</ul>\nplain after nat<br /></li>\n</ul><br />\n",
        ),
        (
            "i488-var-hash-ol",
            "[[ol]]\n[[li]]\n# num\nplain after num\n[[/li]]\n[[/ol]]",
            "<ol>\n<li>\n<ol>\n<li>num</li>\n</ol>\nplain after num<br /></li>\n</ol><br />\n",
        ),
        (
            "i488-var-blank-after-nat",
            "[[ul]]\n[[li]]\n* nat\n\nplain after blank\n[[/li]]\n[[/ul]]",
            "<ul>\n<li>\n<ul>\n<li>nat</li>\n</ul>\nplain after blank<br /></li>\n</ul><br />\n",
        ),
        (
            "i489-witness",
            "[[ul]]\n[[li]]\n|| t1 || t2 ||\n[[/li]]\n[[/ul]]",
            "<ul>\n<li>|| t1 || t2 ||<br /></li>\n</ul><br />\n",
        ),
        (
            "i489-var-ol-compact-close",
            "[[ol]]\n[[li]]\n||a||b||\n[[/li]][[/ol]]",
            "<ol>\n<li>||a||b||<br /></li>\n</ol><br />\n",
        ),
        (
            "i489-ctrl-second-line-table",
            "[[ul]]\n[[li]]\nx\n|| t1 || t2 ||\n[[/li]]\n[[/ul]]",
            "<ul>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>t1</td>\n<td>t2</td>\n</tr>\n</table></li>\n</ul><br />\n",
        ),
        (
            "i490-witness",
            "[[ul_]]\n[[li]]\nx\n|| v ||\n\nafter\n[[/li]]\n[[/ul]]",
            "<ul>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>v</td>\n</tr>\n</table>after<br /></li>\n</ul>",
        ),
        (
            "i490-var-unscored-ul",
            "[[ul]]\n[[li]]\nx\n|| v ||\n\nafter\n[[/li]]\n[[/ul]]",
            "<ul>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>v</td>\n</tr>\n</table>after<br /></li>\n</ul><br />\n",
        ),
        (
            "i490-var-multi-row-ol",
            "[[ol_]]\n[[li]]\nx\n|| a || b ||\n|| c || d ||\n\ntail line\n[[/li]]\n[[/ol]]",
            "<ol>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n<tr>\n<td>c</td>\n<td>d</td>\n</tr>\n</table>tail line<br /></li>\n</ol>",
        ),
        (
            "i491-witness",
            "[[ul]]\n[[li]]\nx\n|| a ||\n* sub\n[[/li]]\n[[/ul]]",
            "<ul>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table>\n<ul>\n<li>sub</li>\n</ul>\n</li>\n</ul><br />\n",
        ),
        (
            "i491-var-scored-ol-hash",
            "[[ol_]]\n[[li]]\nx\n|| a ||\n# sub\n[[/li]]\n[[/ol]]",
            "<ol>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table>\n<ol>\n<li>sub</li>\n</ol>\n</li>\n</ol>",
        ),
        (
            "i491-ctrl-table-end-li",
            "[[ul]]\n[[li]]\nx\n|| a ||\n[[/li]]\n[[li]]y[[/li]]\n[[/ul]]",
            "<ul>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table></li>\n<li>y</li>\n</ul><br />\n",
        ),
        (
            "i492-witness",
            ": a : b\n[[ul_]]\n[[li]]x[[/li]]\n[[/ul]]\n: c : d",
            "<dl>\n<dt>a</dt>\n<dd>b<ul>\n<li>x</li>\n</ul>\n: c : d</dd>\n</dl>\n",
        ),
        (
            "i492-var-plain-tail",
            ": a : b\n[[ol_]]\n[[li]]x[[/li]]\n[[/ol]]\nplain tail",
            "<dl>\n<dt>a</dt>\n<dd>b<ol>\n<li>x</li>\n</ol>\nplain tail</dd>\n</dl>\n",
        ),
        (
            "i492-ctrl-eof-no-tail",
            ": a : b\n[[ul_]]\n[[li]]x[[/li]]\n[[/ul]]",
            ": a : b<ul>\n<li>x</li>\n</ul>",
        ),
        (
            "i494-witness",
            "Lead\n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[ol_]]\n[[li]]b[[/li]]\n[[/ol]]\n\nTail",
            "<p>Lead</p><ul>\n<li>a</li>\n</ul><ol>\n<li>b</li>\n</ol>\nTail",
        ),
        (
            "i494-var-three-scored-lists",
            "Lead\n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[ol_]]\n[[li]]b[[/li]]\n[[/ol]]\n\n[[ul_]]\n[[li]]c[[/li]]\n[[/ul]]\n\nTail",
            "<p>Lead</p><ul>\n<li>a</li>\n</ul><ol>\n<li>b</li>\n</ol><ul>\n<li>c</li>\n</ul>\nTail",
        ),
        (
            "i494-ctrl-no-tail-eof",
            "Lead\n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[ol_]]\n[[li]]b[[/li]]\n[[/ol]]",
            "Lead<ul>\n<li>a</li>\n</ul><ol>\n<li>b</li>\n</ol>",
        ),
        (
            "i495-witness-ul",
            "[[ul]]\n[[li]]--a\n\nb--[[/li]]\n[[/ul]]",
            "<ul>\n<li>&#8212;ab&#8212;</li>\n</ul><br />\n",
        ),
        (
            "i495-var-ol",
            "[[ol]]\n[[li]]--a\n\nb--[[/li]]\n[[/ol]]",
            "<ol>\n<li>&#8212;ab&#8212;</li>\n</ol><br />\n",
        ),
        (
            "i495-var-scored-ul",
            "[[ul_]]\n[[li]]--a\n\nb--[[/li]]\n[[/ul]]",
            "<ul>\n<li>&#8212;ab&#8212;</li>\n</ul>",
        ),
        (
            "i495-var-scored-ol-multi-blank",
            "[[ol_]]\n[[li]]--a\n\nb\n\nc--[[/li]]\n[[/ol]]",
            "<ol>\n<li>&#8212;a\n<p>b</p>\nc&#8212;</li>\n</ol>",
        ),
        (
            "i495-var-second-line-strike",
            "[[ul]]\n[[li]]--a\n\n--b--[[/li]]\n[[/ul]]",
            "<ul>\n<li>&#8212;a<span style=\"text-decoration: line-through;\">b</span></li>\n</ul><br />\n",
        ),
        (
            "i495-ctrl-first-line-strike-second-open",
            "[[ul]]\n[[li]]--a--\n\n--b[[/li]]\n[[/ul]]",
            "<ul>\n<li><span style=\"text-decoration: line-through;\">a</span>&#8212;b</li>\n</ul><br />\n",
        ),
        (
            "i495-var-trailing-table",
            "[[ul]]\n[[li]]--para1\n\npara2-- ^^up^^[[/li]]\n[[/ul]]\n\n|| a || b ||",
            "<ul>\n<li>&#8212;para1para2&#8212; <sup>up</sup></li>\n</ul><br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
        ),
        (
            "i495-var-scored-trailing-table",
            "[[ul_]]\n[[li]]--para1\n\npara2-- ^^up^^[[/li]]\n[[/ul]]\n\n|| a || b ||",
            "<ul>\n<li>&#8212;para1\n<p>para2&#8212; <sup>up</sup></p>\n</li>\n</ul>\n|| a || b ||",
        ),
        (
            "i495-ctrl-same-line-strike",
            "[[ul]]\n[[li]]--a b--[[/li]]\n[[/ul]]",
            "<ul>\n<li><span style=\"text-decoration: line-through;\">a b</span></li>\n</ul><br />\n",
        ),
        (
            "i495-ctrl-single-nl-strike",
            "[[ul]]\n[[li]]--a\nb--[[/li]]\n[[/ul]]",
            "<ul>\n<li><span style=\"text-decoration: line-through;\">a<br />\nb</span></li>\n</ul><br />\n",
        ),
    ];
    for &(id, source, expected) in cases {
        assert_eq!(render_wikidot(source), expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr211_parity() {
    const FN_REF: &str = "<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup>";
    const FN_HEAD: &str = "<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>.";
    let fn_wrap = |body: &str| format!("<p>x{FN_REF}</p>{FN_HEAD}\n{body}</div></div>");
    let lead_fn = |mid: &str| format!("Lead{FN_REF}{mid}{FN_HEAD} f</div></div>");

    let cases: &[(&str, &str, String)] = &[
        (
            "i499-witness-ol-scored",
            "x[[footnote]]\n[[ol_]]\n[[li]]a\n\nb[[/li]]\n[[/ol]]\n[[/footnote]]",
            fn_wrap("<ol>\n<li>ab</li>\n</ol>"),
        ),
        (
            "i499-var-ul-unscored",
            "x[[footnote]]\n[[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n[[/footnote]]",
            fn_wrap("<ul>\n<li>ab</li>\n</ul><br />\n"),
        ),
        (
            "i499-var-ol-scored-multi-blank",
            "x[[footnote]]\n[[ol_]]\n[[li]]a\n\nb\n\nc[[/li]]\n[[/ol]]\n[[/footnote]]",
            fn_wrap("<ol>\n<li>a\n<p>b</p>\nc</li>\n</ol>"),
        ),
        (
            "i499-ctrl-footnote-para-after-list",
            "x[[footnote]]\n[[ol_]]\n[[li]]a\n\nb[[/li]]\n[[/ol]]\n\ntail\n[[/footnote]]",
            fn_wrap("<ol>\n<li>a\n<p>b</p>\n</li>\n</ol>\ntail"),
        ),
        (
            "i500-witness-bof-spaces-ul",
            "[[footnoteblock]]   \n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]",
            "<br />\n<ul>\n<li>a</li>\n</ul><br />\n".to_string(),
        ),
        (
            "i500-var-bof-tab-ol",
            "[[footnoteblock]]\t\n[[ol]]\n[[li]]a[[/li]]\n[[/ol]]",
            "<br />\n<ol>\n<li>a</li>\n</ol><br />\n".to_string(),
        ),
        (
            "i500-var-bof-spaces-ul-scored",
            "[[footnoteblock]]   \n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]",
            "<ul>\n<li>a</li>\n</ul>".to_string(),
        ),
        (
            "i500-ctrl-bof-nospace-ul",
            "[[footnoteblock]]\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]",
            "<ul>\n<li>a</li>\n</ul><br />\n".to_string(),
        ),
        (
            "i500-ctrl-bof-spaces-para",
            "[[footnoteblock]]   \nhello",
            "<p><br />\nhello</p>".to_string(),
        ),
        (
            "i501-witness-footnote-ul-scored",
            "Lead[[footnote]]f[[/footnote]]\n[[ul_]]\n[[li]]item[[/li]]\n[[/ul]]",
            lead_fn("<ul>\n<li>item</li>\n</ul>"),
        ),
        (
            "i501-var-footnote-ol-scored",
            "Lead[[footnote]]f[[/footnote]]\n[[ol_]]\n[[li]]item[[/li]]\n[[/ol]]",
            lead_fn("<ol>\n<li>item</li>\n</ol>"),
        ),
        (
            "i501-ctrl-footnote-ul-unscored",
            "Lead[[footnote]]f[[/footnote]]\n[[ul]]\n[[li]]item[[/li]]\n[[/ul]]",
            lead_fn("<br />\n<ul>\n<li>item</li>\n</ul><br />\n"),
        ),
        (
            "i502-witness-ul-stray-li-strike",
            "[[ul]]\n[[li_]]--a[[/li]]\n\n[[li_]]b--[[/li]]\n[[/ul]]",
            "<ul>\n<li style=\"list-style: none\">[[li_]]&#8212;a[[/li]][[li_]]b&#8212;[[/li]]</li>\n</ul><br />\n".to_string(),
        ),
        (
            "i502-var-ol-scored-stray-li-strike",
            "[[ol_]]\n[[li_]]--a[[/li]]\n\n[[li_]]b--[[/li]]\n[[/ol]]",
            "<ol>\n<li style=\"list-style: none\">[[li_]]&#8212;a[[/li]][[li_]]b&#8212;[[/li]]</li>\n</ol>".to_string(),
        ),
        (
            "i502-ctrl-same-line-stray-li-strike",
            "[[ul]]\n[[li_]]--a[[/li]] [[li_]]b--[[/li]]\n[[/ul]]",
            "<ul>\n<li style=\"list-style: none\">[[li_]]<span style=\"text-decoration: line-through;\">a[<a href=\"/li]]\">[[li_</a>]b</span>[[/li]]</li>\n</ul><br />\n".to_string(),
        ),
        (
            "i503-witness-table-cell-ul-scored",
            "[[table]]\n[[row]]\n[[cell]]\n[[ul_]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td>\n<ul>\n<li>a\n<p>b</p>\n</li>\n</ul>\n</td>\n</tr>\n</table>".to_string(),
        ),
        (
            "i503-var-table-hcell-ol-unscored",
            "[[table]]\n[[row]]\n[[hcell]]\n[[ol]]\n[[li]]a\n\nb[[/li]]\n[[/ol]]\n[[/hcell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<th>\n<ol>\n<li>a\n<p>b</p>\n</li>\n</ol>\n</th>\n</tr>\n</table>".to_string(),
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
    let bib = render_wikidot(
        "Lead((bibcite k))\n[[ul_]]\n[[li]]item[[/li]]\n[[/ul]]\n[[bibliography]]\n: k : ref\n[[/bibliography]]",
    );
    assert!(
        bib.starts_with("Lead<a href=\"javascript:;\" class=\"bibcite\" id=\"bibcite-1-")
            && bib.ends_with("onclick=\"WIKIDOT.page.utils.scrollToReference('bibitem-1')\">1</a><ul>\n<li>item</li>\n</ul><div class=\"bibitems\"><div class=\"title\">Bibliography</div><div class=\"bibitem\" id=\"bibitem-1\">1. ref</div></div>"),
        "case i501-var-bibcite-ul-scored: {bib:?}",
    );
}

#[test]
fn wikidot_refcorr214_parity() {
    const FN_REF: &str = "<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup>";
    const FN_HEAD: &str = "<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>.";
    let fn_wrap = |body: &str| format!("<p>x{FN_REF}</p>{FN_HEAD}\n{body}</div></div>");
    let fn_wrap_inline =
        |body: &str| format!("<p>x{FN_REF}</p>{FN_HEAD} {body}</div></div>");
    let fnb_wrap =
        |tail: &str| format!("<p>Lead{FN_REF}</p>{FN_HEAD} f</div></div>{tail}");

    let cases: &[(&str, &str, String)] = &[
        (
            "i512-witness-ul-blank-tail",
            "x[[footnote]]\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\ntail\n[[/footnote]]",
            fn_wrap("<ul>\n<li>a</li>\n</ul><br />\ntail"),
        ),
        (
            "i512-var-ol-blank-tail",
            "x[[footnote]]\n[[ol]]\n[[li]]a[[/li]]\n[[/ol]]\n\ntail\n[[/footnote]]",
            fn_wrap("<ol>\n<li>a</li>\n</ol><br />\ntail"),
        ),
        (
            "i512-var-ul-blank-two-paras",
            "x[[footnote]]\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\np1\n\np2\n[[/footnote]]",
            fn_wrap("<ul>\n<li>a</li>\n</ul><br />\np1\n<p>p2</p>"),
        ),
        (
            "i512-ctrl-ul-single-nl-tail",
            "x[[footnote]]\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\ntail\n[[/footnote]]",
            fn_wrap("<ul>\n<li>a</li>\n</ul>\ntail"),
        ),
        (
            "i513-witness-footnote-strike-ul-scored",
            "x[[footnote]]\n--open\n\n[[ul_]]\n[[li]]mid[[/li]]\n[[/ul]]\n\nclose--\n[[/footnote]]",
            fn_wrap_inline("<span style=\"text-decoration: line-through;\">open</span>\n<ul>\n<li><span style=\"text-decoration: line-through;\">mid</span></li>\n</ul><span style=\"text-decoration: line-through;\">close</span>"),
        ),
        (
            "i513-var-footnote-strike-ol-scored",
            "x[[footnote]]\n--open\n\n[[ol_]]\n[[li]]mid[[/li]]\n[[/ol]]\n\nclose--\n[[/footnote]]",
            fn_wrap_inline("<span style=\"text-decoration: line-through;\">open</span>\n<ol>\n<li><span style=\"text-decoration: line-through;\">mid</span></li>\n</ol><span style=\"text-decoration: line-through;\">close</span>"),
        ),
        (
            "i513-var-root-strike-ul-scored",
            "--open\n\n[[ul_]]\n[[li]]mid[[/li]]\n[[/ul]]\n\nclose--",
            "<p><span style=\"text-decoration: line-through;\">open</span></p><ul>\n<li><span style=\"text-decoration: line-through;\">mid</span></li>\n</ul><span style=\"text-decoration: line-through;\">close</span>".to_string(),
        ),
        (
            "i513-ctrl-footnote-strike-ul-unscored",
            "x[[footnote]]\n--open\n\n[[ul]]\n[[li]]mid[[/li]]\n[[/ul]]\n\nclose--\n[[/footnote]]",
            fn_wrap_inline("&#8212;open\n<ul>\n<li>mid</li>\n</ul><br />\nclose&#8212;"),
        ),
        (
            "i514-witness-nonempty-fnb-spaces-ul-scored",
            "Lead[[footnote]]f[[/footnote]]\n[[footnoteblock]]   \n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]",
            fnb_wrap("<ul>\n<li>a</li>\n</ul>"),
        ),
        (
            "i514-var-nonempty-fnb-tab-ol-scored",
            "Lead[[footnote]]f[[/footnote]]\n[[footnoteblock]]\t\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]",
            fnb_wrap("<ol>\n<li>a</li>\n</ol>"),
        ),
        (
            "i514-ctrl-nonempty-fnb-spaces-ul-unscored",
            "Lead[[footnote]]f[[/footnote]]\n[[footnoteblock]]   \n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]",
            fnb_wrap("<br />\n<br />\n<ul>\n<li>a</li>\n</ul><br />\n"),
        ),
        (
            "i515-witness-cell-lead-ul-scored",
            "[[table]]\n[[row]]\n[[cell]]lead\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td>lead<ul>\n<li>a</li>\n</ul></td>\n</tr>\n</table>".to_string(),
        ),
        (
            "i515-var-cell-lead-ul-scored-blank-li",
            "[[table]]\n[[row]]\n[[cell]]lead\n[[ul_]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td><p>lead</p><ul>\n<li>a\n<p>b</p>\n</li>\n</ul></td>\n</tr>\n</table>".to_string(),
        ),
        (
            "i515-var-hcell-lead-ol-scored",
            "[[table]]\n[[row]]\n[[hcell]]lead\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]\n[[/hcell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<th>lead<ol>\n<li>a</li>\n</ol></th>\n</tr>\n</table>".to_string(),
        ),
        (
            "i515-ctrl-cell-lead-ul-unscored",
            "[[table]]\n[[row]]\n[[cell]]lead\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td>lead<br />\n<ul>\n<li>a</li>\n</ul></td>\n</tr>\n</table>".to_string(),
        ),
        (
            "i516-witness-cell-ul-p-strike-next-cell",
            "[[table]]\n[[row]]\n[[cell]]\n[[ul_]]\n[[li]]a\n\nb--[[/li]]\n[[/ul]]\n[[/cell]]\n[[cell]]--c[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td>\n<ul>\n<li>a\n<p>b&#8212;</p>\n</li>\n</ul>\n</td>\n<td>&#8212;c</td>\n</tr>\n</table>".to_string(),
        ),
        (
            "i516-var-cell-ol-p-strike-next-cell-ol",
            "[[table]]\n[[row]]\n[[cell]]\n[[ol]]\n[[li]]a\n\nb--[[/li]]\n[[/ol]]\n[[/cell]]\n[[cell]]\n[[ul_]]\n[[li]]--c[[/li]]\n[[/ul]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td>\n<ol>\n<li>a\n<p>b&#8212;</p>\n</li>\n</ol>\n</td>\n<td>\n<ul>\n<li>&#8212;c</li>\n</ul>\n</td>\n</tr>\n</table>".to_string(),
        ),
        (
            "i516-ctrl-cell-plain-strike-next-cell",
            "[[table]]\n[[row]]\n[[cell]]b--[[/cell]]\n[[cell]]--c[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td>b</td>\n<td>c</td>\n</tr>\n</table>".to_string(),
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr217_parity() {
    const FN_REF: &str = "<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup>";
    const FN_HEAD: &str = "<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>.";
    const BIB: &str = "<div class=\"bibitems\"><div class=\"title\">Bibliography</div><div class=\"bibitem\" id=\"bibitem-1\">1. Entry A1</div></div>";
    let fn_wrap = |body: &str| format!("<p>x{FN_REF}</p>{FN_HEAD}\n{body}</div></div>");

    let cases: &[(&str, &str, String)] = &[
        (
            "i527-witness-bof-fnb-ul-table",
            "[[footnoteblock]]   \n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n[[table]][[row]][[cell]]g[[/cell]][[/row]][[/table]]",
            "<p><br /></p><ul>\n<li>a</li>\n</ul><table>\n<tr>\n<td>g</td>\n</tr>\n</table>".to_string(),
        ),
        (
            "i527-var-bof-fnb-ol-table",
            "[[footnoteblock]]\t \n[[ol]]\n[[li]]a[[/li]]\n[[/ol]]\n\n[[ul_]]\n[[li]]b[[/li]]\n[[/ul]]\n[[table]][[row]][[cell]]g[[/cell]][[/row]][[/table]]",
            "<p><br /></p><ol>\n<li>a</li>\n</ol><br />\n<ul>\n<li>b</li>\n</ul><table>\n<tr>\n<td>g</td>\n</tr>\n</table>".to_string(),
        ),
        (
            "i527-ctrl-bof-fnb-ul-no-table",
            "[[footnoteblock]]   \n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]",
            "<br />\n<ul>\n<li>a</li>\n</ul><br />\n".to_string(),
        ),
        (
            "i528-witness-ul-bibliography",
            "[[ul]]\n[[li]]x[[/li]]\n[[/ul]]\n[[bibliography]]\n: a1 : Entry A1\n[[/bibliography]]",
            format!("<ul>\n<li>x</li>\n</ul><br />\n{BIB}"),
        ),
        (
            "i528-var-ol-blank-bibliography",
            "[[ol]]\n[[li]]x[[/li]]\n[[/ol]]\n\n[[bibliography]]\n: a1 : Entry A1\n[[/bibliography]]",
            format!("<ol>\n<li>x</li>\n</ol>{BIB}"),
        ),
        (
            "i528-ctrl-ul-scored-bibliography",
            "[[ul_]]\n[[li]]x[[/li]]\n[[/ul]]\n[[bibliography]]\n: a1 : Entry A1\n[[/bibliography]]",
            format!("<ul>\n<li>x</li>\n</ul>{BIB}"),
        ),
        (
            "i529-witness-footnote-strike-ul-ol-tail",
            "x[[footnote]]\n[[ul_]]\n[[li]]--next[[/li]]\n[[/ul]]\n\n[[ol]]\n[[li]]in-ol[[/li]]\n[[/ol]]\n\ntail--[[/footnote]]",
            fn_wrap("<ul>\n<li><span style=\"text-decoration: line-through;\">next</span></li>\n</ul>\n<ol>\n<li><span style=\"text-decoration: line-through;\">in-ol</span></li>\n</ol><span style=\"text-decoration: line-through;\"><br />\ntail</span>"),
        ),
        (
            "i529-var-root-strike-ul-blank-tail",
            "[[ul]]\n[[li]]--a[[/li]]\n[[/ul]]\n\nb--",
            "<ul>\n<li><span style=\"text-decoration: line-through;\">a</span></li>\n</ul><span style=\"text-decoration: line-through;\"><br />\nb</span>".to_string(),
        ),
        (
            "i529-ctrl-strike-across-li-blank-blocked",
            "[[ul_]]\n[[li]]--a\n\nb--[[/li]]\n[[/ul]]",
            "<ul>\n<li>&#8212;ab&#8212;</li>\n</ul>".to_string(),
        ),
        (
            "i530-witness-unclosed-ul-in-table-ol-eof",
            "[[table]][[row]][[cell]][[ul]][[li]]u[[/cell]][[/row]][[/table]]\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]",
            "<table>\n<tr>\n<td>\n<ul>\n<li>u</li>\n</ul>\n</td>\n</tr>\n</table>\n[[ol_]]<br />\n[[li]]a<br />\n".to_string(),
        ),
        (
            "i530-var-unclosed-ul-in-hcell-ul-eof",
            "[[table]][[row]][[hcell]][[ul]][[li]]h[[/hcell]][[/row]][[/table]]\n[[ul_]]\n[[li]]b[[/li]]\n[[/ul]]",
            "<table>\n<tr>\n<th>\n<ul>\n<li>h</li>\n</ul>\n</th>\n</tr>\n</table>\n[[ul_]]<br />\n[[li]]b<br />\n".to_string(),
        ),
        (
            "i530-ctrl-closed-ul-in-table-ol-eof",
            "[[table]][[row]][[cell]][[ul]][[li]]u[[/li]][[/ul]][[/cell]][[/row]][[/table]]\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]",
            "<table>\n<tr>\n<td>\n<ul>\n<li>u</li>\n</ul>\n</td>\n</tr>\n</table><ol>\n<li>a</li>\n</ol>".to_string(),
        ),
        (
            "i531-witness-upper-ul-scored-ol-footnote",
            "x[[footnote]][[UL_]]\n[[LI]]a[[/LI]]\n[[/UL]]\n\n[[ol_]]\n[[li]]b[[/li]]\n[[/ol]][[/footnote]]",
            fn_wrap("<ul>\n<li>a\n<ol>\n<li>b</li>\n</ol>\n</li>\n</ul>"),
        ),
        (
            "i531-var-upper-ul-scored-blank-li-ol-footnote",
            "x[[footnote]][[UL_]]\n[[LI]]--up1\n\nup2--[[/LI]]\n[[/UL]]\n\n[[ol_]]\n[[li]]low[[/li]]\n[[/ol]][[/footnote]]",
            fn_wrap("<ul>\n<li>&#8212;up1up2&#8212;\n<ol>\n<li>low</li>\n</ol>\n</li>\n</ul>"),
        ),
        (
            "i531-ctrl-upper-ul-unscored-single-closer",
            "[[UL]]A[[ul]]B[[/ul]]",
            "A[[ul]]B<br />\n".to_string(),
        ),
        (
            "i532-witness-table-cell-strike-ul-scored",
            "[[table]][[row]][[cell]]--start\n[[ul_]]\n[[li]]mid[[/li]]\n[[/ul]]\nend--[[/cell]][[/row]][[/table]]",
            "<table>\n<tr>\n<td><span style=\"text-decoration: line-through;\">start</span><ul>\n<li><span style=\"text-decoration: line-through;\">mid</span></li>\n</ul><span style=\"text-decoration: line-through;\">end</span></td>\n</tr>\n</table>".to_string(),
        ),
        (
            "i532-var-table-hcell-plain-ol-scored",
            "[[table]][[row]][[hcell]]lead\n[[ol_]]\n[[li]]item[[/li]]\n[[/ol]]\ntail[[/hcell]][[/row]][[/table]]",
            "<table>\n<tr>\n<th>lead<ol>\n<li>item</li>\n</ol>\ntail</th>\n</tr>\n</table>".to_string(),
        ),
        (
            "i532-ctrl-table-cell-strike-ul-unscored",
            "[[table]][[row]][[cell]]--start\n[[ul]]\n[[li]]mid[[/li]]\n[[/ul]]\nend--[[/cell]][[/row]][[/table]]",
            "<table>\n<tr>\n<td><span style=\"text-decoration: line-through;\">start<br /></span><ul>\n<li><span style=\"text-decoration: line-through;\">mid</span></li>\n</ul><span style=\"text-decoration: line-through;\">end</span></td>\n</tr>\n</table>".to_string(),
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr220_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "i542-witness-cell-lead-mixed-ul-scored-blank",
            "[[table]][[row]][[cell]]lead\n[[Ul_]]\n[[Li]]u1\n\nu2[[/Li]]\n[[/Ul]][[/cell]][[/row]][[/table]]",
            "<table>\n<tr>\n<td><p>lead</p><ul>\n<li>u1</li>\n</ul><p>u2</p></td>\n</tr>\n</table>",
        ),
        (
            "i542-var-cell-lead-mixed-ul-scored-blank-ol",
            "[[Table]][[Row]][[Cell]]lead\n[[Ul_]]\n[[Li]]u1\n\nu2[[/Li]]\n[[/Ul]]\n[[Ol]]\n[[Li]]o1[[/Li]]\n[[/Ol]][[/Cell]][[/Row]][[/Table]]",
            "<table>\n<tr>\n<td><p>lead</p><ul>\n<li>u1</li>\n</ul><p>u2</p><ul>\n<li>o1</li>\n</ul></td>\n</tr>\n</table>",
        ),
        (
            "i542-ctrl-cell-lead-lower-ul-scored-blank",
            "[[table]][[row]][[cell]]lead\n[[ul_]]\n[[li]]u1\n\nu2[[/li]]\n[[/ul]][[/cell]][[/row]][[/table]]",
            "<table>\n<tr>\n<td><p>lead</p><ul>\n<li>u1\n<p>u2</p>\n</li>\n</ul></td>\n</tr>\n</table>",
        ),
        (
            "i543-witness-unclosed-ol-hcell-ol-eof",
            "[[table]][[row]][[hcell]][[ol]][[li]]h[[/hcell]][[/row]][[/table]]\n[[ol_]]\n[[li]]b[[/li]]\n[[/ol]]",
            "<table>\n<tr>\n<th>\n<ol>\n<li>h</li>\n</ol>\n</th>\n</tr>\n</table>\n[[ol_]]<br />\n[[li]]b<ul>\n<li style=\"list-style: none\"><br />\n\n",
        ),
        (
            "i543-var-unclosed-ol-cell-ul-eof",
            "[[table]][[row]][[cell]][[ol]][[li]]c[[/cell]][[/row]][[/table]]\n[[ul]]\n[[li]]b[[/li]]\n[[/ul]]",
            "<table>\n<tr>\n<td>\n<ol>\n<li>c</li>\n</ol>\n</td>\n</tr>\n</table>\n[[ul]]<br />\n[[li]]b<ul>\n<li style=\"list-style: none\"><br />\n\n",
        ),
        (
            "i543-ctrl-unclosed-ul-cell-ol-eof",
            "[[table]][[row]][[cell]][[ul]][[li]]u[[/cell]][[/row]][[/table]]\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]",
            "<table>\n<tr>\n<td>\n<ul>\n<li>u</li>\n</ul>\n</td>\n</tr>\n</table>\n[[ol_]]<br />\n[[li]]a<br />\n",
        ),
        (
            "i544-witness-root-upper-ol-scored-blank-ul",
            "[[OL_]]\n[[LI]]a[[/LI]]\n[[/OL]]\n\n[[ul_]]\n[[li]]b[[/li]]\n[[/ul]]",
            "<ul>\n<li>a</li>\n</ul><ul>\n<li>b</li>\n</ul>",
        ),
        (
            "i544-var-root-upper-ul-scored-blank-ol",
            "[[UL_]]\n[[LI]]a[[/LI]]\n[[/UL]]\n\n[[ol]]\n[[li]]b[[/li]]\n[[/ol]]",
            "<ul>\n<li>a</li>\n</ul><ol>\n<li>b</li>\n</ol><br />\n",
        ),
        (
            "i544-ctrl-footnote-upper-ul-scored-blank-ol",
            "x[[footnote]][[UL_]]\n[[LI]]a[[/LI]]\n[[/UL]]\n\n[[ol_]]\n[[li]]b[[/li]]\n[[/ol]][[/footnote]]",
            "<p>x<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>.\n<ul>\n<li>a\n<ol>\n<li>b</li>\n</ol>\n</li>\n</ul></div></div>",
        ),
        (
            "i545-witness-upper-ul-scored-eof",
            "[[UL_]]\n[[LI]]u[[/LI]]\n[[/UL]]",
            "<ul>\n<li>u\n",
        ),
        (
            "i545-var-table-upper-ol-scored-eof",
            "[[table]][[row]][[cell]]t[[/cell]][[/row]][[/table]]\n[[OL_]]\n[[LI]]--o--[[/LI]]\n[[/OL]]",
            "<table>\n<tr>\n<td>t</td>\n</tr>\n</table><ul>\n<li><span style=\"text-decoration: line-through;\">o</span>\n",
        ),
        (
            "i545-ctrl-upper-ul-unscored-eof",
            "[[UL]]\n[[LI]]u[[/LI]]\n[[/UL]]",
            "<ul>\n<li>u<br />\n",
        ),
        (
            "i546-witness-strike-ul-blank-ul-scored-tail",
            "[[ul]]\n[[li]]--a[[/li]]\n[[/ul]]\n\n[[ul_]]\n[[li]]b[[/li]]\n[[/ul]]\n\nc--",
            "<ul>\n<li><span style=\"text-decoration: line-through;\">a</span></li>\n</ul><span style=\"text-decoration: line-through;\"><br /></span><ul>\n<li><span style=\"text-decoration: line-through;\">b</span></li>\n</ul><span style=\"text-decoration: line-through;\">c</span>",
        ),
        (
            "i546-var-strike-ol-blank-ul-blank-tail",
            "[[ol]]\n[[li]]--a[[/li]]\n[[/ol]]\n\n[[ul]]\n[[li]]b[[/li]]\n[[/ul]]\n\nc--",
            "<ol>\n<li><span style=\"text-decoration: line-through;\">a</span></li>\n</ol><span style=\"text-decoration: line-through;\"><br /></span><ul>\n<li><span style=\"text-decoration: line-through;\">b</span></li>\n</ul><span style=\"text-decoration: line-through;\"><br />\nc</span>",
        ),
        (
            "i546-ctrl-strike-across-li-blank-blocked",
            "[[ul]]\n[[li]]--a\n\nb--[[/li]]\n[[/ul]]",
            "<ul>\n<li>&#8212;ab&#8212;</li>\n</ul><br />\n",
        ),
        (
            "i547-witness-nested-upper-ul-scored-in-ol-li",
            "[[ol_]]\n[[li]]o1\n[[UL_]]\n[[LI]]u1[[/LI]]\n[[/UL]]\n[[/li]]\n[[/ol]]",
            "<ol>\n<li>o1</li>\n<li>u1</li>\n</ol>",
        ),
        (
            "i547-var-footnote-nested-upper-ul-scored-in-ol",
            "Fn[[footnote]][[ol_]]\n[[li]]o1\n[[UL_]]\n[[LI]]u1[[/LI]]\n[[/UL]]\n[[/li]]\n[[/ol]]\n\ntail[[/footnote]].",
            "<p>Fn<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup>.</p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>.\n<ol>\n<li>o1</li>\n<li>u1</li>\n</ol>\ntail</div></div>",
        ),
        (
            "i547-ctrl-nested-lower-ul-scored-in-ol-li",
            "[[ol_]]\n[[li]]o1\n[[ul_]]\n[[li]]u1[[/li]]\n[[/ul]]\n[[/li]]\n[[/ol]]",
            "<ol>\n<li>o1\n<ul>\n<li>u1</li>\n</ul>\n</li>\n</ol>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr223_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc223-01",
            "* **a\n[[ul_]]b**[[/ul]]\n",
            "<ul>\n<li><strong>a</strong></li>\n</ul><ul>\n<li style=\"list-style: none\"><strong>b</strong></li>\n</ul>",
        ),
        (
            "rc223-02",
            "* **a\n[[ul_]][[li_]]b**[[/li]][[/ul]]\n",
            "<ul>\n<li><strong>a</strong></li>\n</ul><ul>\n<li style=\"list-style: none\"><strong>[[li_]]b</strong>[[/li]]</li>\n</ul>",
        ),
        (
            "rc223-03",
            "* ^^a\n[[ol_]]b^^[[/ol]]\n",
            "<ul>\n<li><sup>a</sup></li>\n</ul><ol>\n<li style=\"list-style: none\"><sup>b</sup></li>\n</ol>",
        ),
        (
            "rc223-04",
            "# {{a\n[[ul_]]b}}[[/ul]]\n",
            "<ol>\n<li><tt>a</tt></li>\n</ol><ul>\n<li style=\"list-style: none\"><tt>b</tt></li>\n</ul>",
        ),
        (
            "rc223-05",
            "* **a\n[[ul_]]\n[[li]]b**[[/li]]\n[[/ul]]\n",
            "<ul>\n<li><strong>a</strong></li>\n</ul><ul>\n<li><strong>b</strong></li>\n</ul>",
        ),
        (
            "rc223-06",
            "* **a\n\n[[ul_]]b**[[/ul]]\n",
            "<ul>\n<li><strong>a</strong></li>\n</ul><ul>\n<li style=\"list-style: none\"><strong>b</strong></li>\n</ul>",
        ),
        (
            "rc223-07",
            "* **a\n\n\n[[ul_]]b**[[/ul]]\n",
            "<ul>\n<li><strong>a</strong></li>\n</ul><ul>\n<li style=\"list-style: none\"><strong>b</strong></li>\n</ul>",
        ),
        (
            "rc223-08",
            "* //a __b --c ,,d\n[[ul_]]d,, c-- b__ a//[[/ul]]\n",
            "<ul>\n<li><em>a <span style=\"text-decoration: underline;\">b <span style=\"text-decoration: line-through;\">c <sub>d</sub></span></span></em></li>\n</ul><ul>\n<li style=\"list-style: none\"><em><span style=\"text-decoration: underline;\"><sub>d</sub> c</span> b</em> a</li>\n</ul>",
        ),
        (
            "rc223-09",
            "# **a\n * //b\n[[ol_]]\n[[li]]c// d**[[/li]]\n[[/ol]]\n",
            "<ol>\n<li><strong>a</strong>\n<ul>\n<li><strong><em>b</em></strong></li>\n</ul>\n</li>\n</ol><ol>\n<li><strong><em>c</em> d</strong></li>\n</ol>",
        ),
        (
            "rc223-10",
            "* **a\n[[ul_]]\n[[li]]b\n\nc**[[/li]]\n[[/ul]]\n",
            "<ul>\n<li>**a</li>\n</ul><ul>\n<li>bc**</li>\n</ul>",
        ),
        (
            "rc223-11",
            "[[table]][[row]][[cell]]\n* **a\n[[ul_]]b**[[/ul]]\n[[/cell]][[/row]][[/table]]\n",
            "<table>\n<tr>\n<td><ul>\n<li><strong>a</strong></li>\n</ul><ul>\n<li style=\"list-style: none\"><strong>b</strong></li>\n</ul></td>\n</tr>\n</table>",
        ),
        (
            "rc223-12",
            "* Top **bold //ital [[footnote]]fn1 __under[[/footnote]]\n # Sub --strike ^^sup ,,sub {{tt\n[[ul_]][[li_]]in li_}} ,,end^^ --end__ //end**[[/li]][[/ul]]\n||~ Th || [[table]][[row]][[cell]]**c1[[footnote]]fn2[[/footnote]]||pipe?[[/cell]][[cell]]c2**[[/cell]][[/row]][[/table]] ||\n[[footnoteblock title=\"All In One\"]]\n",
            "<ul>\n<li>Top <strong>bold //ital<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></strong>\n<ol>\n<li><strong>Sub &#8212;strike <sup>sup ,,sub <tt>tt</tt></sup></strong></li>\n</ol>\n</li>\n</ul><ul>\n<li style=\"list-style: none\"><strong><sup><tt>[[li_]]in li_</tt> ,,end</sup> &#8212;end__ //end</strong>[[/li]]</li>\n</ul>\n||~ Th ||\n<table>\n<tr>\n<td><strong>c1<sup class=\"footnoteref\"><a id=\"footnoteref-2\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-2')\">2</a></sup>||pipe?</strong></td>\n<td>c2</td>\n</tr>\n</table><p>||</p><div class=\"footnotes-footer\"><div class=\"title\">All In One</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. fn1 __under</div><div class=\"footnote-footer\" id=\"footnote-2\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-2')\">2</a>. fn2</div></div>",
        ),
        (
            "rc223-13",
            "* **a\n[[ul]]b**[[/ul]]\n",
            "<ul>\n<li>**a</li>\n</ul><ul>\n<li style=\"list-style: none\">b**</li>\n</ul><br />\n",
        ),
        (
            "rc223-14",
            "# ^^a\n[[ol]]\n[[li]]b^^[[/li]]\n[[/ol]]\n",
            "<ol>\n<li>^^a</li>\n</ol><ol>\n<li>b^^</li>\n</ol><br />\n",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr226_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "571-witness",
            "[[ul_]]**a[[/ul]]\n* b**\n",
            "<ul>\n<li style=\"list-style: none\"><strong>a</strong></li>\n</ul><ul>\n<li><strong>b</strong></li>\n</ul>",
        ),
        (
            "571-var-ol-li-num",
            "[[ol_]]\n[[li]]^^a[[/li]]\n[[/ol]]\n# b^^\n",
            "<ol>\n<li><sup>a</sup></li>\n</ol><ol>\n<li><sup>b</sup></li>\n</ol>",
        ),
        (
            "571-var-empty-bridge",
            "* **a\n[[ul_]][[/ul]]\n* b**\n",
            "<ul>\n<li><strong>a</strong></li>\n</ul><ul>\n<li><strong>b</strong></li>\n</ul>",
        ),
        (
            "571-var-blank-between",
            "[[ul_]]**a[[/ul]]\n\n* b**\n",
            "<ul>\n<li style=\"list-style: none\"><strong>a</strong></li>\n</ul><ul>\n<li><strong>b</strong></li>\n</ul>",
        ),
        (
            "571-ctrl-unscored",
            "[[ul]]**a[[/ul]]\n* b**\n",
            "<ul>\n<li style=\"list-style: none\">**a</li>\n</ul><ul>\n<li>b**</li>\n</ul>",
        ),
        (
            "573-witness",
            "* **a\n[[UL_]]b**[[/ul]]\n",
            "<ul>\n<li><strong>a</strong></li>\n</ul><strong>b</strong>",
        ),
        (
            "573-var-ol-upper",
            "* **a\n[[UL_]]b**[[/ul]]\n# ^^c\n[[OL_]]d^^[[/ol]]\n",
            "<ul>\n<li><strong>a</strong></li>\n</ul><strong>b</strong><ol>\n<li><sup>c</sup></li>\n</ol><sup>d</sup>",
        ),
        (
            "573-var-blank-upper",
            "# {{a\n\n[[UL_]]b}}[[/ul]]\n",
            "<ol>\n<li><tt>a</tt></li>\n</ol><tt>b</tt>",
        ),
        (
            "573-ctrl-unscored-upper",
            "* **a\n[[UL]]b**[[/ul]]\n",
            "<ul>\n<li>**a</li>\n</ul>\nb**<br />\n",
        ),
        (
            "576-witness",
            "[[ul]]\n[[li]]\n* **a\n[[ul_]]b**[[/ul]]\n[[/li]]\n[[/ul]]\n",
            "<ul>\n<li>\n<ul>\n<li><strong>a</strong></li>\n</ul>\n\n<ul>\n<li style=\"list-style: none\"><strong>b</strong></li>\n</ul>\n</li>\n</ul><br />\n",
        ),
        (
            "576-var-nested-ol",
            "[[ol]]\n[[li]]\n# ^^a\n[[ol_]]b^^[[/ol]]\n[[/li]]\n[[/ol]]\n",
            "<ol>\n<li>\n<ol>\n<li><sup>a</sup></li>\n</ol>\n\n<ol>\n<li style=\"list-style: none\"><sup>b</sup></li>\n</ol>\n</li>\n</ol><br />\n",
        ),
        (
            "576-ctrl-unscored-nested",
            "[[ul]]\n[[li]]\n* **a\n[[ul]]b**[[/ul]]\n[[/li]]\n[[/ul]]\n",
            "<ul>\n<li>\n<ul>\n<li>**a</li>\n</ul>\n\n<ul>\n<li style=\"list-style: none\">b**</li>\n</ul>\n</li>\n</ul><br />\n",
        ),
        (
            "577-witness",
            "* //c\n [[ul_]]d//[[/ul]]\n",
            "<ul>\n<li><em>c</em></li>\n</ul><ul>\n<li style=\"list-style: none\"><em>d</em></li>\n</ul>",
        ),
        (
            "577-var-multi-space-ol",
            "# __a\n  [[ol_]]b__[[/ol]]\n",
            "<ol>\n<li><span style=\"text-decoration: underline;\">a</span></li>\n</ol><ol>\n<li style=\"list-style: none\"><span style=\"text-decoration: underline;\">b</span></li>\n</ol>",
        ),
        (
            "577-ctrl-unscored-indent",
            "* //c\n [[ul]]d//[[/ul]]\n",
            "<ul>\n<li>//c</li>\n</ul><ul>\n<li style=\"list-style: none\">d//</li>\n</ul><br />\n",
        ),
        (
            "579-witness",
            "|| **a || b ||\n[[ul_]]c**[[/ul]]\n",
            "|| <strong>a || b ||</strong><ul>\n<li style=\"list-style: none\"><strong>c</strong></li>\n</ul>",
        ),
        (
            "579-var-full-table",
            "|| **a || b ||\n[[ul_]]c** //d[[/ul]]\n|| e// || f ||\n",
            "<table class=\"wiki-content-table\">\n<tr>\n<td><strong>a</strong></td>\n<td>b</td>\n<td>\n<ul>\n<li style=\"list-style: none\">c <em>d</em></li>\n</ul>\n</td>\n<td>e</td>\n<td>f</td>\n</tr>\n</table>",
        ),
        (
            "579-ctrl-unscored-pipe",
            "|| **a || b ||\n[[ul]]c**[[/ul]]\n",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>**a</td>\n<td>b</td>\n</tr>\n</table><ul>\n<li style=\"list-style: none\">c**</li>\n</ul><br />\n",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr229_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "590-witness-pipe-upper-ul",
            "|| **a || b ||\n[[UL_]]c**[[/ul]]",
            "|| <strong>a || b ||c</strong>",
        ),
        (
            "590-witness-pipe-indented-ul",
            "|| //d || e ||\n [[ul_]]f//[[/ul]]",
            "|| <em>d || e ||</em><ul>\n<li style=\"list-style: none\"><em>f</em></li>\n</ul>",
        ),
        (
            "590-var-pipe-upper-ol",
            "|| __a || b ||\n[[OL_]]c__[[/ol]]",
            "|| <span style=\"text-decoration: underline;\">a || b ||c</span>",
        ),
        (
            "590-var-pipe-indented-ol",
            "|| ^^a || b ||\n  [[ol_]]c^^[[/ol]]",
            "|| <sup>a || b ||</sup><ol>\n<li style=\"list-style: none\"><sup>c</sup></li>\n</ol>",
        ),
        (
            "590-ctrl-pipe-unscored-indented",
            "|| //d || e ||\n [[ul]]f//[[/ul]]",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>//d</td>\n<td>e</td>\n</tr>\n</table><ul>\n<li style=\"list-style: none\">f//</li>\n</ul><br />\n",
        ),
        (
            "591-witness-cell-pipe-ul",
            "[[table]][[row]][[cell]]\n|| a || b ||\n[[ul_]]c[[/ul]]\n[[/cell]][[hcell]]H[[/hcell]][[/row]][[/table]]",
            "[[table]][[row]][[cell]]<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
        ),
        (
            "591-witness-pipe-blank-ul-pipe-li",
            "|| **a || b ||\n\n[[ul_]]c**[[/ul]]\n\n|| //d || e ||\n[[ul_]]\n[[li]]f\n\ng//[[/li]]\n[[/ul]]",
            "<table class=\"wiki-content-table\">\n<tr>\n<td><strong>a</strong></td>\n<td>b</td>\n<td>\n<ul>\n<li style=\"list-style: none\">c</li>\n</ul>\n</td>\n<td>//d</td>\n<td>e</td>\n</tr>\n</table>\ng//",
        ),
        (
            "591-var-cell-pipe-ol",
            "[[table]][[row]][[cell]]\n|| x || y ||\n[[ol_]]z[[/ol]]\n[[/cell]][[/row]][[/table]]",
            "[[table]][[row]][[cell]]<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>x</td>\n<td>y</td>\n</tr>\n</table>",
        ),
        (
            "591-ctrl-cell-pipe-unscored",
            "[[table]][[row]][[cell]]\n|| a || b ||\n[[ul]]c[[/ul]]\n[[/cell]][[hcell]]H[[/hcell]][[/row]][[/table]]",
            "<table>\n<tr>\n<td><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><ul>\n<li style=\"list-style: none\">c</li>\n</ul></td>\n<th>H</th>\n</tr>\n</table>",
        ),
        (
            "592-witness-bib-before-ul",
            "[[bibliography]]\n: r1 : **a\n[[/bibliography]]\n[[ul_]]b**[[/ul]]",
            "<div class=\"bibitems\"><div class=\"title\">Bibliography</div><div class=\"bibitem\" id=\"bibitem-1\">1. <strong>a</strong></div></div><ul>\n<li style=\"list-style: none\"><strong>b</strong></li>\n</ul>",
        ),
        (
            "592-witness-ul-before-bib",
            "[[ul_]]**a[[/ul]]\n[[bibliography]]\n: r2 : b**\n[[/bibliography]]",
            "<ul>\n<li style=\"list-style: none\"><strong>a</strong></li>\n</ul><div class=\"bibitems\"><div class=\"title\"><strong>Bibliography</strong></div><div class=\"bibitem\" id=\"bibitem-1\"><strong>1. b</strong></div></div>",
        ),
        (
            "592-var-bib-before-ol-blank",
            "[[bibliography]]\n: r1 : //a\n[[/bibliography]]\n\n[[ol_]]b//[[/ol]]",
            "<div class=\"bibitems\"><div class=\"title\">Bibliography</div><div class=\"bibitem\" id=\"bibitem-1\">1. <em>a</em></div></div><ol>\n<li style=\"list-style: none\"><em>b</em></li>\n</ol>",
        ),
        (
            "592-ctrl-bib-before-unscored",
            "[[bibliography]]\n: r1 : **a\n[[/bibliography]]\n[[ul]]b**[[/ul]]",
            "<div class=\"bibitems\"><div class=\"title\">Bibliography</div><div class=\"bibitem\" id=\"bibitem-1\">1. **a</div></div><ul>\n<li style=\"list-style: none\">b**</li>\n</ul><br />\n",
        ),
        (
            "593-witness-footnote-prose-ul",
            "Lead[[footnote]]\n**a\n[[ul_]]b**[[/ul]]\n[[/footnote]]\n[[footnoteblock]]",
            "<p>Lead<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. <strong>a</strong>\n<ul>\n<li style=\"list-style: none\"><strong>b</strong></li>\n</ul></div></div>",
        ),
        (
            "593-var-footnote-prose-ol",
            "Lead[[footnote]]\n//a\n[[ol_]]b//[[/ol]]\n[[/footnote]]\n[[footnoteblock]]",
            "<p>Lead<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. <em>a</em>\n<ol>\n<li style=\"list-style: none\"><em>b</em></li>\n</ol></div></div>",
        ),
        (
            "593-ctrl-footnote-prose-unscored",
            "Lead[[footnote]]\n**a\n[[ul]]b**[[/ul]]\n[[/footnote]]\n[[footnoteblock]]",
            "<p>Lead<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. <strong>a<br /></strong>\n<ul>\n<li style=\"list-style: none\"><strong>b</strong></li>\n</ul><br />\n</div></div>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
    let bib = render_wikidot(
        "|| ((BIBCITE r1)) || ((bibcite  r1 )) ||\n[[ul_]]((bibcite r1)) and ((bibcite r2))[[/ul]]\n[[bibliography]]\n: r1 : Ref one\n: r2 : Ref two\n[[/bibliography]]",
    );
    assert!(
        bib.starts_with(
            "<table class=\"wiki-content-table\">\n<tr>\n<td><a href=\"javascript:;\" class=\"bibcite\" id=\"bibcite-1-"
        ) && bib.ends_with(
            "\" onclick=\"WIKIDOT.page.utils.scrollToReference('bibitem-1')\">1</a></td>\n<td>((bibcite r1 ))</td>\n</tr>\n</table>"
        ),
        "case 591-witness-pipe-ul-bib: {bib:?}"
    );
}

#[test]
fn wikidot_refcorr234_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "i607-witness-mixed-ul-attrs",
            "[[Ul class=\"outer\"]]\n[[Li]]Item 1[[/Li]]\n[[/Ul]]",
            "<ul>\n<li>Item 1<br />\n",
        ),
        (
            "i607-witness-upper-ul-attrs",
            "[[UL class=\"outer\"]]\n[[LI]]Item 1[[/LI]]\n[[/UL]]",
            "<ul>\n<li>Item 1<br />\n",
        ),
        (
            "i607-var-mixed-ol-style-id",
            "[[Ol style=\"color:red\" id=\"ol1\"]]\n[[Li]]Item A[[/Li]]\n[[/Ol]]",
            "<ul>\n<li>Item A<br />\n",
        ),
        (
            "i607-var-upper-ol-scored-attrs",
            "[[OL_ class=\"scored\"]]\n[[LI]]Scored A[[/LI]]\n[[/OL]]",
            "<ul>\n<li>Scored A\n",
        ),
        (
            "i607-var-upper-ul-scored-sibling-attrs",
            "[[UL_ class=\"first\"]]\n[[LI]]First[[/LI]]\n[[/UL]]\n\n[[ul class=\"second\"]]\n[[li]]Second[[/li]]\n[[/ul]]",
            "<ul>\n<li>First</li>\n</ul><ul class=\"second\">\n<li>Second</li>\n</ul><br />\n",
        ),
        (
            "i607-var-mixed-ul-li-attrs",
            "[[Ul class=\"outer\"]]\n[[Li class=\"inner\"]]Item 1[[/Li]]\n[[/Ul]]",
            "<ul>\n<li class=\"inner\">Item 1<br />\n",
        ),
        (
            "i607-ctrl-lower-ul-attrs",
            "[[ul class=\"outer\"]]\n[[li class=\"inner\"]]Item 1[[/li]]\n[[/ul]]",
            "<ul class=\"outer\">\n<li class=\"inner\">Item 1</li>\n</ul><br />\n",
        ),
        (
            "i608-witness-ul-li-native-bullet",
            "[[Ul]]\n[[Li]]A\n* Native\n[[LI]]B[[/LI]]\n[[/Li]]\n[[/Ul]]",
            "<ul>\n<li>A</li>\n</ul><ul>\n<li>Native</li>\n</ul>\n[[LI]]B[[/LI]]<br />\n<br />\n",
        ),
        (
            "i608-witness-ul-li-unclosed-ol-scored",
            "[[Ul class=\"outer\"]]\n[[Li]]Outer\n[[ol_]]\n[[li_]]Sub[[/li_]]\n[[/ol_]]\n[[/Li]]\n[[/Ul]]",
            "<ul>\n<li>Outer<br />\n[[ol_]]<br />\n[[li_]]Sub[[/li_]]<br />\n[[/ol_]]<br />\n<br />\n",
        ),
        (
            "i608-witness-full-nested-mixed-native",
            "[[Ul class=\"outer\"]]\n[[Li]]Outer item 1\n[[ol_ style=\"color:red\"]]\n[[li_]]Scored sub 1\n* Native inside li_\n # Nested native\n[[/li_]]\n[[LI]]Unscored sub 2\n[[ul_]]\n[[li]]Deepest item[[/li]]\n[[/ul_]]\n[[/LI]]\n[[/ol_]]\n[[/Li]]\n[[/Ul]]",
            "<ul>\n<li>Outer item 1<br />\n[[ol_ style=&quot;color:red&quot;]]<br />\n[[li_]]Scored sub 1</li>\n</ul><ul>\n<li>Native inside li_\n<ol>\n<li>Nested native</li>\n</ol>\n</li>\n</ul>\n[[/li_]]<br />\n[[LI]]Unscored sub 2<br />\n[[ul_]]<br />\n[[li]]Deepest item[[/li]]<br />\n[[/ul_]]<br />\n[[/LI]]<br />\n[[/ol_]]<br />\n<br />\n",
        ),
        (
            "i608-var-ol-li-native-number",
            "[[Ol]]\n[[Li]]Lead\n# One\n # Two\n[[/Li]]\n[[/Ol]]",
            "<ul>\n<li>Lead</li>\n</ul><ol>\n<li>One\n<ol>\n<li>Two</li>\n</ol>\n</li>\n</ol><br />\n",
        ),
        (
            "i608-var-upper-ul-scored-native-bullet",
            "[[UL_]]\n[[LI]]Lead\n* Native\n[[/LI]]\n[[/UL]]",
            "<ul>\n<li>Lead</li>\n</ul><ul>\n<li>Native</li>\n</ul>",
        ),
        (
            "i608-var-upper-ul-nested-closed-lower-ol",
            "[[Ul class=\"outer\"]]\n[[Li]]Outer\n[[ol]]\n[[li]]Inner[[/li]]\n[[/ol]]\n[[/Li]]\n[[/Ul]]",
            "<ul>\n<li>Outer<br /></li>\n</ul><ol>\n<li>Inner</li>\n</ol><br />\n",
        ),
        (
            "i608-ctrl-lower-ul-li-native-bullet",
            "[[ul]]\n[[li]]Outer\n* Native\n[[li]]Next[[/li]]\n[[/li]]\n[[/ul]]",
            "<ul>\n<li>Outer\n<ul>\n<li>Native</li>\n</ul>\n[[li]]Next[[/li]]<br /></li>\n</ul><br />\n",
        ),
        (
            "i608-ctrl-lower-ul-unclosed-ol-scored-native",
            "[[ul class=\"outer\"]]\n[[li]]Outer\n[[ol_ style=\"color:red\"]]\n[[li_]]Sub\n* Native\n[[/li_]]\n[[li]]Next[[/li]]\n[[/ol_]]\n[[/li]]\n[[/ul]]",
            "<ul class=\"outer\">\n<li>Outer<br />\n[[ol_ style=&quot;color:red&quot;]]<br />\n[[li_]]Sub\n<ul>\n<li>Native</li>\n</ul>\n[[/li_]]<br />\n[[li]]Next[[/li]]<br />\n[[/ol_]]<br /></li>\n</ul><br />\n",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr235_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "i616-witness-color-ol-eof",
            "##green|After[[ol]]\n[[li]]Inside##[[/li]]\n[[/ol]]",
            "<span style=\"color: green\">After</span><ol>\n<li><span style=\"color: green\">Inside</span></li>\n</ol><br />\n",
        ),
        (
            "i616-witness-ul-scored-then-color-ol",
            "[[ul_]]\n[[li]]A[[/li]]\n[[/ul]]\n##green|After[[ol]]\n[[li]]Inside##[[/li]]\n[[/ol]]",
            "<ul>\n<li>A</li>\n</ul><span style=\"color: green\">After</span><ol>\n<li><span style=\"color: green\">Inside</span></li>\n</ol><br />\n",
        ),
        (
            "i616-var-hex-color-ol-eof",
            "###ff0088|HexLead[[ol]]\n[[li]]HexBody##[[/li]]\n[[/ol]]",
            "<span style=\"color: #ff0088\">HexLead</span><ol>\n<li><span style=\"color: #ff0088\">HexBody</span></li>\n</ol><br />\n",
        ),
        (
            "i616-var-ol-scored-then-color-ul",
            "[[ol_]]\n[[li]]One[[/li]]\n[[/ol]]\n##blue|Lead[[ul]]\n[[li]]Body##[[/li]]\n[[/ul]]",
            "<ol>\n<li>One</li>\n</ol><span style=\"color: blue\">Lead</span><ul>\n<li><span style=\"color: blue\">Body</span></li>\n</ul><br />\n",
        ),
        (
            "i616-ctrl-plain-ol-eof",
            "After [[ol]]\n[[li]]Inside[[/li]]\n[[/ol]]",
            "After<ol>\n<li>Inside</li>\n</ol><br />\n",
        ),
        (
            "i617-witness-ul-loose-prefix-eof",
            "[[Ul]]\nLoose\n[[Li]]Item[[/Li]]\n[[/Ul]]",
            "Loose<ul>\n<li>Item<br />\n",
        ),
        (
            "i617-witness-ul-loose-prefix-tail",
            "[[Ul]]\nLoose\n[[Li]]Item[[/Li]]\n[[/Ul]]\n\nTail",
            "<p>Loose</p><ul>\n<li>Item<br />\nTail</li>\n</ul>",
        ),
        (
            "i617-witness-ul-loose-before-and-after",
            "[[Ul class=\"loose\"]]\nLoose before first Li\n[[Li style=\"font-weight:bold\"]]Middle item[[/Li]]\nLoose after Li\n[[/Ul]]\n\nTrailing paragraph",
            "<p>Loose before first Li</p><ul>\n<li style=\"font-weight:bold\">Middle itemLoose after Li<br />\nTrailing paragraph</li>\n</ul>",
        ),
        (
            "i617-var-ol-loose-prefix-eof",
            "[[Ol]]\nLoose ol\n[[Li]]Item[[/Li]]\n[[/Ol]]",
            "Loose ol<ul>\n<li>Item<br />\n",
        ),
        (
            "i617-var-upper-ul-loose-prefix-two-li",
            "[[UL]]\nIntro\n[[LI]]One[[/LI]]\n[[LI]]Two[[/LI]]\n[[/UL]]\n\nEnd",
            "<p>Intro</p><ul>\n<li>One</li>\n<li>Two<br />\nEnd</li>\n</ul>",
        ),
        (
            "i617-ctrl-lower-ul-loose-prefix",
            "[[ul]]\nLoose\n[[li]]Item[[/li]]\n[[/ul]]",
            "<ul>\n<li style=\"list-style: none\">Loose</li>\n<li>Item</li>\n</ul><br />\n",
        ),
        (
            "i618-witness-scored-ol-pipe-tail",
            "[[ol_]]\n[[li]]First\n\nSecond\n||~ K ||\n|| 1 ||\n\nThird[[/li]]\n[[/ol]]\nTail",
            "<ol>\n<li>FirstSecond<br />\n<table class=\"wiki-content-table\">\n<tr>\n<th>K</th>\n</tr>\n<tr>\n<td>1</td>\n</tr>\n</table>\n<p>Third</p>\n</li>\n</ol>\nTail",
        ),
        (
            "i618-witness-scored-ol-pipe-eof",
            "[[ol_]]\n[[li]]First\n\nSecond\n||~ K ||\n|| 1 ||\n\nThird[[/li]]\n[[/ol]]",
            "<ol>\n<li>FirstSecond<br />\n<table class=\"wiki-content-table\">\n<tr>\n<th>K</th>\n</tr>\n<tr>\n<td>1</td>\n</tr>\n</table>Third</li>\n</ol>",
        ),
        (
            "i618-var-scored-ul-pipe-eof",
            "[[ul_]]\n[[li]]Alpha\n\nBeta\n||~ H ||~ I ||\n|| a || b ||\n\nGamma[[/li]]\n[[/ul]]",
            "<ul>\n<li>AlphaBeta<br />\n<table class=\"wiki-content-table\">\n<tr>\n<th>H</th>\n<th>I</th>\n</tr>\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>Gamma</li>\n</ul>",
        ),
        (
            "i618-var-scored-ol-footnote-pipe-tail",
            "[[ol_ style=\"padding-left:20px\"]]\n[[li]]First para[[footnote]]Fn in scored ol_[[/footnote]]\n\nSecond para\n||~ K ||~ V ||\n|| 1 || 2 ||\n\nThird para after pipe table[[/li]]\n[[/ol]]\nTrailing line after ol_\n\n[[footnoteblock]]",
            "<ol style=\"padding-left:20px\">\n<li>First para<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup>Second para<br />\n<table class=\"wiki-content-table\">\n<tr>\n<th>K</th>\n<th>V</th>\n</tr>\n<tr>\n<td>1</td>\n<td>2</td>\n</tr>\n</table>\n<p>Third para after pipe table</p>\n</li>\n</ol>\nTrailing line after ol_\n<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. Fn in scored ol_</div></div>",
        ),
        (
            "i618-ctrl-scored-ol-three-paras",
            "[[ol_]]\n[[li]]First\n\nSecond\n\nThird[[/li]]\n[[/ol]]",
            "<ol>\n<li>First\n<p>Second</p>\nThird</li>\n</ol>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr233_589_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "589-witness",
            "[[UL_]]**a[[/ul]]\n* b**\n[[OL_]]^^c[[/ol]]\n# d^^",
            "<strong>a</strong><ul>\n<li><strong>b</strong></li>\n</ul><sup>c</sup><ol>\n<li><sup>d</sup></li>\n</ol>",
        ),
        (
            "589-var-lower",
            "[[ul_]]**a[[/ul]]\n* b**\n[[ol_]]^^c[[/ol]]\n# d^^",
            "<ul>\n<li style=\"list-style: none\"><strong>a</strong></li>\n</ul><ul>\n<li><strong>b</strong></li>\n</ul><ol>\n<li style=\"list-style: none\"><sup>c</sup></li>\n</ol><ol>\n<li><sup>d</sup></li>\n</ol>",
        ),
        (
            "589-ctrl-trailing-text",
            "[[UL_]]**a[[/ul]]\n* b**\n[[OL_]]^^c[[/ol]]\n# d^^\ntrailing",
            "<strong>a</strong><ul>\n<li><strong>b</strong></li>\n</ul><sup>c</sup><ol>\n<li><sup>d</sup></li>\n</ol><p>trailing</p>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr240_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc240_01_i629_div_scored_ol_blank_li",
            "[[div_]]\n[[ol]]\n[[li]]\na\n\nb\n[[/li]]\n[[/ol]]\n[[/div]]",
            "<div><ol>\n<li>ab<br /></li>\n</ol></div>",
        ),
        (
            "rc240_02_i629_collapsible_div_scored_ul_scored_blank",
            "[[collapsible show=\"O\" hide=\"C\"]]\n[[div_]]\n[[ul_]]\n[[li]]a[[/li]]\nloose\n[[li]]\nb1\n\nb2\n[[/li]]\n[[/ul]]\n[[/div]]\n[[/collapsible]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">O</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">C</a></div><div class=\"collapsible-block-content\"><div><ul>\n<li>aloose</li>\n<li>b1b2<br /></li>\n</ul></div></div></div></div>",
        ),
        (
            "rc240_03_i629_ctrl_div_unscored_ol_blank_li",
            "[[div]]\n[[ol]]\n[[li]]\na\n\nb\n[[/li]]\n[[/ol]]\n[[/div]]",
            "<div><ol>\n<li>a\n<p>b<br /></p>\n</li>\n</ol></div>",
        ),
        (
            "rc240_04_i630_ul_scored_deflist_blank_native",
            "[[ul_]]\n[[li]]\n: a : 1\n: b : 2\n\n* n\n[[/li]]\n[[/ul]]",
            "<ul>\n<li>: a : 1<br />\n<dl>\n<dt>b</dt>\n<dd>2</dd>\n</dl>\n\n<ul>\n<li>n</li>\n</ul>\n</li>\n</ul>",
        ),
        (
            "rc240_05_i630_div_scored_ul_scored_deflist_native",
            "[[div_]]\n[[ul_]]\n[[li]]\n: a : 1\n: b : 2\n\n* n\n[[/li]]\n[[/ul]]\n[[/div]]",
            "<div><ul>\n<li>: a : 1<br />\n<dl>\n<dt>b</dt>\n<dd>2</dd>\n</dl>\n\n<ul>\n<li>n</li>\n</ul>\n</li>\n</ul></div>",
        ),
        (
            "rc240_06_i630_ctrl_ul_unscored_deflist_native",
            "[[ul]]\n[[li]]\n: a : 1\n: b : 2\n\n* n\n[[/li]]\n[[/ul]]",
            "<ul>\n<li>: a : 1<br />\n<dl>\n<dt>b</dt>\n<dd>2</dd>\n</dl>\n\n<ul>\n<li>n</li>\n</ul>\n</li>\n</ul><br />\n",
        ),
        (
            "rc240_07_i631_ul_blockquote_around_li",
            "[[ul]]\n> before\n[[li]]\n> in\n[[/li]]\n> after\n[[/ul]]",
            "<ul>\n<li style=\"list-style: none; display: inline\"><blockquote><p>before</p></blockquote></li>\n<li><blockquote><p>in</p></blockquote><blockquote><p>after</p></blockquote></li>\n</ul><br />\n",
        ),
        (
            "rc240_08_i631_var_ol_blockquote_around_li",
            "[[ol]]\n> before\n[[li]]\n> in\n[[/li]]\n> after\n[[/ol]]",
            "<ol>\n<li style=\"list-style: none; display: inline\"><blockquote><p>before</p></blockquote></li>\n<li><blockquote><p>in</p></blockquote><blockquote><p>after</p></blockquote></li>\n</ol><br />\n",
        ),
        (
            "rc240_09_i632_ul_scored_ol_nat_loose_post",
            "[[ul_]]\n[[li]]\nlead\n\n[[ol]]\n[[li]]in[[/li]]\n[[/ol]]\n* n\n # m\n[[/li]]\nloose\n[[li]]b[[/li]]\n[[/ul]]\npost",
            "<ul>\n<li>lead\n<ol>\n<li>in</li>\n</ol>\n\n<ul>\n<li>n\n<ol>\n<li>m</li>\n</ol>\n</li>\n</ul>\n\n<p>loose</p>\n</li>\n<li>b</li>\n</ul>\npost",
        ),
        (
            "rc240_10_i632_ctrl_ul_scored_nat_loose_eof",
            "[[ul_]]\n[[li]]\n* a\n[[/li]]\nloose\n[[li]]b[[/li]]\n[[/ul]]",
            "<ul>\n<li>\n<ul>\n<li>a</li>\n</ul>\nloose</li>\n<li>b</li>\n</ul>",
        ),
        (
            "rc240_11_i633_div_ul_scored_div_scored_loose_full",
            "[[div id=\"d-out\"]]\npre-list\n[[ul_]]\nloose-before\n[[li id=\"l-in\" style=\"padding:1px;\"]]\n[[div_ class=\"d-in\"]]\ninside scored div\n\nsecond para\n[[/div]]\ntail in li\n[[/li]]\nloose-after\n[[/ul]]\npost-list\n[[/div]]",
            "<div id=\"u-d-out\">pre-list<ul>\n<li style=\"list-style: none\">loose-before</li>\n<li id=\"u-l-in\" style=\"padding:1px;\"><div class=\"d-in\">inside scored divsecond para</div><br />\ntail in li<br />\nloose-after</li>\n</ul>\npost-list</div>",
        ),
        (
            "rc240_12_i633_div_ul_scored_crossed_div_tail_loose",
            "[[div]]\n[[ul_]]\n[[li]]\n[[div_]]d[[/div]]\ntail\n[[/li]]\nloose\n[[/ul]]\n[[/div]]",
            "<div><ul>\n<li>[[div_]]d</li>\n</ul></div><br />\ntail<br />\nloose[[/div]]",
        ),
        (
            "rc240_13_i634_mc_ol_scored_mixed_close_tail",
            "[[Ol_]]\n[[Li]]a\n* n\n[[/Li]]\n[[li]]b[[/li]]\n[[/oL]]\ntail",
            "<ul>\n<li>a</li>\n</ul><ul>\n<li>n</li>\n</ul><ul>\n<li>btail</li>\n</ul>",
        ),
        (
            "rc240_14_i634_mc_ul_then_text_then_ol_scored",
            "[[Ul]][[Li]]u[[/Li]][[/Ul]]\nmid\n[[Ol_]][[Li]]o[[/Li]][[/Ol]]",
            "<ul>\n<li>umid</li>\n<li>o\n",
        ),
        (
            "rc240_15_i635_mc_ul_nested_ol_scored_after",
            "[[Ul]]\n[[Li]]a\n[[ol_]]\n[[Li]]b[[/Li]]\n[[/ol]]\n[[/Li]]\n[[/Ul]]\nafter",
            "<ul>\n<li>a</li>\n</ul><ol>\n<li>b</li>\n</ol>\nafter",
        ),
        (
            "rc240_16_i635_div_mc_ul_unclosed_li",
            "[[div]]\n[[UL]]\n[[LI]]first\n[[LI]]second\n[[/LI]]\n[[/UL]]\n[[/div]]",
            "<div><ul>\n<li>first<br />\n[[LI]]second<br /></li>\n</ul></div>",
        ),
        (
            "rc240_17_i635_collapsible_mc_ol_inline",
            "[[collapsible show=\"M\" hide=\"N\"]]\n[[Ol]] [[Li]]x[[/Li]] [[/Ol]]\n[[/collapsible]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">M</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">N</a></div><div class=\"collapsible-block-content\"><ul>\n<li>x</li>\n</ul></div></div></div>",
        ),
        (
            "rc240_18_i635_ctrl_mc_ul_loose_prefix_tail",
            "[[Ul]]\nLoose\n[[Li]]Item[[/Li]]\n[[/Ul]]\n\nTail",
            "<p>Loose</p><ul>\n<li>Item<br />\nTail</li>\n</ul>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr244_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc244-01",
            "[[ul_]]\n[[li]]\n[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]\ntail\n[[/li]]\n[[/ul]]",
            "<ul>\n<li><table>\n<tr>\n<td>x</td>\n</tr>\n</table>tail<br /></li>\n</ul>",
        ),
        (
            "rc244-02",
            "[[ul]]\n[[li]]\n[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]\ntail\n[[/li]]\n[[/ul]]",
            "<ul>\n<li><table>\n<tr>\n<td>x</td>\n</tr>\n</table>tail<br /></li>\n</ul><br />\n",
        ),
        (
            "rc244-03",
            "[[ol_]]\n[[li_]]\n[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]\ntail\n[[/li]]\n[[/ol]]",
            "<ol>\n<li style=\"list-style: none\">[[li_]]<table>\n<tr>\n<td>x</td>\n</tr>\n</table>tail<br />\n[[/li]]</li>\n</ol>",
        ),
        (
            "rc244-04",
            "[[ul_]]\n[[li]]\n[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]\ntail\n[[/li]]\n[[/ul]]\n\nafter",
            "<ul>\n<li><table>\n<tr>\n<td>x</td>\n</tr>\n</table>\n<p>tail<br /></p>\n</li>\n</ul>\nafter",
        ),
        (
            "rc244-05",
            "[[blockquote]]\n[[ul_]][[li_]]x[[/li]][[/ul]]\n[[/blockquote]]\n[[ul]][[li]]y[[/li]][[/ul]]",
            "[[blockquote]]<ul>\n<li style=\"list-style: none\">[[li_]]x[[/li]]</li>\n</ul>\n[[/blockquote]]<br />\n<ul>\n<li>y</li>\n</ul><br />\n",
        ),
        (
            "rc244-06",
            "[[blockquote]]\n[[ul_]][[li_]]x[[/li]][[/ul]]\n[[/blockquote]]",
            "<p>[[blockquote]]</p><ul>\n<li style=\"list-style: none\">[[li_]]x[[/li]]</li>\n</ul>\n[[/blockquote]]",
        ),
        (
            "rc244-07",
            "lead\n[[ol_]][[li]]x[[/li]][[/ol]]\nmid\n[[ol]][[li]]y[[/li]][[/ol]]",
            "lead<ol>\n<li>x</li>\n</ol>\nmid<br />\n<ol>\n<li>y</li>\n</ol><br />\n",
        ),
        (
            "rc244-08",
            "lead\n[[ul_]][[li_]]x[[/li]][[/ul]]\nmid\n[[ul]][[li]]y[[/li]][[/ul]]\n\nafter",
            "<p>lead</p><ul>\n<li style=\"list-style: none\">[[li_]]x[[/li]]</li>\n</ul>\nmid<br />\n<ul>\n<li>y</li>\n</ul><br />\nafter",
        ),
        (
            "rc244-09",
            "[[div_]]\n[[ul]]\n[[li_]][[div]]d[[/div]][[/li]]\n[[li]]u\n[[/ul]]\n[[/li]]\n[[/div]]",
            "<div><ul>\n<li style=\"list-style: none\">[[li_]][[div]]d</li>\n</ul></div>\n[[/li]]<br />\n[[li]]u[[/li]]<br />\n[[/div]]",
        ),
        (
            "rc244-10",
            "[[div_]]\n[[ol]]\n[[li_]][[div]]d[[/div]][[/li]]\n[[li]]u\n[[/ol]]\n[[/li]]\n[[/div]]",
            "<div><ol>\n<li style=\"list-style: none\">[[li_]][[div]]d</li>\n</ol></div>\n[[/li]]<br />\n[[li]]u<ul>\n<li style=\"list-style: none\">[[/li]]<br />\n[[/div]]\n",
        ),
        (
            "rc244-11",
            "[[ul]]\n[[li_]]d[[/li]]\n[[li]]u\n[[/ul]]\n[[/li]]",
            "<ul>\n<li style=\"list-style: none\">[[li_]]d[[/li]]<br />\n[[li]]u</li>\n</ul>\n[[/li]]",
        ),
        (
            "rc244-12",
            "[[div_]]\n[[ul]]\n[[li_]][[div]]d[[/div]][[/li]]\n[[li]]u\n[[/ul]]\ntail\n[[/div]]",
            "<div><ul>\n<li style=\"list-style: none\">[[li_]][[div]]d</li>\n</ul></div>\n[[/li]]<br />\n[[li]]utail<br />\n[[/div]]",
        ),
        (
            "rc244-13",
            "[[OL_]]\n[[LI_]]x[[/lI]]\n[[/oL]]",
            "[[LI_]]x[[/lI]]",
        ),
        (
            "rc244-14",
            "[[UL_]]\n[[LI_]]x[[/lI]]\n[[/uL]]",
            "[[LI_]]x[[/lI]]",
        ),
        (
            "rc244-15",
            "[[OL]]\n[[LI_]]x[[/lI]]\n[[/oL]]",
            "[[LI_]]x[[/lI]]<br />\n",
        ),
        (
            "rc244-16",
            "[[OL_]]\n[[LI]]x[[/lI]]\n[[/oL]]",
            "<ul>\n<li>x\n",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr289_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "01_825_scored_upper_ul_li_blank_para",
            "[[UL_]][[LI]]a\n\nb[[/LI]][[LI]]c[[/LI]][[/UL]]\n\npara",
            "<ul>\n<li>a</li>\n</ul><p>b</p><ul>\n<li>cpara</li>\n</ul>",
        ),
        (
            "02_825_scored_upper_ul_li_blank_eof_ctrl",
            "[[UL_]][[LI]]a\n\nb[[/LI]][[LI]]c[[/LI]][[/UL]]",
            "<ul>\n<li>a</li>\n</ul>\nb<ul>\n<li>c\n",
        ),
        (
            "03_825_upper_ul_nested_ol_blank_para",
            "[[UL]][[LI]]a[[ol]][[li]]b\n\nc[[/li]][[/ol]][[/LI]][[LI]]d[[/LI]][[/UL]]\n\npara",
            "<ul>\n<li>a</li>\n</ul><ol>\n<li>b\n<p>c</p>\n</li>\n</ol><ul>\n<li>d<br />\npara</li>\n</ul>",
        ),
        (
            "13_829_noli_break_2tails_in_note",
            "[[note]]\n[[ol_]][[li_]]a _\nb[[/li]]\n\ntail1\n\ntail2[[/ol]]\n[[/note]]\n\npara",
            "<div class=\"wiki-note\"><ol>\n<li style=\"list-style: none\">[[li_]]a<br />\nb[[/li]]\n<p>tail1</p>\ntail2</li>\n</ol></div><p>para</p>",
        ),
        (
            "14_829_noli_break_2tails_in_collapsible",
            "[[collapsible]]\n[[ul_]][[li_]]a _\nb[[/li]]\n\ntail1\n\ntail2[[/ul]]\n[[/collapsible]]\n\npara",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;show&nbsp;block</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">–&nbsp;hide&nbsp;block</a></div><div class=\"collapsible-block-content\"><ul>\n<li style=\"list-style: none\">[[li_]]a<br />\nb[[/li]]\n<p>tail1</p>\ntail2</li>\n</ul></div></div></div><p>para</p>",
        ),
        (
            "15_829_noli_break_2tails_in_scored_div",
            "[[div_]]\n[[ul_]][[li_]]a _\nb[[/li]]\n\ntail1\n\ntail2[[/ul]]\n[[/div]]\n\npara",
            "<div><ul>\n<li style=\"list-style: none\">[[li_]]a<br />\nb[[/li]]\n<p>tail1</p>\ntail2</li>\n</ul></div><p>para</p>",
        ),
        (
            "16_829_noli_break_2tails_in_div_ctrl",
            "[[div]]\n[[ol_]][[li_]]a _\nb[[/li]]\n\ntail1\n\ntail2[[/ol]]\n[[/div]]\n\npara",
            "<div><ol>\n<li style=\"list-style: none\">[[li_]]a<br />\nb[[/li]]\n<p>tail1</p>\ntail2</li>\n</ol></div><p>para</p>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_wave146_list_parity_sweep() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc250_01_flattened_scored_ul_followed_by_unclosed_ul",
            "[[ol]]\n[[li]]outer\n[[UL_]]\n[[li]]u1[[/li]]\n[[/ul]]\n[[ul]]\n[[li]]u2[[/li]]\n[[/li]]\n[[/ol]]",
            "<ol>\n<li>outer</li>\n<li>u1[[ul]]<br />\n[[li]]u2[[/li]]<br /></li>\n</ol><br />\n",
        ),
        (
            "rc250_02_flattened_unscored_ul_followed_by_unclosed_ul",
            "[[ol]]\n[[li]]outer\n[[UL]]\n[[li]]u1[[/li]]\n[[/ul]]\n[[ul]]\n[[li]]u2[[/li]]\n[[/li]]\n[[/ol]]",
            "<ol>\n<li>outer<br /></li>\n<li>u1[[ul]]<br />\n[[li]]u2[[/li]]<br /></li>\n</ol><br />\n",
        ),
        (
            "rc250_05_flattened_scored_ul_blank_before_close_tail",
            "[[ol]]\n[[li]]start\n[[UL_]]\n[[li]]in[[/li]]\n\n[[/ul]]\nafter\n[[/li]]\n[[/ol]]",
            "<ol>\n<li>start</li>\n<li>inafter<br /></li>\n</ol><br />\n",
        ),
        (
            "rc250_07_flattened_unscored_ul_blank_before_close_tail",
            "[[ol]]\n[[li]]start\n[[UL]]\n[[li]]in[[/li]]\n\n[[/ul]]\nafter\n[[/li]]\n[[/ol]]",
            "<ol>\n<li>start<br /></li>\n<li>inafter<br /></li>\n</ol><br />\n",
        ),
        (
            "rc254_01_flattened_scored_ul_blank_after_close_tail",
            "[[ol]]\n[[li]]outer\n[[UL_]]\n[[li]]u1[[/li]]\n[[/ul]]\n\nafter\n[[/li]]\n[[/ol]]",
            "<ol>\n<li>outer</li>\n<li>u1after<br /></li>\n</ol><br />\n",
        ),
        (
            "rc254_03_flattened_unscored_ul_blank_after_close_tail",
            "[[ol]]\n[[li]]outer\n[[UL]]\n[[li]]u1[[/li]]\n[[/ul]]\n\nafter\n[[/li]]\n[[/ol]]",
            "<ol>\n<li>outer<br /></li>\n<li>u1<br />\nafter<br /></li>\n</ol><br />\n",
        ),
        (
            "rc261_12_nested_scored_ol_two_run_loose_tail",
            "[[ul]]\n[[li]]outer\n[[ol_]]\n[[li]]\ninner1\n\ninner2\n[[/li]]\nlooseA\n\nlooseB\n[[/ol]]\n[[/li]]\n[[/ul]]",
            "<ul>\n<li>outer\n<ol>\n<li>inner1\n<p>inner2<br />\nlooseA</p>\nlooseB</li>\n</ol>\n</li>\n</ul><br />\n",
        ),
        (
            "rc261_15_nested_scored_ol_two_run_loose_tail_with_after",
            "[[ul]]\n[[li]]outer\n[[ol_]]\n[[li]]\ninner1\n\ninner2\n[[/li]]\nlooseA\n\nlooseB\n[[/ol]]\nafterInner\n[[/li]]\n[[/ul]]",
            "<ul>\n<li>outer\n<ol>\n<li>inner1\n<p>inner2<br />\nlooseA</p>\nlooseB</li>\n</ol>\nafterInner<br /></li>\n</ul><br />\n",
        ),
        (
            "rc284_07_scored_ol_noli_break_in_div",
            "[[div]]\n[[ol_]][[li_]]a _\nb[[/li]]\n\ntail1[[/ol]]\n[[/div]]\n\npara",
            "<div><ol>\n<li style=\"list-style: none\">[[li_]]a<br />\nb[[/li]]tail1</li>\n</ol></div><p>para</p>",
        ),
        (
            "rc284_08_scored_ul_noli_break_in_note",
            "[[note]]\n[[ul_]][[li_]]a _\nb[[/li]]\n\ntail1[[/ul]]\n[[/note]]\n\npara",
            "<div class=\"wiki-note\"><ul>\n<li style=\"list-style: none\">[[li_]]a<br />\nb[[/li]]tail1</li>\n</ul></div><p>para</p>",
        ),
        (
            "rc284_11_scored_ol_noli_break_toplevel_ctrl",
            "[[ol_]][[li_]]a _\nb[[/li]]\n\ntail1[[/ol]]\n\npara",
            "<ol>\n<li style=\"list-style: none\">[[li_]]a<br />\nb[[/li]]\n<p>tail1</p>\n</li>\n</ol>\npara",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_wave152_list_parity_sweep() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc264_09_nested_scored_ol_three_run_loose_tail",
            "[[ul]]\n[[li]]outer\n[[ol_]]\n[[li]]\ninner1\n\ninner2\n[[/li]]\nlooseA\n\nlooseB\n\nlooseC\n[[/ol]]\n[[/li]]\n[[/ul]]",
            "<ul>\n<li>outer\n<ol>\n<li>inner1\n<p>inner2<br />\nlooseA</p>\n\n<p>looseB</p>\nlooseC</li>\n</ol>\n</li>\n</ul><br />\n",
        ),
        (
            "rc264_10_scored_ol_div_immediate_close_loose_tail",
            "[[div class=\"w\"]]\n[[ol_]]\n[[li]]\ninner1\n\ninner2\n[[/li]]\nlooseA\n\nlooseB\n[[/ol]]\n[[/div]]",
            "<div class=\"w\"><ol>\n<li>inner1\n<p>inner2<br />\nlooseA</p>\nlooseB</li>\n</ol></div>",
        ),
        (
            "rc264_12_scored_ul_div_three_run_loose_tail",
            "[[div class=\"w\"]]\n[[ul_]]\n[[li]]\ninner1\n\ninner2\n[[/li]]\nlooseA\n\nlooseB\n\nlooseC\n[[/ul]]\n[[/div]]",
            "<div class=\"w\"><ul>\n<li>inner1\n<p>inner2<br />\nlooseA</p>\n\n<p>looseB</p>\nlooseC</li>\n</ul></div>",
        ),
        (
            "rc267_07_scored_ul_cell_loose_tail_wraps_final",
            "[[table]][[row]][[cell]]\n[[ul_]]\n[[li]]\na\n\nb\n[[/li]]\nloose1\n\nloose2\n[[/ul]]\n[[/cell]][[/row]][[/table]]",
            "<table>\n<tr>\n<td>\n<ul>\n<li>a\n<p>b<br />\nloose1</p>\n\n<p>loose2</p>\n</li>\n</ul>\n</td>\n</tr>\n</table>",
        ),
        (
            "rc267_09_scored_ol_div_after_loose_tail_wraps_final",
            "[[div class=\"w\"]]\n[[ol_]]\n[[li]]\na\n\nb\n[[/li]]\nloose1\n\nloose2\n[[/ol]]\nafter\n[[/div]]",
            "<div class=\"w\"><ol>\n<li>a\n<p>b<br />\nloose1</p>\n\n<p>loose2</p>\n</li>\n</ol>\nafter</div>",
        ),
        (
            "rc267_15_unscored_ul_div_three_run_loose_tail",
            "[[div class=\"w\"]]\n[[ul]]\n[[li]]\na\n\nb\n[[/li]]\nloose1\n\nloose2\n\nloose3\n[[/ul]]\n[[/div]]",
            "<div class=\"w\"><ul>\n<li>a\n<p>b<br />\nloose1</p>\n\n<p>loose2</p>\n\n<p>loose3</p>\n</li>\n</ul></div>",
        ),
        (
            "rc269_15_scored_ol_note_immediate_close_loose_tail",
            "[[note]]\n[[ol_]]\n[[li]]\na\n\nb\n[[/li]]\nloose1\n\nloose2\n[[/ol]]\n[[/note]]",
            "<div class=\"wiki-note\"><ol>\n<li>a\n<p>b<br />\nloose1</p>\nloose2</li>\n</ol></div>",
        ),
        (
            "rc269_16_scored_ol_divalign_loose_tail_wraps_final",
            "[[=]]\n[[ol_]]\n[[li]]\na\n\nb\n[[/li]]\nloose1\n\nloose2\n[[/ol]]\n[[/=]]",
            "<div style=\"text-align: center;\"><ol>\n<li>a\n<p>b<br />\nloose1</p>\n\n<p>loose2</p>\n</li>\n</ol></div>",
        ),
        (
            "rc280_07_scored_ol_noli_before_blockquote_and_table",
            "[[ol_]][[li_]]a _\nb[[/li]]\n\ntail1[[/ol]]\n\n[[blockquote]]bq1[[/blockquote]]\n\n[[ol_]][[li_]]c _\nd[[/li]]\n\ntail2[[/ol]]\n\n[[table]][[row]][[cell]]t1[[/cell]][[/row]][[/table]]",
            "<ol>\n<li style=\"list-style: none\">[[li_]]a<br />\nb[[/li]]\n<p>tail1</p>\n</li>\n</ol>\n[[blockquote]]bq1[[/blockquote]]<ol>\n<li style=\"list-style: none\">[[li_]]c<br />\nd[[/li]]\n<p>tail2</p>\n</li>\n</ol><table>\n<tr>\n<td>t1</td>\n</tr>\n</table>",
        ),
        (
            "rc287_01_scored_ul_nonfinal_li_blank_para",
            "[[ul_]][[li]]p1\n\np2[[/li]][[li]]p3[[/li]][[/ul]]\n\npara",
            "<ul>\n<li>p1\n<p>p2</p>\n</li>\n<li>p3</li>\n</ul>\npara",
        ),
        (
            "rc287_05_scored_ol_noli_break_in_cell_para",
            "[[table]][[row]][[cell]]\n[[ol_]][[li_]]a _\nb[[/li]]\n\ntail1[[/ol]]\n[[/cell]][[/row]][[/table]]\n\npara",
            "<table>\n<tr>\n<td>\n<ol>\n<li style=\"list-style: none\">[[li_]]a<br />\nb[[/li]]\n<p>tail1</p>\n</li>\n</ol>\n</td>\n</tr>\n</table><p>para</p>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_wave156_list_parity_sweep() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc261_07_scored_ol_noli_blank_before_nested_scored_ul",
            "[[ol_]]\n[[li_]]\na\n\n\nb\n[[/li]]\n[[ul_]]\n[[li]]c\n\nd[[/li]]\n[[/ul]]\n[[/ol]]",
            "<ol>\n<li style=\"list-style: none\">[[li_]]<br />\na\n<p>b<br />\n[[/li]]</p>\n\n<ul>\n<li>cd</li>\n</ul>\n</li>\n</ol>",
        ),
        (
            "rc261_10_scored_ol_unclosed_li_before_nested_scored_ul",
            "[[ol_]]\n[[li_]]\na\n\nb\n[[ul_]]\n[[li]]c[[/li]]\n[[/ul]]\n[[/ol]]",
            "<ol>\n<li style=\"list-style: none\">[[li_]]<br />\nab\n<ul>\n<li>c</li>\n</ul>\n</li>\n</ol>",
        ),
        (
            "rc264_06_scored_ol_two_nested_scored_ul_both_blank_li",
            "[[ol_]]\n[[li_]]\na\n\nb\n[[/li]]\n[[ul_]]\n[[li]]c\n\nd[[/li]]\n[[/ul]]\n[[ul_]]\n[[li]]e\n\nf[[/li]]\n[[/ul]]\n[[/ol]]",
            "<ol>\n<li style=\"list-style: none\">[[li_]]<br />\na\n<p>b<br />\n[[/li]]</p>\n\n<ul>\n<li>c\n<p>d</p>\n</li>\n</ul>\n\n<ul>\n<li>ef</li>\n</ul>\n</li>\n</ol>",
        ),
        (
            "rc264_07_scored_ol_two_nested_scored_ul_second_plain",
            "[[ol_]]\n[[li_]]\na\n\nb\n[[/li]]\n[[ul_]]\n[[li]]c\n\nd[[/li]]\n[[/ul]]\n[[ul_]]\n[[li]]e[[/li]]\n[[/ul]]\n[[/ol]]",
            "<ol>\n<li style=\"list-style: none\">[[li_]]<br />\na\n<p>b<br />\n[[/li]]</p>\n\n<ul>\n<li>cd</li>\n</ul>\n\n<ul>\n<li>e</li>\n</ul>\n</li>\n</ol>",
        ),
        (
            "rc272_10_span_unscored_ul_two_run_loose_tail",
            "[[span]]\n[[ul]]\n[[li]]\na\n\nb\n[[/li]]\nloose1\n\nloose2\n[[/ul]]\n[[/span]]",
            "<p><span><br /></span></p><ul>\n<li><span>a<br />\n<br /></span>\n<p><span>b<br />\nloose1</span></p>\n\n<p><span>loose2</span></p>\n</li>\n</ul>",
        ),
        (
            "rc272_15_note_ul_nested_scored_ol_mid_no_br",
            "[[note]]\n[[ul]]\n[[li]]\n[[ol_]]\n[[li]]in1[[/li]]\n[[/ol]]\n[[/li]]\nmid\n[[li]]two[[/li]]\n[[/ul]]\n[[/note]]",
            "<div class=\"wiki-note\"><ul>\n<li>\n<ol>\n<li>in1</li>\n</ol>\nmid</li>\n<li>two</li>\n</ul></div>",
        ),
        (
            "rc284_02_unscored_ul_nonfinal_li_blank_no_trailing",
            "[[ul]][[li]]p1\n\np2[[/li]][[li]]p3[[/li]][[/ul]]",
            "<ul>\n<li>p1p2</li>\n<li>p3</li>\n</ul><br />\n",
        ),
        (
            "rc284_01_unscored_ul_nonfinal_li_blank_trailing_para",
            "[[ul]][[li]]p1\n\np2[[/li]][[li]]p3[[/li]][[/ul]]\n\npara",
            "<ul>\n<li>p1\n<p>p2</p>\n</li>\n<li>p3</li>\n</ul><br />\npara",
        ),
        (
            "rc284_03_unscored_ul_two_li_both_blank",
            "[[ul]][[li]]p1\n\np2[[/li]][[li]]p3\n\np4[[/li]][[/ul]]",
            "<ul>\n<li>p1\n<p>p2</p>\n</li>\n<li>p3p4</li>\n</ul><br />\n",
        ),
        (
            "rc284_01c_unscored_ul_crlf_two_li_both_blank",
            "[[ul]][[li]]a\r\n\r\nb[[/li]]\r\n[[li]]c\r\n\r\nd[[/li]][[/ul]]",
            "<ul>\n<li>a\n<p>b</p>\n</li>\n<li>cd</li>\n</ul><br />\n",
        ),
        (
            "rc284_03b_unscored_ul_li_blank_then_scored_ul_open",
            "[[ul]][[li]]a\n\nb[[/li]][[ul_]][[li]]x\n\ny[[/li]][[/ul]][[/ul]]",
            "<ul>\n<li>a\n<p>b</p>\n\n<ul>\n<li>xy</li>\n</ul>\n</li>\n</ul><br />\n",
        ),
        (
            "rc284_06_unscored_ul_nonfinal_li_blank_trailing_pipe",
            "[[ul]][[li]]p1\n\np2[[/li]][[li]]p3[[/li]][[/ul]]\n\n|| a || b ||",
            "<ul>\n<li>p1p2</li>\n<li>p3</li>\n</ul><br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
        ),
        (
            "rc287_09_span_unscored_ul_li_blank_single_tail",
            "[[span]]\n[[ul]][[li]]s1\n\ns2[[/li]]\n\ntail1[[/ul]]\n[[/span]]\n\npara",
            "<p><span><br /></span></p><ul>\n<li><span>s1<br />\n<br /></span>\n<p><span>s2tail1</span></p>\n</li>\n</ul><p>para</p>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_list_item_blank_segment_fuses_before_block_follower() {
    // refcorr361 (live captures): a blank-separated last segment of an
    // explicit-list item fuses when a block follower stands between the
    // list close and the later blank line, and wraps when another list
    // follows instead (ct14/ct15 shapes).
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc361_cv10_ol_blank_item_div_follower",
            "[[ol]]\n[[li]]a\n\nb[[/li]]\n[[/ol]]\n[[div]]\nD\n[[/div]]\n\npara",
            "<ol>\n<li>ab</li>\n</ol><br />\n<div><p>D</p></div><p>para</p>",
        ),
        (
            "rc361_cw08_ul_blank_item_heading_follower",
            "A\n[[ul]]\n[[li]]x\n\ny[[/li]]\n[[/ul]]\n+ H\n\npara",
            "<p>A<br /></p><ul>\n<li>xy</li>\n</ul><br />\n<h1 id=\"toc0\"><span>H</span></h1><p>para</p>",
        ),
        (
            "rc361_cw09_ul_blank_item_note_follower",
            "[[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n[[note]]\nn\n[[/note]]\n\npara",
            "<ul>\n<li>ab</li>\n</ul><br />\n<div class=\"wiki-note\"><p>n</p></div><p>para</p>",
        ),
        (
            "rc361_cu19_ul_blank_item_quote_follower",
            "[[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n> edge\n\npara",
            "<ul>\n<li>ab</li>\n</ul><br />\n<blockquote><p>edge</p></blockquote><p>para</p>",
        ),
        (
            "rc361_cu23_ul_blank_item_rule_follower",
            "[[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n----\n\npara",
            "<ul>\n<li>ab</li>\n</ul><br />\n<hr><p>para</p>",
        ),
        (
            "rc361_ct14_ul_blank_item_list_follower",
            "[[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n[[ul]]\n[[li]]z[[/li]]\n[[/ul]]\n\npara",
            "<ul>\n<li>a\n<p>b</p>\n</li>\n</ul><ul>\n<li>z</li>\n</ul><br />\npara",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_wave162_list_parity_sweep() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc250_09_div_scored_upper_ul_blank_nested_ul",
            "[[div_]]\n[[Ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[ul_]]\n[[li]]b[[/li]]\n[[/ul]]\n[[/div]]",
            "<div><ul>\n<li>a\n<ul>\n<li>b</li>\n</ul>\n</li>\n</ul></div>",
        ),
        (
            "rc250_11_div_scored_upper_ol_blank_nested_ol",
            "[[div_]]\n[[Ol_]]\n[[li]]a[[/li]]\n[[/ol]]\n\n[[ol_]]\n[[li]]b[[/li]]\n[[/ol]]\n[[/div]]",
            "<div><ul>\n<li>a\n<ol>\n<li>b</li>\n</ol>\n</li>\n</ul></div>",
        ),
        (
            "rc259_13_scored_ul_li_blank_two_run_tail_eof",
            "[[ul_]]\n[[li]]one\n\ntwo[[/li]]\n\n[[li_]]three\n\nfour[[/li]]\n[[/ul]]",
            "<ul>\n<li>one\n<p>two[[li_]]three</p>\nfour[[/li]]</li>\n</ul>",
        ),
        (
            "rc259_16_scored_ul_li_blank_two_run_loose_eof",
            "[[ul_]]\n[[li]]one\n\ntwo[[/li]]\n\nloose-a\n\nloose-b\n[[/ul]]",
            "<ul>\n<li>one\n<p>twoloose-a</p>\nloose-b</li>\n</ul>",
        ),
        (
            "rc259_17_scored_ul_li_blank_two_run_tail_para",
            "[[ul_]]\n[[li]]one\n\ntwo[[/li]]\n\n[[li_]]three\n\nfour[[/li]]\n[[/ul]]\n\ntrailing-para",
            "<ul>\n<li>one\n<p>two[[li_]]three</p>\n\n<p>four[[/li]]</p>\n</li>\n</ul>\ntrailing-para",
        ),
        (
            "rc274_18_div_unscored_ol_table_li_blank_tail",
            "[[div]]\n[[ol]][[li]][[table]][[row]][[cell]]c1[[/cell]][[/row]][[/table]][[/li]]\n\ntail[[/ol]]\n[[/div]]",
            "<div><ol>\n<li><table>\n<tr>\n<td>c1</td>\n</tr>\n</table>\n<p>tail</p>\n</li>\n</ol></div>",
        ),
        (
            "rc274_19_scored_ul_noli_blank_tail_before_ul_with_blank",
            "[[ul_]][[li_]]line1 _\nline2[[/li]]\n\ntail[[/ul]]\n\n[[ul]][[li_]]line3 _\nline4[[/li]]\n\ntail2[[/ul]]",
            "<ul>\n<li style=\"list-style: none\">[[li_]]line1<br />\nline2[[/li]]\n<p>tail</p>\n</li>\n</ul><ul>\n<li style=\"list-style: none\">[[li_]]line3<br />\nline4[[/li]]tail2</li>\n</ul><br />\n",
        ),
        (
            "rc282_18_scored_ul_noli_blank_tail_before_scored_ul_blank",
            "[[ul_]][[li_]]a _\nb[[/li]]\n\ntail1[[/ul]]\n\n[[ul_]][[li_]]c _\nd[[/li]]\n\ntail2[[/ul]]",
            "<ul>\n<li style=\"list-style: none\">[[li_]]a<br />\nb[[/li]]\n<p>tail1</p>\n</li>\n</ul><ul>\n<li style=\"list-style: none\">[[li_]]c<br />\nd[[/li]]tail2</li>\n</ul>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_wave167_list_parity_sweep() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc246_10_scored_upper_ul_prefix_nested_ol_unclosed",
            "[[UL_ class=\"u1\"]]\n[[LI_]]first\n[[Ol]]\n[[Li]]second[[/Li]]\n[[/Ol]]\n[[/LI]]\n[[/UL]]",
            "[[LI_]]first<br />\n<ul>\n<li>second[[/LI]]\n",
        ),
        (
            "rc247_16_unscored_upper_ul_scored_li_tail_br",
            "[[UL]]\n[[li]]a[[/li]]\n[[LI_]]b[[/lI]]\n[[/uL]]",
            "<ul>\n<li>a[[LI_]]b[[/lI]]<br />\n",
        ),
        (
            "rc268_04_native_ol_scored_anchor_eof_literal",
            "# [[a_ href=\"https://example.com/1\"]]A[[/a]]\n# [[a_ href=\"https://example.com/2\"]]B[[/a]]",
            "# <a href=\"https://example.com/1\">A</a># <a href=\"https://example.com/2\">B</a>",
        ),
        (
            "rc270_11_native_ol_nested_scored_anchor_keeps_next_item",
            "# [[a_ href=\"https://example.com/1\"]]Out [[a href=\"https://example.com/2\"]]In1[[/a]] [[a_ href=\"https://example.com/3\"]]In2[[/a]][[/a]]\n# Next",
            "<ol>\n<li><a href=\"https://example.com/1\">Out</a> <a href=\"https://example.com/2\">In1</a> <a href=\"https://example.com/3\">In2</a></li>\n<li>Next</li>\n</ol>",
        ),
        (
            "rc272_14_ul_nested_scored_ol_unclosed_li_literal",
            "[[ul]]\n[[li]]\n[[ol_]]\n[[li]]in1\n[[/ol]]\n[[/li]]\nmid\n[[li]]two[[/li]]\n[[/ul]]",
            "<ul>\n<li>\n<ol>\n<li style=\"list-style: none\">[[li]]in1</li>\n</ol>\n[[/li]]<br />\nmid<br />\n[[li]]two</li>\n</ul><br />\n",
        ),
        (
            "rc274_15_scored_ul_noli_table_blank_tail_wraps_mid_run",
            "[[ul_]][[li_]][[table]][[row]][[cell]]X[[/cell]][[/row]][[/table]][[/li]]\n\ntail[[/ul]]",
            "<ul>\n<li style=\"list-style: none\">[[li_]]<table>\n<tr>\n<td>X</td>\n</tr>\n</table>\n<p>[[/li]]</p>\ntail</li>\n</ul>",
        ),
        (
            "rc300_03_blockquote_ul_scored_anchor_joins_next_quoted_line",
            "> * item [[a_ href=\"https://example.com\"]]lk[[/a]]\n> next\n>\n> * item2",
            "<blockquote><ul>\n<li>item <a href=\"https://example.com\">lk</a>next</li>\n<li>item2</li>\n</ul></blockquote>",
        ),
        (
            "rc300_04_blockquote_ol_scored_anchor_joins_next_quoted_line",
            "> # item [[a_ href=\"https://example.com\"]]lk[[/a]]\n> next\n> # item2",
            "<blockquote><ol>\n<li>item <a href=\"https://example.com\">lk</a>next</li>\n<li>item2</li>\n</ol></blockquote>",
        ),
        (
            "rc300_07_blockquote_ul_next_line_scored_anchor_joins_item",
            "> * item1\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\nAfter no-blank",
            "<blockquote><ul>\n<li>item1<a href=\"https://example.com\">lk</a></li>\n</ul></blockquote><p>After no-blank</p>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_scored_li_note_collapsible_and_root_pipe_tail_parity() {
    let note_nonl = render_wikidot(
        "[[note]]\n[[ol_]][[li]]head\n\n||a||b||\n\ntail[[/li]][[li]]i2[[/li]][[/ol]]\n[[/note]]",
    );
    assert!(
        note_nonl.contains("</table>tail</li>"),
        "note_nonl={note_nonl}"
    );
    assert!(!note_nonl.contains("<p>tail</p>"), "note_nonl={note_nonl}");

    let note_nl = render_wikidot(
        "[[note]]\n[[ol_]]\n[[li]]\nfirst\n\nsecond\n[[/li]]\n[[/ol]]\n[[/note]]",
    );
    // Superseded by REFCORR363 (dh06): scoped scored item blank runs collapse.
    assert!(
        note_nl.contains("<li>firstsecond<br /></li>"),
        "note_nl={note_nl}"
    );

    let root_divalign = render_wikidot(
        "[[ul_]][[li]]head\n\n||a||b||\n\ntail[[/li]][[/ul]]\n[[>]]\nright\n[[/>]]",
    );
    assert!(
        root_divalign.contains("</table>\n<p>tail</p>\n</li>"),
        "root_divalign={root_divalign}"
    );

    let root_blank_para =
        render_wikidot("[[ul_]][[li]]head\n\n||a||b||\n\ntail[[/li]][[/ul]]\n\npara");
    assert!(
        root_blank_para.contains("</table>\n<p>tail</p>\n</li>"),
        "root_blank_para={root_blank_para}"
    );
}

#[test]
fn wikidot_upper_list_post_close_prose_and_divalign_nesting() {
    let with_para = render_wikidot("[[UL]][[LI]]a[[/LI]][[LI]]b[[/LI]][[/UL]]\n\npara");
    assert!(
        with_para.ends_with("para</li>\n</ul>"),
        "with_para={with_para}"
    );

    let divalign_scored = render_wikidot(
        "[[=]]\n[[UL_]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[ul]]\n[[li]]b[[/li]]\n[[/ul]]\n[[/=]]",
    );
    assert!(
        divalign_scored.contains("<div style=\"text-align: center;\">")
            && divalign_scored.contains("<li>a\n<ul>\n<li>b</li>\n</ul>\n</li>"),
        "divalign_scored={divalign_scored}"
    );

    let divalign_unscored = render_wikidot(
        "[[<]]\n[[UL]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[ul]]\n[[li]]b[[/li]]\n[[/ul]]\n[[/<]]",
    );
    assert!(
        divalign_unscored.contains("<div style=\"text-align: left;\">")
            && divalign_unscored
                .contains("<li>a<br />\n\n<ul>\n<li>b</li>\n</ul>\n</li>"),
        "divalign_unscored={divalign_unscored}"
    );
}

#[test]
fn wikidot_top_level_scored_list_block_boundary_deflist_and_hr_inline() {
    let top_bq = render_wikidot("[[ol_]]\nintro\n> q\n: a : b\n[[/ol]]");
    assert!(
        top_bq.contains(": a : b</li>") && !top_bq.contains("<dl>"),
        "top_bq={top_bq}"
    );

    let in_div =
        render_wikidot("[[div]]\n[[ul_]]\nintro\n> q\n: a : b\n[[/ul]]\n[[/div]]");
    assert!(in_div.contains("<dl>"), "in_div={in_div}");

    let hr_in_div = render_wikidot("[[div]]\n[[ul_]]\n----\n: a : b\n[[/ul]]\n[[/div]]");
    assert!(
        hr_in_div.contains("style=\"list-style: none; display: inline\""),
        "hr_in_div={hr_in_div}"
    );

    let dl_eof = render_wikidot("[[ul]]\n+ H\n[[toc]]\n: a : b\n[[/ul]]");
    assert!(!dl_eof.ends_with("<br />\n"), "dl_eof={dl_eof}");
}

#[test]
fn wikidot_scored_div_li_simple_table_blank_break_collapse() {
    let rendered = render_wikidot(
        "[[div_]]\n[[ul_]][[li]]lead\n\n|| c1 || c2 ||\n\ntail[[/li]][[li]]i2[[/li]][[/ul]]\n[[/div]]\n\npara",
    );
    assert!(
        !rendered.contains("lead<br />") && rendered.contains("</table>tail</li>"),
        "rendered={rendered}"
    );
}

#[test]
fn wikidot_scored_div_loose_tail_heading_break_and_deflist_tail() {
    let div_loose = render_wikidot(
        "[[div_ class=\"dl\"]]\n[[ul_]]\n[[li]]one\n\ntwo[[/li]]\n\n[[li_]]three\n\nfour[[/li]]\n[[/ul]]\n[[/div]]",
    );
    assert!(
        div_loose.contains("<li>one\n<p>two[[li_]]three</p>\nfour[[/li]]</li>"),
        "div_loose={div_loose}"
    );

    let heading_us = render_wikidot("[[ul]][[li]]P _\n+* H1[[/li]][[/ul]]");
    assert_eq!(
        heading_us,
        "<ul>\n<li>P<br />\n<br />\n<h1><span>H1</span></h1></li>\n</ul>"
    );

    let deflist_tail = render_wikidot(
        "[[ul]]\n[[li]] one\n> quoted\n: term : def\ncontinued\n[[/li]]\n[[/ul]]\n",
    );
    assert!(
        deflist_tail.contains("</dl>\ncontinued<br /></li>"),
        "deflist_tail={deflist_tail}"
    );
}

#[test]
fn wikidot_refcorr336_midline_inline_opener_lead_at_eof_and_refcorr254_preceding_prose() {
    let rc336_ol = render_wikidot("**bold[[ol]][[li]]a[[/li]][[/ol]]");
    assert!(
        rc336_ol.starts_with("**bold<ol>"),
        "unclosed inline opener before unscored [[ol]] at EOF should stay bare: {rc336_ol:?}"
    );
    let rc336_ul = render_wikidot("**bold[[ul]][[li]]a[[/li]][[/ul]]");
    assert!(
        rc336_ul.starts_with("**bold<ul>"),
        "unclosed inline opener before unscored [[ul]] at EOF should stay bare: {rc336_ul:?}"
    );

    let rc254_14 = render_wikidot("line1\nline2\n[[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]");
    assert!(
        rc254_14.contains("<li>ab</li>"),
        "preceding prose before root [[ul]] should collapse final inline segment: {rc254_14:?}"
    );
}

#[test]
fn wikidot_scored_list_blank_line_deflist_stays_literal() {
    let ol_only = render_wikidot("[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]\n\n: term : def");
    assert_eq!(ol_only, "<ol>\n<li>a</li>\n</ol>\n: term : def");

    let ol_with_para =
        render_wikidot("[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]\n\n: term : def\n\ntail");
    assert_eq!(
        ol_with_para,
        "<ol>\n<li>a</li>\n</ol>\n: term : def<p>tail</p>"
    );

    let ul_with_para =
        render_wikidot("[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\n: term : def\n\ntail");
    assert_eq!(
        ul_with_para,
        "<ul>\n<li>a</li>\n</ul>\n: term : def<p>tail</p>"
    );
}

#[test]
fn wikidot_list_item_blank_segment_list_follower_scan() {
    // refcorr360 (live captures): when the content after the blank line
    // following a list close is another explicit list, the wrap verdict
    // comes from whatever follows that list; a list running to the end
    // of the document leaves the segment fused.
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc360_list_follower_runs_to_end_fuses",
            "[[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n\n[[ul]]\n[[li]]z[[/li]]\n[[/ul]]",
            "<ul>\n<li>ab</li>\n</ul><br />\n<ul>\n<li>z</li>\n</ul><br />\n",
        ),
        (
            "rc360_list_follower_then_para_wraps",
            "[[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n\n[[ul]]\n[[li]]z[[/li]]\n[[/ul]]\n\npara",
            "<ul>\n<li>a\n<p>b</p>\n</li>\n</ul><br />\n<ul>\n<li>z</li>\n</ul><br />\npara",
        ),
        (
            "rc360_unclosed_list_follower_wraps",
            "[[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n\n[[ul]]\n[[li]]z",
            "<ul>\n<li>a\n<p>b</p>\n</li>\n</ul><br />\n[[ul]]<br />\n[[li]]z",
        ),
        (
            "rc360_nested_list_follower_fuses",
            "[[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n\n[[ul]]\n[[li]]z[[ul]]\n[[li]]w[[/li]]\n[[/ul]][[/li]]\n[[/ul]]",
            "<ul>\n<li>ab</li>\n</ul><br />\n<ul>\n<li>z\n<ul>\n<li>w</li>\n</ul>\n</li>\n</ul><br />\n",
        ),
        (
            "rc360_scored_list_follower_fuses",
            "[[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n\n[[ol_]]\n[[li]]z[[/li]]\n[[/ol]]",
            "<ul>\n<li>ab</li>\n</ul><br />\n<ol>\n<li>z</li>\n</ol>",
        ),
        (
            "rc360_list_follower_extra_opener_fuses",
            "[[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n\n[[ul]]\n[[li]]z\n[[ul]]\n[[/ul]]",
            "<ul>\n<li>ab</li>\n</ul><br />\n<ul>\n<li style=\"list-style: none\">[[li]]z<br />\n[[ul]]</li>\n</ul><br />\n",
        ),
        (
            "rc360_list_follower_extra_opener_then_para_wraps",
            "[[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n\n[[ul]]\n[[li]]z\n[[ul]]\n[[/ul]]\n\npara",
            "<ul>\n<li>a\n<p>b</p>\n</li>\n</ul><br />\n<ul>\n<li style=\"list-style: none\">[[li]]z<br />\n[[ul]]</li>\n</ul><br />\npara",
        ),
        (
            "rc360_list_follower_then_table_fuses",
            "[[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n\n[[ul]]\n[[li]]z[[/li]]\n[[/ul]]\n\n|| t ||",
            "<ul>\n<li>ab</li>\n</ul><br />\n<ul>\n<li>z</li>\n</ul><br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>t</td>\n</tr>\n</table>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_list_close_block_followers_decide_last_segment() {
    // refcorr360 cu06 shape at page level (live captures): a scored
    // list followed by a horizontal rule keeps its last segment fused.
    assert_eq!(
        render_wikidot("[[ol_]]\n[[li]]a\n\nb[[/li]]\n[[/ol]]\n----"),
        "<ol>\n<li>ab</li>\n</ol><hr>"
    );
    // refcorr360 cu07 shape at page level (live captures): a native
    // list right after the close makes the last segment loose.
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n* item"),
        "<ul>\n<li>a\n<p>b</p>\n</li>\n</ul><ul>\n<li>item</li>\n</ul>"
    );
}

#[test]
fn wikidot_email_placeholder_counter_explicit_list_blocks() {
    let counter = |input: &str| {
        let html = render_wikidot(input);
        let marker = html.find("#\u{fffd}").expect("placeholder marker");
        let rest = &html[marker + "#\u{fffd}".len()..];
        let end = rest.find('\u{fffd}').expect("placeholder end");
        rest[..end]
            .chars()
            .rev()
            .collect::<String>()
            .parse::<usize>()
            .expect("placeholder counter")
    };
    let tail = "\n\n[reader@example.org [[$x$]]]";
    let cases = [
        (
            "li_bq_def",
            "[[div]]\n[[ul_]]\n[[li]]a\n> : t : v[[/li]]\n[[/ul]]\n[[/div]]",
            17,
        ),
        (
            "li_raw_def_table",
            "[[table]]\n[[row]][[cell]]\n[[ul]]\n[[li]]s\n: k : v[[/li]]\n[[/ul]]\n[[/cell]][[/row]]\n[[/table]]",
            18,
        ),
        (
            "li_qdef_table",
            "[[table]]\n[[row]][[cell]]\n[[ul]]\n[[li]]s\n> : k : v[[/li]]\n[[/ul]]\n[[/cell]][[/row]]\n[[/table]]",
            21,
        ),
        (
            "li_raw_def_multi_div",
            "[[div]]\n[[ul_]]\n[[li]]s\n: k1 : v1\n: k2 : v2[[/li]]\n[[/ul]]\n[[/div]]",
            20,
        ),
        (
            "li_raw_def_nondef",
            "[[ul]]\n[[li]]s\n: k : v\nplain[[/li]]\n[[/ul]]",
            15,
        ),
        (
            "li_qdef_multi_div",
            "[[div]]\n[[ul_]]\n[[li]]s\n> : k1 : v1\n> : k2 : v2[[/li]]\n[[/ul]]\n[[/div]]",
            21,
        ),
        (
            "li_qdef_blank_div",
            "[[div]]\n[[ul_]]\n[[li]]s\n> : k1 : v1\n> \n> : k2 : v2[[/li]]\n[[/ul]]\n[[/div]]",
            21,
        ),
        (
            "li_qdef_depth_div",
            "[[div]]\n[[ul_]]\n[[li]]s\n> : k1 : v1\n>> : k2 : v2[[/li]]\n[[/ul]]\n[[/div]]",
            25,
        ),
        (
            "li_qdef_nondef",
            "[[ul]]\n[[li]]s\n> : k1 : v1\n> plain[[/li]]\n[[/ul]]",
            16,
        ),
        (
            "li_qdef_para_div",
            "[[div]]\n[[ul_]]\n[[li]]s\n> : k1 : v1\n\n> : k2 : v2[[/li]]\n[[/ul]]\n[[/div]]",
            25,
        ),
        (
            "li_qdef_lead_def_no",
            "[[ul]]\n[[li]]\n: k : v[[/li]]\n[[/ul]]",
            8,
        ),
        ("li_bq_lead", "[[ul]]\n[[li]]\n> q\n[[/li]]\n[[/ul]]", 12),
        (
            "li_bq_after_txt",
            "A\n[[ul]]\n[[li]]x\n> q[[/li]]\n[[/ul]]",
            11,
        ),
        (
            "li_bq_parabreak",
            "[[span]]left\n[[ol_]]\n[[li]]a\n> q\n\nb[[/li]]\n[[/ol]]\n[[/span]]",
            17,
        ),
        (
            "li_bq_nested_depth",
            "[[ul]]\n[[li]]a\n> q1\n>> q2\n>> q3\n> q4[[/li]]\n[[/ul]]",
            17,
        ),
        (
            "li_bq_same_depth",
            "[[ul]]\n[[li]]a\n> q1\n> q2[[/li]]\n[[/ul]]",
            11,
        ),
        (
            "li_bq_split_para",
            "[[ul]]\n[[li]]a\n> q1\n\n> q2[[/li]]\n[[/ul]]",
            14,
        ),
        ("li_bq_same_line_no", "[[ul]]\n[[li]]> q[[/li]]\n[[/ul]]", 8),
        (
            "li_span_ul",
            "[[span]]a\n\n[[ul]]\n[[li]]b\n\nc[[/li]]\n[[/ul]]\n[[/span]]",
            15,
        ),
        (
            "li_span_sc_ol",
            "[[span_]]\n[[ol_]][[li]]a\n\nb[[/li]][[/ol]]\n[[/span]]",
            11,
        ),
        (
            "li_size_ul",
            "[[size 110%]]\n[[ol_]]\n[[li]]a\n> q[[/li]]\n[[/ol]]\n[[/size]]",
            13,
        ),
        (
            "li_native_in_span",
            "Top\n[[span]]\n[[ul]]\n[[li]]\n**[[ul]]\n[[li]]\n* i\n[[/li]]\n[[/ul]]**\n[[/li]]\n[[/ul]]\n[[/span]]\nEnd",
            23,
        ),
        ("li_empty_only", "[[ul]]\n[[li]]\n[[/li]]\n[[/ul]]", 8),
        (
            "li_raw_def_child_div",
            "[[div]]\n[[ul_]]\n[[li]]a\n: k : v\n[[ol]]\n[[li]]b[[/li]]\n[[/ol]][[/li]]\n[[/ul]]\n[[/div]]",
            20,
        ),
        (
            "li_qdef_child_div",
            "[[div]]\n[[ul_]]\n[[li]]a\n> : k : v\n[[ol]]\n[[li]]b[[/li]]\n[[/ol]][[/li]]\n[[/ul]]\n[[/div]]",
            21,
        ),
        (
            "li_qdef_blank_trail",
            "[[ul]]\n[[li]]s\n> : k1 : v1\n> [[/li]]\n[[/ul]]",
            16,
        ),
        (
            "li_qdef_ml_term2",
            "[[div]]\n[[ul_]]\n[[li]]s\n> : term\n> :  : def[[/li]]\n[[/ul]]\n[[/div]]",
            18,
        ),
        (
            "li_raw_def_ml_term2",
            "[[div]]\n[[ul_]]\n[[li]]s\n: term\n:  : def[[/li]]\n[[/ul]]\n[[/div]]",
            17,
        ),
        ("li_bq_nospace", "[[ul]]\n[[li]]a\n>q[[/li]]\n[[/ul]]", 6),
        (
            "li_bq_lead_two",
            "[[ul]]\n[[li]]\n> q1\n> q2\n[[/li]]\n[[/ul]]",
            13,
        ),
    ];
    for (id, body, expected) in cases {
        let input = format!("{body}{tail}");
        assert_eq!(counter(&input), expected, "{id}");
    }
}

#[test]
fn wikidot_email_placeholder_counter_expl_list_table_and_heading() {
    let counter = |input: &str| {
        let html = render_wikidot(input);
        let (_, rest) = html.split_once("#\u{fffd}").expect("email placeholder");
        let (digits, _) = rest.split_once('\u{fffd}').expect("closing placeholder");
        digits
            .chars()
            .rev()
            .collect::<String>()
            .parse::<usize>()
            .expect("numeric placeholder")
    };
    let tail = "\n\n[reader@example.org [[$x$]]]";
    let cases = [
        (
            "tbl_ul_2row_swallow",
            "|| a ||\n[[ul_]][[li]]x\n|| b ||\n\ny[[/li]][[/ul]]",
            17,
        ),
        ("tbl_ul_raw_h_para", "@@r\n\n+ H", 7),
        (
            "heading_star_ul",
            "A\n[[ul]]\n[[li]]x[[/li]]\n[[/ul]]\n+* H",
            11,
        ),
        (
            "heading_empty_after_ul",
            "[[ul]]\n[[li]]x[[/li]]\n[[/ul]]\n+ ",
            10,
        ),
        (
            "expl_tbl_merge_ul",
            "[[ul]][[li]]0[[/li]][[li]]t\n|| h ||[[/li]][[/ul]]\n|| s ||",
            20,
        ),
        (
            "expl_tbl_swallow_ul",
            "[[ul_]][[li]]0[[/li]][[li_]]t\n|| h ||[[/li]][[/ul]]\nthen",
            14,
        ),
        (
            "expl_tbl_li_q_div",
            "[[ul]]\n[[li]]\n> [[div]]\n> || A ||\n> [[/div]]\n[[/li]]\n[[/ul]]",
            18,
        ),
        (
            "expl_tbl_li_q_empty",
            "[[ul]]\n[[li]]\n> || A ||\n> \n> b\n[[/li]]\n[[/ul]]",
            18,
        ),
        (
            "expl_tbl_li_q_span",
            "[[ul]]\n[[li]]\n> [[span]]\n> || A ||\n> [[/span]]\n[[/li]]\n[[/ul]]",
            21,
        ),
        (
            "expl_tbl_after_ul_p",
            "[[ul]][[li]]x\n|| z ||\n[[/li]][[/ul]]\n* x",
            20,
        ),
        (
            "expl_tbl_after_ul_sup",
            "[[ul]][[li]]x\n|| z ||\n[[/li]][[/ul]]\n|| w ||",
            16,
        ),
        (
            "expl_tbl_after_ul_foot",
            "Text[[footnote]]n\n\n[[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n+ An H[[/footnote]]",
            19,
        ),
        (
            "tbl_cmt_ul",
            "|| [!--c--] a ||\n[[ul_]][[li]]x\n\ny[[/li]][[/ul]]",
            13,
        ),
        (
            "ul_ws_nat",
            "[[ul]][[li]]x\n|| z ||\n[[/li]][[/ul]] \n* x",
            20,
        ),
        ("q_li_gap_ws", "[[ul]]\n[[li]]a\n> q[[/li]]\n \n[[/ul]]", 10),
    ];
    for (id, body, expected) in cases {
        let input = format!("{body}{tail}");
        assert_eq!(counter(&input), expected, "{id}");
    }
    assert!(
        render_wikidot(
            "|| a ||\n[[ul_]][[li]][reader@example.org [[$x$]]][[/li]][[/ul]]"
        )
        .contains("a")
    );
}

#[test]
fn wikidot_email_placeholder_counter_tableadv_and_expl_lists() {
    let counter = |input: &str| {
        let html = render_wikidot(input);
        let (_, rest) = html.split_once("#\u{fffd}").expect("email placeholder");
        let (digits, _) = rest.split_once('\u{fffd}').expect("closing placeholder");
        digits
            .chars()
            .rev()
            .collect::<String>()
            .parse::<usize>()
            .expect("numeric placeholder")
    };
    let tail = "\n\n[reader@example.org [[$m$]]]";
    let cases = [
        (
            "tadv_def_hcell_ol",
            "[[table]]\n[[row]][[hcell]]\n[[ol_]]\n[[li]]p\n: u : v[[/li]]\n[[/ol]]\n[[/hcell]][[/row]]\n[[/table]]",
            17,
        ),
        (
            "tadv_def_row_split",
            "[[table]]\n[[row]][[cell]]\n[[ol_]]\n[[li]]p\n: u : v[[/li]]\n[[/ol]]\n[[/cell]]\n[[/row]]\n[[row]][[cell]]q[[/cell]][[/row]]\n[[/table]]",
            23,
        ),
        (
            "tadv_def_bq_split",
            "[[table]]\n[[row]][[cell]]\n[[ul_]]\n[[li]]> p\n> : u : v[[/li]]\n[[/ul]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            21,
        ),
        (
            "tadv_ol_bq_para",
            "[[table]][[row]][[cell]]\n[[ol_]]\n[[li]]p\n> q[[/li]]\n[[/ol]]\n[[/cell]][[/row]][[/table]]",
            17,
        ),
        (
            "tadv_inside_ul_li",
            "[[ul]]\n[[li]]\n[[table]][[row]][[cell]]p[[/cell]][[/row]][[/table]]\n[[/li]]\n[[/ul]]",
            16,
        ),
        (
            "ul_qdef_blank_close",
            "[[ol]]\n[[li]]p\n> : u : v[[/li]]\n[[/ol]]\n\n[[/cell]]",
            19,
        ),
        (
            "ul_qdef_eof_scored",
            "[[ul_]]\n[[li]]> p\n> : u : v[[/li]]\n[[/ul]]",
            15,
        ),
        (
            "ul_qdef_unclosed_cell",
            "[[cell]]\n[[ul_]]\n[[li]]> p\n> : u : v[[/li]]\n[[/ul]]\n[[/cell]]",
            17,
        ),
        (
            "ul_div_ol_native",
            "[[ul]]\n[[li]]\n[[div]]\n[[ol]]\n[[li]]\n* p\n[[/li]]\n[[/ol]]\n[[/div]]\n[[/li]]\n[[/ul]]",
            19,
        ),
        (
            "ul_q_then_qdef",
            "[[ul]]\n[[li]]a\n> q\n> : dt : dd[[/li]]\n[[/ul]]",
            18,
        ),
        (
            "scored_ul_heading",
            "[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n+ H",
            9,
        ),
        (
            "tbl_before_ul",
            "|| a ||\n[[ul]]\n[[li]]x[[/li]]\n[[/ul]]",
            14,
        ),
        (
            "ul_tbl_sameline_plain",
            "[[ul]]\n[[li]]x\n|| a ||[[/li]][[/ul]]\ny\nplain",
            16,
        ),
        (
            "fn_math_tight",
            "lead[[footnote]]f\n\n[[ul]]\n[[li]]p\n\nq[[/li]]\n[[/ul]]\n[[math]]\ny\n[[/math]][[/footnote]]",
            20,
        ),
        (
            "anchor_nested_tbl",
            "* h\n[[a_ href=\"#p\"]]\nmid [[a href=\"#q\"]]in[[/a]] end\n[[/a]]\n|| c ||",
            18,
        ),
        (
            "tadv_ws_both_sides",
            "[[table]][[row]][[cell]]\n [[table]][[row]][[cell]]mid[[/cell]][[/row]][[/table]] \n [[/cell]][[/row]][[/table]]",
            18,
        ),
        (
            "anchor_cmt_utf8",
            "[[a_ href=\"#k\"]]\n  [!--x--]\n日本語\n  [!--y--]\n[[/a]]",
            5,
        ),
        ("named_anchor_punct", "[[# a.b-c_1%2]]", 6),
        (
            "image_multi_alt",
            "[[image https://example.org/p.png\n \nalt=\"写真\"]]",
            4,
        ),
        ("raw_pipe_utf8", "||@@\n@@||@@あ\n@@||尾||", 15),
        (
            "bq_empty_cmt_top",
            "> \n  [!--a--]\n> \n  [!--b--]\n> y",
            11,
        ),
        ("bq_deflist_empty", "> : t : d\n> \n> y", 13),
        ("named_anchor_bad", "[[# bad name]]", 5),
        ("bq_depth_change_top", "> \n>> y", 9),
        (
            "tadv_cell_inline_star",
            "[[table]]\n[[row]]\n[[cell]]* a\n * b\n* c\n[[/cell]]\n[[/row]]\n[[/table]]",
            16,
        ),
        (
            "tadv_cell_bq_cross",
            "> [[table]]\n> [[row]]\n> [[cell]]A[[/cell]]\n> [[/row]]\n[[/table]]\n\n[[table]]\n[[row]]\n[[cell]]\n> q\n[[table]]\n[[row]]\n[[cell]]inner[[/cell]]\n[[/row]]\n[[/table]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            30,
        ),
        (
            "bq_tadv_stepdown",
            ">> [[table]]\n>> [[row]]\n>> [[cell]]x[[/cell]]\n>> [[/row]]\n> [[/table]]",
            14,
        ),
        ("pipe_list_1item", "||x\n* a\ny||", 13),
        ("div_para_in_pipe", "|| [[div_]]\na\n\nb\n[[/div]] ||", 9),
        (
            "pipe_coll_list_min",
            "[[div]]\n||[[hidden]]\n* [[ul]]\n* [[li]]\n* [[collapsible]]\n* x\n* [[/collapsible]]\n* [[/li]]\n* [[/ul]]\n[[/hidden]]||\n[[/div]]",
            37,
        ),
        ("list_2nl_split", "* a\n\n* b", 11),
    ];
    for (id, body, expected) in cases {
        let input = format!("{body}{tail}");
        assert_eq!(counter(&input), expected, "{id}");
    }
    assert_eq!(
        counter("[reader@example.org [[$k$]]]\n\n[[image https://example.org/p.png\n \n"),
        5,
    );
    let lbl_head = "[reader@example.org first\nsecond]\n\n";
    for (id, body, expected) in [
        (
            "ul_bq_empty_lbl",
            "[[ul]]\n[[li]]\n> \n> y\n[[/li]]\n[[/ul]]",
            "7",
        ),
        (
            "ul_bq_empty_depth_lbl",
            "[[ul]]\n[[li]]\n> \n>> y\n[[/li]]\n[[/ul]]",
            "9",
        ),
        (
            "ul_bq_a_empty_lbl",
            "[[ul]]\n[[li]]\n> a\n>> b\n> \n>> c\n[[/li]]\n[[/ul]]",
            "11",
        ),
    ] {
        let rendered = render_wikidot(&format!("{lbl_head}{body}"));
        let got: String = rendered
            .split('\u{fffd}')
            .nth(1)
            .expect("email newline token")
            .chars()
            .rev()
            .collect();
        assert_eq!(got, expected, "{id}");
    }
    assert_eq!(
        render_wikidot("[[image https://example.org/p.png\n \n"),
        "<p>[[image <a href=\"https://example.org/p.png\">https://example.org/p.png</a></p>",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]\n> \n> y\n[[/li]]\n[[/ul]]"),
        "<ul>\n<li><blockquote><p>y</p></blockquote></li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]\n> \n>> y\n[[/li]]\n[[/ul]]"),
        "<ul>\n<li><blockquote><blockquote><p>y</p></blockquote></blockquote></li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot(&format!("|| a ||\n[[ul_]]\n[[li]]x[[/li]]\n[[/ul]]{tail}")),
        "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table>",
    );
}

#[test]
fn refcorr369_nested_list_trims_following_leading_space() {
    assert_eq!(
        render_wikidot(
            "[[ul_]]\n[[li]]: a\n[[ul]][[li]]b[[/li]][[/ul]] : d[[/li]]\n[[/ul]]"
        ),
        "<ul>\n<li>: a<br />\n\n<ul>\n<li>b</li>\n</ul>\n: d</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a\n[[ul]][[li]]b[[/li]][[/ul]]  d[[/li]]\n[[/ul]]"),
        "<ul>\n<li>a<br />\n\n<ul>\n<li>b</li>\n</ul>\nd</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot(
            "[[ul_]]\n[[li]]a\n[[ul]][[li]]b[[/li]][[/ul]]   [[/li]]\n[[/ul]]"
        ),
        "<ul>\n<li>a<br />\n\n<ul>\n<li>b</li>\n</ul>\n</li>\n</ul>",
    );
}

#[test]
fn refcorr371_explicit_list_drops_break_before_scored_anchor_heading() {
    for source in [
        "[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n[[a_ href=\"#x\"]]\n+ H\n[[/a]]",
        "[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[a_ href=\"#x\"]]\n+ H\n[[/a]]",
        "[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n\n[[a_ href=\"#x\"]]\n+ H\n[[/a]]",
    ] {
        assert_eq!(
            render_wikidot(source),
            "<ul>\n<li>a</li>\n</ul><h1 id=\"toc0\"><a href=\"#x\"><span>H</span></a></h1>",
            "{source:?}",
        );
    }
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]a\n[[div]]b[[/div]]\n[[/li]]\n[[/ul]]\n\n[[a_ href=\"#x\"]]\n+ H\n[[/a]]"
        ),
        "<ul>\n<li>a<br />\n[[div]]b[[/div]]<br /></li>\n</ul><h1 id=\"toc0\"><a href=\"#x\"><span>H</span></a></h1>",
    );
    assert_eq!(
        render_wikidot(
            "[[ol]]\n[[li]]a[[/li]]\n[[/ol]]\n\n[[a_ href=\"#x\"]]\n+ H\n[[/a]]"
        ),
        "<ol>\n<li>a</li>\n</ol><h1 id=\"toc0\"><a href=\"#x\"><span>H</span></a></h1>",
    );
    assert_eq!(
        render_wikidot(
            "pre\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[a_ href=\"#x\"]]\n+ H\n[[/a]]"
        ),
        "pre<br />\n<ul>\n<li>a</li>\n</ul><h1 id=\"toc0\"><a href=\"#x\"><span>H</span></a></h1>",
    );
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n[[a_ href=\"#x\"]]\n+* H\n[[/a]]"
        ),
        "<ul>\n<li>a</li>\n</ul><h1><a href=\"#x\"><span>H</span></a></h1>",
    );
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n[[a_ href=\"#x\"]]\n++ H\n[[/a]]"
        ),
        "<ul>\n<li>a</li>\n</ul><h2 id=\"toc0\"><a href=\"#x\"><span>H</span></a></h2>",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n+ [[a href=\"#x\"]]H[[/a]]"),
        "<ul>\n<li>a</li>\n</ul><br />\n<h1 id=\"toc0\"><span><a href=\"#x\">H</a></span></h1>",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n+ [[a_ href=\"#x\"]]H[[/a]]"),
        "<ul>\n<li>a</li>\n</ul><br />\n<h1 id=\"toc0\"><span><a href=\"#x\">H</a></span></h1>",
    );
}

#[test]
fn wikidot_uppercase_list_closes_with_the_paragraph_that_wraps_it() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let list = "[[UL]]\n[[li]]b[[/li]]\n[[/UL]]";
    let render = |before: &str, after: &str| {
        let mut source = format!("{before}{list}{after}");
        ftml::preprocess_for_layout(&mut source, Layout::Wikidot);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    for (before, after, expected) in [
        ("", "", "<ul>\n<li>b<br />\n"),
        ("", "\nz", "<ul>\n<li>bz</li>\n</ul>"),
        ("", " z", "<ul>\n<li>b z</li>\n</ul>"),
        ("", "\n  z", "<ul>\n<li>b z</li>\n</ul>"),
        (
            "",
            "\n\n[[div]]\nq\n[[/div]]",
            "<ul>\n<li>b</li>\n</ul><div><p>q</p></div>",
        ),
        (
            "[[div]]\n",
            "\n\n[[/div]]",
            "<div><ul>\n<li>b</li>\n</ul></div>",
        ),
        ("+ ", "\nz", "<h1 id=\"toc0\"></h1><ul>\n<li>bz\n"),
        (
            "[[div]]\n",
            " \n[[/div]]",
            "<div><ul>\n<li>b</li>\n</ul></div>",
        ),
        ("", "\n\nz\n\ny", "<ul>\n<li>b<br />\nz</li>\n</ul><p>y</p>"),
        (
            "",
            "\n\n  z\n[[div]]\nq\n[[/div]]",
            "<ul>\n<li>b<br />\nz</li>\n</ul><div><p>q</p></div>",
        ),
        (
            "",
            "\n[[div]]\nq\n[[/div]]",
            "<ul>\n<li>b<br /></li>\n</ul><div><p>q</p></div>",
        ),
        (
            "[[div]]\n",
            "\nz\n[[/div]]\ny",
            "<div><ul>\n<li>bz</li>\n</ul></div><br />\ny",
        ),
        (
            "[[div]]\nq\n[[/div]]\n",
            "\nz",
            "<div><p>q</p></div><br />\n<ul>\n<li>bz\n",
        ),
        (
            "",
            "\nz [[span_]]c[[/span]]",
            "<ul>\n<li>bz <span>c</span>\n",
        ),
        ("a", " c", "<p>a</p><ul>\n<li>b c</li>\n</ul>"),
        ("a\n", "\nc", "<p>a<br /></p><ul>\n<li>bc</li>\n</ul>"),
        ("a", "", "a<ul>\n<li>b<br />\n"),
        (
            "a",
            " c[[div]]\nq\n[[/div]]",
            "a<ul>\n<li>b c</li>\n</ul><div><p>q</p></div>",
        ),
    ] {
        assert_eq!(render(before, after), expected, "{before:?} {after:?}");
    }
    assert!(
        render("[[tabview]]\n[[tab t]]\n", "\n[[/tab]]\n[[/tabview]]")
            .contains("<ul>\n<li>b</li>\n</ul></div>")
    );
}

fn assert_wikidot_html(cases: &[(&str, &str)]) {
    for (source, expected) in cases {
        let html = render_wikidot(source);
        assert_eq!(html, *expected, "{source:?}");
    }
}

#[test]
fn item_headed_div_leaves_its_body_after_the_list() {
    assert_wikidot_html(&[
        (
            "* a[[div]]\nx\n[[/div]]\n\nb\n\n+ h\n\ny",
            "<ul>\n<li>a</li>\n</ul><p>x</p><p>b</p><h1 id=\"toc0\"><span>h</span></h1><p>y</p>",
        ),
        (
            "* a[[div]]\n[[table]][[row]][[cell]]\nb\n[[/cell]][[/row]][[/table]]\n[[/div]]",
            "<ul>\n<li>a</li>\n</ul><table>\n<tr>\n<td>b</td>\n</tr>\n</table>",
        ),
        (
            "* a[[div]]\n _\n\n[[/div]]",
            "<ul>\n<li>a</li>\n</ul><p><br /></p>",
        ),
        (
            "* a[[div]]\n[[bibliography]]\n: a : b\n[[/bibliography]]\n[[/div]]",
            "<ul>\n<li>a</li>\n</ul><div class=\"bibitems\"><div class=\"title\">Bibliography</div><div class=\"bibitem\" id=\"bibitem-1\">1. b</div></div>",
        ),
        (
            "* a[[div]]\n[[ul]]\n[[li]]b[[/li]]\n[[/ul]]\n[[/div]]",
            "<ul>\n<li>a</li>\n</ul><ul>\n<li>b</li>\n</ul>",
        ),
        (
            "* [[div]]\n* x\n* [[/div]]\n\ny",
            "<ul>\n<li>x</li>\n</ul><p>y</p>",
        ),
        (
            "* a[[div class=\"\"]]\nb\n[[/div]]",
            "<ul>\n<li>a</li>\n</ul><p>b</p>",
        ),
        (
            "* a[[div class=\"c\"]]\nb\n[[/div]]",
            "<ul>\n<li>a\n<div class=\"c\"></div></li>\n</ul><p>b</p>",
        ),
        (
            "* [wikipedia:Page [[div]]\nb\n[[/div]]]\nz",
            "<ul>\n<li>[wikipedia:Page</li>\n</ul><p>b</p>\n]<br />\nz",
        ),
        (
            "* a[[div]] b\nx\n[[/div]]",
            "<ul>\n<li>a[[div]] b</li>\n</ul><p>x<br />\n[[/div]]</p>",
        ),
        (
            "* root\n   * [[div]]\nb\n[[/div]]\n* after",
            "<ul>\n<li>root</li>\n</ul><p>b</p><ul>\n<li>after</li>\n</ul>",
        ),
        (
            "[[ul]]\n[[li]]\n* [[div]]\n* x\n* [[/div]]\nplain\n[[/li]]\n[[/ul]]",
            "<ul>\n<li>\n<ul>\n<li>x</li>\n</ul>\n<br />\nplain<br /></li>\n</ul><br />\n",
        ),
    ]);
}

#[test]
fn line_after_an_item_headed_div_keeps_its_break_only_before_inline_text() {
    assert_wikidot_html(&[
        (
            "* a[[div]]\nx\n[[/div]]\nz\ny\n\nw",
            "<ul>\n<li>a</li>\n</ul><p>x</p><br />\nz<br />\ny<p>w</p>",
        ),
        (
            "* a[[div]]\nx\n[[/div]]\n[[span]]z[[/span]]\ny",
            "<ul>\n<li>a</li>\n</ul><p>x</p><br />\n<span>z</span><br />\ny",
        ),
        (
            "* a[[div]]\nx\n[[/div]]\n+h",
            "<ul>\n<li>a</li>\n</ul><p>x</p><br />\n+h",
        ),
        (
            "* a[[div]]\nx\n[[/div]]\n---",
            "<ul>\n<li>a</li>\n</ul><p>x</p><br />\n&#8212;-",
        ),
        (
            "* a[[div]]\nx\n[[/div]]\n|| a ||",
            "<ul>\n<li>a</li>\n</ul><p>x</p><br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table>",
        ),
        (
            "* a[[div]]\nx\n[[/div]]\n+ h",
            "<ul>\n<li>a</li>\n</ul><p>x</p><h1 id=\"toc0\"><span>h</span></h1>",
        ),
        (
            "* a[[div]]\nx\n[[/div]]\n----",
            "<ul>\n<li>a</li>\n</ul><p>x</p><hr>",
        ),
        (
            "* a[[div]]\nx\n[[/div]]\n= h",
            "<ul>\n<li>a</li>\n</ul><p>x</p><p style=\"text-align: center;\">h</p>",
        ),
        (
            "* a[[div]]\nx\n[[/div]]\n> q",
            "<ul>\n<li>a</li>\n</ul><p>x</p><blockquote><p>q</p></blockquote>",
        ),
        (
            "* a[[div]]\nx\n[[/div]]\n~~~~",
            "<ul>\n<li>a</li>\n</ul><p>x</p><div style=\"clear:both; height: 0px; font-size: 1px\"></div>",
        ),
        (
            "* a[[div]]\nx\n[[/div]]\n====",
            "<ul>\n<li>a</li>\n</ul><p>x</p><div class=\"content-separator\" style=\"display: none:\"></div>",
        ),
    ]);
}

#[test]
fn item_headed_div_closer_ends_the_enclosing_block() {
    assert_wikidot_html(&[
        (
            "[[div]]\n* a[[div]]\nx\n[[/div]]\n[[/div]]",
            "<div><ul>\n<li>a</li>\n</ul><p>x</p></div>",
        ),
        (
            "[[div]]\n* a[[div]]\nx\n[[/div]]\nw\n[[/div]]\nv",
            "<div><ul>\n<li>a</li>\n</ul><p>x</p></div><br />\nw<br />\nv",
        ),
        (
            "[[note]]\n* a[[div]]\nx\n[[/div]]\nw\n\nz\n[[/note]]\nv",
            "<div class=\"wiki-note\"><ul>\n<li>a</li>\n</ul><p>x</p></div><br />\nw<p>z</p><br />\nv",
        ),
        (
            "[[note]]\n* [[div]]\n* x\n* [[/div]]\n+ w\n[[/note]]\nv",
            "<div class=\"wiki-note\"><ul>\n<li>x</li>\n</ul></div><h1 id=\"toc0\"><span>w</span></h1><br />\nv",
        ),
        (
            "[[collapsible]]\n* [[div]]\nx\n[[/div]]\nw\n[[/collapsible]]\nv",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;show&nbsp;block</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">–&nbsp;hide&nbsp;block</a></div><div class=\"collapsible-block-content\"><p>x</p></div><br />\nw</div></div><br />\nv",
        ),
        (
            "[[div]]\n[[div]]\n* a[[div]]\nx\n[[/div]]\nw\n[[/div]]\nu\n[[/div]]\nv",
            "<div><div><ul>\n<li>a</li>\n</ul><p>x</p></div><br />\nw</div><br />\nu<br />\nv",
        ),
        (
            "[[div]]\n* [[div]]\nb\n[[/div]] z\n[[/div]]",
            "<div><p>b</p></div>z",
        ),
        (
            "[[div]]\n* a[[div_]]\nx\n[[/div]]\nw\n[[/div]]\nv",
            "<div><ul>\n<li>a\n<div>x</div></li>\n</ul><p>w</p></div><br />\nv",
        ),
        (
            "[[div]]\n[[table]]\n[[row]]\n[[cell]]\n* a[[div]]\nx\n[[/div]]\n[[/cell]]\n[[/row]]\n[[/table]]\nw\n[[/div]]\nv",
            "<div><table>\n<tr>\n<td><ul>\n<li>a</li>\n</ul><p>x</p></td>\n</tr>\n</table><p>w</p></div><br />\nv",
        ),
    ]);
}

#[test]
fn scored_one_line_div_leaves_its_line_end_to_the_list() {
    assert_wikidot_html(&[
        (
            "* a[[div_]]\nx\n[[/div]]\nz",
            "<ul>\n<li>a\n<div>x</div></li>\n</ul><p>z</p>",
        ),
        (
            "* a[[div_]]\nx\ny\n[[/div]]\nz",
            "<ul>\n<li>a\n<div>x</div></li>\n</ul>\ny<br />\nz",
        ),
    ]);
}

#[test]
fn line_continuation_joins_a_div_onto_quote_and_item_lines() {
    assert_wikidot_html(&[
        (
            "* a\\\n[[div]]\nq\n[[/div]]",
            "<ul>\n<li>a</li>\n</ul><p>q</p>",
        ),
        (
            "> a\\\n[[div]]\nq\n[[/div]]",
            "<blockquote>a</blockquote><p>q</p>",
        ),
        (
            "* [[iframe http://example.com/x]]\\\n[[div]]\nq\n[[/div]]",
            "<ul>\n<li><iframe src=\"http://example.com/x]]/[[div]]q[[/div\" align=\"\" frameborder=\"\" height=\"\" scrolling=\"\" width=\"\" class=\"\" style=\"\"></iframe></li>\n</ul>",
        ),
        ("a\\\n[[div]]\nq\n[[/div]]", "a\n<div><p>q</p></div>"),
    ]);
}

#[test]
fn inline_edges_of_items_and_headings_lose_their_spaces() {
    assert_wikidot_html(&[
        ("+ //// z", "<h1 id=\"toc0\"><span>z</span></h1>"),
        ("* //// z", "<ul>\n<li>z</li>\n</ul>"),
        (
            "* a [[embed]]x[[/embed]]",
            "<ul>\n<li>a<div class=\"error-block\">Sorry, no match for the embedded content.</div></li>\n</ul>",
        ),
        (
            "* [[embed]] _\nb[[/embed]] z",
            "<ul>\n<li><div class=\"error-block\">Sorry, no match for the embedded content.</div>z</li>\n</ul>",
        ),
        (
            "[[span_]][[div]]\nb\n[[/div]][[/span]]\nz",
            "<div><p><span>b</span></p></div>\nz",
        ),
        ("* **a** z", "<ul>\n<li><strong>a</strong> z</li>\n</ul>"),
    ]);
}

#[test]
fn block_openers_outside_their_own_line_stay_text() {
    assert_wikidot_html(&[
        (
            "* [[gallery]]\nb\n[[/gallery]]",
            "<ul>\n<li>[[gallery]]</li>\n</ul><p>b<br />\n[[/gallery]]</p>",
        ),
        (
            "b\n[[/gallery]]\nc",
            "<p>b<br />\n[[/gallery]]<br />\nc</p>",
        ),
        (
            "+ [[math]]\nx--y\n[[/math]]",
            "<h1 id=\"toc0\"><span>[[math]]</span></h1><p>x&#8212;y<br />\n[[/math]]</p>",
        ),
    ]);
}

#[test]
fn empty_inline_owners_keep_their_neighbours() {
    assert_wikidot_html(&[
        (
            "[[$[[span_]]a[[/span]]$]]",
            "<p><span class=\"math-inline\">$$</span></p>",
        ),
        ("[[a]] _\nb[[/a]]", "<p><a href=\"\"><br />\nb</a></p>"),
        ("“``b``”", "<p>“b”</p>"),
    ]);
}

#[test]
fn item_headed_ordered_list_leaves_its_last_item_open() {
    assert_wikidot_html(&[
        (
            "* [[ol]]\n[[li]]b[[/li]]\n[[/ol]]",
            "<ul>\n<li>b</li>\n<li style=\"list-style: none\"><br />\n\n",
        ),
        (
            "* [[ol]]\n[[li]]b[[/li]]\n[[/ol]]z",
            "<ul>\n<li>b</li>\n<li style=\"list-style: none\">z\n",
        ),
        (
            "* [[ol]]\n[[li]]b[[/li]]\n[[/ol]]\nz\n\ny",
            "<ul>\n<li>b</li>\n<li style=\"list-style: none\">z</li>\n</ul><p>y</p>",
        ),
        (
            "* [[ol]]\n[[li]]b[[/li]]\n[[/ol]]\n\n**z**",
            "<ul>\n<li>b</li>\n<li style=\"list-style: none\"><br />\n<strong>z</strong>\n",
        ),
        (
            "* [[ol_]]\n[[li]]b[[/li]]\n[[/ol]]\n\nz",
            "<ul>\n<li>b</li>\n<li style=\"list-style: none\">z\n",
        ),
        (
            "* [[ol]]\n[[li]]b[[/li]]\n[[/ol]]\nz\n+ h\ny",
            "<ul>\n<li>b</li>\n<li style=\"list-style: none\">z</li>\n</ul><h1 id=\"toc0\"><span>h</span></h1><p>y</p>",
        ),
        (
            "* [[ol]]\n[[li]]b[[/li]]\n[[/ol]]\n* c",
            "<ul>\n<li>b</li>\n</ul><ul>\n<li>c</li>\n</ul>",
        ),
        (
            "[[div]]\n* [[ol]]\n[[li]]b[[/li]]\n[[/ol]]\nz\n[[/div]]\ny",
            "<div><ul>\n<li>b</li>\n<li style=\"list-style: none\">z</li>\n</ul></div><br />\ny",
        ),
        (
            "* [[ol]]\n[[li]]b[[/li]]\n[[li]]c[[/li]]\n[[/ol]]\n[[div]]\nq\n[[/div]]",
            "<ul>\n<li>b</li>\n<li>c</li>\n<li style=\"list-style: none\"><br />\n</li>\n</ul><div><p>q</p></div>",
        ),
    ]);
}

#[test]
fn item_headed_uppercase_list_continues_its_last_item() {
    assert_wikidot_html(&[
        ("* [[OL]]\n[[li]]b[[/li]]\n[[/OL]]", "<ul>\n<li>b<br />\n"),
        (
            "* [[OL]]\n[[li]]b[[/li]]\n[[/OL]]\n\nz",
            "<ul>\n<li>b<br />\nz\n",
        ),
        (
            "* [[OL]]\n[[li]]b[[/li]]\n[[/OL]]\nz\n\ny",
            "<ul>\n<li>bz</li>\n</ul><p>y</p>",
        ),
        (
            "* [[OL]]\n[[li]]b[[/li]]\n[[/OL]]\n+ h",
            "<ul>\n<li>b<br /></li>\n</ul><h1 id=\"toc0\"><span>h</span></h1>",
        ),
    ]);
}

#[test]
fn explicit_list_after_item_text_ends_the_item() {
    assert_wikidot_html(&[
        (
            "* a[[ol]]\n[[li]]b[[/li]]\n[[/ol]]\nz\n\ny",
            "<ul>\n<li>a</li>\n</ul><ul>\n<li>b</li>\n<li style=\"list-style: none\">z</li>\n</ul><p>y</p>",
        ),
        (
            "* a[[ol]]\n[[li]]b[[/li]]\n[[li]]c[[/li]]\n[[/ol]]\n+ h",
            "<ul>\n<li>a</li>\n</ul><ul>\n<li>b</li>\n<li>c</li>\n<li style=\"list-style: none\"><br />\n</li>\n</ul><h1 id=\"toc0\"><span>h</span></h1>",
        ),
        (
            "* **a**[[ol]]\n[[li]]b[[/li]]\n[[/ol]]\nz",
            "<ul>\n<li><strong>a</strong></li>\n</ul><ul>\n<li>b</li>\n<li style=\"list-style: none\">z\n",
        ),
        (
            "* [mail@example.com x] //a//[[ul]]\n[[li]]b[[/li]]\n[[/ul]]\nz",
            "<ul>\n<li><span class=\"wiki-email\">moc.elpmaxe|liam#x</span> <em>a</em></li>\n</ul><ul>\n<li>b</li>\n</ul>\nz",
        ),
        (
            "* a\n* c[[ol]]\n[[li]]b[[/li]]\n[[/ol]]\n* d",
            "<ul>\n<li>a</li>\n<li>c</li>\n</ul><ul>\n<li>b</li>\n</ul><ul>\n<li>d</li>\n</ul>",
        ),
    ]);
}

#[test]
fn wikidot_fused_list_close_residual_stays_bare() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    for (source, expected) in [
        (
            "[[ul]]\n[[li]]b[[/li]]\n[[/ul]]]]",
            "<ul>\n<li>b</li>\n</ul>\n]]",
        ),
        (
            "[[ul]]\n[[li]]b[[/li]]\n[[/ul]]]x",
            "<ul>\n<li>b</li>\n</ul>\n]x",
        ),
    ] {
        let tokenization = ftml::tokenize(source);
        let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(html, expected, "source: {source}");
    }
}

#[test]
fn block_on_a_definition_line_leaves_its_body_after_the_list() {
    assert_wikidot_html(&[
        (
            ": t : **b**[[div]]\nq\n[[/div]]",
            "<dl>\n<dt>t</dt>\n<dd><strong>b</strong></dd>\n</dl>\n<p>q</p>",
        ),
        (
            ": t : b[[div]]\nq\nr\n[[/div]]\n\nz",
            "<dl>\n<dt>t</dt>\n<dd>b</dd>\n</dl>\n<p>q<br />\nr</p><p>z</p>",
        ),
        (
            "[[div]]\n: t : [[div]]\nq\n[[/div]]\nw\n[[/div]]\nv",
            "<div><dl>\n<dt>t</dt>\n<dd></dd>\n</dl>\n<p>q</p></div><br />\nw<br />\nv",
        ),
        (
            ": t : b[[div]]\nq\n: u : c\n[[/div]]\nz",
            "<dl>\n<dt>t</dt>\n<dd>b</dd>\n</dl>\nq<br />\n<dl>\n<dt>u</dt>\n<dd>c</dd>\n</dl>\n<br />\nz",
        ),
        (
            ": s : r\n: t : a[[div]]\n* c\n[[/div]]\n+ h",
            "<dl>\n<dt>s</dt>\n<dd>r</dd>\n<dt>t</dt>\n<dd>a</dd>\n</dl>\n<ul>\n<li>c</li>\n</ul><h1 id=\"toc0\"><span>h</span></h1>",
        ),
        (
            ": t : a [[div]]\n[[/div]]\nz",
            "<dl>\n<dt>t</dt>\n<dd>a</dd>\n</dl>\n<br />\nz",
        ),
        (
            "[[note]]\n: t : a[[div]]\nq\n[[/div]]\nw\n[[/note]]\nv",
            "<div class=\"wiki-note\"><dl>\n<dt>t</dt>\n<dd>a</dd>\n</dl>\n<p>q</p></div><br />\nw<br />\nv",
        ),
        (
            ": t : a[[note]]\nq\n[[/note]]\nv",
            "<dl>\n<dt>t</dt>\n<dd>a<div class=\"wiki-note\"></div></dd>\n</dl>\n<p>q</p><br />\nv",
        ),
        (
            ": t : a[[collapsible]]\nq\n[[/collapsible]]\nv",
            "<dl>\n<dt>t</dt>\n<dd>a<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;show&nbsp;block</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">–&nbsp;hide&nbsp;block</a></div><div class=\"collapsible-block-content\"></div></div></div></dd>\n</dl>\n<p>q</p><br />\nv",
        ),
        (
            "[[table]][[row]][[cell]]\n: t : b[[div]]\nq\n[[/div]]\n[[/cell]][[/row]][[/table]]",
            "<table>\n<tr>\n<td><dl>\n<dt>t</dt>\n<dd>b</dd>\n</dl>\n<p>q</p></td>\n</tr>\n</table>",
        ),
    ]);
}

#[test]
fn block_away_from_the_end_of_a_definition_line_stays_there() {
    assert_wikidot_html(&[
        (
            ": t : a[[div]] q\nr\n[[/div]]",
            "<dl>\n<dt>t</dt>\n<dd>a[[div]] q</dd>\n</dl>\n<p>r<br />\n[[/div]]</p>",
        ),
        (
            ": t : a[[div_]]\nr\n[[/div]]\nz",
            "<dl>\n<dt>t</dt>\n<dd>a<div>r</div></dd>\n</dl>\n<p>z</p>",
        ),
    ]);
}

#[test]
fn heading_ends_at_its_line_when_an_explicit_list_crosses_it() {
    assert_wikidot_html(&[
        (
            "+ [[ul]]\n[[li]]b[[/li]]\n[[/ul]][[div]]\nq\n[[/div]]",
            "<h1 id=\"toc0\"></h1><ul>\n<li>b</li>\n</ul><div><p>q</p></div>",
        ),
        (
            "+ a[[ul]]\n[[li]]b[[/li]]\n[[/ul]] x[[div]]\nq\n[[/div]]",
            "<h1 id=\"toc0\"><span>a</span></h1><ul>\n<li>b</li>\n</ul>\nx\n<div><p>q</p></div>",
        ),
        (
            "+ [[ul]]\n[[li]]b[[/li]]\n[[/ul]]+ b",
            "<h1 id=\"toc0\"></h1><ul>\n<li>b</li>\n</ul>\n+ b",
        ),
        (
            "+ [[ul]]\n[[li]]b[[/li]]\n[[/ul]]\n+ h",
            "<h1 id=\"toc0\"></h1><ul>\n<li>b</li>\n</ul><br />\n<h1 id=\"toc1\"><span>h</span></h1>",
        ),
        (
            "+ [[ul]]\n[[li]]b[[/li]]\n[[/ul]][[footnote]]b[[/footnote]] z",
            "<h1 id=\"toc0\"></h1><ul>\n<li>b</li>\n</ul><sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup> z<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. b</div></div>",
        ),
        (
            "+ [[UL]]\n[[li]]b[[/li]]\n[[/ul]]\n+ h",
            "<h1 id=\"toc0\"></h1><ul>\n<li>b<br /></li>\n</ul><h1 id=\"toc1\"><span>h</span></h1>",
        ),
        (
            "+ a [[span]]b[[/span]]\nz",
            "<h1 id=\"toc0\"><span>a <span>b</span></span></h1><p>z</p>",
        ),
    ]);
}

#[test]
fn text_after_an_explicit_list_in_a_tab_stays_bare() {
    assert_wikidot_html(&[
        (
            "[[tabview]]\n[[tab]]\nx\n[[ul]]\n[[li]]b[[/li]]\n[[/ul]]\nz\n[[/tab]]\n[[/tabview]]",
            "<div id=\"wiki-tabview-cb1b29f812e5161287fa4c26392f9b9a\" class=\"yui-navset\"><ul class=\"yui-nav\"><li class=\"selected\"><a href=\"javascript:;\"><em>untitled</em></a></li></ul><div class=\"yui-content\"><div id=\"wiki-tab-0-0\"><p>x<br /></p><ul>\n<li>b</li>\n</ul>\nz</div></div></div>",
        ),
        (
            "[[tabview]]\n[[tab]]\n* a\nz\n[[/tab]]\n[[/tabview]]",
            "<div id=\"wiki-tabview-cb1b29f812e5161287fa4c26392f9b9a\" class=\"yui-navset\"><ul class=\"yui-nav\"><li class=\"selected\"><a href=\"javascript:;\"><em>untitled</em></a></li></ul><div class=\"yui-content\"><div id=\"wiki-tab-0-0\"><ul>\n<li>a</li>\n</ul><p>z</p></div></div></div>",
        ),
    ]);
}

#[test]
fn open_implied_list_keeps_following_blocks_inside_a_div() {
    assert_wikidot_html(&[
        (
            "[[div]]\n* [[OL]]\n[[li]]b[[/li]]\n[[/OL]]\n+ h\nz\n[[/div]]\nw",
            "<div><ul>\n<li>b<br />\n<h1 id=\"toc0\"><span>h</span></h1>\n<p>z</p>\n</li>\n</ul></div><br />\nw",
        ),
        (
            "[[div]]\n* [[ol]]\n[[li]]b[[/li]]\n[[/ol]]\n+ h\nz\n[[/div]]\nw",
            "<div><ul>\n<li>b</li>\n<li style=\"list-style: none\"><br />\n<h1 id=\"toc0\"><span>h</span></h1>\n<p>z</p>\n</li>\n</ul></div><br />\nw",
        ),
        (
            "* [[ol]]\n[[li]]b[[/li]]\n[[/ol]]\n+ h\nz",
            "<ul>\n<li>b</li>\n<li style=\"list-style: none\"><br />\n</li>\n</ul><h1 id=\"toc0\"><span>h</span></h1><p>z</p>",
        ),
    ]);
}

#[test]
fn heading_list_leaves_the_heading_line_to_following_blocks() {
    assert_wikidot_html(&[
        (
            "+ [[ul]]\n[[li]]b[[/li]]\n[[/ul]][[div]]\nq\n[[/div]]",
            "<h1 id=\"toc0\"></h1><ul>\n<li>b</li>\n</ul><div><p>q</p></div>",
        ),
        (
            "+ [[UL]]\n[[li]]b[[/li]]\n[[/ul]][[note]]\nq\n[[/note]]",
            "<h1 id=\"toc0\"></h1><ul>\n<li>b</li>\n</ul><div class=\"wiki-note\"><p>q</p></div>",
        ),
    ]);
}

#[test]
fn never_close_list_inside_div_absorbs_the_rest_of_the_div() {
    assert_wikidot_html(&[
        (
            "[[div]]\n[[OL]]\n[[li]]b[[/li]]\n[[/ol]][[div]]\nq\n[[/div]]\n[[/div]]",
            "<div><ul>\n<li>b<div><p>q</p></div></li>\n</ul></div>",
        ),
        (
            "[[div]]\n[[UL]]\n[[li]]b[[/li]]\n[[/ul]]\npara\n[[div]]\nq\n[[/div]]\n[[/div]]",
            "<div><ul>\n<li>bpara<div><p>q</p></div></li>\n</ul></div>",
        ),
        (
            "[[div]]\n[[UL]]\n[[li]]b[[/li]]\n[[/ul]][[div]]\nq\n[[/div]]\ntail\n[[/div]]",
            "<div><ul>\n<li>b<div><p>q</p></div><br />\ntail</li>\n</ul></div>",
        ),
        (
            "[[div]]\n[[ul]]\n[[li]]b[[/li]]\n[[/ul]][[div]]\nq\n[[/div]]\n[[/div]]",
            "<div><ul>\n<li>b</li>\n</ul><div><p>q</p></div></div>",
        ),
    ]);
}
