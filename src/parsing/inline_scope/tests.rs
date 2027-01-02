use super::*;

#[test]
fn lowering_traverses_partial_list_items_without_paragraph_safety_checks() {
    let mut elements = vec![Element::Partial(PartialElement::ListItem(
        ListItem::Elements {
            attributes: AttributeMap::new(),
            elements: Box::new(vec![
                Element::Partial(PartialElement::InlineSizeOpen(Box::new((
                    cow!("170%"),
                    cow!(""),
                    None,
                )))),
                text!("partial body"),
                Element::Partial(PartialElement::InlineSizeClose(Box::new(cow!(
                    "[[/size]]"
                )))),
            ]),
        },
    ))];

    lower_wikidot_inline_size_scopes(&mut elements);

    let Element::Partial(PartialElement::ListItem(ListItem::Elements {
        elements: nested,
        ..
    })) = &elements[0]
    else {
        panic!("partial list item was not preserved: {elements:#?}");
    };
    let Element::Container(container) = &nested[0] else {
        panic!("inline size scope was not lowered: {nested:#?}");
    };
    assert_eq!(container.ctype(), ContainerType::Size);
    assert_eq!(container.elements(), &[text!("partial body")]);
}

#[test]
fn lowering_caps_active_inline_scope_depth() {
    let mut elements = Vec::new();
    for _ in 0..(MAX_ACTIVE_INLINE_SCOPES + 1) {
        elements.push(Element::Partial(PartialElement::InlineSizeOpen(Box::new(
            (cow!("font-size: larger;"), cow!(""), None),
        ))));
    }
    elements.push(text!("bounded"));
    for _ in 0..(MAX_ACTIVE_INLINE_SCOPES + 1) {
        elements.push(Element::Partial(PartialElement::InlineSizeClose(Box::new(
            cow!("[[/size]]"),
        ))));
    }

    lower_wikidot_inline_size_scopes(&mut elements);

    assert_eq!(
        max_inline_scope_container_depth(&elements),
        MAX_ACTIVE_INLINE_SCOPES
    );
}

#[test]
fn size_close_at_sequence_end_drops_trailing_space() {
    let mut elements = vec![Element::Container(Box::new(Container::new(
        ContainerType::Paragraph,
        vec![
            Element::Partial(PartialElement::InlineSizeOpen(Box::new((
                cow!("font-size:0%;"),
                cow!(""),
                None,
            )))),
            text!("literal"),
            text!(" "),
            Element::Partial(PartialElement::InlineSizeClose(Box::new(cow!(
                "[[/size]]"
            )))),
        ],
        AttributeMap::new(),
    )))];

    lower_wikidot_inline_size_scopes(&mut elements);

    let [Element::Container(paragraph)] = elements.as_slice() else {
        panic!("expected one paragraph: {elements:#?}");
    };
    let [Element::Container(container)] = paragraph.elements() else {
        panic!("expected only a lowered size container: {paragraph:#?}");
    };
    assert_eq!(container.ctype(), ContainerType::Size);
    assert_eq!(container.elements(), &[text!("literal")]);
}

#[test]
fn lowering_caps_mixed_inline_scope_depth() {
    let kinds = (0..(MAX_ACTIVE_INLINE_SCOPES + 2))
        .map(|index| {
            if index % 2 == 0 {
                ScopeKind::Size
            } else {
                ScopeKind::Span
            }
        })
        .collect::<Vec<_>>();
    let mut elements = Vec::new();
    for kind in &kinds {
        match kind {
            ScopeKind::Size => {
                elements.push(Element::Partial(PartialElement::InlineSizeOpen(Box::new(
                    (cow!("font-size: larger;"), cow!(""), None),
                ))))
            }
            ScopeKind::Span => {
                elements.push(Element::Partial(PartialElement::InlineSpanOpen(
                    AttributeMap::new(),
                    Box::new(cow!("")),
                    false,
                )))
            }
            ScopeKind::Format(_) | ScopeKind::Color | ScopeKind::Anchor => {
                unreachable!()
            }
        }
    }
    elements.push(text!("mixed bounded"));
    for kind in kinds.iter().rev() {
        match kind {
            ScopeKind::Size => {
                elements.push(Element::Partial(PartialElement::InlineSizeClose(
                    Box::new(cow!("[[/size]]")),
                )));
            }
            ScopeKind::Span => elements.push(Element::Partial(
                PartialElement::InlineSpanClose(Box::new(cow!("[[/span]]"))),
            )),
            ScopeKind::Format(_) | ScopeKind::Color | ScopeKind::Anchor => {
                unreachable!()
            }
        }
    }

    lower_wikidot_inline_size_scopes(&mut elements);

    assert_eq!(
        max_inline_scope_container_depth(&elements),
        MAX_ACTIVE_INLINE_SCOPES
    );
}

