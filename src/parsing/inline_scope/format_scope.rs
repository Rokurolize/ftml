use super::*;

pub(super) fn format_class_index(kind: InlineFormatKind) -> usize {
    match kind {
        InlineFormatKind::Bold => 0,
        InlineFormatKind::Italics => 1,
        InlineFormatKind::Underline => 2,
        InlineFormatKind::Superscript => 3,
        InlineFormatKind::Subscript => 4,
        InlineFormatKind::Strikethrough => 5,
        InlineFormatKind::Monospace => 6,
    }
}

pub(super) fn format_kind_of(ctype: ContainerType) -> Option<InlineFormatKind> {
    match ctype {
        ContainerType::Bold => Some(InlineFormatKind::Bold),
        ContainerType::Italics => Some(InlineFormatKind::Italics),
        ContainerType::Underline => Some(InlineFormatKind::Underline),
        ContainerType::Superscript => Some(InlineFormatKind::Superscript),
        ContainerType::Subscript => Some(InlineFormatKind::Subscript),
        ContainerType::Strikethrough => Some(InlineFormatKind::Strikethrough),
        ContainerType::Monospace => Some(InlineFormatKind::Monospace),
        _ => None,
    }
}

pub(super) fn format_segment_has_content(elements: &[Element<'_>]) -> bool {
    elements.iter().any(|element| match element {
        Element::LineBreak | Element::LineBreaks(_) => false,
        Element::Text(text) => !text.trim().is_empty(),
        _ => true,
    })
}

/// Flush the collected run for a segmented format crossing an explicit list
/// or a `[[code]]` block. Leading breaks are trimmed except for the
/// own-line opener of the pair (live renders that leading chunk as a
/// paragraph chunk, CK61) and for a run seeded by a code boundary (live keeps
/// the break between the code div and the following content). An empty or
/// break-only run is dropped unless the pair is stopped at the boundary (its
/// content continues unstyled), or it is the own-line opener (kept and
/// tagged `WIKIDOT_BLOCK_CHUNK_PREFIX_MARKER`), or it was seeded by a code
/// boundary (emitted as a format segment); otherwise it becomes a format
/// segment (formed), tagged for the stopped-pair family and the own-line
/// opener family when applicable.
pub(super) struct FormatSegmentFlags {
    ctype: ContainerType,
    stop_at_list: bool,
    boundary_seen: bool,
    keep_leading_breaks: bool,
    wrap_lead: bool,
    keep_one_leading_break: bool,
}

pub(super) fn seal_format_segment<'t>(
    output: &mut Vec<Element<'t>>,
    run: &mut Vec<Element<'t>>,
    formed: &mut bool,
    flags: FormatSegmentFlags,
) {
    let FormatSegmentFlags {
        ctype,
        stop_at_list,
        boundary_seen,
        keep_leading_breaks,
        wrap_lead,
        keep_one_leading_break,
    } = flags;
    let first_list = !boundary_seen;
    // Only runs after a boundary lose their leading breaks. The first
    // (pre-list) segment is styled — crossing or stopped — and live keeps the
    // opener-line break(s) inside its format span
    // (`__\na` renders `<span style="text-decoration: underline;"><br>a<br></span>`).
    if !first_list && !keep_leading_breaks {
        if keep_one_leading_break {
            keep_single_leading_break(run);
        } else {
            while matches!(
                run.first(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            ) {
                run.remove(0);
            }
        }
    }
    if stop_at_list && boundary_seen {
        output.extend(mem::take(run));
        return;
    }
    if format_segment_has_content(run) || (keep_leading_breaks && !run.is_empty()) {
        *formed = true;
        let mut attributes = AttributeMap::new();
        if stop_at_list {
            attributes.insert(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER, Cow::Borrowed(""));
        }
        if first_list && !stop_at_list && wrap_lead {
            // The own-line opener of the pair: live renders the leading chunk as a paragraph chunk.
            attributes.insert(WIKIDOT_BLOCK_CHUNK_PREFIX_MARKER, Cow::Borrowed(""));
        }
        output.push(Element::Container(Container::new(
            ctype,
            mem::take(run),
            attributes,
        )));
        return;
    }
    if first_list
        && !run.is_empty()
        && run
            .iter()
            .all(|e| matches!(e, Element::LineBreak | Element::LineBreaks(_)))
    {
        // A break-only leading chunk (own-line opener of the pair, or the
        // break-only pre segment of a stopped pair). Live emits it as a
        // segment; paragraph-wrap it only when `wrap_lead` (text-first / CK61
        // shapes). Code-first items keep the chunk bare (no <p>) but the
        // segment itself must remain (item 85 / 84a own-line,
        // harvest-markwrap). A stopped pair tags it so lowering leaves the
        // enclosing scope's stack entry in place (`stopped_pre_segment`).
        *formed = true;
        let mut attributes = AttributeMap::new();
        if stop_at_list {
            attributes.insert(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER, Cow::Borrowed(""));
        } else if wrap_lead {
            attributes.insert(WIKIDOT_BLOCK_CHUNK_PREFIX_MARKER, Cow::Borrowed(""));
        }
        output.push(Element::Container(Container::new(
            ctype,
            mem::take(run),
            attributes,
        )));
        return;
    }
    run.clear();
}

pub(super) fn segment_format_run<'t>(
    elements: Vec<Element<'t>>,
    ctype: ContainerType,
    formed: &mut bool,
    stop_at_list: bool,
) -> Vec<Element<'t>> {
    let label_inside = label_scope_straddles_list(&elements);
    let mut output = Vec::with_capacity(elements.len());
    let mut run: Vec<Element<'t>> = Vec::new();
    let mut seen_list = false;
    // A run seeded by a code block keeps its leading break(s); live keeps
    // the break between the code div and the following content.
    let mut run_starts_after_code = false;
    let mut run_follows_blank_gap = false;
    let mut prev_list_post_blank = false;
    for element in elements {
        if matches!(
            element,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        ) {
            let keep_all = mem::replace(&mut run_starts_after_code, false);
            if prev_list_post_blank && !keep_all {
                let leading = run
                    .iter()
                    .take_while(|element| {
                        matches!(element, Element::LineBreak | Element::LineBreaks(_))
                    })
                    .count();
                if leading > 1 {
                    run.drain(..leading - 1);
                }
            }
            seal_format_segment(
                &mut output,
                &mut run,
                formed,
                FormatSegmentFlags {
                    ctype,
                    stop_at_list,
                    boundary_seen: seen_list,
                    keep_leading_breaks: keep_all || prev_list_post_blank,
                    wrap_lead: !seen_list
                        && !stop_at_list
                        && formed_chunk_wraps(&element)
                        && !format_close_inside_list(&element, ctype),
                    keep_one_leading_break: mem::replace(
                        &mut run_follows_blank_gap,
                        false,
                    ),
                },
            );
            let mut list = element;
            if let Element::List { attributes, .. } = &mut list
                && attributes
                    .remove(WIKIDOT_POST_LIST_BLANK_GAP_MARKER)
                    .is_some()
            {
                run_follows_blank_gap = true;
            }
            prev_list_post_blank = take_post_blank_gap_mark(&mut list);
            segment_format_list_items(
                &mut list,
                ctype,
                formed,
                stop_at_list,
                label_inside,
            );
            output.push(list);
            seen_list = true;
        } else if let Element::Code(mut code) = element {
            // Live segments the format pair around a [[code]] block inside
            // the item: the code div stays bare, and the pair re-forms on
            // the far side (wrapping the code block's inline content in
            // `<pre>` too).
            seal_format_segment(
                &mut output,
                &mut run,
                formed,
                FormatSegmentFlags {
                    ctype,
                    stop_at_list,
                    boundary_seen: seen_list,
                    keep_leading_breaks: mem::replace(&mut run_starts_after_code, false),
                    wrap_lead: true,
                    keep_one_leading_break: mem::replace(
                        &mut run_follows_blank_gap,
                        false,
                    ),
                },
            );
            if let Some(kind) = format_kind_of(ctype) {
                code.wikidot_code_format_wrappers.push(kind);
            }
            output.push(Element::Code(code));
            seen_list = true;
            run_starts_after_code = true;
        } else {
            run.push(element);
        }
    }
    let post_blank_gap = prev_list_post_blank && !run_starts_after_code;
    if post_blank_gap {
        let leading = run
            .iter()
            .take_while(|element| {
                matches!(element, Element::LineBreak | Element::LineBreaks(_))
            })
            .count();
        if leading > 1 {
            run.drain(..leading - 1);
        }
    } else if !run_starts_after_code {
        if run_follows_blank_gap {
            keep_single_leading_break(&mut run);
        } else {
            while matches!(
                run.first(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            ) {
                run.remove(0);
            }
        }
    }
    if stop_at_list && seen_list {
        output.extend(run);
    } else if format_segment_has_content(&run)
        || (run_starts_after_code && !run.is_empty())
        || (post_blank_gap && !run.is_empty())
    {
        *formed = true;
        output.push(Element::Container(Container::new(
            ctype,
            run,
            AttributeMap::new(),
        )));
    }
    output
}

