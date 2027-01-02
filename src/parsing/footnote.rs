/*
 * parsing/footnote.rs
 *
 * ftml - Library to parse Wikidot text
 * Copyright (C) 2019-2026 Wikijump Team
 *
 * This program is free software: you can redistribute it and/or modify
 * it under the terms of the GNU Affero General Public License as published by
 * the Free Software Foundation, either version 3 of the License, or
 * (at your option) any later version.
 */

use crate::tree::{
    AttributeMap, ColorElement, Container, ContainerType, Element, ListItem, ListType,
    PartialElement, WIKIDOT_FOOTNOTE_LITERAL_DIV_FORMAT_MARKER,
};
use std::borrow::Cow;
use std::vec::IntoIter;

pub(crate) fn repair_wikidot_footnote_list_chrome<'t>(
    elements: &mut Vec<Element<'t>>,
) -> bool {
    let mut changed = false;
    for element in elements.iter_mut() {
        crate::work::record_work(1);
        changed |= repair_footnote_list_element(element);
    }
    changed |= merge_trailing_one_item_list(elements);
    changed
}

pub(crate) fn drop_footnote_heading_split_remnants<'t>(elements: &mut Vec<Element<'t>>) {
    let mut index = 0;
    while index + 1 < elements.len() {
        crate::work::record_work(1);
        if heading_split_remnant(&elements[index], &elements[index + 1]) {
            elements.remove(index);
        } else {
            index += 1;
        }
    }
}

fn heading_split_remnant(first: &Element<'_>, second: &Element<'_>) -> bool {
    let Element::Container(remnant) = first else {
        return false;
    };
    if !matches!(remnant.ctype(), ContainerType::Span | ContainerType::Size)
        || !remnant
            .elements()
            .iter()
            .all(|element| matches!(element, Element::LineBreak))
    {
        return false;
    }
    let Element::Container(header) = second else {
        return false;
    };
    if !matches!(header.ctype(), ContainerType::Header(_)) {
        return false;
    }
    match header.elements().first() {
        Some(Element::Container(inner)) => {
            inner.ctype() == remnant.ctype() && inner.attributes() == remnant.attributes()
        }
        _ => false,
    }
}

fn repair_footnote_list_element<'t>(element: &mut Element<'t>) -> bool {
    let Element::List {
        items,
        wikidot_explicit_block,
        ..
    } = element
    else {
        if let Element::Container(container) = element {
            return repair_wikidot_footnote_list_chrome(container.elements_mut());
        }
        return false;
    };

    let mut changed = !*wikidot_explicit_block && lift_footnote_list_items(items);
    changed |= drop_empty_footnote_list_items(items);
    for item in items.iter_mut() {
        crate::work::record_work(1);
        match item {
            ListItem::Elements { elements, .. } => {
                changed |= repair_wikidot_footnote_list_chrome(elements);
            }
            ListItem::SubList { element } => {
                changed |= repair_footnote_list_element(element);
            }
        }
    }
    changed
}

fn lift_footnote_list_items<'t>(items: &mut Vec<ListItem<'t>>) -> bool {
    let original = std::mem::take(items);
    let mut changed = false;
    for item in original {
        crate::work::record_work(1);
        let ListItem::Elements {
            mut elements,
            attributes,
        } = item
        else {
            items.push(item);
            continue;
        };
        let Some(inner) = take_wrapped_list(&mut elements) else {
            items.push(ListItem::Elements {
                elements,
                attributes,
            });
            continue;
        };
        changed = true;
        if !elements.is_empty() {
            items.push(ListItem::Elements {
                elements,
                attributes,
            });
        }
        items.extend(inner);
    }
    changed
}

pub(crate) fn drop_empty_footnote_list_items_deep<'t>(elements: &mut Vec<Element<'t>>) {
    for element in elements.iter_mut() {
        crate::work::record_work(1);
        drop_empty_footnote_list_items_in_element(element);
    }
}

fn drop_empty_footnote_list_items_in_element<'t>(element: &mut Element<'t>) {
    match element {
        Element::List { items, .. } => {
            drop_empty_footnote_list_items(items);
            for item in items.iter_mut() {
                crate::work::record_work(1);
                match item {
                    ListItem::Elements { elements, .. } => {
                        drop_empty_footnote_list_items_deep(elements);
                    }
                    ListItem::SubList { element } => {
                        drop_empty_footnote_list_items_in_element(element);
                    }
                }
            }
        }
        Element::Container(container) => {
            drop_empty_footnote_list_items_deep(container.elements_mut());
        }
        _ => {}
    }
}

fn drop_empty_footnote_list_items<'t>(items: &mut Vec<ListItem<'t>>) -> bool {
    let has_content = items.iter().any(|item| match item {
        ListItem::Elements { elements, .. } => !elements.is_empty(),
        ListItem::SubList { .. } => true,
    });
    if !has_content {
        return false;
    }
    let before = items.len();
    items.retain(|item| {
        !matches!(item, ListItem::Elements { elements, .. } if elements.is_empty())
    });
    items.len() != before
}

fn take_wrapped_list<'t>(elements: &mut Vec<Element<'t>>) -> Option<Vec<ListItem<'t>>> {
    let rest_start = elements
        .iter()
        .position(|element| !matches!(element, Element::Text(_)))?;
    if elements[..rest_start].iter().any(|element| {
        !matches!(
            element,
            Element::Text(text)
                if quote_marker_residue(text) || text.trim().is_empty()
        )
    }) {
        return None;
    }
    if elements.len() != rest_start + 1 {
        return None;
    }
    let wrapped = elements.pop()?;
    let inner = match wrapped {
        Element::List { items, .. } => items,
        Element::Partial(PartialElement::ListItem(ListItem::Elements {
            elements: mut body,
            ..
        })) if body.len() == 1 => match body.pop()? {
            Element::List { items, .. } => items,
            other => {
                body.push(other);
                elements.push(Element::Partial(PartialElement::ListItem(
                    ListItem::Elements {
                        elements: body,
                        attributes: AttributeMap::new(),
                    },
                )));
                return None;
            }
        },
        other => {
            elements.push(other);
            return None;
        }
    };
    if elements
        .iter()
        .all(|element| matches!(element, Element::Text(text) if text.trim().is_empty()))
    {
        elements.clear();
    }
    Some(*inner)
}

fn quote_marker_residue(text: &str) -> bool {
    let trimmed = text.trim();
    !trimmed.is_empty() && trimmed.bytes().all(|byte| byte == b'>')
}

fn one_item_list_is_quote_residue<'t>(items: &[ListItem<'t>]) -> bool {
    match items {
        [ListItem::Elements { elements, .. }] => {
            !elements.is_empty()
                && elements.iter().all(|element| match element {
                    Element::Text(text) => {
                        quote_marker_residue(text) || text.trim().is_empty()
                    }
                    _ => false,
                })
        }
        _ => false,
    }
}

fn merge_trailing_one_item_list<'t>(elements: &mut Vec<Element<'t>>) -> bool {
    let original = std::mem::take(elements);
    let mut changed = false;
    for element in original {
        crate::work::record_work(1);
        match (element, elements.last_mut()) {
            (
                Element::List { items, ltype, .. },
                Some(Element::List {
                    ltype: previous,
                    wikidot_explicit_block: true,
                    items: previous_items,
                    ..
                }),
            ) if items.len() == 1
                && ltype == *previous
                && one_item_list_is_quote_residue(&items) =>
            {
                previous_items.extend(*items);
                changed = true;
            }
            (element, _) => elements.push(element),
        }
    }
    changed
}

pub(crate) fn restore_wikidot_literal_div_line_breaks<'t>(
    elements: &mut Vec<Element<'t>>,
) {
    let mut index = 0;
    while index < elements.len() {
        crate::work::record_work(1);
        crate::parsing::inline_scope::visit_children_mut(
            &mut elements[index],
            &mut restore_wikidot_literal_div_line_breaks,
        );
        let split = match &elements[index] {
            Element::Text(text) => text
                .find("\n[[div]][[/div]]\n")
                .map(|start| (text.clone(), start)),
            _ => None,
        };
        if let Some((text, start)) = split {
            let literal = "[[div]][[/div]]";
            let prefix = &text[..start];
            let suffix = &text[start + 1 + literal.len() + 1..];
            let previous_break =
                index > 0 && matches!(elements.get(index - 1), Some(Element::LineBreak));
            let next_break = matches!(elements.get(index + 1), Some(Element::LineBreak));
            let mut replacement = Vec::new();
            if !prefix.is_empty() {
                replacement.push(Element::Text(Cow::Owned(prefix.to_owned())));
            }
            if !prefix.is_empty() || !previous_break {
                replacement.push(Element::LineBreak);
            }
            replacement.push(Element::Text(Cow::Borrowed(literal)));
            if !suffix.is_empty() || !next_break {
                replacement.push(Element::LineBreak);
            }
            if !suffix.is_empty() {
                replacement.push(Element::Text(Cow::Owned(suffix.to_owned())));
            }
            let replacement_len = replacement.len();
            elements.splice(index..=index, replacement);
            index += replacement_len;
        } else {
            index += 1;
        }
    }
    for element in elements.iter_mut() {
        crate::work::record_work(1);
        let Element::Container(container) = element else {
            continue;
        };
        if !matches!(
            container.ctype(),
            ContainerType::Strikethrough | ContainerType::Subscript
        ) {
            continue;
        }
        let literal_div_tail = matches!(
            container.elements(),
            [.., Element::LineBreak, Element::Text(text), Element::LineBreak]
                if text.as_ref() == "[[div]][[/div]]"
        ) || matches!(
            container.elements(),
            [
                ..,
                Element::LineBreak,
                Element::Text(open),
                Element::Text(close),
                Element::LineBreak
            ] if open.as_ref() == "[[div]]" && close.as_ref() == "[[/div]]"
        );
        if literal_div_tail {
            container.attributes_mut().insert(
                WIKIDOT_FOOTNOTE_LITERAL_DIV_FORMAT_MARKER,
                Cow::Borrowed(""),
            );
        }
    }
    let mut index = 0;
    while index + 1 < elements.len() {
        crate::work::record_work(1);
        let marked = matches!(
            &elements[index],
            Element::Container(container)
                if container
                    .attributes()
                    .get()
                    .contains_key(WIKIDOT_FOOTNOTE_LITERAL_DIV_FORMAT_MARKER)
        );
        if marked
            && matches!(&elements[index + 1], Element::Text(text) if text.as_ref() == " ")
        {
            elements.remove(index + 1);
        }
        index += 1;
    }
}

pub(crate) fn merge_wikidot_split_inline_marker_paragraphs(
    elements: &mut Vec<Element<'_>>,
) {
    let mut index = 0;
    while index + 1 < elements.len() {
        crate::work::record_work(1);
        let marker = match &elements[index] {
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph
                    && container.attributes().get().is_empty() =>
            {
                match container.elements() {
                    [Element::Text(text)]
                        if matches!(text.as_ref(), "—" | ",," | "{{") =>
                    {
                        Some(text.to_string())
                    }
                    _ => None,
                }
            }
            _ => None,
        };
        let Some(marker) = marker else {
            index += 1;
            continue;
        };
        if let Some(Element::Text(text)) = elements.get_mut(index + 1) {
            text.to_mut().insert_str(0, &marker);
            elements.remove(index);
        } else {
            index += 1;
        }
    }
}

