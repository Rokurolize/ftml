use super::*;

pub(super) fn is_bare_empty_anchor_attributes(attributes: &AttributeMap<'_>) -> bool {
    attributes
        .get()
        .iter()
        .all(|(key, value)| key == "href" && value.is_empty())
}

pub(super) fn is_bare_empty_anchor_open(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Partial(PartialElement::InlineAnchorOpen(attributes, None))
            if is_bare_empty_anchor_attributes(attributes)
    )
}

pub(super) fn is_lone_empty_anchor_open(children: &[Element<'_>]) -> bool {
    children.len() == 1 && is_bare_empty_anchor_open(&children[0])
}

pub(super) fn match_empty_anchor_close_token(
    items: &[Element<'_>],
    start: usize,
) -> Option<usize> {
    if matches!(
        items.get(start),
        Some(Element::Partial(PartialElement::InlineAnchorClose(_)))
    ) {
        return Some(start + 1);
    }
    let mut matched = 0usize;
    let mut idx = start;
    while let Some(Element::Text(text)) = items.get(idx) {
        let target = &b"[[/a]]"[matched..];
        let bytes = text.as_bytes();
        if bytes.len() > target.len()
            || !bytes
                .iter()
                .zip(target.iter())
                .all(|(a, b)| a.eq_ignore_ascii_case(b))
        {
            return None;
        }
        matched += bytes.len();
        idx += 1;
        if matched == 6 {
            return Some(idx);
        }
    }
    None
}

pub(super) fn collapse_empty_anchor_multiplicity<'t>(elements: &mut Vec<Element<'t>>) {
    for element in elements.iter_mut() {
        let mut visit = |children: &mut Vec<Element<'t>>| {
            collapse_empty_anchor_multiplicity(children);
        };
        visit_children_mut(element, &mut visit);
    }
    if !elements.iter().any(is_bare_empty_anchor_open) {
        return;
    }
    let items = mem::take(elements);
    let mut output = Vec::with_capacity(items.len());
    let mut i = 0usize;
    while i < items.len() {
        if !is_bare_empty_anchor_open(&items[i]) {
            i += 1;
            continue;
        }
        let mut openers = 0usize;
        let mut scan = i;
        while scan < items.len() && is_bare_empty_anchor_open(&items[scan]) {
            openers += 1;
            scan += 1;
            let mut ws = scan;
            while ws < items.len() && matches!(items[ws], Element::LineBreak) {
                ws += 1;
            }
            if ws < items.len() && is_bare_empty_anchor_open(&items[ws]) {
                scan = ws;
            } else {
                scan = ws;
                break;
            }
        }
        if openers >= 2 {
            let mut closes = 0usize;
            let mut close_scan = scan;
            while let Some(next_pos) = match_empty_anchor_close_token(&items, close_scan)
            {
                closes += 1;
                close_scan = next_pos;
                let ws_start = close_scan;
                while close_scan < items.len()
                    && matches!(items[close_scan], Element::LineBreak)
                {
                    close_scan += 1;
                }
                if match_empty_anchor_close_token(&items, close_scan).is_none() {
                    close_scan = ws_start;
                    break;
                }
            }
            if closes > 0 {
                let mut iter = items.into_iter();
                output.extend(iter.by_ref().take(i));
                for _ in i..close_scan {
                    let _ = iter.next();
                }
                for _ in 0..openers {
                    output.push(Element::Anchor {
                        elements: Box::new(Vec::new()),
                        attributes: AttributeMap::new(),
                        target: None,
                    });
                }
                let mut rest: Vec<Element<'t>> = iter.collect();
                collapse_empty_anchor_multiplicity(&mut rest);
                output.extend(rest);
                *elements = output;
                return;
            }
        }
        i += 1;
    }
    *elements = items;
}

pub(super) fn flatten_anchor_crossing_inline_containers<'t>(
    elements: &mut Vec<Element<'t>>,
) {
    flatten_anchor_container_items(elements, false);
}

pub(super) fn flatten_anchor_container_items<'t>(
    elements: &mut Vec<Element<'t>>,
    in_anchor: bool,
) {
    if !in_anchor
        && !elements.iter().any(|element| {
            matches!(
                element,
                Element::Partial(PartialElement::InlineAnchorOpen(..))
            )
        })
    {
        for element in elements.iter_mut() {
            let mut visit = |children: &mut Vec<Element<'t>>| {
                flatten_anchor_container_items(children, false);
            };
            visit_children_mut(element, &mut visit);
        }
        return;
    }
    let mut output = Vec::with_capacity(elements.len());
    let mut anchors = in_anchor;
    for mut element in mem::take(elements) {
        match &element {
            Element::Partial(PartialElement::InlineAnchorOpen(..)) => {
                anchors = true;
                output.push(element);
                continue;
            }
            Element::Partial(PartialElement::InlineAnchorClose(_)) => {
                anchors = false;
                output.push(element);
                continue;
            }
            _ => {}
        }
        let flattens = anchors
            && (subtree_contains_anchor_producer(&element)
                || subtree_contains_anchor_open(&element));
        if flattens
            && let Element::Container(container) = &mut element
            && let Some(kind) = format_kind_of(container.ctype())
        {
            let mut children = mem::take(container.elements_mut());
            flatten_anchor_container_items(&mut children, true);
            output.push(Element::Partial(PartialElement::InlineFormatOpen(kind)));
            output.extend(children);
            output.push(Element::Partial(PartialElement::InlineFormatClose(kind)));
            continue;
        }
        if flattens && let Element::Color(color) = &mut element {
            let ColorElement {
                color,
                background,
                elements: children,
                ..
            } = color.as_mut();
            let mut children = mem::take(children);
            flatten_anchor_container_items(&mut children, true);
            output.push(Element::Partial(PartialElement::InlineColorOpen(
                Box::new(color.clone()),
                *background,
            )));
            output.extend(children);
            output.push(Element::Partial(PartialElement::InlineColorClose));
            continue;
        }
        let mut visit = |children: &mut Vec<Element<'t>>| {
            flatten_anchor_container_items(children, anchors);
        };
        visit_children_mut(&mut element, &mut visit);
        output.push(element);
    }
    *elements = output;
}

pub(super) fn is_close_only_anchor_close_paragraph(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Container(container)
            if container.ctype() == ContainerType::Paragraph
                && matches!(
                    container.elements(),
                    [Element::Partial(PartialElement::InlineAnchorClose(_))]
                )
    )
}