pub(super) fn segment_format_list_items<'t>(
    list: &mut Element<'t>,
    ctype: ContainerType,
    formed: &mut bool,
    stop_at_list: bool,
    label_inside: bool,
) {
    let Element::List { items, .. } = list else {
        return;
    };
    for item in items.iter_mut() {
        match item {
            ListItem::Elements { elements, .. } => {
                if !stop_at_list {
                    let inner = mem::take(elements);
                    *elements = segment_format_run(inner, ctype, formed, stop_at_list);
                    if label_inside {
                        for element in elements.iter_mut() {
                            if let Element::Container(container) = element
                                && container.ctype() == ctype
                            {
                                container.attributes_mut().insert(
                                    WIKIDOT_FORMAT_LABEL_INSIDE_LIST_MARKER,
                                    Cow::Borrowed(""),
                                );
                            }
                        }
                    }
                }
            }
            ListItem::SubList { element } => {
                if !stop_at_list {
                    segment_format_list_items(
                        element,
                        ctype,
                        formed,
                        stop_at_list,
                        label_inside,
                    );
                }
            }
        }
    }
}

/// Re-open a bare color scope inside the items of an explicit list it
/// crosses. Live styles each item's content with the continuing color
/// (exactly like the container formats' `segment_format_list_items`); the
/// hand-rolled Color segmentation below only split the runs around the list.
/// A pair that closes inside an item is left alone: that shape is already
/// resolved by the inline-scope lowering (its close partial lives in the
/// item), and re-wrapping here would double the scope.
pub(super) fn segment_color_list_items<'t>(
    list: &mut Element<'t>,
    color: Cow<'t, str>,
    background: bool,
) {
    let Element::List { items, .. } = list else {
        return;
    };
    for item in items.iter_mut() {
        match item {
            ListItem::Elements { elements, .. } => {
                let inner = mem::take(elements);
                *elements = segment_color_run(inner, &color, background);
            }
            ListItem::SubList { element } => {
                segment_color_list_items(element, color.clone(), background);
            }
        }
    }
}

pub(super) fn segment_color_run<'t>(
    elements: Vec<Element<'t>>,
    color: &Cow<'t, str>,
    background: bool,
) -> Vec<Element<'t>> {
    let mut output = Vec::with_capacity(elements.len());
    let mut run: Vec<Element<'t>> = Vec::new();
    let mut seen_list = false;
    for element in elements {
        if matches!(
            element,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        ) {
            if seen_list {
                strip_leading_breaks(&mut run);
            }
            if format_segment_has_content(&run) {
                output.push(Element::Color {
                    color: color.clone(),
                    background,
                    elements: mem::take(&mut run),
                    attributes: AttributeMap::new(),
                });
            } else {
                run.clear();
            }
            let mut list = element;
            segment_color_list_items(&mut list, color.clone(), background);
            output.push(list);
            seen_list = true;
        } else {
            run.push(element);
        }
    }
    if seen_list {
        strip_leading_breaks(&mut run);
    }
    if format_segment_has_content(&run) {
        output.push(Element::Color {
            color: color.clone(),
            background,
            elements: run,
            attributes: AttributeMap::new(),
        });
    }
    output
}