fn text_run_before(elements: &[Element<'_>], end: usize) -> (usize, String) {
    let mut start = end;
    let mut run = String::new();
    while start > 0 {
        crate::work::record_work(1);
        let Element::Text(text) = &elements[start - 1] else {
            break;
        };
        start -= 1;
        run.insert_str(0, text);
    }
    (start, run)
}

fn text_run_after(elements: &[Element<'_>], start: usize) -> (usize, String) {
    let mut end = start;
    let mut run = String::new();
    while let Some(Element::Text(text)) = elements.get(end) {
        crate::work::record_work(1);
        run.push_str(text);
        end += 1;
    }
    (end, run)
}

fn literal_div_open_at_end(text: &str) -> bool {
    let line = text.rsplit('\n').next().unwrap_or(text);
    line.len() >= "[[div]]".len()
        && line
            .get(..5)
            .is_some_and(|head| head.eq_ignore_ascii_case("[[div"))
        && matches!(line.as_bytes().get(5), Some(b' ' | b'\t' | b']'))
        && line.ends_with("]]")
}

fn literal_div_close_at_start(text: &str) -> bool {
    text.get(..8)
        .is_some_and(|head| head.eq_ignore_ascii_case("[[/div]]"))
}

fn strip_one_trailing_newline(elements: &mut Vec<Element<'_>>, index: usize) {
    let Element::Text(text) = &mut elements[index] else {
        return;
    };
    if text.as_ref() == "\n" {
        elements.remove(index);
    } else if text.ends_with('\n') {
        text.to_mut().pop();
    }
}

pub(crate) fn repair_wikidot_literal_real_div_geometry(elements: &mut Vec<Element<'_>>) {
    let mut index = 0;
    while index < elements.len() {
        crate::work::record_work(1);
        if matches!(elements.get(index), Some(Element::Code(_))) {
            let (_, before) = text_run_before(elements, index);
            let opens_literal_div = literal_div_open_at_end(&before);
            let closes_literal_div =
                matches!(elements.get(index + 1), Some(Element::LineBreak)) && {
                    let (_, after) = text_run_after(elements, index + 2);
                    literal_div_close_at_start(&after)
                };
            if closes_literal_div {
                elements.insert(index + 1, Element::Text(Cow::Borrowed("\n\n")));
            }
            if opens_literal_div {
                elements.insert(index, Element::Text(Cow::Borrowed("\n")));
                index += 1;
            }
        }
        let is_literal_close_paragraph = matches!(
            elements.get(index),
            Some(Element::Container(container))
                if container.ctype() == ContainerType::Paragraph && {
                    let (_, run) = text_run_after(container.elements(), 0);
                    literal_div_close_at_start(&run)
                }
        );
        if is_literal_close_paragraph && index > 0 {
            let newline_index = index - 1;
            let (_, before) = text_run_before(elements, newline_index);
            let before_open = literal_div_open_at_end(&before);
            if before_open
                && matches!(elements.get(newline_index), Some(Element::Text(text)) if text.ends_with('\n'))
            {
                strip_one_trailing_newline(elements, newline_index);
            }
        }
        index += 1;
    }
}

fn marked_blank_footnote_span_mut<'a, 't>(
    element: &'a mut Element<'t>,
) -> Option<(&'a mut Box<Container<'t>>, bool)> {
    let Element::Container(container) = element else {
        return None;
    };
    if container.ctype() != ContainerType::Span
        || !container.elements().is_empty()
        || !container
            .attributes()
            .get()
            .contains_key(crate::tree::WIKIDOT_FOOTNOTE_BLANK_SPAN_MARKER)
    {
        return None;
    }
    let has_id = container.attributes().get().contains_key("id");
    Some((container, has_id))
}

fn strip_blank_span_marker(container: &mut Container<'_>) {
    container
        .attributes_mut()
        .remove(crate::tree::WIKIDOT_FOOTNOTE_BLANK_SPAN_MARKER);
}

pub(crate) fn repair_wikidot_blank_footnote_spans(elements: &mut Vec<Element<'_>>) {
    let mut index = 0;
    while index < elements.len() {
        crate::work::record_work(1);
        let mut duplicate_before = None;
        if let Element::Container(container) = &mut elements[index]
            && container.ctype() == ContainerType::Paragraph
        {
            let mut remove_positions = Vec::new();
            for (child_index, child) in container.elements_mut().iter_mut().enumerate() {
                crate::work::record_work(1);
                let Some((span, has_id)) = marked_blank_footnote_span_mut(child) else {
                    continue;
                };
                strip_blank_span_marker(span);
                if has_id {
                    if duplicate_before.is_none() {
                        duplicate_before = Some(Element::Container(span.clone()));
                    }
                } else {
                    remove_positions.push(child_index);
                }
            }
            for child_index in remove_positions.into_iter().rev() {
                crate::work::record_work(1);
                container.elements_mut().remove(child_index);
            }
        }
        if let Some(span) = duplicate_before {
            elements.insert(index, span);
            index += 1;
        }
        if let Some((_, false)) = marked_blank_footnote_span_mut(&mut elements[index]) {
            elements.remove(index);
            continue;
        }
        if let Some(Element::Container(container)) = elements.get_mut(index)
            && container.ctype() == ContainerType::Span
        {
            strip_blank_span_marker(container);
        }
        index += 1;
    }
    for element in elements.iter_mut() {
        crate::work::record_work(1);
        crate::parsing::inline_scope::visit_children_mut(
            element,
            &mut repair_wikidot_blank_footnote_spans,
        );
    }
}

pub(crate) fn drop_wikidot_quote_tail_footnote_refs(elements: &mut Vec<Element<'_>>) {
    elements.retain(|element| !is_dropped_quote_tail_footnote(element));
    repair_wikidot_inline_div_eref_and_bib(elements);
}

fn is_dropped_quote_tail_footnote(element: &Element<'_>) -> bool {
    match element {
        Element::Footnote(reference) => reference.drop_after_quote_close,
        Element::Container(container)
            if matches!(
                container.ctype(),
                ContainerType::Paragraph | ContainerType::Blockquote
            ) =>
        {
            !container.elements().is_empty()
                && container
                    .elements()
                    .iter()
                    .all(is_dropped_quote_tail_footnote)
        }
        _ => false,
    }
}

pub(crate) fn normalize_wikidot_blocks(
    elements: &mut Vec<Element<'_>>,
    footnotes_empty: bool,
) {
    normalize_wikidot_blocks_inner(elements, footnotes_empty, true);
}

fn normalize_wikidot_blocks_inner(
    elements: &mut Vec<Element<'_>>,
    footnotes_empty: bool,
    is_root: bool,
) {
    let root = std::mem::take(elements);
    let mut stack = vec![ElementFrame::new(None, root)];

    while let Some(frame) = stack.last_mut() {
        crate::work::record_work(1);
        if let Some(element) = frame.input.next() {
            match element {
                Element::Container(container)
                    if container.ctype() == ContainerType::Paragraph =>
                {
                    let start = frame.output.len();
                    normalize_paragraph(&mut frame.output, *container, footnotes_empty);
                    frame.contains.extend(
                        frame.output[start..]
                            .iter()
                            .map(subtree_contains_footnote_block),
                    );
                    continue;
                }
                Element::Container(mut container) => {
                    let children = std::mem::take(container.elements_mut());
                    stack.push(ElementFrame::new(Some(*container), children));
                    continue;
                }
                Element::Collapsible(mut collapsible) => {
                    normalize_wikidot_blocks_inner(
                        &mut collapsible.elements,
                        footnotes_empty,
                        false,
                    );
                    frame.contains.push(false);
                    frame.output.push(Element::Collapsible(collapsible));
                    continue;
                }
                Element::TabView(mut tabs) => {
                    for tab in tabs.iter_mut() {
                        normalize_wikidot_blocks_inner(
                            tab.elements_mut(),
                            footnotes_empty,
                            false,
                        );
                    }
                    frame.contains.push(false);
                    frame.output.push(Element::TabView(tabs));
                    continue;
                }
                Element::WikidotBlockFrame(mut block_frame) => {
                    normalize_wikidot_blocks_inner(
                        &mut block_frame.children,
                        footnotes_empty,
                        false,
                    );
                    frame.contains.push(false);
                    frame.output.push(Element::WikidotBlockFrame(block_frame));
                    continue;
                }
                element => {
                    let contains = subtree_contains_footnote_block(&element);
                    if !footnotes_empty && contains {
                        for dissolved in dissolve_footnote_block_containers(vec![element])
                        {
                            frame
                                .contains
                                .push(subtree_contains_footnote_block(&dissolved));
                            frame.output.push(dissolved);
                        }
                    } else {
                        frame.contains.push(contains);
                        frame.output.push(element);
                    }
                    continue;
                }
            }
        }

        let ElementFrame {
            parent,
            mut output,
            mut contains,
            ..
        } = stack.pop().expect("normalization stack was not empty");
        if !footnotes_empty {
            normalize_block_sequence(&mut output, &mut contains);
        }
        let frame_contains = contains.iter().any(|contains| *contains);
        let Some(mut parent) = parent else {
            if is_root {
                if footnotes_empty {
                    drop_post_list_break_before_empty_footnote_block(&mut output);
                } else if needs_footnote_block_hoist(&output) {
                    hoist_wikidot_footnote_blocks(&mut output);
                }
            }
            *elements = output;
            break;
        };
        if footnotes_empty
            && !matches!(
                parent.ctype(),
                ContainerType::Bold
                    | ContainerType::Italics
                    | ContainerType::Underline
                    | ContainerType::Strikethrough
                    | ContainerType::Monospace
                    | ContainerType::Superscript
                    | ContainerType::Subscript
                    | ContainerType::Span
                    | ContainerType::Size
            )
        {
            remove_empty_inline_blocks(&mut output);
        }
        if !footnotes_empty
            && frame_contains
            && let Some((open, close)) = delimiter_markers(parent.ctype())
        {
            let parent_frame = stack
                .last_mut()
                .expect("nested normalization frame has a parent");
            parent_frame.output.push(Element::Text(Cow::Borrowed(open)));
            parent_frame.contains.push(false);
            for (element, contains) in output.into_iter().zip(contains) {
                crate::work::record_work(1);
                parent_frame.output.push(element);
                parent_frame.contains.push(contains);
            }
            parent_frame
                .output
                .push(Element::Text(Cow::Borrowed(close)));
            parent_frame.contains.push(false);
            continue;
        }
        *parent.elements_mut() = output;
        let parent_frame = stack
            .last_mut()
            .expect("nested normalization frame has a parent");
        parent_frame
            .output
            .push(Element::Container(Box::new(parent)));
        parent_frame.contains.push(frame_contains);
    }
}

/// Live renders a `[[footnoteblock]]` with no footnotes as nothing, and the
/// post-list trailing break FTML's explicit-list rule emits in front of it never
/// appears on the saved page (probes `muse-probe-fb75-fn-attached-empty-v2` and
/// the ad75 matrix's a1/b1/b2/b3/b4/b5/a3/a5/a6/a7/a9/b6/c6 cells; the blank-line
/// gap `fn-blank-empty-v2` already drops the break for both trees). The break is
/// kept whenever the footer does render, including when the only footnote is
/// defined after the block (`fn-attached-ref-in-item-v2`, `fn-ref-before-v2`,
/// `fn-ref-after-v2`), so the decision belongs to this post-parse pass: it is the
/// first point where the whole page's footnote list is known and non-empty
/// footnotes are exactly the footer's render condition
/// (`Element::FootnoteBlock` renders only when `footnotes` is non-empty; the
/// Wikidot layout ignores `hide`).
///
/// The signature matched is the one the divergence actually takes in the tree —
/// `[List, LineBreak, FootnoteBlock]` in the root block sequence, the explicit
/// list's post-list break — so no other break-before-block shape changes. Only the
/// root sequence is touched: a nested explicit list never emits that break
/// (`!nested` in the list rule), and live's empty footer emits nothing at any
/// depth.
///
/// The swallow is unconditional, not only at end of input: `muse-probe-fb75-*`
/// shows live dropping the break for every empty-footer follower shape —
/// `fn-empty-then-div` (`</ul><div>`, no break), `fn-empty-blank-after`
/// (`</ul><p>x</p>`, no break) and `fn-empty-then-text` (`</ul><br>x`: no
/// post-list break; the `<br>` there is the prose line after the block, and the
/// tail is bare). Dropping the break fixes the first two outright; the third
/// keeps a single residual — the post-block bare tail with its leading break —
/// which is the after-list tail-gap family recorded on the m3x3 residual (live:
/// adjacent content → bare tail with a leading break; blank line → wrapped
/// paragraph), not a break-drop question.
fn drop_post_list_break_before_empty_footnote_block(elements: &mut Vec<Element<'_>>) {
    let mut index = 0;
    while index + 2 < elements.len() {
        crate::work::record_work(1);
        let is_post_list_break = matches!(elements[index], Element::List { .. })
            && matches!(elements[index + 1], Element::LineBreak)
            && matches!(elements[index + 2], Element::FootnoteBlock { .. });
        if is_post_list_break {
            elements.remove(index + 1);
            mark_bare_tail_after_empty_footnote_block(elements, index + 1);
        } else {
            index += 1;
        }
    }
}

fn mark_bare_tail_after_empty_footnote_block(
    elements: &mut [Element<'_>],
    footer_index: usize,
) {
    if footer_index + 1 >= elements.len() {
        return;
    }
    if let [
        Element::FootnoteBlock {
            wikidot_tail_attached: true,
            ..
        },
        Element::Container(container),
    ] = &mut elements[footer_index..=footer_index + 1]
        && container.ctype() == ContainerType::Paragraph
    {
        container.attributes_mut().insert(
            crate::tree::WIKIDOT_EMPTY_FOOTNOTE_TAIL_BARE_MARKER,
            Cow::Borrowed(""),
        );
    }
}

struct ElementFrame<'t> {
    parent: Option<Container<'t>>,
    input: IntoIter<Element<'t>>,
    output: Vec<Element<'t>>,
    contains: Vec<bool>,
}

impl<'t> ElementFrame<'t> {
    fn new(parent: Option<Container<'t>>, input: Vec<Element<'t>>) -> Self {
        let capacity = input.len();
        Self {
            parent,
            input: input.into_iter(),
            output: Vec::with_capacity(capacity),
            contains: Vec::with_capacity(capacity),
        }
    }
}

fn normalize_paragraph<'t>(
    output: &mut Vec<Element<'t>>,
    container: Container<'t>,
    footnotes_empty: bool,
) {
    if footnotes_empty {
        let mut container = container;
        remove_empty_inline_blocks(container.elements_mut());
        output.push(Element::Container(Box::new(container)));
        return;
    }

    let attributes = container.attributes().clone();
    let children: Vec<Element<'t>> = container.into();
    let children = dissolve_footnote_block_containers(children);
    if !children
        .iter()
        .any(|element| matches!(element, Element::FootnoteBlock { .. }))
    {
        output.push(Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            children,
            attributes,
        ))));
        return;
    }

    let mut fragment = Vec::new();
    let mut after_suffix_inline = false;
    for child in children {
        crate::work::record_work(1);
        if let Element::FootnoteBlock {
            wikidot_inline_suffix,
            wikidot_inline_prefix,
            ..
        } = child
        {
            push_before_fragment(
                output,
                &mut fragment,
                &attributes,
                wikidot_inline_prefix,
            );
            output.push(child);
            after_suffix_inline = wikidot_inline_suffix;
        } else {
            fragment.push(child);
        }
    }
    push_after_fragment(output, &mut fragment, &attributes, after_suffix_inline);
}