#[test]
fn unmatched_over_limit_inline_scopes_fail_closed() {
    let mut elements = Vec::new();
    for _ in 0..(MAX_ACTIVE_INLINE_SCOPES + 1) {
        elements.push(Element::Partial(PartialElement::InlineSizeOpen(Box::new(
            (cow!("font-size: larger;"), cow!(""), None),
        ))));
    }
    elements.push(text!("unmatched"));

    lower_wikidot_inline_size_scopes(&mut elements);

    assert_eq!(elements, vec![text!("unmatched")]);
    assert_eq!(max_inline_scope_container_depth(&elements), 0);
}

fn max_inline_scope_container_depth(elements: &[Element<'_>]) -> usize {
    elements
        .iter()
        .map(|element| match element {
            Element::Container(container)
                if matches!(
                    container.ctype(),
                    ContainerType::Size | ContainerType::Span
                ) =>
            {
                1 + max_inline_scope_container_depth(container.elements())
            }
            Element::Container(container) => {
                max_inline_scope_container_depth(container.elements())
            }
            _ => 0,
        })
        .max()
        .unwrap_or(0)
}

#[test]
fn is_break_only_span_matches_shallow_non_empty_break_spans_only() {
    let span = |elements| {
        Element::Container(Box::new(Container::new(
            ContainerType::Span,
            elements,
            AttributeMap::new(),
        )))
    };

    assert!(is_break_only_span(&span(vec![Element::LineBreak])));
    assert!(!is_break_only_span(&span(vec![])));
    assert!(!is_break_only_span(&span(vec![text!(" ")])));
    assert!(!is_break_only_span(&span(vec![span(vec![
        Element::LineBreak
    ])])));
}

fn discarded_boundary() -> Element<'static> {
    Element::Delayed(crate::delayed::DelayedElement::discarded_control_boundary())
}

fn span_open() -> Element<'static> {
    Element::Partial(PartialElement::InlineSpanOpen(
        AttributeMap::new(),
        Box::new(cow!("[[span]]")),
        false,
    ))
}

fn span_close() -> Element<'static> {
    Element::Partial(PartialElement::InlineSpanClose(Box::new(cow!("[[/span]]"))))
}

#[test]
fn spaced_allocation_scan_skips_discarded_control_boundaries() {
    // Discarded control boundaries may sit before the units, between a
    // pair's open and its internal space, and between the space and the
    // close; the scan skips all of them.
    let elements = vec![
        discarded_boundary(),
        span_open(),
        discarded_boundary(),
        text!(" "),
        discarded_boundary(),
        span_close(),
        text!(" "),
        Element::Partial(PartialElement::InlineSizeOpen(Box::new((
            cow!("110%"),
            cow!(""),
            None,
        )))),
        Element::Partial(PartialElement::InlineSizeClose(Box::new(cow!("[[/size]]")))),
    ];
    assert!(sequence_is_spaced_empty_inline_allocation(&elements));
}

#[test]
fn strip_after_leading_vanished_units_keeps_trailing_separator() {
    // Units and a separator with nothing after them: nothing to strip
    // the separator for, so the sequence is left alone.
    let mut elements = vec![span_open(), span_close(), text!(" ")];
    strip_space_after_leading_vanished_units(&mut elements);
    assert_eq!(elements.len(), 3);
}

#[test]
fn strip_after_vanished_units_in_anchors_removes_separator() {
    let mut elements = vec![
        Element::Partial(PartialElement::InlineAnchorOpen(AttributeMap::new(), None)),
        span_open(),
        span_close(),
        text!(" "),
        text!("x"),
        Element::Partial(PartialElement::InlineAnchorClose(Box::new(cow!("[[/a]]")))),
    ];
    strip_space_after_vanished_units_in_anchors(&mut elements);
    assert_eq!(elements.len(), 5);
    assert_eq!(elements[3], text!("x"));
}

#[test]
fn hoist_inside_scope_uses_first_element_separator_run() {
    let mut elements = vec![Element::Container(Box::new(Container::new(
        ContainerType::Bold,
        vec![text!(" "), text!("x")],
        AttributeMap::new(),
    )))];
    hoist_closed_container_leading_spaces(&mut elements, false);
    assert_eq!(elements.len(), 2);
    assert_eq!(elements[0], text!(" "));
    let Element::Container(container) = &elements[1] else {
        panic!("container was not preserved: {elements:#?}");
    };
    assert_eq!(container.elements(), &[text!("x")]);
}