/// Whether the pair a format container of `ctype` opens closes inside `list`
/// (an item subtree holds the pair's close partial). Live keeps the pre-list
/// chunk of such a pair bare; only a pair closing beyond the list earns the
/// paragraph wrapper.
pub(super) fn format_close_inside_list(list: &Element<'_>, ctype: ContainerType) -> bool {
    let Some(kind) = format_kind_of(ctype) else {
        return false;
    };
    let mut found = false;
    let mut visitor = |children: &[Element<'_>]| {
        for element in children {
            if let Element::Partial(PartialElement::InlineFormatClose(k)) = element
                && *k == kind
            {
                found = true;
            }
        }
    };
    visit_children(list, &mut visitor);
    found
}

pub(super) fn color_close_inside_list(list: &Element<'_>) -> bool {
    let Element::List { items, .. } = list else {
        return false;
    };
    items.iter().any(|item| match item {
        ListItem::Elements { elements, .. } => {
            elements.iter().any(|element| match element {
                Element::Partial(PartialElement::InlineColorClose) => true,
                Element::List { .. } => color_close_inside_list(element),
                _ => false,
            })
        }
        ListItem::SubList { element } => color_close_inside_list(element),
    })
}

pub(crate) fn literalises_around_explicit_list(element: &Element<'_>) -> bool {
    let Element::Container(container) = element else {
        return false;
    };
    if format_kind_of(container.ctype()).is_none() {
        return false;
    }
    if !container.elements().iter().any(|child| {
        matches!(
            child,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        )
    }) {
        return false;
    }
    if container.elements().iter().any(is_wikidot_flow_block) {
        return false;
    }
    subtree_contains_native_list(element)
        || container.elements().iter().any(|child| {
            matches!(
                child,
                Element::List {
                    wikidot_explicit_block: true,
                    ..
                }
            ) && (subtree_contains_flow_block(child)
                || subtree_contains_blank_line_item(child)
                || subtree_contains_early_pairing_block(child))
        })
}

pub(super) fn literalised_color<'t>(
    color: &Cow<'t, str>,
    background: bool,
    children: Vec<Element<'t>>,
) -> Vec<Element<'t>> {
    let open = if background {
        format!("###{}|", color)
    } else {
        format!("##{}|", color)
    };
    let mut output = Vec::with_capacity(children.len() + 2);
    output.push(Element::Text(Cow::Owned(open)));
    output.extend(trim_post_list_leading_breaks(children));
    output.push(Element::Text(Cow::Borrowed("##")));
    output
}