fn push_before_fragment<'t>(
    output: &mut Vec<Element<'t>>,
    fragment: &mut Vec<Element<'t>>,
    attributes: &AttributeMap<'t>,
    prefix_inline: bool,
) {
    if fragment.is_empty() {
        return;
    }

    if !prefix_inline {
        if matches!(fragment.last(), Some(Element::LineBreak)) {
            fragment.pop();
        }
        push_paragraph(output, fragment, attributes);
        return;
    }

    output.append(fragment);
    output.push(Element::LineBreak);
}

fn push_after_fragment<'t>(
    output: &mut Vec<Element<'t>>,
    fragment: &mut Vec<Element<'t>>,
    attributes: &AttributeMap<'t>,
    suffix_inline: bool,
) {
    if fragment.is_empty() {
        return;
    }

    if !suffix_inline {
        if matches!(fragment.first(), Some(Element::LineBreak)) {
            fragment.remove(0);
        }
        push_paragraph(output, fragment, attributes);
        return;
    }

    output.push(Element::LineBreak);
    trim_leading_inline_ws(fragment);
    output.append(fragment);
}

fn trim_leading_inline_ws(elements: &mut Vec<Element<'_>>) {
    while let Some(Element::Text(text)) = elements.first_mut() {
        let trimmed = text.trim_start_matches([' ', '\t']);
        if trimmed.is_empty() {
            elements.remove(0);
        } else {
            if trimmed.len() != text.len() {
                *text = Cow::Owned(trimmed.to_owned());
            }
            break;
        }
    }
}

fn subtree_contains_footnote_block(element: &Element<'_>) -> bool {
    let mut stack = vec![element];
    while let Some(element) = stack.pop() {
        crate::work::record_work(1);
        match element {
            Element::FootnoteBlock { .. } => return true,
            Element::Container(container) => stack.extend(container.elements().iter()),
            Element::Color(color) => {
                let ColorElement { elements, .. } = color.as_ref();
                stack.extend(elements.iter())
            }
            _ => {}
        }
    }
    false
}

fn delimiter_markers(ctype: ContainerType) -> Option<(&'static str, &'static str)> {
    match ctype {
        ContainerType::Bold => Some(("**", "**")),
        ContainerType::Italics => Some(("//", "//")),
        ContainerType::Underline => Some(("__", "__")),
        ContainerType::Superscript => Some(("^^", "^^")),
        ContainerType::Subscript => Some((",,", ",,")),
        ContainerType::Strikethrough => Some(("--", "--")),
        ContainerType::Monospace => Some(("{{", "}}")),
        _ => None,
    }
}

enum DissolveStep<'t> {
    Process(Element<'t>),
    PushText(Cow<'t, str>),
    FinishContainer(ContainerType, AttributeMap<'t>),
}

fn dissolve_footnote_block_containers<'t>(
    elements: Vec<Element<'t>>,
) -> Vec<Element<'t>> {
    if !elements.iter().any(subtree_contains_footnote_block) {
        return elements;
    }
    let mut out_stack: Vec<Vec<Element<'t>>> = vec![Vec::with_capacity(elements.len())];
    let mut steps: Vec<DissolveStep<'t>> = elements
        .into_iter()
        .rev()
        .map(DissolveStep::Process)
        .collect();
    while let Some(step) = steps.pop() {
        crate::work::record_work(1);
        match step {
            DissolveStep::PushText(text) => {
                out_stack
                    .last_mut()
                    .expect("dissolve output stack was empty")
                    .push(Element::Text(text));
            }
            DissolveStep::FinishContainer(ctype, attributes) => {
                let children = out_stack.pop().expect("dissolve child output missing");
                out_stack
                    .last_mut()
                    .expect("dissolve output stack was empty")
                    .push(Element::Container(Box::new(Container::new(
                        ctype, children, attributes,
                    ))));
            }
            DissolveStep::Process(element) => {
                if !subtree_contains_footnote_block(&element) {
                    out_stack
                        .last_mut()
                        .expect("dissolve output stack was empty")
                        .push(element);
                    continue;
                }

                match element {
                    Element::Container(container) => {
                        match delimiter_markers(container.ctype()) {
                            Some((open, close)) => {
                                let children: Vec<Element<'t>> = (*container).into();
                                steps.push(DissolveStep::PushText(Cow::Borrowed(close)));
                                steps.extend(
                                    children.into_iter().rev().map(DissolveStep::Process),
                                );
                                steps.push(DissolveStep::PushText(Cow::Borrowed(open)));
                            }
                            None => {
                                let (ctype, attributes) =
                                    (container.ctype(), container.attributes().clone());
                                let children: Vec<Element<'t>> = (*container).into();
                                steps.push(DissolveStep::FinishContainer(
                                    ctype, attributes,
                                ));
                                out_stack.push(Vec::new());
                                steps.extend(
                                    children.into_iter().rev().map(DissolveStep::Process),
                                );
                            }
                        }
                    }
                    Element::Color(color) => {
                        let ColorElement {
                            color,
                            background,
                            elements: children,
                            ..
                        } = *color;
                        let open = if background {
                            format!("##|{color}|")
                        } else {
                            format!("##{color}|")
                        };
                        steps.push(DissolveStep::PushText(Cow::Borrowed("##")));
                        steps.extend(
                            children.into_iter().rev().map(DissolveStep::Process),
                        );
                        steps.push(DissolveStep::PushText(Cow::Owned(open)));
                    }
                    element => {
                        out_stack
                            .last_mut()
                            .expect("dissolve output stack was empty")
                            .push(element);
                    }
                }
            }
        }
    }
    debug_assert_eq!(out_stack.len(), 1);
    out_stack.pop().expect("dissolve output missing")
}

fn push_paragraph<'t>(
    output: &mut Vec<Element<'t>>,
    paragraph: &mut Vec<Element<'t>>,
    attributes: &AttributeMap<'t>,
) {
    if paragraph.is_empty() {
        return;
    }
    output.push(Element::Container(Box::new(Container::new(
        ContainerType::Paragraph,
        std::mem::take(paragraph),
        attributes.clone(),
    ))));
}

fn normalize_block_sequence(elements: &mut Vec<Element<'_>>, contains: &mut Vec<bool>) {
    if !contains.iter().any(|contains| *contains) {
        return;
    }

    let input = std::mem::take(elements);
    let input_contains = std::mem::take(contains);
    let mut output = Vec::with_capacity(input.len());
    let mut output_contains = Vec::with_capacity(input.len());
    let mut iter = input.into_iter().zip(input_contains).peekable();
    while let Some((element, contains)) = iter.next() {
        crate::work::record_work(1);
        let Element::FootnoteBlock {
            title,
            hide,
            wikidot_wrappers,
            wikidot_inline_prefix,
            wikidot_inline_suffix,
            wikidot_tail_attached,
            wikidot_head_attached,
        } = element
        else {
            output.push(element);
            output_contains.push(contains);
            continue;
        };

        if wikidot_inline_prefix
            && wikidot_inline_suffix
            && output
                .last()
                .is_some_and(is_sole_literal_div_open_paragraph)
            && iter
                .peek()
                .is_some_and(|(next, _)| is_literal_div_close_element(next))
        {
            output.pop();
            output_contains.pop();
            let _ = iter.next();
            let block = Element::FootnoteBlock {
                title,
                hide,
                wikidot_wrappers,
                wikidot_inline_prefix: false,
                wikidot_inline_suffix: false,
                wikidot_tail_attached,
                wikidot_head_attached,
            };
            output.push(Element::Container(Box::new(Container::new(
                ContainerType::Div,
                vec![block],
                AttributeMap::new(),
            ))));
            output_contains.push(true);
            continue;
        }

        if wikidot_head_attached
            && matches!(
                output.last(),
                Some(Element::Container(container))
                    if container.ctype() == ContainerType::Paragraph
                        && container.attributes().get().is_empty()
            )
            && let Some(Element::Container(container)) = output.pop()
        {
            output_contains.pop();
            let children: Vec<Element<'_>> = (*container).into();
            let n = children.len();
            output.extend(children);
            output_contains.extend(std::iter::repeat_n(false, n));
            output.push(Element::LineBreak);
            output_contains.push(false);
        } else if wikidot_inline_prefix
            && !output.is_empty()
            && !matches!(output.last(), Some(Element::LineBreak))
            && !matches!(
                output.last(),
                Some(Element::List {
                    wikidot_explicit_block: true,
                    ..
                })
            )
        {
            output.push(Element::LineBreak);
            output_contains.push(false);
        }
        let prev_is_table = matches!(output.last(), Some(Element::Table(_)));
        output.push(Element::FootnoteBlock {
            title,
            hide,
            wikidot_wrappers,
            wikidot_inline_prefix,
            wikidot_inline_suffix,
            wikidot_tail_attached,
            wikidot_head_attached,
        });
        output_contains.push(true);
        if wikidot_tail_attached
            && prev_is_table
            && let Some((Element::Container(container), _)) = iter.next_if(|(next, _)| {
                matches!(
                    next,
                    Element::Container(container)
                        if container.ctype() == ContainerType::Paragraph
                            && container
                                .elements()
                                .first()
                                .is_some_and(|el| matches!(el, Element::Text(text) if text.trim_start_matches([' ', '\t']).starts_with("||")))
                )
            })
        {
            output.push(Element::LineBreak);
            output_contains.push(false);
            for child in Vec::<Element<'_>>::from(*container) {
                output.push(child);
                output_contains.push(false);
            }
            continue;
        }
        if wikidot_inline_suffix
            && wikidot_tail_attached
            && let Some((Element::Container(container), _)) = iter.next_if(|(next, _)| {
                matches!(
                    next,
                    Element::Container(container)
                        if container.ctype() == ContainerType::Paragraph
                )
            })
        {
            output.push(Element::LineBreak);
            output_contains.push(false);
            output.push(Element::LineBreak);
            output_contains.push(false);
            for child in Vec::<Element<'_>>::from(*container) {
                output.push(child);
                output_contains.push(false);
            }
            continue;
        }
        if wikidot_inline_suffix
            && iter
                .peek()
                .is_some_and(|(next, _)| !matches!(next, Element::LineBreak))
        {
            output.push(Element::LineBreak);
            output_contains.push(false);
        }
    }
    *elements = output;
    *contains = output_contains;
}

fn is_sole_literal_div_open_container(container: &Container<'_>) -> bool {
    if container.ctype() != ContainerType::Paragraph
        || !container.attributes().get().is_empty()
    {
        return false;
    }
    let text: String = container
        .elements()
        .iter()
        .filter_map(|el| match el {
            Element::Text(t) => Some(t.as_ref()),
            _ => None,
        })
        .collect();
    container
        .elements()
        .iter()
        .all(|el| matches!(el, Element::Text(_)))
        && text.eq_ignore_ascii_case("[[div]]")
}

fn is_sole_literal_div_open_paragraph(element: &Element<'_>) -> bool {
    matches!(element, Element::Container(container) if is_sole_literal_div_open_container(container))
}

fn is_literal_div_close_element(element: &Element<'_>) -> bool {
    match element {
        Element::Text(text) => text.eq_ignore_ascii_case("[[/div]]"),
        _ => false,
    }
}