pub(super) fn split_trailing_breaks_after_anchor_close<'t>(
    elements: &mut Vec<Element<'t>>,
) -> Vec<Element<'t>> {
    if !elements.iter().any(|element| {
        matches!(
            element,
            Element::Partial(PartialElement::InlineAnchorClose(_))
        )
    }) {
        return Vec::new();
    }
    let mut split = 0usize;
    for element in elements.iter().rev() {
        if matches!(element, Element::LineBreak | Element::LineBreaks(_)) {
            split += 1;
        } else {
            break;
        }
    }
    if split == 0 {
        Vec::new()
    } else {
        elements.split_off(elements.len() - split)
    }
}

/// Whether a format container's explicit-list crossing runs through an
/// anchor's scope controls: an anchor open stranded on one side of the
/// list with its close on the other. Segmenting such a container freezes
/// it as an element outside the scope nesting live rebuilds at the
/// boundary (the items reopen scopes in chain order while the pre/post
/// segments nest the container outside them). Balanced anchor pairs
/// wholly inside one run segment normally. A span/size/color scope
/// opening inside the runs means the format is (at least partly) outer
/// in source order, which segmentation already nests correctly, so those
/// shapes keep the segmented path.
pub(super) fn anchor_straddles_explicit_list(children: &[Element<'_>]) -> bool {
    fn is_scope_open(element: &Element<'_>) -> bool {
        match element {
            Element::Partial(
                PartialElement::InlineSpanOpen(..)
                | PartialElement::InlineSizeOpen(..)
                | PartialElement::InlineColorOpen(..),
            ) => true,
            Element::Container(container) => {
                matches!(container.ctype(), ContainerType::Span | ContainerType::Size)
            }
            Element::Color { .. } => true,
            _ => false,
        }
    }
    fn count_controls(
        element: &Element<'_>,
        opens: &mut usize,
        closes: &mut usize,
        scope_opens: &mut usize,
    ) {
        if is_scope_open(element) {
            *scope_opens += 1;
        }
        match element {
            Element::Partial(PartialElement::InlineAnchorOpen(..)) => *opens += 1,
            Element::Partial(PartialElement::InlineAnchorClose(_)) => *closes += 1,
            Element::Anchor { elements, .. } => {
                for child in elements.iter() {
                    count_controls(child, opens, closes, scope_opens);
                }
            }
            _ => {
                if let Some(nested) = subtree_children(element) {
                    for child in nested {
                        count_controls(child, opens, closes, scope_opens);
                    }
                }
            }
        }
    }
    let mut open_before = 0;
    let mut close_before = 0;
    let mut open_after = 0;
    let mut close_after = 0;
    let mut scope_opens_in_runs = 0;
    let mut seen_list = false;
    for child in children {
        if matches!(
            child,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        ) {
            seen_list = true;
            continue;
        }
        let (mut opens, mut closes, mut scope_opens) = (0, 0, 0);
        count_controls(child, &mut opens, &mut closes, &mut scope_opens);
        scope_opens_in_runs += scope_opens;
        if seen_list {
            open_after += opens;
            close_after += closes;
        } else {
            open_before += opens;
            close_before += closes;
        }
    }
    scope_opens_in_runs == 0
        && ((open_before > 0 && close_after > 0) || (close_before > 0 && open_after > 0))
}

pub(super) fn swallow_wikidot_simple_table_multiline_scored_anchor<'t>(
    elements: &mut Vec<Element<'t>>,
) {
    let mut i = 0;
    while i + 1 < elements.len() {
        let is_simple_table = matches!(
            &elements[i],
            Element::Table(table) if table.table_type == TableType::Simple
        );
        if !is_simple_table {
            i += 1;
            continue;
        }
        // Case 1: bare inline elements directly after the simple table.
        if matches!(
            &elements[i + 1],
            Element::Partial(PartialElement::InlineAnchorOpen(attributes, _))
                if attributes.get().contains_key(WIKIDOT_SCORE_ANCHOR_ATTRIBUTE)
        ) {
            let mut first_br = None;
            let mut close_idx = None;
            for (k, el) in elements.iter().enumerate().skip(i + 2) {
                if !el.paragraph_safe() {
                    break;
                }
                if first_br.is_none() && matches!(el, Element::LineBreak) {
                    first_br = Some(k);
                } else if matches!(
                    el,
                    Element::Partial(PartialElement::InlineAnchorClose(_))
                ) {
                    if first_br.is_some() {
                        close_idx = Some(k);
                    }
                    break;
                }
            }
            if let (Some(br_idx), Some(c_idx)) = (first_br, close_idx) {
                elements.remove(c_idx);
                elements.drain((i + 1)..=br_idx);
                i += 1;
                continue;
            }
        }
        // Case 2: paragraph starting with multiline scored anchor after simple table.
        if let Element::Container(container) = &elements[i + 1]
            && container.ctype() == ContainerType::Paragraph
            && matches!(
                container.elements().first(),
                Some(Element::Partial(PartialElement::InlineAnchorOpen(
                    attributes,
                    _,
                ))) if attributes.get().contains_key(WIKIDOT_SCORE_ANCHOR_ATTRIBUTE)
            )
        {
            let elems = container.elements();
            let first_br = elems
                .iter()
                .enumerate()
                .skip(1)
                .find_map(|(k, el)| matches!(el, Element::LineBreak).then_some(k));
            let close_idx = first_br.and_then(|br| {
                elems.iter().enumerate().skip(br + 1).find_map(|(k, el)| {
                    matches!(el, Element::Partial(PartialElement::InlineAnchorClose(_)))
                        .then_some(k)
                })
            });
            if let (Some(br_idx), Some(c_idx)) = (first_br, close_idx)
                && let Element::Container(mut container) = elements.remove(i + 1)
            {
                let inner = container.elements_mut();
                inner.remove(c_idx);
                inner.drain(0..=br_idx);
                let tail = std::mem::take(inner);
                elements.splice((i + 1)..(i + 1), tail);
                i += 1;
                continue;
            }
        }
        i += 1;
    }
}