pub(super) fn format_explicit_list_segments<'t>(
    element: &mut Element<'t>,
) -> Option<Vec<Element<'t>>> {
    if matches!(element, Element::Color { .. }) {
        let crosses_list = match element {
            Element::Color { elements, .. } => elements.iter().any(|child| {
                matches!(
                    child,
                    Element::List {
                        wikidot_explicit_block: true,
                        ..
                    }
                )
            }),
            _ => false,
        };
        let has_flow = match element {
            Element::Color { elements, .. } => elements.iter().any(is_wikidot_flow_block),
            _ => false,
        };
        if !crosses_list || has_flow {
            if let Element::Color { attributes, .. } = element {
                strip_span_list_close_tail_markers(attributes);
                strip_understrike_list_close_tail_markers(attributes);
                strip_format_label_list_close_tail_markers(attributes);
            }
            return None;
        }
        // A color pair that crosses an explicit list whose item subtree holds
        // a blank-line paragraph break, a native list, or an early-pairing
        // block (blockquote/heading) or flow block is rejected by live like
        // the container formats: the markers stay literal. The stopped color
        // inside a span/size/anchor body keeps its own segmentation below.
        let crosses_poison_list = match element {
            Element::Color { elements, .. } => elements.iter().any(|child| {
                matches!(
                    child,
                    Element::List {
                        wikidot_explicit_block: true,
                        ..
                    }
                ) && (subtree_contains_blank_line_item(child)
                    || subtree_contains_early_pairing_block(child)
                    || subtree_contains_flow_block(child))
            }),
            _ => false,
        };
        let (
            color_clone,
            bg_clone,
            understrike_tail_mark,
            understrike_blank,
            stops_at_list,
        ) = match element {
            Element::Color {
                color,
                background,
                attributes,
                ..
            } => (
                color.clone(),
                *background,
                understrike_list_close_tail_of(attributes),
                understrike_tail_blank_of(attributes),
                attributes
                    .get()
                    .contains_key(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER),
            ),
            _ => return None,
        };
        if (subtree_contains_native_list(element) || crosses_poison_list)
            && !stops_at_list
        {
            let Element::Color {
                elements,
                attributes,
                ..
            } = element
            else {
                unreachable!("color element checked above")
            };
            strip_span_list_close_tail_markers(attributes);
            strip_understrike_list_close_tail_markers(attributes);
            strip_format_label_list_close_tail_markers(attributes);
            let children = std::mem::take(elements);
            return Some(literalised_color(&color_clone, bg_clone, children));
        }
        if !stops_at_list {
            let Element::Color {
                elements,
                attributes,
                ..
            } = element
            else {
                unreachable!("color element checked above")
            };
            strip_span_list_close_tail_markers(attributes);
            strip_understrike_list_close_tail_markers(attributes);
            strip_format_label_list_close_tail_markers(attributes);
            let mut replacement = Vec::with_capacity(elements.len() + 2);
            replacement.push(Element::Partial(PartialElement::InlineColorOpen(
                color_clone,
                bg_clone,
            )));
            replacement.extend(std::mem::take(elements));
            replacement.push(Element::Partial(PartialElement::InlineColorClose));
            let mut cleaned = Vec::with_capacity(replacement.len());
            for element in replacement {
                if matches!(element, Element::LineBreak | Element::LineBreaks(_))
                    && matches!(
                        cleaned.last(),
                        Some(Element::List {
                            wikidot_explicit_block: true,
                            ..
                        })
                    )
                {
                    continue;
                }
                cleaned.push(element);
            }
            return Some(cleaned);
        }
        if let Element::Color { elements, .. } = element {
            let children = std::mem::take(elements);
            let mut segmented: Vec<Element<'t>> = Vec::new();
            let mut current_run: Vec<Element<'t>> = Vec::new();
            let mut seen_list = false;
            for child in children {
                match &child {
                    Element::List {
                        wikidot_explicit_block: true,
                        ..
                    } => {
                        // Mirror `seal_format_segment`: post-boundary runs
                        // lose leading breaks, so the newline after the list
                        // does not become a leading `<br>` in the post-list
                        // segment (anchres R1: the color tail was
                        // keep-everything, unlike the Container path). The
                        // first (pre-list) run keeps them for a stopped pair
                        // like it already does for a crossing one: live keeps
                        // the opener-line break inside the color span
                        // (`##red|\na` renders `<span color><br>a<br></span>`).
                        if seen_list {
                            strip_leading_breaks(&mut current_run);
                        }
                        if !current_run.is_empty() {
                            let mut seg_attrs = AttributeMap::new();
                            if stops_at_list && !seen_list {
                                seg_attrs.insert(
                                    WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER,
                                    Cow::Borrowed(""),
                                );
                            }
                            if stops_at_list && seen_list {
                                segmented.append(&mut current_run);
                            } else {
                                let mut segment_children =
                                    std::mem::take(&mut current_run);
                                let trailing = if stops_at_list {
                                    split_trailing_breaks_after_anchor_close(
                                        &mut segment_children,
                                    )
                                } else {
                                    Vec::new()
                                };
                                segmented.push(Element::Color {
                                    color: color_clone.clone(),
                                    background: bg_clone,
                                    elements: segment_children,
                                    attributes: seg_attrs,
                                });
                                segmented.extend(trailing);
                                current_run.clear();
                            }
                            if !(stops_at_list && seen_list) {
                                current_run.clear();
                            }
                        }
                        let mut list = child;
                        if !stops_at_list && !color_close_inside_list(&list) {
                            segment_color_list_items(
                                &mut list,
                                color_clone.clone(),
                                bg_clone,
                            );
                        }
                        segmented.push(list);
                        seen_list = true;
                    }
                    _ => {
                        current_run.push(child);
                    }
                }
            }
            if seen_list {
                strip_leading_breaks(&mut current_run);
            }
            if !current_run.is_empty() {
                if stops_at_list && seen_list {
                    segmented.append(&mut current_run);
                } else {
                    segmented.push(Element::Color {
                        color: color_clone.clone(),
                        background: bg_clone,
                        elements: current_run,
                        attributes: AttributeMap::new(),
                    });
                }
            }
            if let Some(tail_mark) = understrike_tail_mark
                && stops_at_list
            {
                let marker = match tail_mark {
                    SpanListCloseTail::Break => {
                        WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BREAK_MARKER
                    }
                    SpanListCloseTail::Bare => {
                        WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BARE_MARKER
                    }
                    SpanListCloseTail::Lead => {
                        WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_LEAD_MARKER
                    }
                    SpanListCloseTail::Fold => {
                        WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_FOLD_MARKER
                    }
                    SpanListCloseTail::Blank => {
                        unreachable!("blank tails only stamp the span family")
                    }
                };
                for elem in segmented.iter_mut() {
                    if let Element::List { attributes, .. } = elem {
                        attributes.insert(marker, Cow::Borrowed(""));
                    }
                }
            }
            if understrike_blank && stops_at_list {
                for elem in segmented.iter_mut() {
                    if let Element::List { attributes, .. } = elem {
                        attributes.insert(
                            WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BLANK_MARKER,
                            Cow::Borrowed(""),
                        );
                    }
                }
            }
            return Some(segmented);
        }
        return None;
    }

    let Element::Container(container) = &element else {
        return None;
    };
    let kind = format_kind_of(container.ctype())?;
    let ctype = container.ctype();
    let crosses_list = container.elements().iter().any(|child| {
        matches!(
            child,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        )
    });
    if !crosses_list || container.elements().iter().any(is_wikidot_flow_block) {
        let Element::Container(container) = element else {
            unreachable!()
        };
        strip_span_list_close_tail_markers(container.attributes_mut());
        strip_understrike_list_close_tail_markers(container.attributes_mut());
        strip_format_label_list_close_tail_markers(container.attributes_mut());
        return None;
    }
    // A format pair that crosses an explicit list whose subtree holds a
    // flow block (an unquoted `[[div]]`/`[[note]]`/`[[=]]`/collapsible/
    // math block inside an item, at any nesting depth) is rejected by live:
    // the markers stay literal and the list parses normally. Quoted flow
    // lines inside the item either already literalise via the native-list
    // poison below or vanish from the item before lowering.
    let crosses_flow_list = container.elements().iter().any(|child| {
        matches!(
            child,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        ) && subtree_contains_flow_block(child)
    });
    // A blank line inside a crossed item is a real paragraph break to live's
    // stage-1 inline pairing, and a blockquote/heading source line is consumed
    // by an early rule there; either stops the pair, literalising both markers.
    let crosses_blank_list = container.elements().iter().any(|child| {
        matches!(
            child,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        ) && subtree_contains_blank_line_item(child)
    });
    let crosses_early_list = container.elements().iter().any(|child| {
        matches!(
            child,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        ) && subtree_contains_early_pairing_block(child)
    });
    let poisoned = subtree_contains_native_list(element)
        || crosses_flow_list
        || crosses_blank_list
        || crosses_early_list;
    let Element::Container(container) = element else {
        unreachable!()
    };
    let tail_mark = span_list_close_tail_of(container.attributes());
    let understrike_tail_mark = understrike_list_close_tail_of(container.attributes());
    let label_tail_mark = format_label_list_close_tail_of(container.attributes());
    let span_blank = span_blank_tail_of(container.attributes());
    let understrike_blank = understrike_tail_blank_of(container.attributes());
    let stops_at_list = container
        .attributes()
        .get()
        .contains_key(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER);
    let children = mem::take(container.elements_mut());
    let literalised = |children: Vec<Element<'t>>| {
        // Strikethrough's `--` renders as an em dash in live Wikidot text;
        // emit the typographed form so the literal markers match.
        let (open_marker, close_marker) = match kind {
            InlineFormatKind::Strikethrough => ("—", "—"),
            _ => (kind.open_marker(), kind.close_marker()),
        };
        let mut output = Vec::with_capacity(children.len() + 2);
        output.push(Element::Text(Cow::Borrowed(open_marker)));
        output.extend(children);
        output.push(Element::Text(Cow::Borrowed(close_marker)));
        output
    };
    if poisoned {
        // The post-list run attaches to the list on live (never
        // `</ul><br>c**`): drop the source newline that follows each
        // crossed list before re-emitting the body under literal markers.
        // The pair's classified tail shape rides the crossed lists to the
        // post-list run: root lowering unwraps the run's paragraph when the
        // literalised close marker sits between it and the list
        // (m3x3 `</ul>**y`, not `</ul>**<p>y</p>`).
        let mut orphaned = trim_post_list_leading_breaks(children);
        if let Some(tail_mark) = tail_mark {
            let marker = match tail_mark {
                SpanListCloseTail::Break => WIKIDOT_SPAN_LIST_CLOSE_TAIL_BREAK_MARKER,
                SpanListCloseTail::Bare => WIKIDOT_SPAN_LIST_CLOSE_TAIL_BARE_MARKER,
                SpanListCloseTail::Lead => WIKIDOT_SPAN_LIST_CLOSE_TAIL_LEAD_MARKER,
                SpanListCloseTail::Blank => WIKIDOT_SPAN_LIST_CLOSE_TAIL_BLANK_MARKER,
                SpanListCloseTail::Fold => WIKIDOT_SPAN_LIST_CLOSE_TAIL_FOLD_MARKER,
            };
            for element in orphaned.iter_mut() {
                if let Element::List { attributes, .. } = element {
                    attributes.insert(marker, Cow::Borrowed(""));
                }
            }
        }
        return Some(literalised(orphaned));
    }
    if !stops_at_list
        && anchor_straddles_explicit_list(&children)
        && !subtree_contains_flow_block(element)
    {
        // A format pair whose list crossing runs through an anchor's scope
        // controls (open stranded on one side, close on the other):
        // segmenting it would freeze the container as an element outside
        // the scope nesting live rebuilds at the boundary, while the items
        // reopen scopes in chain order (spadj cell 3: pre/tail
        // `<strong><span>` vs live `<span><strong>`, item already right).
        // Flatten to scope partials so boundary sync governs the order in
        // every segment; the anchor still dies at the list in lowering.
        // The pair's post-list tail shape rides to the list exactly like
        // the segmented path below. (A stopped pair keeps its unstyled
        // segmented handling; poisoned shapes literalise above.)
        let mut flattened = Vec::with_capacity(children.len() + 2);
        flattened.push(Element::Partial(PartialElement::InlineFormatOpen(kind)));
        let tail_marker = tail_mark.map(|tail_mark| match tail_mark {
            SpanListCloseTail::Break => WIKIDOT_SPAN_LIST_CLOSE_TAIL_BREAK_MARKER,
            SpanListCloseTail::Bare => WIKIDOT_SPAN_LIST_CLOSE_TAIL_BARE_MARKER,
            SpanListCloseTail::Lead => WIKIDOT_SPAN_LIST_CLOSE_TAIL_LEAD_MARKER,
            SpanListCloseTail::Blank => WIKIDOT_SPAN_LIST_CLOSE_TAIL_BLANK_MARKER,
            SpanListCloseTail::Fold => WIKIDOT_SPAN_LIST_CLOSE_TAIL_FOLD_MARKER,
        });
        let mut run_start = false;
        for mut child in children {
            if let Element::List { attributes, .. } = &mut child {
                if let Some(marker) = tail_marker {
                    attributes.insert(marker, Cow::Borrowed(""));
                }
                run_start = true;
            } else if run_start
                && matches!(child, Element::LineBreak | Element::LineBreaks(_))
            {
                continue;
            } else {
                run_start = false;
            }
            flattened.push(child);
        }
        flattened.push(Element::Partial(PartialElement::InlineFormatClose(kind)));
        return Some(flattened);
    }
    let mut formed = false;
    let mut segmented = segment_format_run(children, ctype, &mut formed, stops_at_list);
    let formed = formed || stops_at_list;
    if let Some(tail_mark) = tail_mark
        && formed
    {
        // The closed format pair beyond this explicit list (spanin family)
        // hands its post-list tail shape to the list, so root lowering can
        // apply it to the span-content paragraph that follows the list. The
        // fold shape (pair closer immediately followed by the enclosing
        // scope close, pw90's frozen item-21 remainder) rides the same
        // channel: root lowering suppresses the synthetic post-list
        // continuation break for it.
        let marker = match tail_mark {
            SpanListCloseTail::Break => WIKIDOT_SPAN_LIST_CLOSE_TAIL_BREAK_MARKER,
            SpanListCloseTail::Bare => WIKIDOT_SPAN_LIST_CLOSE_TAIL_BARE_MARKER,
            SpanListCloseTail::Lead => WIKIDOT_SPAN_LIST_CLOSE_TAIL_LEAD_MARKER,
            SpanListCloseTail::Blank => WIKIDOT_SPAN_LIST_CLOSE_TAIL_BLANK_MARKER,
            SpanListCloseTail::Fold => WIKIDOT_SPAN_LIST_CLOSE_TAIL_FOLD_MARKER,
        };
        for element in segmented.iter_mut() {
            if let Element::List { attributes, .. } = element {
                attributes.insert(marker, Cow::Borrowed(""));
            }
        }
    }
    if let Some(tail_mark) = understrike_tail_mark
        && stops_at_list
    {
        let marker = match tail_mark {
            SpanListCloseTail::Break => WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BREAK_MARKER,
            SpanListCloseTail::Bare => WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BARE_MARKER,
            SpanListCloseTail::Lead => WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_LEAD_MARKER,
            SpanListCloseTail::Fold => WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_FOLD_MARKER,
            SpanListCloseTail::Blank => {
                unreachable!("blank tails only stamp the span family")
            }
        };
        for element in segmented.iter_mut() {
            if let Element::List { attributes, .. } = element {
                attributes.insert(marker, Cow::Borrowed(""));
            }
        }
    }
    // Sptail blank tails ride the same hand-off: the spanin blank mark only
    // for formed pairs (like the spanin tail above), the stopped companion
    // for stopped pairs (like the understrike tail above).
    if span_blank && formed {
        for element in segmented.iter_mut() {
            if let Element::List { attributes, .. } = element {
                attributes
                    .insert(WIKIDOT_SPAN_LIST_CLOSE_TAIL_BLANK_MARKER, Cow::Borrowed(""));
            }
        }
    }
    if understrike_blank && stops_at_list {
        for element in segmented.iter_mut() {
            if let Element::List { attributes, .. } = element {
                attributes.insert(
                    WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BLANK_MARKER,
                    Cow::Borrowed(""),
                );
            }
        }
    }
    if let Some(tail_mark) = label_tail_mark
        && formed
    {
        // Inverse strong-x shape: the pair's tail segment closed a span/size
        // scope beyond the list, so the paragraph after the list carries
        // this tail shape instead of a paragraph wrapper.
        let marker = match tail_mark {
            SpanListCloseTail::Break => WIKIDOT_FORMAT_LABEL_LIST_CLOSE_TAIL_BREAK_MARKER,
            SpanListCloseTail::Bare => WIKIDOT_FORMAT_LABEL_LIST_CLOSE_TAIL_BARE_MARKER,
            SpanListCloseTail::Lead => WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_LEAD_MARKER,
            SpanListCloseTail::Fold => WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_FOLD_MARKER,
            SpanListCloseTail::Blank => {
                unreachable!("blank tails only stamp the span family")
            }
        };
        for element in segmented.iter_mut() {
            if let Element::List { attributes, .. } = element {
                attributes.insert(marker, Cow::Borrowed(""));
            }
        }
    }
    if formed {
        Some(segmented)
    } else {
        Some(literalised(segmented))
    }
}