fn repair_wikidot_inline_div_eref_and_bib<'t>(elements: &mut Vec<Element<'t>>) {
    let mut index = 0;
    while index < elements.len() {
        // #2759 Case 2: [[div]][[eref m1]][[/div]] split across <p>[[div]]</p> + EquationReference + Text("[[/div]]")
        if matches!(elements.get(index + 1), Some(Element::EquationReference(_))) {
            let mut slot = Element::LineBreak;
            std::mem::swap(&mut slot, &mut elements[index]);
            match slot {
                Element::Container(mut container)
                    if is_sole_literal_div_open_container(&container) =>
                {
                    let mut take_end = index + 2;
                    while matches!(
                        elements.get(take_end),
                        Some(Element::Text(_) | Element::EquationReference(_))
                    ) {
                        take_end += 1;
                    }
                    let tail: Vec<_> = elements.drain(index + 1..take_end).collect();
                    container.elements_mut().extend(tail);
                    elements[index] = Element::Container(container);
                    index += 1;
                    continue;
                }
                other => {
                    elements[index] = other;
                }
            }
        }

        // #2762 Case 3a: <p>[[div]][[bibliography]]<br /></p> before <dl>
        if matches!(elements.get(index + 1), Some(Element::DefinitionList(_))) {
            let mut slot = Element::LineBreak;
            std::mem::swap(&mut slot, &mut elements[index]);
            match slot {
                Element::Container(container)
                    if container.ctype() == ContainerType::Paragraph
                        && matches!(
                            container.elements().last(),
                            Some(Element::LineBreak)
                        )
                        && paragraph_contains_literal_bibliography(
                            container.elements(),
                        ) =>
                {
                    elements.remove(index);
                    let children: Vec<_> = (*container).into();
                    let len = children.len();
                    elements.splice(index..index, children);
                    index += len;
                    continue;
                }
                other => {
                    elements[index] = other;
                }
            }
        }

        // #2762 Case 3b: </dl> followed by <span><br />[[/bibliography]]</span>
        if matches!(elements.get(index), Some(Element::DefinitionList(_)))
            && let Some(Element::Container(span)) = elements.get_mut(index + 1)
            && span.ctype() == ContainerType::Span
            && matches!(span.elements().first(), Some(Element::LineBreak))
            && span_starts_with_literal_bibliography_close(&span.elements()[1..])
        {
            span.elements_mut().remove(0);
            let span_el = elements.remove(index + 1);
            elements.insert(
                index + 1,
                Element::Container(Box::new(Container::new(
                    ContainerType::Paragraph,
                    vec![span_el],
                    AttributeMap::new(),
                ))),
            );
            index += 2;
            continue;
        }

        index += 1;
    }
}

fn paragraph_contains_literal_bibliography(elements: &[Element<'_>]) -> bool {
    let text: String = elements
        .iter()
        .filter_map(|el| match el {
            Element::Text(t) => Some(t.as_ref()),
            _ => None,
        })
        .collect();
    text.to_ascii_lowercase().contains("[[bibliography")
}

fn span_starts_with_literal_bibliography_close(elements: &[Element<'_>]) -> bool {
    let text: String = elements
        .iter()
        .filter_map(|el| match el {
            Element::Text(t) => Some(t.as_ref()),
            _ => None,
        })
        .collect();
    text.to_ascii_lowercase().starts_with("[[/bibliography")
}

fn remove_empty_inline_blocks(elements: &mut Vec<Element<'_>>) -> bool {
    let mut output = Vec::with_capacity(elements.len());
    let mut pending_hyphen = None;
    let mut removed_any = false;

    for mut element in elements.drain(..) {
        crate::work::record_work(1);
        if matches!(element, Element::FootnoteBlock { .. }) {
            removed_any = true;
            if pending_hyphen.is_none()
                && matches!(output.last(), Some(Element::Text(text)) if text.ends_with('-'))
            {
                pending_hyphen = output.pop();
            }
            continue;
        }

        if let Some(Element::Text(mut text)) = pending_hyphen.take() {
            let rest = match &element {
                Element::Text(next) => next.strip_prefix('-').map(str::to_owned),
                _ => None,
            };
            if let Some(rest) = rest {
                let mut value = text.to_string();
                value.pop();
                value.push('\u{2014}');
                text = Cow::Owned(value);
                element = Element::Text(Cow::Owned(rest));
            }
            output.push(Element::Text(text));
        }

        match &mut element {
            Element::Container(container) => {
                let ctype = container.ctype();
                if matches!(
                    ctype,
                    ContainerType::Bold
                        | ContainerType::Italics
                        | ContainerType::Underline
                        | ContainerType::Strikethrough
                        | ContainerType::Monospace
                        | ContainerType::Superscript
                        | ContainerType::Subscript
                        | ContainerType::Span
                        | ContainerType::Size
                ) {
                    let removed = remove_empty_inline_blocks(container.elements_mut());
                    removed_any |= removed;
                    if removed && container.elements().is_empty() {
                        match ctype {
                            ContainerType::Strikethrough => {
                                output.push(Element::Text(Cow::Borrowed(
                                    "\u{2014}\u{2014}",
                                )));
                                continue;
                            }
                            ContainerType::Span | ContainerType::Size
                                if container.attributes().get().contains_key("id") => {}
                            _ => continue,
                        }
                    }
                }
            }
            Element::Color(color) => {
                let ColorElement {
                    color,
                    background,
                    elements: children,
                    ..
                } = color.as_mut();
                let removed = remove_empty_inline_blocks(children);
                removed_any |= removed;
                if removed && children.is_empty() {
                    let pipe = if *background { "|" } else { "" };
                    output.push(Element::Text(Cow::Owned(format!("##{pipe}{color}|##"))));
                    continue;
                }
            }
            Element::Anchor {
                elements: children, ..
            } => {
                removed_any |= remove_empty_inline_blocks(children);
            }
            _ => {}
        }
        output.push(element);
    }

    *elements = output;
    removed_any
}

fn needs_footnote_block_hoist(elements: &[Element<'_>]) -> bool {
    let mut stack: Vec<&[Element<'_>]> = vec![elements];
    while let Some(elements) = stack.pop() {
        crate::work::record_work(1);
        for element in elements {
            crate::work::record_work(1);
            match element {
                Element::Container(container)
                    if hoistable_line_container(container.ctype()) =>
                {
                    if container
                        .elements()
                        .iter()
                        .any(|child| matches!(child, Element::FootnoteBlock { .. }))
                    {
                        return true;
                    }
                    stack.push(container.elements());
                }
                Element::List {
                    items,
                    wikidot_explicit_block: false,
                    ..
                } => {
                    for item in items.iter() {
                        crate::work::record_work(1);
                        let ListItem::Elements { elements, .. } = item else {
                            continue;
                        };
                        if elements
                            .iter()
                            .any(|child| matches!(child, Element::FootnoteBlock { .. }))
                        {
                            return true;
                        }
                        stack.push(elements);
                    }
                }
                Element::Container(container) => stack.push(container.elements()),
                Element::Anchor { elements, .. } => stack.push(elements),
                Element::Color(color) => {
                    let ColorElement { elements, .. } = color.as_ref();
                    stack.push(elements)
                }
                Element::Collapsible(collapsible) => stack.push(&collapsible.elements),
                Element::Include(include) => stack.push(&include.elements),
                Element::List { items, .. } => {
                    for item in items.iter() {
                        crate::work::record_work(1);
                        match item {
                            ListItem::Elements { elements, .. } => stack.push(elements),
                            ListItem::SubList { element } => {
                                stack.push(std::slice::from_ref(element.as_ref()))
                            }
                        }
                    }
                }
                Element::WikidotBlockFrame(frame) => stack.push(&frame.children),
                _ => {}
            }
        }
    }
    false
}

/// Live Wikidot hoists a `[[footnoteblock]]` out of the line container it
/// was authored in: a native list splits around it (same-depth remainder items
/// become a second list after the footer), and a blockquote, header or
/// definition list keeps only the content before the footer.
fn hoist_wikidot_footnote_blocks(elements: &mut Vec<Element<'_>>) {
    let taken = std::mem::take(elements);
    *elements = hoist_block_sequence(taken);
}

fn hoist_block_sequence<'t>(elements: Vec<Element<'t>>) -> Vec<Element<'t>> {
    let mut output = Vec::with_capacity(elements.len());
    for element in elements {
        crate::work::record_work(1);
        match element {
            Element::Container(mut container)
                if hoistable_line_container(container.ctype()) =>
            {
                let children =
                    hoist_block_sequence(std::mem::take(container.elements_mut()));
                let mut children = children;
                let footer_position = children
                    .iter()
                    .position(|element| matches!(element, Element::FootnoteBlock { .. }));
                let Some(footer_position) = footer_position else {
                    *container.elements_mut() = children;
                    output.push(Element::Container(container));
                    continue;
                };

                let after = children.split_off(footer_position + 1);
                let footer = children
                    .pop()
                    .expect("footnote block position is the final element");
                let suffix_inline = matches!(
                    &footer,
                    Element::FootnoteBlock {
                        wikidot_inline_suffix: true,
                        ..
                    }
                );
                trim_hoisted_before(&mut children);
                let ctype = container.ctype();
                let attributes = container.attributes().clone();
                *container.elements_mut() = children;
                if !(matches!(ctype, ContainerType::Header(heading) if !heading.has_toc)
                    && container.elements().is_empty())
                {
                    output.push(Element::Container(container));
                }
                output.push(footer);
                if suffix_inline {
                    output.extend(after);
                } else if !after.is_empty() {
                    output.push(Element::Container(Box::new(Container::new(
                        ctype, after, attributes,
                    ))));
                }
            }

            Element::List {
                ltype,
                attributes,
                items,
                wikidot_explicit_block,
                wikidot_marker_head_spawn,
                wikidot_unclosed,
            } => {
                let (list, hoisted) = hoist_list_footnote_block(
                    ltype,
                    attributes,
                    *items,
                    WikidotListFlags {
                        explicit_block: wikidot_explicit_block,
                        marker_head_spawn: wikidot_marker_head_spawn,
                        unclosed: wikidot_unclosed,
                    },
                );
                if let Some(list) = list {
                    output.push(list);
                }
                if let Some((footer, after)) = hoisted {
                    output.push(footer);
                    output.extend(after);
                }
            }

            other => output.push(hoist_nested_footnote_blocks(other)),
        }
    }
    output
}

fn hoistable_line_container(ctype: ContainerType) -> bool {
    matches!(ctype, ContainerType::Blockquote | ContainerType::Header(_))
}

fn hoist_nested_footnote_blocks<'t>(mut element: Element<'t>) -> Element<'t> {
    match &mut element {
        Element::Container(container) => {
            let children = hoist_block_sequence(std::mem::take(container.elements_mut()));
            *container.elements_mut() = children;
        }
        Element::Anchor { elements, .. } => {
            let children = hoist_block_sequence(std::mem::take(elements));
            **elements = children;
        }
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_mut();
            let children = hoist_block_sequence(std::mem::take(elements));
            *elements = children;
        }
        Element::Collapsible(collapsible) => {
            let children =
                hoist_block_sequence(std::mem::take(&mut collapsible.elements));
            collapsible.elements = children;
        }
        Element::Include(include) => {
            let children = hoist_block_sequence(std::mem::take(&mut include.elements));
            include.elements = children;
        }
        Element::WikidotBlockFrame(frame) => {
            let hoisted = hoist_block_sequence(std::mem::take(&mut frame.children));
            frame.children = hoisted;
        }
        _ => {}
    }
    element
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct WikidotListFlags {
    explicit_block: bool,
    marker_head_spawn: bool,
    unclosed: bool,
}

fn hoist_list_footnote_block<'t>(
    ltype: ListType,
    attributes: AttributeMap<'t>,
    mut items: Vec<ListItem<'t>>,
    flags: WikidotListFlags,
) -> (Option<Element<'t>>, Option<(Element<'t>, Vec<Element<'t>>)>) {
    let WikidotListFlags {
        explicit_block: wikidot_explicit_block,
        marker_head_spawn: wikidot_marker_head_spawn,
        unclosed: wikidot_unclosed,
    } = flags;
    let rebuild =
        |items: Vec<ListItem<'t>>, attributes: AttributeMap<'t>| Element::List {
            ltype,
            attributes,
            items: Box::new(items),
            wikidot_explicit_block,
            wikidot_marker_head_spawn,
            wikidot_unclosed,
        };

    if wikidot_explicit_block {
        return (Some(rebuild(items, attributes)), None);
    }

    let mut found = None;
    for (index, item) in items.iter_mut().enumerate() {
        crate::work::record_work(1);
        let ListItem::Elements { elements, .. } = item else {
            continue;
        };
        let Some(position) = elements
            .iter()
            .position(|element| matches!(element, Element::FootnoteBlock { .. }))
        else {
            continue;
        };

        let after = elements.split_off(position + 1);
        let footer = elements
            .pop()
            .expect("footnote block position is the final element");
        found = Some((index, footer, after));
        break;
    }

    let Some((index, footer, after)) = found else {
        return (Some(rebuild(items, attributes)), None);
    };

    let suffix_inline = matches!(
        &footer,
        Element::FootnoteBlock {
            wikidot_inline_suffix: true,
            ..
        }
    );
    let mut after_elements = Vec::new();
    if suffix_inline && !after.is_empty() {
        after_elements.push(Element::LineBreak);
        after_elements.extend(after);
    } else {
        after_elements.extend(after);
    }

    let remainder_items = items.split_off(index + 1);
    let current_item_empty = matches!(&items[index], ListItem::Elements { elements, .. } if elements.is_empty());
    if current_item_empty {
        items.pop();
    }

    let first_list = if items.is_empty() {
        None
    } else {
        Some(rebuild(items, attributes.clone()))
    };
    if !remainder_items.is_empty() {
        after_elements.push(rebuild(remainder_items, attributes));
    }

    (first_list, Some((footer, after_elements)))
}