pub(super) fn split_scored_anchor_after_blank_anchor<'t>(
    elements: &mut Vec<Element<'t>>,
) {
    let mut index = 0;
    while index < elements.len() {
        let element = mem::replace(&mut elements[index], Element::LineBreak);
        let mut container = match element {
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph =>
            {
                container
            }
            element => {
                elements[index] = element;
                index += 1;
                continue;
            }
        };
        let split_points = {
            let mut points = Vec::new();
            let mut anchor_scored_stack: Vec<bool> = Vec::new();
            let mut span_scored_stack: Vec<bool> = Vec::new();
            let mut prev_unscored_anchor_close = false;
            let mut prev_unscored_span_close = false;
            let mut prev_unscored_span_blank: Option<usize> = None;
            for (pos, item) in container.elements().iter().enumerate() {
                match item {
                    Element::Partial(PartialElement::InlineAnchorOpen(attributes, _)) => {
                        let scored = attributes
                            .get()
                            .contains_key(WIKIDOT_SCORE_ANCHOR_ATTRIBUTE);
                        let after_blank = attributes.get().contains_key(
                            WIKIDOT_SCORE_ANCHOR_AFTER_ANCHOR_BLANK_ATTRIBUTE,
                        );
                        if scored && after_blank && prev_unscored_anchor_close {
                            points.push((pos, None));
                        }
                        anchor_scored_stack.push(scored);
                        prev_unscored_anchor_close = false;
                        prev_unscored_span_close = false;
                        prev_unscored_span_blank = None;
                    }
                    Element::Partial(PartialElement::InlineAnchorClose(_)) => {
                        let closed_scored = anchor_scored_stack.pop().unwrap_or(false);
                        prev_unscored_anchor_close = !closed_scored;
                        prev_unscored_span_close = false;
                        prev_unscored_span_blank = None;
                    }
                    Element::Partial(PartialElement::InlineSpanOpen(attributes, ..)) => {
                        let scored =
                            attributes.get().contains_key("data-ftml-score-span");
                        if scored && prev_unscored_span_blank.is_some() {
                            points.push((pos, prev_unscored_span_blank));
                        }
                        span_scored_stack.push(scored);
                        prev_unscored_anchor_close = false;
                        prev_unscored_span_close = false;
                        prev_unscored_span_blank = None;
                    }
                    Element::Partial(PartialElement::InlineSpanClose(_)) => {
                        let closed_scored = span_scored_stack.pop().unwrap_or(false);
                        prev_unscored_span_close = !closed_scored;
                        prev_unscored_span_blank = None;
                        prev_unscored_anchor_close = false;
                    }
                    Element::Text(text) if text == "\n\n" => {
                        if prev_unscored_span_close {
                            prev_unscored_span_blank = Some(pos);
                        }
                    }
                    Element::Text(text) if text.trim().is_empty() => {}
                    _ => {
                        prev_unscored_anchor_close = false;
                        prev_unscored_span_close = false;
                        prev_unscored_span_blank = None;
                    }
                }
            }
            points
        };
        if split_points.is_empty() {
            elements[index] = Element::Container(container);
            index += 1;
            continue;
        }
        let attributes = container.attributes().clone();
        let mut remaining = mem::take(container.elements_mut());
        let mut chunks = Vec::with_capacity(split_points.len() + 1);
        for (point, drop_sep) in split_points.into_iter().rev() {
            let tail = remaining.split_off(point);
            if let Some(sep_pos) = drop_sep
                && sep_pos < remaining.len()
            {
                remaining.remove(sep_pos);
            }
            chunks.push(Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                tail,
                attributes.clone(),
            ))));
        }
        chunks.push(Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            remaining,
            attributes,
        ))));
        chunks.reverse();
        let width = chunks.len();
        elements.splice(index..=index, chunks);
        index += width;
    }
}

pub(super) fn top_up_crossing_anchor_color_breaks<'t>(output: &mut [Element<'t>]) {
    let Some(last) = output.last_mut() else {
        return;
    };
    let Element::Color(color) = last else {
        return;
    };
    let ColorElement { elements, .. } = color.as_mut();
    if !elements.iter().any(tree_contains_anchor_element) {
        return;
    }
    for _ in count_trailing_breaks(elements)..2 {
        elements.push(Element::LineBreak);
    }
}

/// Unwraps every anchor container in place, splicing its children: live
/// never styles a bare-marker pre-list head with the anchor scope. Only the
/// stamped container goes; scope state is untouched, so items, tails, and
/// the scope close itself lower exactly as before.
pub(super) fn strip_anchor_containers(elements: &mut Vec<Element<'_>>) {
    let mut index = 0;
    while index < elements.len() {
        match mem::replace(&mut elements[index], Element::LineBreak) {
            Element::Anchor {
                elements: mut inner,
                ..
            } => {
                strip_anchor_containers(&mut inner);
                let count = inner.len();
                elements.splice(index..=index, *inner);
                index += count;
            }
            mut other => {
                match &mut other {
                    Element::Container(container) => {
                        strip_anchor_containers(container.elements_mut());
                    }
                    Element::Color(color) => {
                        let ColorElement { elements, .. } = color.as_mut();
                        strip_anchor_containers(elements)
                    }
                    _ => {}
                }
                elements[index] = other;
                index += 1;
            }
        }
    }
}

pub(super) struct FlattenedScopeClose<'a, 't> {
    pub(super) tag: InlineTag,
    pub(super) close_kind: ScopeKind,
    pub(super) close_ordinal: usize,
    pub(super) next: Option<&'a Element<'t>>,
}

pub(super) fn close_flattened_scope<'t>(
    output: &mut Vec<Element<'t>>,
    run: &mut Vec<Element<'t>>,
    active: &mut ActiveScopes<'t>,
    last_run_outer_scope: &mut RunMergeState,
    run_has_content: &mut bool,
    close: FlattenedScopeClose<'_, 't>,
) {
    let FlattenedScopeClose {
        tag,
        close_kind,
        close_ordinal,
        next,
    } = close;
    let next_starts_with_space =
        matches!(next, Some(Element::Text(text)) if text.starts_with(' '));
    let has_next = next.is_some();
    let resolved = active.resolve_close(close_ordinal, tag);
    if resolved.is_some_and(|position| active.has_anchor_above(position)) {
        active.pop_istack_through_anchor();
        return;
    }
    let empty = !resolved.is_some_and(|position| active.scope_has_content(position))
        && run.is_empty();
    let trailing_space = matches!(run.last(), Some(Element::Text(text)) if text == " ");
    let trailing_break = matches!(run.last(), Some(Element::LineBreak));
    let next_is_break = matches!(next, Some(Element::LineBreak | Element::LineBreaks(_)));
    if trailing_space {
        run.pop();
    }
    flush_close_run(output, run, active, last_run_outer_scope, run_has_content);
    let hoisted_trailing_space =
        matches!(output.last(), Some(Element::Text(text)) if text == " ");
    let crossed = resolved.is_some_and(|position| {
        active.active_tail != Some(position) || active.scopes[position].kind != close_kind
    });
    let keep_trailing_space = crossed
        && !next_starts_with_space
        && output.last().is_some_and(element_has_real_content);
    if !keep_trailing_space {
        trim_trailing_space(output);
    }
    if resolved.is_some() {
        active.tidy_close(tag);
    }
    let space_moves_out =
        trailing_space || hoisted_trailing_space || trailing_break && !next_is_break;
    if space_moves_out && !next_starts_with_space && !empty && has_next {
        run.push(text!(" "));
        *run_has_content = true;
    }
}