pub(super) fn format_kind_literalised_around_flow_block(
    element: &Element<'_>,
) -> Option<InlineFormatKind> {
    let Element::Container(container) = element else {
        return None;
    };
    let kind = format_kind_of(container.ctype())?;
    container
        .elements()
        .iter()
        .any(is_wikidot_flow_block)
        .then_some(kind)
}

/// Split every format container in this sequence that holds an inline-kind
/// `[[code]]` block into segments around it: the code div stays bare, and
/// the pair re-forms on the far side, reopening its format wrapper inside
/// the code block's `<pre>` content (rendered from the code element's
/// wrapper list). Live keeps the break between the code div and the
/// following content in the re-formed segment.
pub(super) fn split_code_children_of_format_containers<'t>(
    elements: &mut Vec<Element<'t>>,
) {
    if !elements.iter().any(|element| {
        matches!(
            element,
            Element::Container(container)
                if format_kind_of(container.ctype()).is_some()
                    && container
                        .elements()
                        .iter()
                        .any(|child| matches!(child, Element::Code(_)))
        )
    }) {
        return;
    }
    let original = mem::take(elements);
    let mut output = Vec::with_capacity(original.len());
    for mut element in original {
        let split = matches!(
            &element,
            Element::Container(container)
                if format_kind_of(container.ctype()).is_some()
                    && container
                        .elements()
                        .iter()
                        .any(|child| matches!(child, Element::Code(_)))
        );
        if !split {
            output.push(element);
            continue;
        }
        let Element::Container(container) = &mut element else {
            unreachable!()
        };
        let ctype = container.ctype();
        let children = mem::take(container.elements_mut());
        let mut formed = false;
        output.extend(segment_format_run(children, ctype, &mut formed, false));
    }
    *elements = output;
}