fn trim_hoisted_before(elements: &mut Vec<Element<'_>>) {
    loop {
        match elements.last_mut() {
            Some(Element::LineBreak) => {
                elements.pop();
            }
            Some(Element::Text(text)) if text.chars().all(char::is_whitespace) => {
                elements.pop();
            }
            Some(Element::Text(text)) if text.ends_with([' ', '\t']) => {
                let trimmed = text.trim_end_matches([' ', '\t']).to_owned();
                *text = Cow::Owned(trimmed);
                break;
            }
            Some(Element::Container(container))
                if container.ctype() == ContainerType::Paragraph =>
            {
                trim_hoisted_before(container.elements_mut());
                if container.elements().is_empty() {
                    elements.pop();
                }
                break;
            }
            _ => break,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FootnoteInlineScopeKind {
    Span,
    Size,
}

impl FootnoteInlineScopeKind {
    fn is_open<'t>(self, element: &Element<'t>) -> bool {
        matches!(
            (self, element),
            (
                FootnoteInlineScopeKind::Span,
                Element::Partial(PartialElement::InlineSpanOpen(..)),
            ) | (
                FootnoteInlineScopeKind::Size,
                Element::Partial(PartialElement::InlineSizeOpen(..)),
            )
        )
    }

    fn is_close<'t>(self, element: &Element<'t>) -> bool {
        matches!(
            (self, element),
            (
                FootnoteInlineScopeKind::Span,
                Element::Partial(PartialElement::InlineSpanClose(_)),
            ) | (
                FootnoteInlineScopeKind::Size,
                Element::Partial(PartialElement::InlineSizeClose(_)),
            )
        )
    }

    fn close_element<'t>(self) -> Element<'t> {
        match self {
            FootnoteInlineScopeKind::Span => Element::Partial(
                PartialElement::InlineSpanClose(Box::new(Cow::Borrowed("[[/span]]"))),
            ),
            FootnoteInlineScopeKind::Size => Element::Partial(
                PartialElement::InlineSizeClose(Box::new(Cow::Borrowed("[[/size]]"))),
            ),
        }
    }
}

#[derive(Debug, Clone)]
enum FootnoteInlineScope<'t> {
    Span(AttributeMap<'t>),
    Size(Cow<'t, str>, Cow<'t, str>, Option<usize>),
}

impl<'t> FootnoteInlineScope<'t> {
    fn into_open_element(self) -> Element<'t> {
        match self {
            FootnoteInlineScope::Span(attributes) => {
                Element::Partial(PartialElement::InlineSpanOpen(
                    attributes,
                    Box::new(Cow::Borrowed("")),
                    false,
                ))
            }
            FootnoteInlineScope::Size(value, head, empty_raw_units) => {
                Element::Partial(PartialElement::InlineSizeOpen(Box::new((
                    value,
                    head,
                    empty_raw_units.and_then(|u| u32::try_from(u).ok()),
                ))))
            }
        }
    }
}

fn collect_unclosed_footnote_inline_scopes<'t>(
    elements: &[Element<'t>],
    footnote_idx: usize,
    unclosed: &mut Vec<(usize, FootnoteInlineScope<'t>)>,
    kind: FootnoteInlineScopeKind,
) {
    for element in elements {
        match element {
            Element::Partial(PartialElement::InlineSpanOpen(attrs, _, _))
                if kind == FootnoteInlineScopeKind::Span =>
            {
                unclosed.push((footnote_idx, FootnoteInlineScope::Span(attrs.clone())));
            }
            Element::Partial(PartialElement::InlineSizeOpen(data))
                if kind == FootnoteInlineScopeKind::Size =>
            {
                let (value, head, empty_raw_units) = data.as_ref();
                let value = value.clone();
                let head = head.clone();
                let empty_raw_units = empty_raw_units.map(|u| u as usize);
                unclosed.push((
                    footnote_idx,
                    FootnoteInlineScope::Size(value, head, empty_raw_units),
                ));
            }
            partial if kind.is_close(partial) => {
                if unclosed.last().is_some_and(|(idx, _)| *idx == footnote_idx) {
                    unclosed.pop();
                }
            }
            Element::Container(container) => {
                collect_unclosed_footnote_inline_scopes(
                    container.elements(),
                    footnote_idx,
                    unclosed,
                    kind,
                );
            }
            _ => {}
        }
    }
}

fn find_first_unmatched_inline_close_in_slice(
    elements: &[Element<'_>],
    local_open_depth: &mut usize,
    kind: FootnoteInlineScopeKind,
) -> Option<usize> {
    for (idx, element) in elements.iter().enumerate() {
        if kind.is_open(element) {
            *local_open_depth += 1;
        } else if kind.is_close(element) {
            if *local_open_depth > 0 {
                *local_open_depth -= 1;
            } else {
                return Some(idx);
            }
        }
    }
    None
}

fn element_contains_footnoteblock(element: &Element<'_>) -> bool {
    match element {
        Element::FootnoteBlock { .. } => true,
        Element::Container(container) => container
            .elements()
            .iter()
            .any(element_contains_footnoteblock),
        Element::List { items, .. } => items.iter().any(|item| match item {
            ListItem::Elements { elements, .. } => {
                elements.iter().any(element_contains_footnoteblock)
            }
            ListItem::SubList { element } => element_contains_footnoteblock(element),
        }),
        Element::Table(table) => table.rows.iter().any(|row| {
            row.cells
                .iter()
                .any(|cell| cell.elements.iter().any(element_contains_footnoteblock))
        }),
        Element::Anchor { elements, .. } => {
            elements.iter().any(element_contains_footnoteblock)
        }
        Element::Collapsible(collapsible) => collapsible
            .elements
            .iter()
            .any(element_contains_footnoteblock),
        Element::TabView(tabs) => tabs
            .iter()
            .any(|tab| tab.elements().iter().any(element_contains_footnoteblock)),
        _ => false,
    }
}

/// Pair unclosed inline-scope openers inside footnotes with trailing unmatched
/// closers appearing after `[[footnoteblock]]`, mirroring live Wikidot where
/// `Footnoteblock` splices footnote bodies before inline scopes run.
fn resolve_wikidot_footnote_trailing_inline_scopes<'t>(
    elements: &mut Vec<Element<'t>>,
    footnotes: &mut [Vec<Element<'t>>],
    kind: FootnoteInlineScopeKind,
) {
    let mut unclosed = Vec::new();
    for (idx, footnote) in footnotes.iter().enumerate() {
        collect_unclosed_footnote_inline_scopes(footnote, idx, &mut unclosed, kind);
    }
    if unclosed.is_empty() {
        return;
    }
    let Some(fnb_idx) = elements.iter().position(element_contains_footnoteblock) else {
        return;
    };

    let mut local_open_depth = 0usize;
    let mut idx = fnb_idx + 1;
    while idx < elements.len() && !unclosed.is_empty() {
        if kind.is_open(&elements[idx]) {
            local_open_depth += 1;
            idx += 1;
            continue;
        }
        if kind.is_close(&elements[idx]) {
            if local_open_depth > 0 {
                local_open_depth -= 1;
                idx += 1;
                continue;
            }
            let (footnote_idx, scope) = unclosed.pop().unwrap();
            footnotes[footnote_idx].push(kind.close_element());
            if idx == fnb_idx + 1 {
                elements.remove(idx);
            } else {
                elements.insert(fnb_idx + 1, scope.into_open_element());
                idx += 2;
            }
            continue;
        }
        if let Element::Container(container) = &mut elements[idx]
            && container.ctype() == ContainerType::Paragraph
            && let Some(close_pos) = find_first_unmatched_inline_close_in_slice(
                container.elements(),
                &mut local_open_depth,
                kind,
            )
        {
            let (footnote_idx, scope) = unclosed.pop().unwrap();
            footnotes[footnote_idx].push(kind.close_element());
            if idx == fnb_idx + 1 && close_pos == 0 {
                container.elements_mut().remove(0);
                if container.elements().is_empty() {
                    elements.remove(idx);
                    continue;
                }
            } else if idx == fnb_idx + 1 {
                container
                    .elements_mut()
                    .insert(0, scope.into_open_element());
            } else {
                elements.insert(fnb_idx + 1, scope.into_open_element());
                idx += 1;
            }
            continue;
        }
        idx += 1;
    }
}

pub(crate) fn resolve_wikidot_footnote_trailing_spans<'t>(
    elements: &mut Vec<Element<'t>>,
    footnotes: &mut [Vec<Element<'t>>],
) {
    resolve_wikidot_footnote_trailing_inline_scopes(
        elements,
        footnotes,
        FootnoteInlineScopeKind::Span,
    );
}

pub(crate) fn resolve_wikidot_footnote_trailing_sizes<'t>(
    elements: &mut Vec<Element<'t>>,
    footnotes: &mut [Vec<Element<'t>>],
) {
    resolve_wikidot_footnote_trailing_inline_scopes(
        elements,
        footnotes,
        FootnoteInlineScopeKind::Size,
    );
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::*;

    #[test]
    fn explicit_block_normalization_handles_deep_container_trees_iteratively() {
        const DEPTH: usize = 2_048;

        let paragraph = Container::new(
            ContainerType::Paragraph,
            vec![
                Element::Text(Cow::Borrowed("before")),
                Element::FootnoteBlock {
                    title: None,
                    hide: false,
                    wikidot_wrappers: Box::new(Vec::new()),
                    wikidot_inline_suffix: false,
                    wikidot_inline_prefix: false,
                    wikidot_tail_attached: false,
                    wikidot_head_attached: false,
                },
                Element::Text(Cow::Borrowed("after")),
            ],
            AttributeMap::new(),
        );
        let mut elements = vec![Element::Container(Box::new(paragraph))];
        for _ in 0..DEPTH {
            elements = vec![Element::Container(Box::new(Container::new(
                ContainerType::Div,
                elements,
                AttributeMap::new(),
            )))];
        }

        normalize_wikidot_blocks(&mut elements, false);

        for _ in 0..DEPTH {
            let element = elements.pop().expect("nested div");
            assert!(matches!(element, Element::Container(_)));
            let container = crate::test::take_container(element).expect("container");
            assert_eq!(container.ctype(), ContainerType::Div);
            elements = container.into();
        }
        assert_eq!(elements.len(), 3);
        assert!(matches!(elements[0], Element::Container(_)));
        assert!(matches!(elements[1], Element::FootnoteBlock { .. }));
        assert!(matches!(elements[2], Element::Container(_)));
    }

    fn deep_footnote_shape(depth: usize) -> Vec<Element<'static>> {
        let paragraph = Container::new(
            ContainerType::Paragraph,
            vec![
                Element::Text(Cow::Borrowed("before")),
                Element::FootnoteBlock {
                    title: None,
                    hide: false,
                    wikidot_wrappers: Box::new(Vec::new()),
                    wikidot_inline_suffix: false,
                    wikidot_inline_prefix: false,
                    wikidot_tail_attached: false,
                    wikidot_head_attached: false,
                },
                Element::Text(Cow::Borrowed("after")),
            ],
            AttributeMap::new(),
        );
        let mut elements = vec![Element::Container(Box::new(paragraph))];
        for _ in 0..depth {
            elements = vec![Element::Container(Box::new(Container::new(
                ContainerType::Div,
                elements,
                AttributeMap::new(),
            )))];
        }
        elements
    }

    #[test]
    fn footnote_normalization_preserves_exact_deep_tree() {
        const DEPTH: usize = 32;

        let mut elements = deep_footnote_shape(DEPTH);
        let mut expected = vec![
            Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                vec![Element::Text(Cow::Borrowed("before"))],
                AttributeMap::new(),
            ))),
            Element::FootnoteBlock {
                title: None,
                hide: false,
                wikidot_wrappers: Box::new(Vec::new()),
                wikidot_inline_suffix: false,
                wikidot_inline_prefix: false,
                wikidot_tail_attached: false,
                wikidot_head_attached: false,
            },
            Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                vec![Element::Text(Cow::Borrowed("after"))],
                AttributeMap::new(),
            ))),
        ];
        for _ in 0..DEPTH {
            expected = vec![Element::Container(Box::new(Container::new(
                ContainerType::Div,
                expected,
                AttributeMap::new(),
            )))];
        }

        normalize_wikidot_blocks(&mut elements, false);

        assert_eq!(elements, expected);
    }

    #[test]
    fn footnote_normalization_deep_tree_is_linear() {
        const DEPTH: usize = 2_048;

        let mut elements = deep_footnote_shape(DEPTH);
        crate::reset_work();
        crate::work::observe_input(DEPTH);
        normalize_wikidot_blocks(&mut elements, false);
        for _ in 0..DEPTH {
            let element = elements.pop().expect("nested div");
            assert!(matches!(element, Element::Container(_)));
            let container = crate::test::take_container(element).expect("container");
            assert_eq!(container.ctype(), ContainerType::Div);
            elements = container.into();
        }
        assert_eq!(elements.len(), 3);
        assert!(matches!(elements[0], Element::Container(_)));
        assert!(matches!(elements[1], Element::FootnoteBlock { .. }));
        assert!(matches!(elements[2], Element::Container(_)));
        assert!(
            crate::work_within_linear_bound(256, 4096),
            "work {} exceeded linear bound for {} input bytes",
            crate::work_units(),
            crate::input_bytes(),
        );
    }

    /// Live pin: https://sandbox-for-codex.wikidot.com/n10-en-triage-20261208-120156-5cf1a104
    /// (rev 0 / revision_id=1548880178, case n10_20_span_unclosed_in_footnote; #2475).
    #[test]
    fn wikidot_unclosed_span_in_footnote_pairs_with_trailing_close_after_footnoteblock() {
        let render = |source: &str| {
            let mut text = source.to_owned();
            let page_info = crate::data::PageInfo::dummy();
            let settings = crate::settings::WikitextSettings::from_mode(
                crate::settings::WikitextMode::Page,
                crate::layout::Layout::Wikidot,
            );
            use crate::render::Render;
            crate::preprocess(&mut text);
            let tokens = crate::tokenize(&text);
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body
        };

        let exact = render(
            "[[span class=\"a\"]][[footnote]][[span class=\"b\"]]note[[/footnote]][[/span]]\n[[footnoteblock]]\n[[/span]]",
        );
        assert!(exact.contains("<span class=\"b\">note</span>"), "{exact}");
        assert!(!exact.contains("[[/span]]"), "{exact}");

        let no_trailing = render(
            "[[span class=\"a\"]][[footnote]][[span class=\"b\"]]note[[/footnote]][[/span]]\n[[footnoteblock]]",
        );
        assert!(
            no_trailing.contains("[[span class=&quot;b&quot;]]note"),
            "{no_trailing}"
        );

        let text_after_fnb = render(
            "[[span class=\"a\"]][[footnote]][[span class=\"b\"]]note[[/footnote]][[/span]]\n[[footnoteblock]]\nafter[[/span]]",
        );
        assert!(
            text_after_fnb.contains("<span class=\"b\">note</span>")
                && text_after_fnb.contains("<p><span class=\"b\">after</span></p>"),
            "{text_after_fnb}"
        );

        let no_fnb = render(
            "[[span class=\"a\"]][[footnote]][[span class=\"b\"]]note[[/footnote]][[/span]]\n[[/span]]",
        );
        assert!(
            no_fnb.contains("[[/span]]</p>")
                && no_fnb.contains("[[span class=&quot;b&quot;]]note"),
            "{no_fnb}"
        );
    }

    /// Refcorr102 (`c01`/`c02`): `[[footnoteblock]]` inside `[[div]]` and intervening `[[=]]` blocks.
    #[test]
    fn wikidot_refcorr102_footnote_trailing_span_across_div_and_align() {
        let render = |source: &str| {
            let mut text = source.to_owned();
            let page_info = crate::data::PageInfo::dummy();
            let settings = crate::settings::WikitextSettings::from_mode(
                crate::settings::WikitextMode::Page,
                crate::layout::Layout::Wikidot,
            );
            use crate::render::Render;
            crate::preprocess(&mut text);
            let tokens = crate::tokenize(&text);
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body
        };
        for source in [
            "[[div]]\n[[footnoteblock]]\n[[/div]]\n\n[[=]]\nA\n[[/=]]\n\n[[=]]\n> B\n[[/=]]\n\nx[[footnote]][[span]]f[[/footnote]]\n[[/span]]",
            "[[footnoteblock]]\n\n[[=]]\nA\n[[/=]]\n\n[[=]]\n> B\n[[/=]]\n\nx[[footnote]][[span]]f[[/footnote]]\n[[/span]]",
        ] {
            let html = render(source);
            assert!(html.contains("1</a>. <span>f</span>"), "{html}");
            assert!(html.contains("<p><span>A</span></p>"), "{html}");
            assert!(
                html.contains("<blockquote><p><span>B</span></p></blockquote>"),
                "{html}"
            );
            assert!(html.contains("<p><span>x<sup"), "{html}");
            assert!(!html.contains("[[/span]]"), "{html}");
        }
    }

    #[test]
    fn wikidot_standalone_footnoteblock_before_table_omits_break() {
        let render = |source: &str| {
            let mut text = source.to_string();
            let page_info = crate::data::PageInfo::dummy();
            let settings = crate::settings::WikitextSettings::from_mode(
                crate::settings::WikitextMode::Page,
                crate::layout::Layout::Wikidot,
            );
            use crate::render::Render;
            crate::preprocess_for_layout(&mut text, settings.layout);
            let tokens = crate::tokenize(&text);
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body
        };
        for source in [
            "a[[footnote]]f[[/footnote]]\n\n[[footnoteblock]]\n|| b ||",
            "|| a[[footnote]]f[[/footnote]] ||\n[[footnoteblock]]\n|| b ||",
        ] {
            let html = render(source);
            assert!(
                html.contains("</div><table class=\"wiki-content-table\">"),
                "standalone footnoteblock before table should omit break: {html}"
            );
        }
        let inline_split =
            render("|| a[[footnote]]f[[/footnote]] || [[footnoteblock]] ||");
        assert!(
            inline_split.contains("</div><br />\n||")
                && !inline_split.contains("<br />\n<br />"),
            "table-split footnoteblock before literal || should emit one break: {inline_split}"
        );
    }
}