pub(super) fn emit_segment_copies<'t>(
    output: &mut Vec<Element<'t>>,
    run: &mut Vec<Element<'t>>,
    active: &mut ActiveScopes<'t>,
    last_run_outer_scope: &mut RunMergeState,
) {
    if active.any_unmaterialized() {
        run.push(Element::Partial(PartialElement::WikidotEmptyInlineOwner));
        flush_run(output, run, active, last_run_outer_scope);
    }
}

pub(super) fn wikidot_inline_closes_anchor(element: &Element<'_>) -> bool {
    match element {
        Element::Link { .. }
        | Element::AnchorName(_)
        | Element::Footnote(_)
        | Element::EquationReference(_)
        | Element::StandaloneButton(_)
        | Element::FileLink { .. }
        | Element::BibliographyCite { .. } => true,
        Element::Image(image) => image.link.is_some(),
        _ => false,
    }
}

pub(super) fn subtree_contains_anchor_producer(element: &Element<'_>) -> bool {
    if wikidot_inline_closes_anchor(element) {
        return true;
    }
    let mut found = false;
    visit_children(element, &mut |children| {
        found |= children.iter().any(subtree_contains_anchor_producer);
    });
    found
}

pub(super) fn subtree_contains_anchor_close_partial(element: &Element<'_>) -> bool {
    if matches!(
        element,
        Element::Partial(PartialElement::InlineAnchorClose(_))
    ) {
        return true;
    }
    let mut found = false;
    visit_children(element, &mut |children| {
        found |= children.iter().any(subtree_contains_anchor_close_partial);
    });
    found
}

pub(super) fn subtree_contains_anchor_open(element: &Element<'_>) -> bool {
    if matches!(
        element,
        Element::Partial(PartialElement::InlineAnchorOpen(..))
    ) {
        return true;
    }
    let mut found = false;
    visit_children(element, &mut |children| {
        found |= children.iter().any(subtree_contains_anchor_open);
    });
    found
}

pub(super) fn wikidot_close_anchor_scope<'t>(
    output: &mut Vec<Element<'t>>,
    run: &mut Vec<Element<'t>>,
    active: &mut ActiveScopes<'t>,
    last_run_outer_scope: &mut RunMergeState,
    hoist_flushed_break: bool,
) -> bool {
    let Some(position) = active.anchor_position() else {
        return false;
    };
    // libtidy moves a closing element's trailing whitespace out to the next
    // text, so live leaves one separating space between the two closed copies
    // (saved pages muse-probe-fu82b-li-cross-anchor-two-anchors and
    // muse-probe-awb2-li-cross-anchor-two-anchors-text:
    // `<a><br></a> <a><br><br></a>`); a same-line pair keeps none
    // (muse-probe-awb2-li-cross-anchor-two-anchors-same-line).
    let flushed_copy_break = hoist_flushed_break
        && run.is_empty()
        && output.last().is_some_and(|last| {
            matches!(
                last,
                Element::Anchor { elements, .. }
                    if matches!(
                        elements.last(),
                        Some(Element::LineBreak | Element::LineBreaks(_))
                    )
            )
        });
    let trailing_break =
        matches!(run.last(), Some(Element::LineBreak)) || flushed_copy_break;
    let trailing_space = trim_run_trailing_space(run) || trailing_break;
    let empty = (!active.scope_has_content(position)
        || !active.scope_materialized(position))
        && run.iter().all(element_is_whitespace_only);
    if empty {
        // Retract the anchor stack entry BEFORE the scope kill (spcont
        // #1335 rule): `kill_from` drops the killed anchor's own istack
        // entry, so a pop afterwards drains every enclosing scope opened
        // outside the anchor. The empty wrapper flushes through the active
        // scopes so an enclosing span/size wraps it (spadj cell 2: live
        // `<span><a></a>...`, and the span must survive for the list).
        active.pop_istack_through_anchor();
        run.push(Element::Partial(PartialElement::WikidotEmptyInlineOwner));
        flush_run(output, run, active, last_run_outer_scope);
        active.kill_from(position);
        return true;
    }
    if run.iter().all(element_is_whitespace_only)
        && let ScopeWrapper::Anchor { attributes, target } =
            active.scope_wrapper(position)
        && let Some(Element::Anchor {
            target: flushed_target,
            attributes: flushed_attributes,
            elements,
        }) = output.last_mut()
        && *flushed_target == *target
        && *flushed_attributes == *attributes
        && elements.iter().all(element_is_whitespace_only)
    {
        **elements = vec![Element::Partial(PartialElement::WikidotEmptyInlineOwner)];
        active.pop_istack_through_anchor();
        active.kill_from(position);
        last_run_outer_scope.reset();
        return true;
    }
    flush_run(output, run, active, last_run_outer_scope);
    active.pop_istack_through_anchor();
    active.kill_from(position);
    if trailing_space {
        output.push(text!(" "));
    }
    true
}