pub(super) fn sequence_has_formed_format(elements: &[Element<'_>]) -> bool {
    elements.iter().any(|element| match element {
        Element::Container(container) => {
            (format_kind_of(container.ctype()).is_some() && !stopped_pre_segment(element))
                || sequence_has_formed_format(container.elements())
        }
        Element::Color { elements, .. } => sequence_has_formed_format(elements),
        Element::Anchor { elements, .. } => sequence_has_formed_format(elements),
        _ => false,
    })
}

/// Whether the pending sequence contains an inline-format segment produced
/// by segmentation (a format-kind container: bold/italics/underline/
/// superscript/subscript/strikethrough/monospace, or a `Color` segment).
/// That is the shape every segmentation-produced inline chunk has in
/// pending: live re-wraps it in a paragraph when the containing chunk was
/// cut by an explicit list (the frozen pre-list segment family), while
/// ordinary inline content parked at a root boundary (an image, bare
/// text/link before a block) stays bare. A `Color` element itself counts:
/// segmentation emits it as a leaf segment (`format_explicit_list_segments`
/// splits `Element::Color` around the list), so without counting it the
/// color pre-list segment never qualified for the wrap (item 90(ii)).
pub(super) fn sequence_contains_format_container(elements: &[Element<'_>]) -> bool {
    elements.iter().any(|element| match element {
        Element::Color { .. } => true,
        Element::Container(container) => {
            format_kind_of(container.ctype()).is_some()
                || sequence_contains_format_container(container.elements())
        }
        Element::Anchor { elements, .. } => sequence_contains_format_container(elements),
        _ => false,
    })
}

pub(super) fn subtree_has_color<'t>(elements: &[Element<'t>]) -> bool {
    for element in elements {
        if matches!(element, Element::Color { .. }) {
            return true;
        }
        if let Some(children) = subtree_children(element)
            && subtree_has_color(children)
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod targeted_format_scope_tests {
    use super::*;
    use crate::tree::{
        AttributeMap, CodeBlock, Container, ContainerType, Element, InlineFormatKind,
        ListItem, ListType, PartialElement,
    };

    fn list(items: Vec<ListItem<'static>>, explicit: bool) -> Element<'static> {
        Element::List {
            ltype: ListType::Bullet,
            items,
            attributes: AttributeMap::new(),
            wikidot_explicit_block: explicit,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }
    }

    fn item(elements: Vec<Element<'static>>) -> ListItem<'static> {
        ListItem::Elements {
            elements,
            attributes: AttributeMap::new(),
        }
    }

    #[test]
    fn segment_color_and_literalised_helpers_cover_list_branches() {
        let color = cow!("red");
        let elements = vec![
            Element::LineBreak,
            Element::Text(cow!("a")),
            list(
                vec![
                    item(vec![
                        Element::Partial(PartialElement::InlineColorClose),
                        Element::Text(cow!("inner")),
                    ]),
                    ListItem::SubList {
                        element: Box::new(list(
                            vec![item(vec![Element::Text(cow!("sub"))])],
                            true,
                        )),
                    },
                ],
                true,
            ),
            Element::LineBreak,
            Element::Text(cow!("b")),
        ];
        let output = segment_color_run(elements, &color, true);
        assert!(output.len() >= 3);
        let plain = vec![
            Element::Text(cow!("x")),
            list(vec![item(vec![Element::Text(cow!("y"))])], true),
        ];
        let _ = segment_color_run(plain, &color, false);
        let mut non_list = Element::Text(cow!("x"));
        segment_color_list_items(&mut non_list, color.clone(), false);
        assert!(!color_close_inside_list(&non_list));
        let mut nested = list(
            vec![item(vec![list(
                vec![item(vec![Element::Partial(
                    PartialElement::InlineColorClose,
                )])],
                true,
            )])],
            true,
        );
        assert!(color_close_inside_list(&nested));
        let mut sublist = list(
            vec![ListItem::SubList {
                element: Box::new(list(
                    vec![item(vec![Element::Partial(
                        PartialElement::InlineColorClose,
                    )])],
                    true,
                )),
            }],
            true,
        );
        assert!(color_close_inside_list(&sublist));
        segment_color_list_items(&mut nested, color.clone(), true);
        segment_color_list_items(&mut sublist, color.clone(), true);

        assert_eq!(literalised_color(&color, true, Vec::new()).len(), 2);
        assert_eq!(literalised_color(&color, false, Vec::new()).len(), 2);
    }

    #[test]
    fn format_segment_list_and_subtree_helpers_cover_shapes() {
        let mut formed = false;
        let mut output = Vec::new();
        let mut run = vec![Element::LineBreak, Element::Text(cow!("a"))];
        seal_format_segment(
            &mut output,
            &mut run,
            &mut formed,
            FormatSegmentFlags {
                ctype: ContainerType::Bold,
                stop_at_list: false,
                boundary_seen: true,
                keep_leading_breaks: false,
                wrap_lead: false,
                keep_one_leading_break: false,
            },
        );
        assert_eq!(run.len(), 0);
        let mut run = vec![
            Element::LineBreak,
            Element::LineBreak,
            Element::Text(cow!("a")),
        ];
        seal_format_segment(
            &mut output,
            &mut run,
            &mut formed,
            FormatSegmentFlags {
                ctype: ContainerType::Bold,
                stop_at_list: false,
                boundary_seen: true,
                keep_leading_breaks: false,
                wrap_lead: false,
                keep_one_leading_break: true,
            },
        );
        assert_eq!(run.len(), 0);

        let mut non_list = Element::Text(cow!("x"));
        segment_format_list_items(
            &mut non_list,
            ContainerType::Bold,
            &mut formed,
            false,
            false,
        );
        let mut list_element = list(
            vec![
                item(vec![
                    Element::Partial(PartialElement::InlineFormatClose(
                        InlineFormatKind::Bold,
                    )),
                    Element::Text(cow!("x")),
                ]),
                ListItem::SubList {
                    element: Box::new(list(
                        vec![item(vec![Element::Text(cow!("sub"))])],
                        true,
                    )),
                },
            ],
            true,
        );
        assert!(format_close_inside_list(&list_element, ContainerType::Bold));
        assert!(!format_close_inside_list(
            &list_element,
            ContainerType::Paragraph
        ));
        segment_format_list_items(
            &mut list_element,
            ContainerType::Bold,
            &mut formed,
            false,
            true,
        );

        let code = Element::Code(Box::new(CodeBlock {
            contents: cow!("x"),
            language: None,
            name: None,
            show_lines: None,
            show_link: None,
            wikidot_block_open_elements: Vec::new(),
            wikidot_label_spans: Vec::new(),
            wikidot_code_format_wrappers: Vec::new(),
        }));
        let _ = segment_format_run(
            vec![
                Element::LineBreak,
                Element::LineBreak,
                Element::Text(cow!("pre")),
                list(vec![item(vec![Element::Text(cow!("item"))])], true),
                Element::LineBreak,
                Element::Text(cow!("post")),
                code,
            ],
            ContainerType::Bold,
            &mut formed,
            false,
        );
        let _ = sequence_has_formed_format(&[
            Element::Text(cow!("x")),
            Element::Color {
                color: cow!("red"),
                background: false,
                elements: vec![Element::Text(cow!("y"))],
                attributes: AttributeMap::new(),
            },
        ]);
        let nested = Container::new(
            ContainerType::Hidden,
            vec![Element::Color {
                color: cow!("red"),
                background: false,
                elements: Vec::new(),
                attributes: AttributeMap::new(),
            }],
            AttributeMap::new(),
        );
        assert!(subtree_has_color(&[Element::Container(nested)]));
    }
}

#[cfg(test)]
mod targeted_format_scope_branch_tests {
    use super::*;
    use crate::tree::{
        CodeBlock, ContainerType, Element, InlineFormatKind, ListItem, ListType,
    };

    fn list(items: Vec<ListItem<'static>>, explicit: bool) -> Element<'static> {
        Element::List {
            ltype: ListType::Bullet,
            items,
            attributes: AttributeMap::new(),
            wikidot_explicit_block: explicit,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }
    }

    fn item(elements: Vec<Element<'static>>) -> ListItem<'static> {
        ListItem::Elements {
            elements,
            attributes: AttributeMap::new(),
        }
    }

    fn code() -> Element<'static> {
        Element::Code(Box::new(CodeBlock {
            contents: cow!("code"),
            language: None,
            name: None,
            show_lines: None,
            show_link: None,
            wikidot_block_open_elements: Vec::new(),
            wikidot_label_spans: Vec::new(),
            wikidot_code_format_wrappers: Vec::new(),
        }))
    }

    #[test]
    fn segment_format_run_drains_blank_gap_breaks_after_list() {
        let mut first_list = list(vec![item(vec![text!("one")])], true);
        let attributes = test_list_attributes_mut(&mut first_list).unwrap();
        attributes.insert(WIKIDOT_LIST_POST_BLANK_GAP_MARKER, Cow::Borrowed(""));
        let elements = vec![
            first_list,
            Element::LineBreak,
            Element::LineBreak,
            text!("tail"),
            list(vec![item(vec![text!("two")])], true),
        ];
        let mut formed = false;
        let output =
            segment_format_run(elements, ContainerType::Bold, &mut formed, false);
        assert!(formed);
        assert_eq!(output.len(), 3);

        let mut last_list = list(vec![item(vec![text!("one")])], true);
        let attributes = test_list_attributes_mut(&mut last_list).unwrap();
        attributes.insert(WIKIDOT_LIST_POST_BLANK_GAP_MARKER, Cow::Borrowed(""));
        let mut formed = false;
        let output = segment_format_run(
            vec![
                last_list,
                Element::LineBreak,
                Element::LineBreak,
                text!("tail"),
            ],
            ContainerType::Bold,
            &mut formed,
            false,
        );
        assert!(formed);
        assert_eq!(output.len(), 2);
    }

    #[test]
    fn segment_format_run_handles_code_without_format_kind() {
        let mut formed = false;
        let output = segment_format_run(
            vec![text!("before"), code()],
            ContainerType::Paragraph,
            &mut formed,
            false,
        );
        assert_eq!(output.len(), 2);
        assert!(formed);
    }

    #[test]
    fn segment_format_list_items_skips_non_matching_children() {
        let mut outer = list(
            vec![item(vec![list(vec![item(vec![text!("nested")])], true)])],
            true,
        );
        let mut formed = false;
        segment_format_list_items(
            &mut outer,
            ContainerType::Bold,
            &mut formed,
            false,
            true,
        );
        assert!(formed);
    }

    #[test]
    fn segment_color_run_strips_leading_breaks_before_second_list() {
        let mut elements = vec![
            list(vec![item(vec![text!("one")])], true),
            Element::LineBreak,
            list(vec![item(vec![text!("two")])], true),
        ];
        let output =
            segment_color_run(std::mem::take(&mut elements), &cow!("red"), false);
        assert_eq!(output.len(), 2);
    }

    #[test]
    fn color_close_inside_list_ignores_plain_children() {
        let list = list(vec![item(vec![text!("plain")])], true);
        assert!(!color_close_inside_list(&list));
    }

    #[test]
    fn format_explicit_list_segments_returns_none_for_non_crossing_color() {
        let mut color = Element::Color {
            color: cow!("red"),
            background: false,
            elements: vec![text!("plain")],
            attributes: AttributeMap::new(),
        };
        assert!(format_explicit_list_segments(&mut color).is_none());
    }

    #[test]
    fn format_explicit_list_segments_segments_stopped_color_lists() {
        let mut attributes = AttributeMap::new();
        attributes.insert(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER, Cow::Borrowed(""));
        let mut color = Element::Color {
            color: cow!("red"),
            background: false,
            elements: vec![
                list(vec![item(vec![text!("one")])], true),
                text!("middle"),
                list(vec![item(vec![text!("two")])], true),
            ],
            attributes,
        };
        let output = format_explicit_list_segments(&mut color)
            .expect("stopped color crossing a list was not segmented");
        assert_eq!(output.len(), 3);
        assert_eq!(output[1], text!("middle"));
    }

    #[test]
    fn format_explicit_list_segments_stamps_stopped_color_understrike_lead_tail() {
        let mut attributes = AttributeMap::new();
        attributes.insert(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER, Cow::Borrowed(""));
        attributes.insert(
            WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_LEAD_MARKER,
            Cow::Borrowed(""),
        );
        let mut color = Element::Color {
            color: cow!("red"),
            background: false,
            elements: vec![list(vec![item(vec![text!("one")])], true)],
            attributes,
        };
        let output = format_explicit_list_segments(&mut color)
            .expect("stopped color did not segment");
        assert_eq!(output.len(), 1);
        let attributes = test_list_attributes(&output[0]).unwrap();
        assert!(
            attributes
                .get()
                .contains_key(WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_LEAD_MARKER)
        );
    }

    #[test]
    fn format_explicit_list_segments_flattens_anchor_straddling_lists_with_tail_markers()
    {
        for marker in [
            WIKIDOT_SPAN_LIST_CLOSE_TAIL_BREAK_MARKER,
            WIKIDOT_SPAN_LIST_CLOSE_TAIL_BARE_MARKER,
            WIKIDOT_SPAN_LIST_CLOSE_TAIL_LEAD_MARKER,
            WIKIDOT_SPAN_LIST_CLOSE_TAIL_BLANK_MARKER,
            WIKIDOT_SPAN_LIST_CLOSE_TAIL_FOLD_MARKER,
        ] {
            let mut attributes = AttributeMap::new();
            attributes.insert(marker, Cow::Borrowed(""));
            let mut container = Element::Container(Container::new(
                ContainerType::Bold,
                vec![
                    Element::Partial(PartialElement::InlineAnchorOpen(
                        AttributeMap::new(),
                        None,
                    )),
                    list(vec![item(vec![text!("item")])], true),
                    Element::Partial(PartialElement::InlineAnchorClose(cow!("[[/a]]"))),
                ],
                attributes,
            ));
            let output = format_explicit_list_segments(&mut container)
                .expect("anchor-straddling container was not flattened");
            assert!(matches!(
                output.first(),
                Some(Element::Partial(PartialElement::InlineFormatOpen(
                    InlineFormatKind::Bold
                )))
            ));
            assert!(matches!(
                output.last(),
                Some(Element::Partial(PartialElement::InlineFormatClose(
                    InlineFormatKind::Bold
                )))
            ));
            assert!(output.iter().any(|element| matches!(
                element,
                Element::List { attributes, .. } if attributes.get().contains_key(marker)
            )));
        }
    }

    #[test]
    fn format_explicit_list_segments_literalises_unformed_list_container() {
        let mut container = Element::Container(Container::new(
            ContainerType::Bold,
            vec![list(vec![item(vec![Element::LineBreak])], true)],
            AttributeMap::new(),
        ));
        let output = format_explicit_list_segments(&mut container)
            .expect("unformed list container was not literalised");
        assert_eq!(output.len(), 3);
        assert_eq!(output[0], text!("**"));
        assert_eq!(output[2], text!("**"));
    }
}