#[cfg(test)]
mod targeted_footnote_helpers_tests {
    use super::*;
    use crate::data::PageRef;
    use crate::tree::{
        AttributeMap, CollapsibleElement, Container, ContainerType, Element,
        IncludeElement, ListItem, ListType, TabViewItem, WikidotBlockFrameElement,
    };

    fn container(
        ctype: ContainerType,
        elements: Vec<Element<'static>>,
    ) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ctype,
            elements,
            AttributeMap::new(),
        )))
    }

    fn paragraph(elements: Vec<Element<'static>>) -> Element<'static> {
        container(ContainerType::Paragraph, elements)
    }

    fn footnote_block() -> Element<'static> {
        Element::FootnoteBlock {
            title: None,
            hide: false,
            wikidot_wrappers: Box::new(Vec::new()),
            wikidot_inline_suffix: false,
            wikidot_inline_prefix: false,
            wikidot_tail_attached: false,
            wikidot_head_attached: false,
        }
    }

    fn list(items: Vec<ListItem<'static>>, explicit: bool) -> Element<'static> {
        Element::List {
            ltype: ListType::Bullet,
            items: Box::new(items),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: explicit,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }
    }

    fn item(elements: Vec<Element<'static>>) -> ListItem<'static> {
        ListItem::Elements {
            elements: Box::new(elements),
            attributes: AttributeMap::new(),
        }
    }

    #[test]
    fn footnote_list_and_text_helpers_cover_edges() {
        let mut items = vec![item(Vec::new()), item(Vec::new())];
        assert!(!drop_empty_footnote_list_items(&mut items));
        let mut items = vec![item(Vec::new()), item(vec![Element::Text(cow!("x"))])];
        assert!(drop_empty_footnote_list_items(&mut items));
        assert_eq!(items.len(), 1);

        let mut elements = vec![
            Element::Text(cow!("plain")),
            list(vec![item(vec![Element::Text(cow!("x"))])], false),
        ];
        assert_eq!(take_wrapped_list(&mut elements), None);
        let mut elements = vec![
            Element::Text(cow!("> ")),
            list(vec![item(vec![Element::Text(cow!("x"))])], false),
        ];
        assert!(take_wrapped_list(&mut elements).is_some());
        let mut elements =
            vec![Element::Text(cow!("> ")), Element::Text(cow!("not list"))];
        assert_eq!(take_wrapped_list(&mut elements), None);
        let mut elements = vec![Element::Partial(PartialElement::ListItem(
            ListItem::Elements {
                elements: Box::new(vec![Element::Text(cow!("x"))]),
                attributes: AttributeMap::new(),
            },
        ))];
        assert_eq!(take_wrapped_list(&mut elements), None);

        let previous = list(vec![item(vec![Element::Text(cow!("keep"))])], true);
        let mut elements = vec![
            previous,
            list(vec![item(vec![Element::Text(cow!(">"))])], false),
        ];
        assert!(merge_trailing_one_item_list(&mut elements));
        let _ = &mut elements;

        let mut elements = vec![Element::Text(cow!("x\n"))];
        strip_one_trailing_newline(&mut elements, 0);
        let mut elements = vec![Element::Text(cow!("plain"))];
        strip_one_trailing_newline(&mut elements, 0);
        assert_eq!(elements, vec![Element::Text(cow!("plain"))]);
        let mut elements = vec![Element::Text(cow!("\n"))];
        strip_one_trailing_newline(&mut elements, 0);
        assert!(elements.is_empty());
        let mut elements = vec![Element::LineBreak];
        strip_one_trailing_newline(&mut elements, 0);

        assert_eq!(delimiter_markers(ContainerType::Bold), Some(("**", "**")));
        assert_eq!(
            delimiter_markers(ContainerType::Italics),
            Some(("//", "//"))
        );
        assert_eq!(
            delimiter_markers(ContainerType::Underline),
            Some(("__", "__"))
        );
        assert_eq!(
            delimiter_markers(ContainerType::Superscript),
            Some(("^^", "^^"))
        );
        assert_eq!(
            delimiter_markers(ContainerType::Subscript),
            Some((",,", ",,"))
        );
        assert_eq!(
            delimiter_markers(ContainerType::Strikethrough),
            Some(("--", "--"))
        );
        assert_eq!(
            delimiter_markers(ContainerType::Monospace),
            Some(("{{", "}}"))
        );
        assert_eq!(delimiter_markers(ContainerType::Paragraph), None);
        assert!(is_literal_div_close_element(&Element::Text(cow!(
            "[[/div]]"
        ))));
        assert!(!is_literal_div_close_element(&Element::LineBreak));

        let mut elements = vec![
            paragraph(vec![Element::Text(cow!("x"))]),
            Element::Text(cow!("tail")),
        ];
        merge_wikidot_split_inline_marker_paragraphs(&mut elements);
        let mut elements = vec![
            paragraph(vec![Element::Text(cow!("—"))]),
            Element::Text(cow!("tail")),
        ];
        merge_wikidot_split_inline_marker_paragraphs(&mut elements);
        let mut elements = vec![
            paragraph(vec![Element::Text(cow!("—"))]),
            Element::LineBreak,
        ];
        merge_wikidot_split_inline_marker_paragraphs(&mut elements);

        let mut elements = vec![
            Element::Text(cow!("x\n[[div]][[/div]]\ny")),
            Element::LineBreak,
        ];
        restore_wikidot_literal_div_line_breaks(&mut elements);
        let mut elements = vec![
            Element::LineBreak,
            Element::Text(cow!("\n[[div]][[/div]]\n")),
            Element::LineBreak,
        ];
        restore_wikidot_literal_div_line_breaks(&mut elements);
    }

    #[test]
    fn blank_span_and_hoist_helpers_cover_shapes() {
        let mut marker_attrs = AttributeMap::new();
        marker_attrs.insert_raw(
            cow!(crate::tree::WIKIDOT_FOOTNOTE_BLANK_SPAN_MARKER),
            cow!(""),
        );
        let mut id_attrs = marker_attrs.clone();
        id_attrs.insert("id", cow!("x"));
        let mut paragraph_elements = vec![
            Element::Container(Box::new(Container::new(
                ContainerType::Span,
                Vec::new(),
                marker_attrs.clone(),
            ))),
            Element::Container(Box::new(Container::new(
                ContainerType::Span,
                Vec::new(),
                id_attrs,
            ))),
        ];
        let mut elements = vec![paragraph(std::mem::take(&mut paragraph_elements))];
        repair_wikidot_blank_footnote_spans(&mut elements);
        let mut elements = vec![
            Element::Container(Box::new(Container::new(
                ContainerType::Span,
                Vec::new(),
                marker_attrs,
            ))),
            Element::Text(cow!("x")),
        ];
        repair_wikidot_blank_footnote_spans(&mut elements);

        let mut elements = vec![Element::LineBreak];
        trim_hoisted_before(&mut elements);
        assert!(elements.is_empty());
        let mut elements = vec![paragraph(Vec::new())];
        trim_hoisted_before(&mut elements);
        assert!(elements.is_empty());
        let mut elements = vec![Element::Text(cow!("  "))];
        trim_hoisted_before(&mut elements);
        assert!(elements.is_empty());
        let mut elements = vec![Element::Text(cow!("x"))];
        trim_hoisted_before(&mut elements);
        assert_eq!(elements, vec![Element::Text(cow!("x"))]);
        let mut elements = vec![Element::Text(cow!("x "))];
        trim_hoisted_before(&mut elements);
        assert_eq!(elements, vec![Element::Text(cow!("x"))]);
        let mut elements = vec![
            paragraph(vec![Element::Text(cow!(" x "))]),
            Element::Text(cow!("head")),
        ];
        trim_hoisted_before(&mut elements);
        let mut elements = vec![paragraph(vec![Element::Text(cow!(" "))])];
        trim_hoisted_before(&mut elements);
        assert!(elements.is_empty());

        assert!(element_contains_footnoteblock(&footnote_block()));
        assert!(element_contains_footnoteblock(&list(
            vec![ListItem::SubList {
                element: Box::new(footnote_block()),
            }],
            false,
        )));
        assert!(element_contains_footnoteblock(&Element::Anchor {
            elements: Box::new(vec![footnote_block()]),
            attributes: AttributeMap::new(),
            target: None,
        }));
        assert!(element_contains_footnoteblock(&Element::Collapsible(
            Box::new(CollapsibleElement {
                elements: vec![footnote_block()],
                unfolded_tail_start: None,
                wikidot_label_spans: Vec::new(),
                wikidot_bottom_label_spans: None,
                wikidot_block_open_elements: Vec::new(),
                attributes: AttributeMap::new(),
                start_open: false,
                show_text: None,
                hide_text: None,
                show_top: true,
                show_bottom: true,
            })
        )));
        assert!(element_contains_footnoteblock(&Element::TabView(vec![
            TabViewItem::Content(vec![footnote_block()]),
        ])));
        assert!(!element_contains_footnoteblock(&Element::LineBreak));

        let mut footnotes = vec![vec![Element::Partial(PartialElement::InlineSizeOpen(
            Box::new((cow!("[[size]]"), cow!("120%"), None)),
        ))]];
        let mut elements = vec![Element::Text(cow!("no footer"))];
        resolve_wikidot_footnote_trailing_inline_scopes(
            &mut elements,
            &mut footnotes,
            FootnoteInlineScopeKind::Size,
        );
    }

    #[test]
    fn dissolve_and_hoist_container_helpers_cover_shapes() {
        let mut marker_elements = vec![footnote_block()];
        let elements = vec![
            container(ContainerType::Bold, std::mem::take(&mut marker_elements)),
            container(ContainerType::Paragraph, vec![footnote_block()]),
            Element::Color(Box::new(ColorElement {
                color: cow!("red"),
                background: true,
                elements: vec![footnote_block()],
                attributes: AttributeMap::new(),
            })),
            Element::Color(Box::new(ColorElement {
                color: cow!("blue"),
                background: false,
                elements: vec![footnote_block()],
                attributes: AttributeMap::new(),
            })),
        ];
        let dissolved = dissolve_footnote_block_containers(elements);
        assert!(!dissolved.is_empty());
        let inactive = dissolve_footnote_block_containers(vec![Element::Text(cow!("x"))]);
        assert_eq!(inactive.len(), 1);
        let hoistable = || container(ContainerType::Blockquote, vec![footnote_block()]);
        assert!(!needs_footnote_block_hoist(&[Element::Text(cow!("x"))]));
        assert!(needs_footnote_block_hoist(&[hoistable()]));
        assert!(needs_footnote_block_hoist(&[container(
            ContainerType::Paragraph,
            vec![hoistable()],
        )]));
        assert!(!needs_footnote_block_hoist(&[container(
            ContainerType::Paragraph,
            vec![footnote_block()],
        )]));
        assert!(!needs_footnote_block_hoist(&[list(
            vec![ListItem::SubList {
                element: Box::new(footnote_block()),
            }],
            false,
        )]));
        assert!(needs_footnote_block_hoist(&[list(
            vec![item(vec![footnote_block()])],
            false,
        )]));
        assert!(needs_footnote_block_hoist(&[list(
            vec![item(vec![hoistable()])],
            true,
        )]));
        assert!(needs_footnote_block_hoist(&[list(
            vec![ListItem::SubList {
                element: Box::new(hoistable()),
            }],
            true,
        )]));
        assert!(needs_footnote_block_hoist(&[Element::Anchor {
            elements: Box::new(vec![hoistable()]),
            attributes: AttributeMap::new(),
            target: None,
        }]));
        assert!(needs_footnote_block_hoist(&[Element::Color(Box::new(
            ColorElement {
                color: cow!("red"),
                background: false,
                elements: vec![hoistable()],
                attributes: AttributeMap::new(),
            }
        ))]));
        assert!(needs_footnote_block_hoist(&[Element::Collapsible(
            Box::new(CollapsibleElement {
                elements: vec![hoistable()],
                unfolded_tail_start: None,
                wikidot_label_spans: Vec::new(),
                wikidot_bottom_label_spans: None,
                wikidot_block_open_elements: Vec::new(),
                attributes: AttributeMap::new(),
                start_open: false,
                show_text: None,
                hide_text: None,
                show_top: true,
                show_bottom: true,
            })
        )]));
        assert!(needs_footnote_block_hoist(&[Element::Include(Box::new(
            IncludeElement {
                paragraph_safe: true,
                variables: crate::tree::VariableMap::new(),
                location: PageRef::page_only("x"),
                elements: vec![hoistable()],
            }
        ))]));
        assert!(needs_footnote_block_hoist(&[Element::WikidotBlockFrame(
            Box::new(WikidotBlockFrameElement {
                attributes: AttributeMap::new(),
                children: vec![hoistable()],
                collapsible_link: None,
                omit_close: false,
                outer_close_eof: false,
            })
        )]));

        let _ = hoist_nested_footnote_blocks(Element::Anchor {
            elements: Box::new(vec![footnote_block()]),
            attributes: AttributeMap::new(),
            target: None,
        });
        let _ = hoist_nested_footnote_blocks(Element::Color(Box::new(ColorElement {
            color: cow!("red"),
            background: false,
            elements: vec![footnote_block()],
            attributes: AttributeMap::new(),
        })));
        let _ = hoist_nested_footnote_blocks(Element::Collapsible(Box::new(
            CollapsibleElement {
                elements: vec![footnote_block()],
                unfolded_tail_start: None,
                wikidot_label_spans: Vec::new(),
                wikidot_bottom_label_spans: None,
                wikidot_block_open_elements: Vec::new(),
                attributes: AttributeMap::new(),
                start_open: false,
                show_text: None,
                hide_text: None,
                show_top: true,
                show_bottom: true,
            },
        )));
        let _ =
            hoist_nested_footnote_blocks(Element::Include(Box::new(IncludeElement {
                paragraph_safe: true,
                variables: crate::tree::VariableMap::new(),
                location: PageRef::page_only("x"),
                elements: vec![footnote_block()],
            })));
        let _ = hoist_nested_footnote_blocks(Element::WikidotBlockFrame(Box::new(
            WikidotBlockFrameElement {
                attributes: AttributeMap::new(),
                children: vec![footnote_block()],
                collapsible_link: None,
                omit_close: false,
                outer_close_eof: false,
            },
        )));

        let flags = WikidotListFlags {
            explicit_block: false,
            marker_head_spawn: false,
            unclosed: false,
        };
        let (list_part, hoisted) = hoist_list_footnote_block(
            ListType::Bullet,
            AttributeMap::new(),
            vec![
                ListItem::SubList {
                    element: Box::new(Element::Text(cow!("sub"))),
                },
                item(vec![footnote_block(), Element::Text(cow!("after"))]),
            ],
            flags,
        );
        assert!(list_part.is_some());
        assert!(hoisted.is_some());

        let mut elements = vec![
            paragraph(vec![Element::Text(cow!("keep"))]),
            footnote_block(),
        ];
        let _ = hoist_block_sequence(std::mem::take(&mut elements));
        let mut list_elements =
            vec![list(vec![item(vec![Element::Text(cow!("x"))])], false)];
        hoist_wikidot_footnote_blocks(&mut list_elements);
        let mut remove_elements = vec![
            Element::Text(cow!("a-")),
            footnote_block(),
            Element::Text(cow!("-b")),
        ];
        remove_empty_inline_blocks(&mut remove_elements);
        assert!(
            remove_elements
                .iter()
                .any(|e| matches!(e, Element::Text(t) if t.contains('—')))
        );
    }

    fn footnote_block_with_flags(
        inline_prefix: bool,
        inline_suffix: bool,
        tail_attached: bool,
    ) -> Element<'static> {
        Element::FootnoteBlock {
            title: None,
            hide: false,
            wikidot_wrappers: Box::new(Vec::new()),
            wikidot_inline_suffix: inline_suffix,
            wikidot_inline_prefix: inline_prefix,
            wikidot_tail_attached: tail_attached,
            wikidot_head_attached: false,
        }
    }
    #[test]
    fn targeted_footnote_helpers_cover_remaining_shapes() {
        let mut id_attrs = AttributeMap::new();
        id_attrs.insert_raw(
            cow!(crate::tree::WIKIDOT_FOOTNOTE_BLANK_SPAN_MARKER),
            cow!(""),
        );
        id_attrs.insert("id", cow!("x"));
        let mut elements = vec![paragraph(vec![
            Element::Container(Box::new(Container::new(
                ContainerType::Span,
                Vec::new(),
                id_attrs.clone(),
            ))),
            Element::Container(Box::new(Container::new(
                ContainerType::Span,
                Vec::new(),
                id_attrs,
            ))),
        ])];
        repair_wikidot_blank_footnote_spans(&mut elements);

        let mut whitespace = vec![text!("  "), Element::Text(cow!(" x"))];
        trim_leading_inline_ws(&mut whitespace);
        assert_eq!(whitespace, vec![Element::Text(cow!("x"))]);

        let mut elements = vec![
            paragraph(vec![Element::Text(cow!("[[div]]"))]),
            footnote_block_with_flags(true, true, false),
            Element::Text(cow!("[[/div]]")),
        ];
        let mut contains = vec![true, true, false];
        normalize_block_sequence(&mut elements, &mut contains);
        assert!(elements.iter().any(
            |e| matches!(e, Element::Container(c) if c.ctype() == ContainerType::Div)
        ));

        let mut elements = vec![
            paragraph(vec![Element::Text(cow!("[[div]]"))]),
            Element::EquationReference(cow!("x")),
            Element::Text(cow!("[[/div]]")),
        ];
        repair_wikidot_inline_div_eref_and_bib(&mut elements);
        assert_eq!(elements.len(), 1);

        let mut elements = vec![
            paragraph(vec![Element::Text(cow!("plain"))]),
            Element::EquationReference(cow!("x")),
        ];
        repair_wikidot_inline_div_eref_and_bib(&mut elements);
        assert_eq!(elements.len(), 2);

        let mut paragraph_el = vec![paragraph(vec![Element::Text(cow!(" x "))])];
        trim_hoisted_before(&mut paragraph_el);
        assert_eq!(paragraph_el.len(), 1);
        let mut paragraph_el = vec![paragraph(vec![Element::Text(cow!("  "))])];
        trim_hoisted_before(&mut paragraph_el);
        assert!(paragraph_el.is_empty());
    }
}