#[test]
fn frame_scored_anchor_block_wrap_normalizes_preceding_text_and_break() {
    fn scored_open() -> Element<'static> {
        let mut attributes = AttributeMap::new();
        attributes.insert(WIKIDOT_SCORE_ANCHOR_ATTRIBUTE, cow!(""));
        Element::Partial(PartialElement::InlineAnchorOpen(attributes, None))
    }

    fn paragraph(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            elements,
            AttributeMap::new(),
        )))
    }

    let mut children = vec![
        paragraph(vec![text!("break"), Element::LineBreak, scored_open()]),
        Element::HorizontalRule,
        paragraph(vec![text!("text"), scored_open()]),
        Element::HorizontalRule,
    ];

    assert!(prepare_frame_scored_anchor_block_wrap(&mut children));
    let [
        Element::Container(break_paragraph),
        _,
        Element::Container(text_paragraph),
        _,
    ] = &children[..]
    else {
        panic!("expected paragraph and horizontal-rule pairs: {children:#?}");
    };
    assert_eq!(break_paragraph.elements()[1], text!(" "));
    assert_eq!(text_paragraph.elements()[1], text!(" "));
}

#[test]
fn tabview_scope_trail_moves_panel_head_segment_after_tabview() {
    // A size scope crossing a tabview whose panel starts with a heading
    // leaves one bare break after the tabview and no break-only segment
    // at the panel head (opus-med-1 cc/size/tab).
    let mut label_spans = AttributeMap::new();
    label_spans.insert("style", cow!("font-size:90%;"));
    let heading = Element::Container(Box::new(Container::new(
        ContainerType::Header(crate::tree::Heading {
            level: crate::tree::HeadingLevel::One,
            has_toc: true,
        }),
        vec![text!("Heading one")],
        AttributeMap::new(),
    )));
    let segment = Element::Container(Box::new(Container::new(
        ContainerType::Size,
        vec![Element::LineBreak, Element::LineBreak],
        label_spans.clone(),
    )));
    let mut elements = vec![Element::TabView(vec![TabViewItem::Tab(crate::tree::Tab {
        label: cow!("T"),
        elements: vec![segment, heading],
        wikidot_label_spans: vec![label_spans],
        wikidot_row_cut: None,
    })])];

    repair_tabview_scope_trail(&mut elements, true);

    assert_eq!(elements.len(), 2);
    assert!(matches!(elements[1], Element::LineBreak));
    let Element::TabView(items) = &elements[0] else {
        panic!("tabview was not preserved: {elements:#?}");
    };
    let panel = items[0].elements();
    assert_eq!(panel.len(), 1);
    assert!(matches!(
        &panel[0],
        Element::Container(container)
            if matches!(container.ctype(), ContainerType::Header(_))
    ));
}

#[test]
fn tabview_tail_heading_or_math_detection() {
    fn tab(elements: Vec<Element<'_>>) -> Element<'_> {
        Element::TabView(vec![TabViewItem::Content(elements)])
    }
    fn heading() -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Header(crate::tree::Heading {
                level: crate::tree::HeadingLevel::One,
                has_toc: true,
            }),
            vec![text!("Heading one")],
            AttributeMap::new(),
        )))
    }
    let math = Element::Math(Box::new(crate::tree::MathElement {
        name: None,
        latex_source: cow!("x"),
        environment: None,
        wikidot_closer_line_br_prefix: false,
        wikidot_block_open_elements: Vec::new(),
        wikidot_label_spans: Vec::new(),
        wikidot_capture_eq: false,
    }));

    assert!(!tabview_ends_with_heading_or_math(&text!("plain")));
    assert!(!tabview_ends_with_heading_or_math(&Element::TabView(
        Vec::new()
    )));
    assert!(tabview_ends_with_heading_or_math(&tab(vec![math])));
    assert!(tabview_ends_with_heading_or_math(&tab(vec![
        Element::Container(Box::new(Container::new(
            ContainerType::Div,
            vec![heading()],
            AttributeMap::new(),
        ))),
    ])));
    assert!(tabview_ends_with_heading_or_math(&tab(vec![
        heading(),
        Element::LineBreak,
    ])));
    assert!(!tabview_ends_with_heading_or_math(&tab(vec![text!(
        "tail"
    )])));
}