pub(super) fn end_anchor_at_explicit_list<'t>(
    output: &mut Vec<Element<'t>>,
    run: &mut Vec<Element<'t>>,
    active: &mut ActiveScopes<'t>,
    last_run_outer_scope: &mut RunMergeState,
    blank_anchor_reopen: bool,
) {
    let Some(position) = active.anchor_position() else {
        return;
    };
    if active.scope_is_pending(position) && active.scopes[position].lifecycle.afterlife {
        return;
    }
    if !active.scope_is_pending(position) {
        close_live_anchor(output, run, active, last_run_outer_scope);
    } else if blank_anchor_reopen && !active.scope_materialized(position) {
        // A blank quoted line closes the anchor in place and reopens it: live
        // repeats the empty anchor paragraph before the explicit list.
        let wrapper = active.scope_wrapper(position).clone();
        let owner = wrapper.wrap(vec![Element::Partial(
            PartialElement::WikidotEmptyInlineOwner,
        )]);
        output.push(Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![owner],
            AttributeMap::new(),
        ))));
    }
    let Some(position) = active.anchor_position() else {
        return;
    };
    // Retract the anchor stack entries BEFORE the scope kill: `kill_from`
    // drops the killed anchor own istack entry, so a pop-through-anchor
    // afterwards finds no Anchor to stop at and drains the entries of every
    // enclosing scope (span/size) opened outside the anchor - live keeps
    // those open across the list.
    active.pop_istack_through_anchor();
    active.kill_from(position);
}

pub(super) fn rewrite_unknown_module_under_anchor<'t>(
    element: &mut Element<'t>,
    active: &mut ActiveScopes<'t>,
    trim_next_break: &mut bool,
) -> bool {
    let Some(position) = active.anchor_position() else {
        return false;
    };
    let Some(name) = unknown_module_error_block_name(element) else {
        return false;
    };
    if matches!(element, Element::Module(_)) {
        *trim_next_break = true;
    }
    let anchor_wrapper = active.scopes[position].wrapper.clone();
    let emphasized_name = Element::Container(Box::new(Container::new(
        ContainerType::Italics,
        vec![Element::Text(name)],
        AttributeMap::new(),
    )));
    let linked_prefix = anchor_wrapper.wrap(vec![
        Element::Text(Cow::Borrowed("[[module ")),
        emphasized_name,
        Element::Text(Cow::Borrowed("]] No such module, please")),
    ]);
    let empty_anchor = anchor_wrapper.wrap(Vec::new());
    let documentation_link = Element::Link {
        ltype: LinkType::Direct,
        link: Box::new(LinkLocation::Url(Cow::Borrowed(
            "https://www.wikidot.com/doc:modules",
        ))),
        label: Box::new(LinkLabel::Text(Cow::Borrowed("check available modules"))),
        target: Some(AnchorTarget::NewTab),
    };
    let mut attributes = AttributeMap::new();
    attributes.insert("class", Cow::Borrowed("error-block"));
    *element = Element::Container(Box::new(Container::new(
        ContainerType::Div,
        vec![
            linked_prefix,
            empty_anchor,
            Element::Text(Cow::Borrowed(" ")),
            documentation_link,
            Element::Text(Cow::Borrowed(" and fix this page.")),
        ],
        attributes,
    )));
    active.kill_from(position);
    true
}

pub(super) fn close_live_anchor<'t>(
    output: &mut Vec<Element<'t>>,
    run: &mut Vec<Element<'t>>,
    active: &mut ActiveScopes<'t>,
    last_run_outer_scope: &mut RunMergeState,
) {
    let Some(position) = active.anchor_position() else {
        return;
    };
    if active.scope_is_pending(position) {
        return;
    }
    let was_scored = active.scope_is_scored(position);
    emit_segment_copies(output, run, active, last_run_outer_scope);
    active.kill_from(position);
    if was_scored {
        active.killed_scored_anchor_closers += 1;
    }
}

#[inline(never)]
pub(super) fn is_empty_wikidot_anchor(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Anchor { elements, .. }
            if elements.iter().all(|item| {
                matches!(
                    item,
                    Element::Partial(
                        PartialElement::WikidotEmptyInlineOwner
                            | PartialElement::WikidotEmptyRawSpan
                    )
                )
            })
    )
}