#[cfg(test)]
mod targeted_footnote_core_tests {
    use super::*;
    use crate::tree::{AttributeMap, Container, ContainerType};

    fn footnote_block() -> Element<'static> {
        Element::FootnoteBlock {
            title: None,
            hide: false,
            wikidot_wrappers: Box::new(Vec::new()),
            wikidot_inline_suffix: false,
            wikidot_inline_prefix: false,
            wikidot_tail_attached: false,
            wikidot_head_attached: false,
        }
    }

    #[test]
    fn footnote_newline_strip_and_hoist_trim_edges() {
        let mut elements = vec![Element::Text(Cow::Borrowed("a\n"))];
        strip_one_trailing_newline(&mut elements, 0);
        assert!(matches!(
            &elements[0],
            Element::Text(text) if text.as_ref() == "a"
        ));
        let mut elements = vec![Element::Text(Cow::Borrowed("\n"))];
        strip_one_trailing_newline(&mut elements, 0);
        assert!(elements.is_empty());

        let mut elements = vec![Element::Text(Cow::Borrowed("x  "))];
        trim_hoisted_before(&mut elements);
        assert!(matches!(
            &elements[0],
            Element::Text(text) if text.as_ref() == "x"
        ));
        let mut elements = vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::Text(Cow::Borrowed("y  "))],
            AttributeMap::new(),
        )))];
        trim_hoisted_before(&mut elements);
        assert_eq!(elements.len(), 1);
    }

    #[test]
    fn remove_empty_inline_blocks_handles_hyphen_then_non_text() {
        let mut elements = vec![
            Element::Text(Cow::Borrowed("x-")),
            footnote_block(),
            Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                vec![Element::Text(Cow::Borrowed("body"))],
                AttributeMap::new(),
            ))),
        ];
        remove_empty_inline_blocks(&mut elements);
        assert_eq!(elements.len(), 2);
    }

    #[test]
    fn normalize_wikidot_blocks_recurses_into_wikidot_block_frame() {
        let mut elements = vec![Element::WikidotBlockFrame(Box::new(
            crate::tree::WikidotBlockFrameElement {
                attributes: AttributeMap::new(),
                children: vec![Element::Container(Box::new(Container::new(
                    ContainerType::Paragraph,
                    vec![footnote_block()],
                    AttributeMap::new(),
                )))],
                collapsible_link: None,
                omit_close: false,
                outer_close_eof: false,
            },
        ))];
        normalize_wikidot_blocks(&mut elements, false);
        assert!(matches!(
            elements.as_slice(),
            [Element::WikidotBlockFrame(frame)]
                if matches!(frame.children.as_slice(), [Element::FootnoteBlock { .. }])
        ));
    }

    #[test]
    fn heading_split_remnant_only_drops_for_reopened_identical_container() {
        use crate::tree::{Heading, HeadingLevel};

        fn container(
            ctype: ContainerType,
            elements: Vec<Element<'static>>,
        ) -> Element<'static> {
            Element::Container(Box::new(Container::new(
                ctype,
                elements,
                AttributeMap::new(),
            )))
        }
        fn header(elements: Vec<Element<'static>>) -> Element<'static> {
            container(
                ContainerType::Header(Heading {
                    level: HeadingLevel::One,
                    has_toc: true,
                }),
                elements,
            )
        }
        fn remnant(ctype: ContainerType) -> Element<'static> {
            container(ctype, vec![Element::LineBreak])
        }
        fn reopened_size_heading() -> Element<'static> {
            header(vec![container(
                ContainerType::Size,
                vec![Element::Text(Cow::Borrowed("Heading"))],
            )])
        }

        let cases: Vec<(Vec<Element<'static>>, usize)> = vec![
            (
                vec![remnant(ContainerType::Size), reopened_size_heading()],
                1,
            ),
            (
                vec![Element::Text(Cow::Borrowed("x")), reopened_size_heading()],
                2,
            ),
            (
                vec![
                    container(ContainerType::Paragraph, vec![Element::LineBreak]),
                    reopened_size_heading(),
                ],
                2,
            ),
            (
                vec![
                    container(
                        ContainerType::Size,
                        vec![Element::Text(Cow::Borrowed("x"))],
                    ),
                    reopened_size_heading(),
                ],
                2,
            ),
            (
                vec![
                    remnant(ContainerType::Size),
                    Element::Text(Cow::Borrowed("x")),
                ],
                2,
            ),
            (
                vec![
                    remnant(ContainerType::Size),
                    container(
                        ContainerType::Paragraph,
                        vec![Element::Text(Cow::Borrowed("x"))],
                    ),
                ],
                2,
            ),
            (
                vec![
                    remnant(ContainerType::Size),
                    header(vec![Element::Text(Cow::Borrowed("Heading"))]),
                ],
                2,
            ),
            (
                vec![remnant(ContainerType::Span), reopened_size_heading()],
                2,
            ),
        ];

        for (mut elements, expected_len) in cases {
            drop_footnote_heading_split_remnants(&mut elements);
            assert_eq!(elements.len(), expected_len);
        }
    }

    #[test]
    fn footnote_list_lifting_keeps_sublists_and_requires_a_trailing_wrapped_list() {
        let nested = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(Vec::new()),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let mut items = vec![ListItem::SubList {
            element: Box::new(nested),
        }];
        assert!(!lift_footnote_list_items(&mut items));
        assert!(matches!(items.as_slice(), [ListItem::SubList { .. }]));

        let wrapped = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(Vec::new()),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let mut elements = vec![
            Element::Text(Cow::Borrowed("> ")),
            wrapped,
            Element::Text(Cow::Borrowed("trailing text")),
        ];
        assert!(take_wrapped_list(&mut elements).is_none());
        assert_eq!(elements.len(), 3);
    }

    #[test]
    fn literal_div_repairs_cover_code_closers_and_attributed_open_paragraphs() {
        let mut elements = vec![
            Element::Code(Box::default()),
            Element::LineBreak,
            Element::Text(Cow::Borrowed("[[/div]]")),
        ];
        repair_wikidot_literal_real_div_geometry(&mut elements);
        assert!(matches!(&elements[1], Element::Text(text) if text == "\n\n"));

        let open = Container::new(
            ContainerType::Paragraph,
            vec![Element::Text(Cow::Borrowed("[[DIV]]"))],
            AttributeMap::new(),
        );
        assert!(is_sole_literal_div_open_container(&open));
        let mixed = Container::new(
            ContainerType::Paragraph,
            vec![Element::Text(Cow::Borrowed("[[div]]")), Element::LineBreak],
            AttributeMap::new(),
        );
        assert!(!is_sole_literal_div_open_container(&mixed));

        let mut attributes = AttributeMap::new();
        attributes.insert("id", Cow::Borrowed("opening"));
        let attributed = Container::new(
            ContainerType::Paragraph,
            vec![Element::Text(Cow::Borrowed("[[div]]"))],
            attributes,
        );
        assert!(!is_sole_literal_div_open_container(&attributed));
    }

    #[test]
    fn empty_inline_cleanup_preserves_an_id_span_and_hoisting_keeps_non_footer_blocks() {
        let mut attributes = AttributeMap::new();
        attributes.insert("id", Cow::Borrowed("kept"));
        let mut elements = vec![Element::Container(Box::new(Container::new(
            ContainerType::Span,
            vec![footnote_block()],
            attributes,
        )))];
        assert!(remove_empty_inline_blocks(&mut elements));
        assert!(matches!(
            elements.as_slice(),
            [Element::Container(container)]
                if container.ctype() == ContainerType::Span && container.elements().is_empty()
        ));

        let blockquote = Element::Container(Box::new(Container::new(
            ContainerType::Blockquote,
            vec![Element::Text(Cow::Borrowed("kept"))],
            AttributeMap::new(),
        )));
        let hoisted = hoist_block_sequence(vec![blockquote.clone()]);
        assert_eq!(hoisted, vec![blockquote]);
    }

    #[test]
    fn empty_footnote_lists_recurse_through_sublists_and_check_blank_shapes() {
        let emptying_sublist = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![footnote_block()]),
                attributes: AttributeMap::new(),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let mut marker_items = vec![ListItem::SubList {
            element: Box::new(emptying_sublist),
        }];
        assert!(!strip_footnote_block_list_items(&mut marker_items, false));
        assert!(matches!(
            marker_items.as_slice(),
            [ListItem::SubList { element }]
                if matches!(element.as_ref(), Element::List { items, .. } if items.is_empty())
        ));
        let mut non_list_sublist = vec![ListItem::SubList {
            element: Box::new(footnote_block()),
        }];
        assert!(!strip_footnote_block_list_items(
            &mut non_list_sublist,
            false
        ));

        let nested_explicit = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![footnote_block()]),
                attributes: AttributeMap::new(),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let mut items = vec![ListItem::SubList {
            element: Box::new(nested_explicit),
        }];
        assert!(drop_footnote_block_list(&mut items));
        assert!(items.is_empty());

        let paragraph = Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::Text(Cow::Borrowed(" ")), Element::LineBreak],
            AttributeMap::new(),
        )));
        assert!(wikidot_blank_element(&paragraph));
        assert!(wikidot_blank_element(&Element::LineBreak));
        assert!(!wikidot_blank_element(&footnote_block()));
    }
}