#[test]
fn module_scope_paragraph_edges_split_out() {
    fn module_scope() -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Span,
            vec![Element::Style(cow!(".a { color: red; }"))],
            AttributeMap::new(),
        )))
    }
    fn paragraph(children: Vec<Element<'_>>) -> Element<'_> {
        Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            children,
            AttributeMap::new(),
        )))
    }
    fn is_span(element: &Element<'_>) -> bool {
        matches!(
            element,
            Element::Container(container) if container.ctype() == ContainerType::Span
        )
    }

    // A paragraph holding only the module scope plus breaks and space
    // unwraps to the bare scope.
    let mut elements = vec![paragraph(vec![
        Element::LineBreak,
        module_scope(),
        text!(" "),
    ])];
    split_module_scope_paragraphs(&mut elements);
    assert_eq!(elements.len(), 1);
    assert!(is_span(&elements[0]));

    // A trailing module scope after a break splits out of the paragraph.
    let mut elements = vec![paragraph(vec![
        text!("Before"),
        Element::LineBreak,
        module_scope(),
    ])];
    split_module_scope_paragraphs(&mut elements);
    assert_eq!(elements.len(), 2);
    assert!(is_span(&elements[1]));

    // A leading module scope before a break splits out of the paragraph.
    let mut elements = vec![paragraph(vec![
        module_scope(),
        Element::LineBreak,
        text!("After"),
    ])];
    split_module_scope_paragraphs(&mut elements);
    assert_eq!(elements.len(), 2);
    assert!(is_span(&elements[0]));

    let mut elements = vec![paragraph(vec![
        text!("prefix"),
        text!("  "),
        module_scope(),
    ])];
    split_module_scope_paragraphs(&mut elements);
    assert_eq!(elements.len(), 2);
    assert!(is_span(&elements[1]));

    let mut elements = vec![paragraph(vec![text!("prefix "), module_scope()])];
    split_module_scope_paragraphs(&mut elements);
    assert_eq!(elements.len(), 2);
    assert!(is_span(&elements[1]));

    let mut elements = vec![module_scope(), text!(" "), text!("  suffix")];
    split_module_scope_paragraphs(&mut elements);
    assert_eq!(elements.len(), 2);
    assert!(matches!(
        &elements[1],
        Element::Container(p) if p.ctype() == ContainerType::Paragraph
    ));

    let mut elements = vec![
        module_scope(),
        Element::Container(Box::new(Container::new(
            ContainerType::Span,
            vec![Element::Partial(PartialElement::WikidotEmptyInlineOwner)],
            AttributeMap::new(),
        ))),
    ];
    split_module_scope_paragraphs(&mut elements);
    assert_eq!(elements.len(), 2);
    assert!(is_span(&elements[1]));

    let mut elements = vec![module_scope(), text!("suffix")];
    split_module_scope_paragraphs(&mut elements);
    assert_eq!(elements.len(), 2);
    assert!(matches!(
        &elements[1],
        Element::Container(p) if p.ctype() == ContainerType::Paragraph && p.elements() == [text!("suffix")]
    ));

    let mut elements = vec![module_scope(), Element::Raw(cow!("RAW"))];
    split_module_scope_paragraphs(&mut elements);
    assert_eq!(elements.len(), 2);
    assert!(matches!(
        &elements[1],
        Element::Container(p) if p.ctype() == ContainerType::Paragraph
    ));
}

#[test]
fn wrap_post_module_span_size_runs_wraps_span_after_module() {
    let mut elements = vec![
        Element::Module(Box::new(Module::Backlinks { page: None })),
        Element::Container(Box::new(Container::new(
            ContainerType::Span,
            vec![text!("x")],
            AttributeMap::new(),
        ))),
    ];
    wrap_post_module_span_size_runs(&mut elements);
    let Element::Container(paragraph) = &elements[1] else {
        panic!("expected paragraph wrapper, got {:?}", elements[1]);
    };
    assert_eq!(paragraph.ctype(), ContainerType::Paragraph);
    assert!(matches!(
        paragraph.elements(),
        [Element::Container(inner)] if inner.ctype() == ContainerType::Span
    ));
}

#[test]
fn unknown_module_error_block_name_rejects_non_url_link() {
    let mut attributes = AttributeMap::new();
    attributes.insert("class", cow!("error-block"));
    let element = Element::Container(Box::new(Container::new(
        ContainerType::Div,
        vec![
            text!("[[module "),
            Element::Container(Box::new(Container::new(
                ContainerType::Italics,
                vec![text!("Bogus")],
                AttributeMap::new(),
            ))),
            text!("]] No such module, please "),
            Element::Link {
                ltype: LinkType::Direct,
                link: Box::new(LinkLocation::Page(
                    crate::data::PageRef::parse("doc").unwrap(),
                )),
                label: Box::new(LinkLabel::Text(cow!("check available modules"))),
                target: None,
            },
            text!(" and fix this page."),
        ],
        attributes,
    )));
    assert_eq!(unknown_module_error_block_name(&element), None);
}