pub(super) fn frame_has_empty_scored_anchor_before_code(
    children: &[Element<'_>],
) -> bool {
    children.windows(2).any(|pair| {
        matches!(
            pair,
            [Element::Container(paragraph), Element::Code(_)]
                if paragraph.ctype() == ContainerType::Paragraph
                    && matches!(
                        paragraph.elements(),
                        [
                            Element::Partial(PartialElement::InlineAnchorOpen(attributes, _)),
                            rest @ ..,
                        ] if attributes.get().contains_key(WIKIDOT_SCORE_ANCHOR_ATTRIBUTE)
                            && rest
                                .iter()
                                .all(|e| matches!(e, Element::LineBreak | Element::LineBreaks(_)))
                    )
        )
    })
}

#[inline(never)]
pub(super) fn prepare_frame_scored_anchor_block_wrap<'t>(
    children: &mut [Element<'t>],
) -> bool {
    let mut found = false;
    for i in 0..children.len().saturating_sub(1) {
        let next_is_target = matches!(
            &children[i + 1],
            Element::HorizontalRule | Element::Container(_)
        ) && (matches!(&children[i + 1], Element::HorizontalRule)
            || matches!(
                &children[i + 1],
                Element::Container(c) if matches!(c.ctype(), ContainerType::Header(_))
            ));
        if !next_is_target {
            continue;
        }
        let (left, right) = children.split_at_mut(i + 1);
        let Element::Container(p) = &mut left[i] else {
            continue;
        };
        if p.ctype() != ContainerType::Paragraph || !p.attributes().get().is_empty() {
            continue;
        }
        if let Some(last) = p.elements().last()
            && is_empty_wikidot_anchor(last)
            && let Element::Anchor { attributes, .. } = last
        {
            let next_matches_anchor = match &right[0] {
                Element::Container(c) if matches!(c.ctype(), ContainerType::Header(_)) => {
                    c.elements().first().is_some_and(|el| {
                        matches!(el, Element::Anchor { attributes: h_attrs, .. } if h_attrs == attributes)
                    })
                }
                _ => false,
            };
            if next_matches_anchor {
                found = true;
                continue;
            }
        }
        let Some(Element::Partial(PartialElement::InlineAnchorOpen(attrs, _))) =
            p.elements().last()
        else {
            continue;
        };
        if !attrs.get().contains_key(WIKIDOT_SCORE_ANCHOR_ATTRIBUTE) {
            continue;
        }
        found = true;
        let keep_preceding_break = attrs
            .get()
            .contains_key(WIKIDOT_SCORE_KEEP_PRECEDING_BREAK_ATTRIBUTE);
        let elems = p.elements_mut();
        if !keep_preceding_break {
            if elems.len() >= 3
                && matches!(
                    elems.get(elems.len() - 2),
                    Some(Element::LineBreak | Element::LineBreaks(_))
                )
            {
                let idx = elems.len() - 2;
                elems[idx] = text!(" ");
            } else if elems.len() >= 2
                && matches!(
                    elems.get(elems.len() - 2),
                    Some(Element::Text(t)) if !t.is_empty() && !t.ends_with(char::is_whitespace)
                )
            {
                let idx = elems.len() - 1;
                elems.insert(idx, text!(" "));
            }
        }
    }
    found
}

#[inline(never)]
pub(super) fn finalize_frame_scored_anchor_block_wrap<'t>(
    children: &mut Vec<Element<'t>>,
) {
    let mut out = Vec::with_capacity(children.len());
    let mut iter = std::mem::take(children).into_iter().peekable();
    let mut saw_wrap = false;
    while let Some(el) = iter.next() {
        let next_is_header_or_hr = iter.peek().is_some_and(|next| {
            matches!(next, Element::HorizontalRule)
                || matches!(
                    next,
                    Element::Container(c) if matches!(c.ctype(), ContainerType::Header(_))
                )
        });
        if let Element::Container(mut p) = el {
            let after_header_or_hr = saw_wrap
                && out.last().is_some_and(|prev| {
                    matches!(prev, Element::HorizontalRule)
                        || matches!(
                            prev,
                            Element::Container(c)
                                if matches!(c.ctype(), ContainerType::Header(_))
                        )
                });
            if after_header_or_hr
                && p.ctype() == ContainerType::Paragraph
                && p.attributes().get().is_empty()
                && !p.elements().is_empty()
            {
                if p.elements().iter().all(|item| {
                    is_empty_wikidot_anchor(item)
                        || matches!(item, Element::Text(t) if t.trim().is_empty())
                }) && p.elements().iter().any(is_empty_wikidot_anchor)
                {
                    if matches!(out.last(), Some(Element::HorizontalRule))
                        && matches!(
                            iter.peek(),
                            Some(Element::Container(next_p))
                                if next_p.ctype() == ContainerType::Paragraph
                                    && next_p.attributes().get().is_empty()
                        )
                        && let Some(Element::Container(mut next_p)) = iter.next()
                    {
                        out.append(next_p.elements_mut());
                    }
                    continue;
                }
                if p.elements().first().is_some_and(is_empty_wikidot_anchor) {
                    let mut elems = std::mem::take(p.elements_mut());
                    while elems.first().is_some_and(is_empty_wikidot_anchor) {
                        elems.remove(0);
                    }
                    out.append(&mut elems);
                    continue;
                }
            }
            if next_is_header_or_hr
                && p.ctype() == ContainerType::Paragraph
                && p.attributes().get().is_empty()
                && p.elements().last().is_some_and(is_empty_wikidot_anchor)
            {
                let next_is_hr = matches!(iter.peek(), Some(Element::HorizontalRule));
                out.append(p.elements_mut());
                saw_wrap = true;
                if next_is_hr && let Some(hr) = iter.next() {
                    out.push(hr);
                    if let Some(Element::Container(mut h)) = iter.next() {
                        if matches!(h.ctype(), ContainerType::Header(_))
                            && h.elements().len() == 1
                            && matches!(
                                h.elements().first(),
                                Some(Element::Anchor { .. })
                            )
                            && let Some(Element::Anchor {
                                elements: mut inner,
                                ..
                            }) = h.elements_mut().pop()
                        {
                            h.elements_mut().append(&mut inner);
                        }
                        out.push(Element::Container(h));
                    }
                }
                continue;
            }
            out.push(Element::Container(p));
            continue;
        }
        if saw_wrap
            && is_empty_wikidot_anchor(&el)
            && out.last().is_some_and(|prev| {
                matches!(prev, Element::HorizontalRule)
                    || matches!(
                        prev,
                        Element::Container(c)
                            if matches!(c.ctype(), ContainerType::Header(_))
                    )
            })
        {
            continue;
        }
        out.push(el);
    }
    *children = out;
}

/// Anchor-wrap follow-up (item 82): when an inline anchor scope crosses the
/// `outer_close_eof` frame close, live's post-list wrapper carries one break
/// more than the plain shape — closer line + block end + the anchor's
/// continuation — i.e. 3 breaks after the closer literal (saved pages
/// `muse-probe-fu82-aw-anchor-wrap` div and note, `aw2-cross-second-list`,
/// `aw3-cross-h2`, and the literal-trail forms `aw2-cross-trail`,
/// `aw2-cross-blank`, `aw3-cross-blankfollower`, `aw3-cross-second-trail`
/// — all with one break as lowered). An outer span/size scope open over the
/// heading absorbs the anchor break back to 2 (`aw3-cross-outerspan`,
/// `aw3-cross-outersize`, already lowered correctly), so this no-ops under
/// `outer_scope`.
///
/// The crossing anchor is recognised structurally: libtidy keeps the inline
/// stack across block boundaries, and the block boundary at the frame drops
/// the anchor scope into a continuation element ahead of the reduced list
/// (directly for a pre-frame anchor, or in the frame's leading paragraph for
/// an anchor opened inside the frame). Shapes where the anchor closes inside
/// the frame do not carry an anchor ahead of the list (the close is at or
/// after the list). The gate is additionally limited to the lowered wrapper
/// state of exactly one trailing break, which is the shape whose block-end
/// break the anchor continuation has already consumed; other lowered counts
/// are left to R2 and recorded as residuals (see RESULTS).
pub(super) fn fix_crossing_anchor_breaks<'t>(
    children: &mut [Element<'t>],
    anchor: usize,
    outer_scope: bool,
) -> bool {
    if outer_scope {
        return false;
    }
    let crossing_anchor = children[..anchor].iter().any(tree_contains_anchor_element);
    if !crossing_anchor {
        return false;
    }
    const TARGET: usize = 3;
    let Some((container, literal_end)) =
        children[anchor + 1..].iter_mut().rev().find_map(|element| {
            let Element::Container(container) = element else {
                return None;
            };
            if !matches!(container.ctype(), ContainerType::Span | ContainerType::Size) {
                return None;
            }
            closer_literal_end_index(container.elements())
                .map(|literal_end| (container, literal_end))
        })
    else {
        return false;
    };
    let elements = container.elements_mut();
    let mut breaks = 0usize;
    for element in &elements[literal_end..] {
        match element {
            Element::LineBreak => breaks += 1,
            Element::LineBreaks(count) => breaks += count.get() as usize,
            Element::Text(text) if text.trim().is_empty() => {}
            _ => return false,
        }
    }
    // Exactly one trailing break is the lowered state whose block-end break
    // the anchor continuation has already consumed. Two breaks are either the
    // anchor-close-inside-frame shape (live dissolves the wrapper) or the
    // content-after-frame shape; both are recorded as residuals, not forced.
    if breaks != 1 {
        return false;
    }
    for _ in breaks..TARGET {
        elements.push(Element::LineBreak);
    }
    true
}