/// With no footnotes collected on the page, a `[[footnoteblock]]` inside a
/// list item renders nothing in live Wikidot, and the block takes its item
/// with it: an item left with only breaks and whitespace disappears, and a
/// list whose items all disappear is removed as well, leaving whatever
/// surrounded the list (including a following line break) untouched. An
/// item that also carries real content keeps that content, with the block
/// and one adjacent break removed. Measured shapes: the well-formed
/// `li/fnb` gap family (a lone block item under `[[ul]]` renders as a bare
/// `<br />` after the list dissolves); the same block in a second item
/// removes only that item; an item holding text plus the block keeps the
/// text. Authored empty items carry no block and are never touched, and
/// marker (star) lists are never dissolved: their items stay.
pub(crate) fn drop_wikidot_empty_footnote_block_list_items<'t>(
    elements: &mut Vec<Element<'t>>,
) {
    strip_empty_footnote_block_lists(elements);
}

/// Walks a block sequence, dissolving lists emptied by
/// `drop_footnote_block_list`. Returns true when this pass removed a list
/// from the sequence.
fn strip_empty_footnote_block_lists<'t>(elements: &mut Vec<Element<'t>>) -> bool {
    let mut remove: Vec<usize> = Vec::new();
    for (index, element) in elements.iter_mut().enumerate() {
        crate::work::record_work(1);
        match element {
            Element::Container(container) => {
                strip_empty_footnote_block_lists(container.elements_mut());
            }
            Element::List {
                items,
                wikidot_explicit_block,
                ..
            } => {
                if strip_footnote_block_list_items(items, *wikidot_explicit_block) {
                    remove.push(index);
                }
            }
            _ => {}
        }
    }
    let removed = !remove.is_empty();
    if removed {
        let mut index = 0usize;
        elements.retain(|_| {
            let keep = !remove.contains(&index);
            index += 1;
            keep
        });
    }
    removed
}

/// Applies the dissolution to one list when it is an explicit
/// `[[ul]]`/`[[ol]]` block, returning true when the list emptied and the
/// caller should remove it. Marker lists keep their items: a star item
/// holding only a spacer and the block stays as a break item in live,
/// unlike an explicit `[[li]]`; nested explicit lists inside marker
/// items are still visited.
fn strip_footnote_block_list_items<'t>(
    items: &mut Vec<ListItem<'t>>,
    wikidot_explicit_block: bool,
) -> bool {
    if wikidot_explicit_block {
        return drop_footnote_block_list(items);
    }
    for item in items.iter_mut() {
        crate::work::record_work(1);
        match item {
            ListItem::Elements { elements, .. } => {
                strip_empty_footnote_block_lists(elements);
            }
            ListItem::SubList { element } => {
                if let Element::List {
                    items: sub_items,
                    wikidot_explicit_block: sub_explicit,
                    ..
                } = element.as_mut()
                {
                    strip_footnote_block_list_items(sub_items, *sub_explicit);
                }
            }
        }
    }
    false
}

/// Applies the empty-`[[footnoteblock]]` dissolution to one list's items.
/// Returns true when every item was dropped over the block, so the caller
/// removes the list itself.
fn drop_footnote_block_list<'t>(items: &mut Vec<ListItem<'t>>) -> bool {
    let mut dropped_any = false;
    let mut kept: Vec<ListItem<'t>> = Vec::with_capacity(items.len());
    for mut item in std::mem::take(items) {
        crate::work::record_work(1);
        match &mut item {
            ListItem::Elements { elements, .. } => {
                let nested_removed = strip_empty_footnote_block_lists(elements);
                let had_block = strip_item_footnote_block(elements);
                if (nested_removed || had_block)
                    && elements.iter().all(wikidot_blank_element)
                {
                    dropped_any = true;
                    continue;
                }
            }
            ListItem::SubList { element } => {
                if let Element::List {
                    items: sub_items,
                    wikidot_explicit_block: sub_explicit,
                    ..
                } = element.as_mut()
                    && strip_footnote_block_list_items(sub_items, *sub_explicit)
                {
                    dropped_any = true;
                    continue;
                }
            }
        }
        kept.push(item);
    }
    *items = kept;
    dropped_any && items.is_empty()
}

/// Removes each `[[footnoteblock]]` element from an item along with one
/// adjacent line break (the following one when present, else the
/// preceding one). Returns true when the item held a block.
fn strip_item_footnote_block<'t>(elements: &mut Vec<Element<'t>>) -> bool {
    let mut removed = false;
    let mut index = 0usize;
    while index < elements.len() {
        crate::work::record_work(1);
        if matches!(elements[index], Element::FootnoteBlock { .. }) {
            removed = true;
            elements.remove(index);
            if matches!(elements.get(index), Some(Element::LineBreak)) {
                elements.remove(index);
            } else if index > 0 && matches!(elements[index - 1], Element::LineBreak) {
                elements.remove(index - 1);
                index -= 1;
            }
            continue;
        }
        index += 1;
    }
    removed
}

fn wikidot_blank_element(element: &Element<'_>) -> bool {
    match element {
        Element::LineBreak | Element::LineBreaks(_) => true,
        Element::Text(text) => text.trim().is_empty(),
        Element::Container(container) => {
            container.ctype() == ContainerType::Paragraph
                && container.elements().iter().all(wikidot_blank_element)
        }
        _ => false,
    }
}