#[test]
fn paragraph_scope_tail_continuation_dispatches_scope_wrappers() {
    let span = |children| {
        Element::Container(Box::new(Container::new(
            ContainerType::Span,
            children,
            AttributeMap::new(),
        )))
    };
    let anchor = |children| Element::Anchor {
        target: None,
        attributes: AttributeMap::new(),
        elements: Box::new(children),
    };
    let color = |children| {
        Element::Color(Box::new(ColorElement {
            color: cow!("red"),
            background: false,
            elements: children,
            attributes: AttributeMap::new(),
        }))
    };
    assert!(!paragraph_scope_tail_continues(
        &span(vec![text!("x")]),
        &span(vec![text!("y")]),
    ));
    assert!(paragraph_scope_tail_continues(
        &anchor(vec![text!("x")]),
        &anchor(vec![text!("y")]),
    ));
    assert!(paragraph_scope_tail_continues(
        &color(vec![Element::LineBreak]),
        &color(Vec::new()),
    ));
}

#[test]
fn deep_scope_sibling_merge_dispatches_color_wrappers() {
    let mut previous = Element::Color(Box::new(ColorElement {
        color: cow!("red"),
        background: false,
        elements: vec![text!("left")],
        attributes: AttributeMap::new(),
    }));
    let next = Element::Color(Box::new(ColorElement {
        color: cow!("red"),
        background: false,
        elements: vec![text!("right")],
        attributes: AttributeMap::new(),
    }));
    assert!(deep_scope_sibling_merge(&mut previous, next).is_ok());
    assert!(matches!(
        previous,
        Element::Color(color) if color.elements == vec![text!("left"), text!("right")]
    ));
}

#[test]
fn module_scope_paragraph_split_keeps_inline_host_fragments_inside() {
    use crate::tree::{HostFragment, Module};

    let inline_host = || {
        Element::Module(Box::new(Module::host_fragment(HostFragment::inline(
            "timer",
            "[[timer]]",
        ))))
    };
    let span_with = |element| {
        Element::Container(Box::new(Container::new(
            ContainerType::Span,
            vec![element],
            AttributeMap::new(),
        )))
    };
    let paragraph = |children| {
        Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            children,
            AttributeMap::new(),
        )))
    };

    let mut elements = vec![paragraph(vec![span_with(inline_host())])];
    split_module_scope_paragraphs(&mut elements);
    assert_eq!(elements.len(), 1);
    assert!(matches!(
        &elements[0],
        Element::Container(container)
            if container.ctype() == ContainerType::Paragraph
    ));

    let mut elements = vec![paragraph(vec![text!("before"), span_with(inline_host())])];
    split_module_scope_paragraphs(&mut elements);
    assert_eq!(elements.len(), 1);
    assert!(matches!(
        &elements[0],
        Element::Container(container)
            if container.ctype() == ContainerType::Paragraph
                && container.elements().len() == 2
    ));

    let block_host = Element::Module(Box::new(Module::host_fragment(
        HostFragment::block("figure", "[[figure]]"),
    )));
    let mut elements = vec![paragraph(vec![span_with(block_host)])];
    split_module_scope_paragraphs(&mut elements);
    assert!(matches!(
        &elements[0],
        Element::Container(container) if container.ctype() == ContainerType::Span
    ));

    let mut elements = vec![paragraph(vec![span_with(Element::Module(Box::new(
        Module::rate(),
    )))])];
    split_module_scope_paragraphs(&mut elements);
    assert!(matches!(
        &elements[0],
        Element::Container(container) if container.ctype() == ContainerType::Span
    ));
}

#[test]
fn block_segment_distinguishes_host_fragment_placement() {
    use crate::tree::{HostFragment, Module};

    let inline_host = Element::Module(Box::new(Module::host_fragment(
        HostFragment::inline("timer", "[[timer]]"),
    )));
    let block_host = Element::Module(Box::new(Module::host_fragment(
        HostFragment::block("figure", "[[figure]]"),
    )));
    let ordinary = Element::Module(Box::new(Module::rate()));

    assert!(!parent_is_block_segment(&inline_host));
    assert!(!is_block_boundary(&inline_host));
    assert!(parent_is_block_segment(&block_host));
    assert!(is_block_boundary(&block_host));
    assert!(parent_is_block_segment(&ordinary));
    assert!(is_block_boundary(&ordinary));
}