pub(super) fn tree_contains_anchor_element(element: &Element<'_>) -> bool {
    if matches!(element, Element::Anchor { .. }) {
        return true;
    }
    let mut found = false;
    visit_children(element, &mut |children| {
        if !found && children.iter().any(tree_contains_anchor_element) {
            found = true;
        }
    });
    found
}

#[cfg(test)]
mod targeted_anchor_scope_tests {
    use super::*;
    use crate::tree::{ColorElement, Heading, HeadingLevel, Table, TableType};

    fn anchor_open() -> Element<'static> {
        Element::Partial(PartialElement::InlineAnchorOpen(AttributeMap::new(), None))
    }

    fn anchor_close() -> Element<'static> {
        Element::Partial(PartialElement::InlineAnchorClose(Box::new(cow!("[[/a]]"))))
    }

    fn anchor(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Anchor {
            target: None,
            attributes: AttributeMap::new(),
            elements: Box::new(elements),
        }
    }

    fn paragraph(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            elements,
            AttributeMap::new(),
        )))
    }

    fn header(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Header(Heading {
                level: HeadingLevel::One,
                has_toc: false,
            }),
            elements,
            AttributeMap::new(),
        )))
    }

    #[test]
    fn collapse_empty_anchor_multiplicity_keeps_leading_items() {
        let mut elements = vec![
            text!("leading"),
            anchor_open(),
            anchor_open(),
            anchor_close(),
        ];
        collapse_empty_anchor_multiplicity(&mut elements);
        assert_eq!(elements.len(), 3);
        assert_eq!(elements[0], text!("leading"));
        assert!(matches!(elements[1], Element::Anchor { .. }));
        assert!(matches!(elements[2], Element::Anchor { .. }));
    }

    #[test]
    fn flatten_anchor_container_items_flattens_crossing_color() {
        let mut elements = vec![
            anchor_open(),
            Element::Color(Box::new(ColorElement {
                color: cow!("red"),
                background: false,
                elements: vec![anchor_open()],
                attributes: AttributeMap::new(),
            })),
        ];
        flatten_anchor_container_items(&mut elements, false);
        assert!(matches!(
            elements.last(),
            Some(Element::Partial(PartialElement::InlineColorClose))
        ));
    }

    #[test]
    fn split_trailing_breaks_after_anchor_close_returns_break_tail() {
        let mut elements = vec![anchor_close(), Element::LineBreak, Element::LineBreak];
        let tail = split_trailing_breaks_after_anchor_close(&mut elements);
        assert_eq!(tail, vec![Element::LineBreak, Element::LineBreak]);
        assert_eq!(elements, vec![anchor_close()]);

        let mut without_breaks = vec![anchor_close()];
        assert!(split_trailing_breaks_after_anchor_close(&mut without_breaks).is_empty());

        let mut without_close = vec![Element::LineBreak];
        assert!(split_trailing_breaks_after_anchor_close(&mut without_close).is_empty());
    }

    #[test]
    fn anchor_straddles_counts_color_and_nested_anchor_controls() {
        let color = Element::Color(Box::new(ColorElement {
            color: cow!("red"),
            background: false,
            elements: Vec::new(),
            attributes: AttributeMap::new(),
        }));
        let nested = anchor(vec![anchor_open()]);
        assert!(!anchor_straddles_explicit_list(&[color, nested]));
    }

    #[test]
    fn swallow_simple_table_anchor_removes_multiline_anchor() {
        let table = Element::Table(Box::new(Table {
            table_type: TableType::Simple,
            attributes: AttributeMap::new(),
            rows: Vec::new(),
        }));
        let mut attributes = AttributeMap::new();
        attributes.insert(WIKIDOT_SCORE_ANCHOR_ATTRIBUTE, Cow::Borrowed(""));
        let mut elements = vec![
            table,
            Element::Partial(PartialElement::InlineAnchorOpen(attributes, None)),
            Element::LineBreak,
            anchor_close(),
        ];
        swallow_wikidot_simple_table_multiline_scored_anchor(&mut elements);
        assert_eq!(elements.len(), 1);
        assert!(matches!(elements[0], Element::Table(_)));
    }

    #[test]
    fn split_scored_anchor_after_unscored_span_blank() {
        let mut elements = vec![paragraph(vec![
            Element::Partial(PartialElement::InlineSpanOpen(
                AttributeMap::new(),
                Box::new(cow!("")),
                false,
            )),
            Element::Partial(PartialElement::InlineSpanClose(Box::new(cow!(
                "[[/span]]"
            )))),
            text!("\n\n"),
        ])];
        split_scored_anchor_after_blank_anchor(&mut elements);
        assert_eq!(elements.len(), 1);
    }

    #[test]
    fn split_scored_anchor_after_unscored_anchor_replaces_the_paragraph() {
        let mut attributes = AttributeMap::new();
        attributes.insert(WIKIDOT_SCORE_ANCHOR_ATTRIBUTE, Cow::Borrowed(""));
        attributes.insert(
            WIKIDOT_SCORE_ANCHOR_AFTER_ANCHOR_BLANK_ATTRIBUTE,
            Cow::Borrowed(""),
        );
        let mut elements = vec![paragraph(vec![
            anchor_open(),
            anchor_close(),
            Element::Partial(PartialElement::InlineAnchorOpen(attributes, None)),
            text!("body"),
        ])];

        split_scored_anchor_after_blank_anchor(&mut elements);

        assert_eq!(elements.len(), 2);
        assert!(elements.iter().all(|element| {
            matches!(element, Element::Container(container) if container.ctype() == ContainerType::Paragraph)
        }));
    }

    #[test]
    fn split_scored_span_after_unscored_span_blank() {
        let mut attributes = AttributeMap::new();
        attributes.insert("data-ftml-score-span", Cow::Borrowed(""));
        let mut elements = vec![paragraph(vec![
            Element::Partial(PartialElement::InlineSpanOpen(
                AttributeMap::new(),
                Box::new(cow!("")),
                false,
            )),
            Element::Partial(PartialElement::InlineSpanClose(Box::new(cow!(
                "[[/span]]"
            )))),
            text!("\n\n"),
            Element::Partial(PartialElement::InlineSpanOpen(
                attributes,
                Box::new(cow!("")),
                false,
            )),
            text!("body"),
        ])];

        split_scored_anchor_after_blank_anchor(&mut elements);

        assert_eq!(elements.len(), 2);
    }

    #[test]
    fn split_scored_anchor_after_blank_anchor_keeps_non_container_elements() {
        let mut elements = vec![Element::HorizontalRule];

        split_scored_anchor_after_blank_anchor(&mut elements);

        assert_eq!(elements, vec![Element::HorizontalRule]);
    }

    #[test]
    fn strip_anchor_containers_recurses_through_color() {
        let mut elements = vec![Element::Color(Box::new(ColorElement {
            color: cow!("red"),
            background: false,
            elements: vec![anchor(vec![text!("inner")])],
            attributes: AttributeMap::new(),
        }))];
        strip_anchor_containers(&mut elements);
        let elements = test_color_elements(&elements[0]).unwrap();
        assert_eq!(elements, &[text!("inner")]);
    }

    #[test]
    fn strip_anchor_containers_recurses_through_containers() {
        let mut elements = vec![paragraph(vec![anchor(vec![text!("inner")])])];

        strip_anchor_containers(&mut elements);

        assert_eq!(
            test_container(&elements[0]).unwrap().elements(),
            &[text!("inner")]
        );
    }

    #[test]
    fn prepare_scored_anchor_wrap_handles_empty_anchor_before_rule_and_header() {
        let mut before_rule = vec![
            paragraph(vec![text!("x"), anchor(Vec::new())]),
            Element::HorizontalRule,
        ];
        assert!(!prepare_frame_scored_anchor_block_wrap(&mut before_rule));

        let mut before_header = vec![
            paragraph(vec![text!("x"), anchor(Vec::new())]),
            header(vec![anchor(vec![text!("heading")])]),
        ];
        assert!(prepare_frame_scored_anchor_block_wrap(&mut before_header));
    }

    #[test]
    fn finalize_scored_anchor_wrap_merges_following_paragraph() {
        let mut children = vec![
            paragraph(vec![text!("a"), anchor(Vec::new())]),
            header(vec![text!("h")]),
            Element::HorizontalRule,
            paragraph(vec![anchor(Vec::new())]),
            paragraph(vec![text!("merged")]),
        ];
        finalize_frame_scored_anchor_block_wrap(&mut children);
        assert!(children.contains(&text!("merged")));
        assert!(children.iter().all(|element| !matches!(
            element,
            Element::Container(container) if container.ctype() == ContainerType::Paragraph && container.elements() == [text!("merged")]
        )));
    }

    #[test]
    fn finalize_scored_anchor_wrap_unwraps_anchor_header_after_rule() {
        let mut children = vec![
            paragraph(vec![text!("a"), anchor(Vec::new())]),
            Element::HorizontalRule,
            header(vec![anchor(vec![text!("heading")])]),
        ];
        finalize_frame_scored_anchor_block_wrap(&mut children);
        let header = test_container(children.last().unwrap()).unwrap();
        assert!(matches!(header.ctype(), ContainerType::Header(_)));
        assert_eq!(header.elements(), &[text!("heading")]);
    }

    #[test]
    fn fix_crossing_anchor_breaks_counts_multi_breaks() {
        let mut children = vec![
            anchor(vec![text!("open")]),
            text!("after"),
            Element::Container(Box::new(Container::new(
                ContainerType::Span,
                vec![
                    text!("[[/div]]"),
                    Element::LineBreaks(std::num::NonZeroU32::new(1).unwrap()),
                ],
                AttributeMap::new(),
            ))),
        ];
        assert!(fix_crossing_anchor_breaks(&mut children, 1, false));
        let container = test_container(&children[2]).unwrap();
        assert_eq!(container.elements().len(), 4);
    }

    #[test]
    fn fix_crossing_anchor_breaks_skips_non_matching_following_elements() {
        let mut children = vec![
            anchor(vec![text!("open")]),
            text!("after"),
            Element::HorizontalRule,
            paragraph(vec![text!("not a span closer")]),
        ];

        assert!(!fix_crossing_anchor_breaks(&mut children, 1, false));
    }

    #[test]
    fn swallow_simple_table_anchor_close_before_break_is_kept() {
        let table = Element::Table(Box::new(Table {
            table_type: TableType::Simple,
            attributes: AttributeMap::new(),
            rows: Vec::new(),
        }));
        let mut attributes = AttributeMap::new();
        attributes.insert(WIKIDOT_SCORE_ANCHOR_ATTRIBUTE, Cow::Borrowed(""));
        let mut elements = vec![
            table,
            Element::Partial(PartialElement::InlineAnchorOpen(attributes, None)),
            anchor_close(),
        ];
        swallow_wikidot_simple_table_multiline_scored_anchor(&mut elements);
        assert_eq!(elements.len(), 3);
    }

    #[test]
    fn split_scored_anchor_after_blank_without_span_close_is_kept() {
        let mut elements = vec![paragraph(vec![text!("\n\n")])];
        split_scored_anchor_after_blank_anchor(&mut elements);
        assert_eq!(elements.len(), 1);
        let container = test_container(&elements[0]).unwrap();
        assert_eq!(container.elements(), &[text!("\n\n")]);
    }

    #[test]
    fn finalize_scored_anchor_wrap_keeps_non_anchor_header_after_rule() {
        let mut children = vec![
            paragraph(vec![text!("a"), anchor(Vec::new())]),
            Element::HorizontalRule,
            header(vec![text!("plain")]),
        ];
        finalize_frame_scored_anchor_block_wrap(&mut children);
        let header = test_container(children.last().unwrap()).unwrap();
        assert!(matches!(header.ctype(), ContainerType::Header(_)));
        assert_eq!(header.elements(), &[text!("plain")]);
    }
}
