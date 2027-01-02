/*
 * parsing/rule/impls/list.rs
 *
 * ftml - Library to parse Wikidot text
 * Copyright (C) 2019-2026 Wikijump Team
 *
 * This program is free software: you can redistribute it and/or modify
 * it under the terms of the GNU Affero General Public License as published by
 * the Free Software Foundation, either version 3 of the License, or
 * (at your option) any later version.
 *
 * This program is distributed in the hope that it will be useful,
 * but WITHOUT ANY WARRANTY; without even the implied warranty of
 * MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the
 * GNU Affero General Public License for more details.
 *
 * You should have received a copy of the GNU Affero General Public License
 * along with this program. If not, see <http://www.gnu.org/licenses/>.
 */

use super::footnote_first::{starts_footnote, unowned_footnote_first};
use super::line_owner::{
    LineOwner, try_consume_literal_list_alignment, try_consume_lost_owner_block,
};
use super::prelude::*;
use crate::parsing::collect::{collect_consume_keep_split, consume_valid_comment};
use crate::parsing::paragraph::ParagraphStack;
use crate::parsing::parser::QuoteBodyLineStatus;
use crate::parsing::wikidot_scored::{
    ScoredConstruct, line_joins_scored_closer, line_run_loses_its_end,
};
use crate::parsing::{
    DepthItem, DepthList, ParagraphSplitEntry, ParagraphSplitKind, ParseSuccess,
    process_depths,
};
use crate::tree::{
    AttributeMap, Container, ContainerType, Element, ListItem, ListType, PartialElement,
    WIKIDOT_IMPLIED_LIST_MARKER,
};
use std::borrow::Cow;

const MAX_LIST_DEPTH: usize = 128;

const fn get_list_type(token: Token) -> Option<ListType> {
    match token {
        Token::BulletItem => Some(ListType::Bullet),
        Token::NumberedItem => Some(ListType::Numbered),
        _ => None,
    }
}

const fn native_list_marker(list_type: ListType) -> Option<&'static str> {
    match list_type {
        ListType::Bullet => Some("*"),
        ListType::Numbered => Some("#"),
        ListType::Generic => None,
    }
}

enum ListItemStep<'t> {
    End,
    Item((usize, ListType, Vec<Element<'t>>), bool),
    Fallback(Vec<Element<'t>>),
    Split {
        control: Option<(usize, ListType, Vec<Element<'t>>)>,
        escaped: Vec<Element<'t>>,
        escaped_split: Option<Vec<ParagraphSplitEntry>>,
        escaped_safe: bool,
        run_leaf: Option<(usize, ListType, Vec<Element<'t>>)>,
    },
    SplitItems {
        control: Option<(usize, ListType, Vec<Element<'t>>)>,
        items: Vec<(usize, ListType, Vec<Element<'t>>)>,
        trailing: Option<(Vec<Element<'t>>, Vec<ParagraphSplitEntry>, bool)>,
    },
}

fn wikidot_native_item_has_no_visible_body(elements: &[Element]) -> bool {
    !elements.is_empty()
        && elements
            .iter()
            .all(|element| matches!(element, Element::LineBreak))
}

pub const RULE_LIST: Rule = Rule {
    name: "list",
    position: LineRequirement::StartOfLine,
    try_consume_fn,
};

fn wikidot_control_only_marker_line(source: &str, marker_start: usize) -> bool {
    let line_end = source[marker_start..]
        .find('\n')
        .map_or(source.len(), |offset| marker_start + offset);
    let line = &source[marker_start..line_end];
    let Some(rest) = line.get(2..) else {
        return false;
    };
    let rest = rest.trim_start_matches([' ', '\t']);
    !rest.is_empty()
        && rest.chars().all(|character| {
            character == ' '
                || character == '\t'
                || matches!(character as u32,
                    0x00..=0x08 | 0x0b..=0x0c | 0x0e..=0x1a | 0x1c..=0x1f)
        })
        && rest.chars().any(|character| {
            matches!(character as u32,
                0x01..=0x08 | 0x0e..=0x1a | 0x1c..=0x1f)
        })
}

pub(super) fn trim_leading_inline_spaces(run: &mut Vec<Element<'_>>) {
    while let Some(Element::Text(text)) = run.first_mut() {
        let trimmed = text.trim_start_matches([' ', '\t']);
        if trimmed.is_empty() {
            run.remove(0);
        } else {
            if trimmed.len() != text.len() {
                *text = std::borrow::Cow::Owned(trimmed.to_owned());
            }
            break;
        }
    }
}

pub(super) fn trim_trailing_inline_spaces(run: &mut Vec<Element<'_>>) {
    while let Some(Element::Text(text)) = run.last_mut() {
        let trimmed = text.trim_end_matches([' ', '\t']);
        if trimmed.is_empty() {
            run.pop();
        } else {
            if trimmed.len() != text.len() {
                *text = std::borrow::Cow::Owned(trimmed.to_owned());
            }
            break;
        }
    }
}

fn split_wikidot_list_aligned_images(elements: &mut [Element<'_>]) {
    for element in elements {
        let Element::List { items, .. } = element else {
            continue;
        };
        for item in items.iter_mut() {
            let elements = match item {
                ListItem::Elements { elements, .. } => elements,
                ListItem::SubList { element } => {
                    split_wikidot_list_aligned_images(std::slice::from_mut(
                        element.as_mut(),
                    ));
                    continue;
                }
            };
            split_wikidot_list_aligned_images(elements);
            if !elements.iter().any(|el| {
                matches!(
                    el,
                    Element::Image(image) if image.alignment.is_some()
                )
            }) {
                continue;
            }
            let original = std::mem::take(elements.as_mut());
            let mut out = Vec::with_capacity(original.len());
            let mut run = Vec::new();
            let mut seen_aligned = false;
            for el in original {
                if matches!(
                    &el,
                    Element::Image(image) if image.alignment.is_some()
                ) {
                    if !seen_aligned {
                        trim_trailing_inline_spaces(&mut run);
                        out.append(&mut run);
                    } else {
                        // Intermediate text between two aligned/floated images in a
                        // native list item becomes its own paragraph (<p>mid</p>).
                        flush_aligned_image_paragraph(&mut run, &mut out);
                    }
                    out.push(el);
                    seen_aligned = true;
                } else if matches!(el, Element::List { .. }) {
                    if seen_aligned {
                        trim_leading_inline_spaces(&mut run);
                    }
                    out.append(&mut run);
                    out.push(el);
                    seen_aligned = false;
                } else {
                    run.push(el);
                }
            }
            // REFCORR263 (#717): trailing text after an aligned/floated image at
            // the end of a native list item stays bare inside <li> rather than
            // wrapping in <p>...</p>.
            if seen_aligned {
                trim_leading_inline_spaces(&mut run);
            }
            out.append(&mut run);
            **elements = out;
        }
    }
}

fn flush_aligned_image_paragraph<'t>(
    run: &mut Vec<Element<'t>>,
    out: &mut Vec<Element<'t>>,
) {
    trim_leading_inline_spaces(run);
    trim_trailing_inline_spaces(run);
    if run.is_empty() {
        return;
    }
    out.push(Element::Container(Box::new(Container::new(
        ContainerType::Paragraph,
        std::mem::take(run),
        AttributeMap::new(),
    ))));
}

fn mark_wikidot_control_only_list_items(elements: &mut [Element<'_>]) {
    for element in elements {
        let Element::List { items, .. } = element else {
            continue;
        };
        for item in items.iter_mut() {
            let ListItem::Elements {
                attributes,
                elements,
            } = item
            else {
                continue;
            };
            let has_control = elements.iter().any(|element| {
                matches!(
                    element,
                    Element::Delayed(delayed) if delayed.is_discarded_control_boundary()
                )
            });
            let invisible_only = elements.iter().all(|element| {
                matches!(
                    element,
                    Element::Delayed(delayed) if delayed.is_discarded_control_boundary()
                ) || matches!(element, Element::LineBreak)
                    || matches!(element, Element::Text(text) if text.trim().is_empty())
            });
            if has_control && invisible_only {
                elements.clear();
                attributes.insert(
                    crate::tree::WIKIDOT_CONTROL_ONLY_LIST_ITEM_MARKER,
                    std::borrow::Cow::Borrowed(""),
                );
            }
        }
    }
}

fn wikidot_empty_marker_line(source: &str, marker_start: usize) -> bool {
    let line_end = source[marker_start..]
        .find('\n')
        .map_or(source.len(), |offset| marker_start + offset);
    let line = &source[marker_start..line_end];
    let bytes = line.as_bytes();
    let mut cursor = 1;
    if !matches!(bytes.get(cursor), Some(b' ' | b'\t')) {
        return false;
    }
    while matches!(bytes.get(cursor), Some(b' ' | b'\t')) {
        cursor += 1;
    }
    loop {
        while matches!(bytes.get(cursor), Some(b' ' | b'\t')) {
            cursor += 1;
        }
        if cursor == line.len() {
            return true;
        }
        let empty_pair = match bytes.get(cursor) {
            Some(b'*' | b'/' | b'^' | b',' | b'_' | b'-') => {
                bytes.get(cursor + 1) == bytes.get(cursor)
                    && bytes.get(cursor + 2) == bytes.get(cursor)
                    && bytes.get(cursor + 3) == bytes.get(cursor)
            }
            Some(b'{') => {
                bytes.get(cursor + 1) == Some(&b'{')
                    && bytes.get(cursor + 2) == Some(&b'}')
                    && bytes.get(cursor + 3) == Some(&b'}')
            }
            _ => false,
        };
        if !empty_pair {
            return false;
        }
        cursor += 4;
    }
}

fn try_consume_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    if parser.wikidot_footnote_zone_blocks(parser.current().span_start()) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.wikidot_scored_div_first_line_suppresses_at(parser.current().span_start())
        || parser
            .wikidot_scored_div_trailing_trims_marker_space(parser.current().span_end())
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && parser.in_wikidot_anchor_body()
        && wikidot_list_suppressed_by_scored_anchor_close(
            parser.full_text().inner(),
            parser.current().span_start(),
        )
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && parser.native_blockquote_depth().is_none()
        && !parser.in_wikidot_anchor_body()
        && !parser.in_wikidot_span_body()
        && (line_joins_scored_closer(
            parser.full_text().inner(),
            parser.current().span_start(),
        ) || line_run_loses_its_end(
            parser.full_text().inner(),
            parser.current().span_start(),
            &[ScoredConstruct::Anchor, ScoredConstruct::Span],
            |next_line| next_line.trim_start_matches(' ').starts_with(['*', '#']),
        ))
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let entry_parser = parser.clone();
    let empty_marker_line = parser.settings().layout.legacy()
        && wikidot_empty_marker_line(
            parser.full_text().inner(),
            entry_parser.current().span_start(),
        );
    let control_only_marker_line = parser.settings().layout.legacy()
        && wikidot_control_only_marker_line(
            parser.full_text().inner(),
            entry_parser.current().span_start(),
        );

    let mut start_parser = parser.clone();
    if let Some(start_depth) = parse_list_depth(&mut start_parser)? {
        if start_depth > MAX_LIST_DEPTH {
            return Err(parser.make_err(ParseErrorKind::ListDepthExceeded));
        }
        if start_depth > 0 {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
    }

    let mut depths = Vec::new();
    let mut errors = Vec::new();
    let mut escaped_elements = Vec::new();
    let mut run_leaf_body: Option<(usize, ListType, Vec<Element<'t>>)> = None;
    let mut gate_escape: Option<(Vec<ParagraphSplitEntry>, bool)> = None;
    let mut unclosed_list = false;

    let mut paragraph_safe = false;

    let quote_rows = parser.in_note() || parser.quote_body_owns_current_line();
    let quote_base_indent = quoted_item_indent(parser).unwrap_or(0);
    let mut ended = false;
    while !ended {
        if !depths.is_empty() && skip_wikidot_list_comment_lines(parser, &depths)? {
            continue;
        }
        if !depths.is_empty()
            && quote_rows
            && parser.prepare_quote_body_line()? == QuoteBodyLineStatus::Boundary
        {
            ended = true;
            continue;
        }
        if !depths.is_empty()
            && parser.settings().layout.legacy()
            && parser
                .quote_body_empty_line_spaces()
                .is_some_and(|spaces| spaces > 1)
        {
            parser.step()?;
            continue;
        }
        if !depths.is_empty() && !parser.in_note() && quoted_item_closes_body(parser) {
            ended = true;
            continue;
        }
        match parse_next_list_item(
            parser,
            &mut errors,
            &mut paragraph_safe,
            !depths.is_empty(),
            quote_base_indent,
            &mut unclosed_list,
        )? {
            ListItemStep::End => ended = true,
            ListItemStep::Item(item, ends_run) => {
                depths.push(item);
                ended =
                    ends_run || parser.native_blockquote_depth().is_some() && !quote_rows;
            }
            ListItemStep::Fallback(elements) => {
                debug_assert!(depths.is_empty());
                return ok!(true; elements, errors);
            }
            ListItemStep::Split {
                control,
                mut escaped,
                escaped_split,
                escaped_safe,
                run_leaf,
            } => {
                if let Some(control) = control {
                    depths.push(control);
                }
                if let Some(leaf) = run_leaf {
                    run_leaf_body = Some(leaf);
                }
                mark_wikidot_marker_head_spawned_lists(&mut escaped);
                escaped_elements.extend(escaped);
                if escaped_split.is_some() {
                    gate_escape = escaped_split.map(|split| (split, escaped_safe));
                }
                ended = true;
            }
            ListItemStep::SplitItems {
                control,
                items,
                trailing,
            } => {
                if let Some(control) = control {
                    depths.push(control);
                }
                depths.extend(items);
                if let Some((mut escaped, split, safe)) = trailing {
                    mark_wikidot_marker_head_spawned_lists(&mut escaped);
                    escaped_elements.extend(escaped);
                    gate_escape = Some((split, safe));
                    ended = true;
                }
            }
        }
    }

    if escaped_elements.is_empty()
        && run_leaf_body.is_none()
        && parser.settings().layout.legacy()
        && parser.native_blockquote_depth().is_none()
        && parser.body_end_boundaries_is_empty()
        && !parser.in_wikidot_span_body()
        && !parser.in_wikidot_scored_span_body()
        && !parser.in_wikidot_size_body()
        && parser.current().token == Token::InputEnd
        && !parser.full_text().inner().ends_with('\n')
        && depths.last().is_some_and(|(_, _, els)| {
            let ends_scored_inline = matches!(
                els.last(),
                Some(
                    Element::Anchor { .. }
                        | Element::Partial(
                            PartialElement::InlineAnchorClose(_)
                                | PartialElement::InlineSpanClose(_)
                        )
                )
            )
                && ParagraphStack::wikidot_run_ends_with_scored_alias(els);
            let ends_scored_void_at_eof = (matches!(
                els.last(),
                Some(Element::HorizontalRule | Element::ClearFloat(_))
            ) || matches!(
                els.last(),
                Some(Element::Container(c))
                    if matches!(c.ctype(), crate::tree::ContainerType::Header(_))
            )) && parser
                .full_text()
                .inner()
                .get(entry_parser.current().span_start()..)
                .is_some_and(|tail| {
                    let trimmed = tail.trim_end_matches([' ', '\t', '\r', '\n']);
                    let bytes = trimmed.as_bytes();
                    bytes
                        .last_chunk::<6>()
                        .is_some_and(|s| s.eq_ignore_ascii_case(b"[[/a]]"))
                        || bytes
                            .last_chunk::<9>()
                            .is_some_and(|s| s.eq_ignore_ascii_case(b"[[/span]]"))
                });
            ends_scored_inline || ends_scored_void_at_eof
        })
        && !parser
            .full_text()
            .inner()
            .get(entry_parser.current().span_start()..)
            .is_some_and(|tail| {
                let trimmed = tail.trim_end_matches(['\r', '\n']);
                trimmed
                    .as_bytes()
                    .last_chunk::<12>()
                    .is_some_and(|s| s.eq_ignore_ascii_case(b"[[/a]][[/a]]"))
            })
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if escaped_elements.is_empty()
        && run_leaf_body.is_none()
        && parser.settings().layout.legacy()
        && starts_footnote(parser)
    {
        let only_item = depths.len() == 1;
        if let Some((_, list_type, elements)) = depths.last_mut() {
            let mut candidate = parser.clone_with_rule(RULE_LIST);
            if let Ok(footnote) = super::RULE_BLOCK.try_consume(&mut candidate)
                && let Elements::Single(Element::Footnote(index)) = footnote.item
            {
                if elements.is_empty()
                    && only_item
                    && let Some(marker) = native_list_marker(*list_type)
                {
                    errors.extend(footnote.errors);
                    parser.update(&candidate);
                    return ok!(
                        true;
                        vec![text!(marker), Element::Footnote(index)],
                        errors,
                    );
                }
                if !elements.is_empty() {
                    elements.push(Element::Footnote(index));
                    errors.extend(footnote.errors);
                    parser.update(&candidate);
                }
            }
        }
    }

    if depths.is_empty() && escaped_elements.is_empty() && run_leaf_body.is_none() {
        if parser.settings().layout.legacy()
            && parser.current().span_start() > entry_parser.current().span_start()
        {
            debug_assert!(!empty_marker_line);
            return Ok(ParseSuccess::new(Vec::new().into(), errors, true));
        }
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if escaped_elements.is_empty()
        && run_leaf_body.is_none()
        && gate_escape.is_none()
        && parser.settings().layout.legacy()
        && let Some(formation) =
            wikidot_lone_explicit_list_formation(parser, &entry_parser, &depths)
    {
        let mut success = ParseSuccess::new(formation.elements.into(), errors, false);
        success.paragraph_split = formation.paragraph_split;
        return Ok(success);
    }

    let mut hoisted_footnote_blocks = Vec::new();
    if parser.settings().layout.legacy()
        && depths.iter().any(|(_, _, elements)| {
            !elements.is_empty() && !wikidot_item_is_only_footnote_block(elements)
        })
        && let Some((_, _, elements)) = depths.last_mut()
        && wikidot_item_is_only_footnote_block(elements)
        && let Some(block) = footnote_block_in(elements)
    {
        elements.clear();
        hoisted_footnote_blocks.push(block);
    }

    let single_top_level_depth =
        parser.wikidot_li_pairing_depth() == 0 && depths.len() == 1;
    let last_depth_entry = depths.last().map(|(depth, ltype, _)| (*depth, *ltype));
    let depths = retain_active_nested_list_types(depths);
    let depth_lists = process_depths(ListType::Generic, depths);
    let mut elements: Vec<Element> = depth_lists
        .into_iter()
        .filter_map(|(ltype, depth_list)| build_list_element(ltype, depth_list))
        .collect();
    if unclosed_list
        && let Some(Element::List {
            wikidot_explicit_block: false,
            wikidot_unclosed,
            ..
        }) = elements.last_mut()
    {
        *wikidot_unclosed = true;
    }
    let list_count = elements.len();
    let footnote_block_count = hoisted_footnote_blocks.len();
    let preserve_top_level_explicit =
        single_top_level_depth && escaped_elements.is_empty() && run_leaf_body.is_none();
    elements.extend(hoisted_footnote_blocks);
    elements.extend(escaped_elements);
    if parser.settings().layout.legacy() {
        apply_run_leaf_list(
            &mut elements,
            list_count,
            footnote_block_count,
            last_depth_entry,
            gate_escape.is_some(),
            run_leaf_body,
        );
        if preserve_top_level_explicit {
            for element in &mut elements {
                if let Element::List {
                    items,
                    wikidot_explicit_block: false,
                    ..
                } = element
                    && items.len() == 1
                    && let ListItem::Elements {
                        elements: item_elements,
                        ..
                    } = &mut items[0]
                    && item_elements.len() == 2
                    && matches!(
                        item_elements[0],
                        Element::List {
                            wikidot_explicit_block: true,
                            ..
                        }
                    )
                    && matches!(item_elements[1], Element::LineBreak)
                {
                    item_elements.pop();
                }
            }
        } else {
            elements = elements
                .into_iter()
                .flat_map(flatten_wikidot_run_list_element)
                .collect();
        }
    }
    if parser.settings().layout.legacy() {
        split_wikidot_list_aligned_images(&mut elements);
    }
    if control_only_marker_line {
        mark_wikidot_control_only_list_items(&mut elements);
    }
    if elements.is_empty() && control_only_marker_line {
        elements.push(control_only_empty_list_element(
            entry_parser.current().token,
        ));
    }
    if elements.is_empty() && parser.settings().layout.legacy() {
        paragraph_safe = true;
        if empty_marker_line
            && parser.current().span_start() > entry_parser.current().span_start()
        {
            parser.mark_wikidot_empty_list_marker_boundary();
        }
    }

    let mut result = ParseSuccess::new(elements.into(), errors, paragraph_safe);
    if let Some((entries, escape_safe)) = gate_escape {
        if list_count > 0 {
            let mut full = vec![(list_count, false, ParagraphSplitKind::Paragraph)];
            full.extend(entries);
            result.paragraph_split = Some(full);
        } else if entries.len() >= 2 {
            result.paragraph_split = Some(entries);
            result.paragraph_safe = escape_safe;
        } else {
            result.paragraph_safe = escape_safe;
        }
    }
    Ok(result)
}

fn flatten_wikidot_run_list_element<'t>(element: Element<'t>) -> Vec<Element<'t>> {
    let element = collapse_wikidot_run_element(element);
    if let Element::List {
        items,
        wikidot_explicit_block: false,
        ..
    } = &element
        && items.len() == 1
        && let ListItem::Elements {
            elements: body_elements,
            ..
        } = &items[0]
        && body_elements
            .iter()
            .filter(|inner| !matches!(inner, Element::LineBreak))
            .count()
            >= 2
        && body_elements
            .iter()
            .all(|inner| matches!(inner, Element::List { .. } | Element::LineBreak))
    {
        return body_elements
            .iter()
            .filter(|inner| !matches!(inner, Element::LineBreak))
            .cloned()
            .collect();
    }
    vec![element]
}

fn skip_leading_line_break_entries(
    flat: &[Element<'_>],
    entries: &[ParagraphSplitEntry],
) -> (usize, usize) {
    let mut offset = 0_usize;
    let mut skip = 0_usize;
    for (count, _, kind) in entries {
        if matches!(kind, ParagraphSplitKind::Item(_)) {
            break;
        }
        let slice = &flat[offset..offset + count];
        if slice
            .iter()
            .all(|element| matches!(element, Element::LineBreak))
        {
            skip += 1;
            offset += *count;
        } else {
            break;
        }
    }
    (offset, skip)
}

fn retain_active_nested_list_types<T>(
    items: impl IntoIterator<Item = (usize, ListType, T)>,
) -> Vec<(usize, ListType, T)> {
    let mut active_types = Vec::new();
    let mut normalized = Vec::new();

    for (depth, ltype, item) in items {
        let effective_type = if depth == 0 {
            active_types.truncate(1);
            if active_types.is_empty() {
                active_types.push(ltype);
            } else {
                active_types[0] = ltype;
            }
            ltype
        } else if depth >= active_types.len() {
            active_types.resize(depth + 1, ltype);
            ltype
        } else {
            active_types.truncate(depth + 1);
            active_types[depth]
        };
        normalized.push((depth, effective_type, item));
    }

    normalized
}

fn wikidot_escape_batch_breaks_block(element: &Element) -> bool {
    if matches!(
        element,
        Element::Partial(
            PartialElement::WikidotBlockOpen(_) | PartialElement::WikidotBlockClose(_)
        )
    ) {
        return false;
    }
    !element.paragraph_safe()
}

fn wikidot_escape_batches(escaped: &[Element]) -> Vec<ParagraphSplitEntry> {
    let mut entries: Vec<ParagraphSplitEntry> = Vec::new();
    let mut index = 0usize;
    let mut run_start = 0usize;
    let mut run_safe = true;
    while index < escaped.len() {
        let element = &escaped[index];
        if matches!(
            element,
            Element::Partial(PartialElement::WikidotBlockClose(_))
        ) {
            if index > run_start {
                entries.push((
                    index - run_start,
                    run_safe,
                    ParagraphSplitKind::Paragraph,
                ));
            }
            run_start = index;
            run_safe = false;
            index += 1;
        } else if wikidot_escape_batch_breaks_block(element) {
            if index > run_start {
                entries.push((
                    index - run_start,
                    run_safe,
                    ParagraphSplitKind::Paragraph,
                ));
            }
            entries.push((1, false, ParagraphSplitKind::Paragraph));
            index += 1;
            run_start = index;
            run_safe = true;
        } else {
            index += 1;
        }
    }
    if escaped.len() > run_start {
        entries.push((
            escaped.len() - run_start,
            run_safe,
            ParagraphSplitKind::Paragraph,
        ));
    }
    entries
}

fn mark_wikidot_marker_head_spawned_lists<'t>(elements: &mut [Element<'t>]) {
    for element in elements {
        if let Element::List {
            wikidot_marker_head_spawn,
            ..
        } = element
        {
            *wikidot_marker_head_spawn = true;
        }
    }
}

/// The split point for a native item with an explicit list after a text
/// prefix: live ends the item at the explicit head and renders the list as
/// a sibling. A format pair that spans the list is literalised on both
/// sides of it.
enum MidItemExplicitListSplit<'t> {
    Direct {
        split_at: usize,
    },
    FormatWrap {
        markers: (&'static str, &'static str),
        list_at: usize,
        children: Vec<Element<'t>>,
    },
}

fn explicit_list_at(elements: &[Element]) -> Option<usize> {
    elements.iter().position(|element| {
        matches!(
            element,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        )
    })
}

/// The item closer that Text_Wiki writes before a mid-item `[[ol]]` leaves its
/// items without a list, so libtidy supplies an unordered one.
fn imply_mid_item_list(element: Option<&mut Element>) {
    if let Some(Element::List {
        ltype,
        attributes,
        wikidot_marker_head_spawn,
        wikidot_unclosed,
        ..
    }) = element
        && *ltype == ListType::Numbered
    {
        *ltype = ListType::Bullet;
        *wikidot_marker_head_spawn = true;
        *wikidot_unclosed = true;
        attributes.insert(WIKIDOT_IMPLIED_LIST_MARKER, Cow::Borrowed(""));
    }
}

fn format_markers(ctype: ContainerType) -> Option<(&'static str, &'static str)> {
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

fn item_span_has_frame_barrier(
    parser: &Parser<'_, '_>,
    start: usize,
    end: usize,
) -> bool {
    let source = parser.full_text().inner();
    let start = start.min(source.len());
    let end = end.min(source.len());
    let lower = source[start..end].to_ascii_lowercase();
    ["[[div", "[[note", "[[collapsible"]
        .into_iter()
        .any(|marker| lower.contains(marker))
}

fn mid_item_explicit_list_split<'t>(
    elements: &[Element<'t>],
) -> Option<MidItemExplicitListSplit<'t>> {
    if let [Element::Container(container)] = elements
        && let Some(markers) = format_markers(container.ctype())
        && let Some(list_at) = explicit_list_at(container.elements())
    {
        return Some(MidItemExplicitListSplit::FormatWrap {
            markers,
            list_at,
            children: container.elements().to_vec(),
        });
    }
    let split_at = explicit_list_at(elements)?;
    if split_at == 0 {
        return None;
    }
    let mut prefix = elements[..split_at].iter().filter(|element| {
        !matches!(element, Element::Text(text) if text.chars().all(|c| c.is_whitespace()))
    });
    let has_text = prefix.next().is_some();
    let stays_inline = elements[..split_at].iter().all(|element| {
        element.paragraph_safe() && !matches!(element, Element::Partial(_))
    });
    (has_text && stays_inline).then_some(MidItemExplicitListSplit::Direct { split_at })
}

fn item_line_list_body_is_unowned(parser: &Parser<'_, '_>, content_start: usize) -> bool {
    let source = parser.full_text().inner();
    let rest = &source[content_start.min(source.len())..];
    let Some(line_end) = rest.find('\n') else {
        return false;
    };
    let first_line = &rest[..line_end];
    let Some(head) = first_line.find("[[") else {
        return false;
    };
    let word: String = first_line[head + 2..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    let view = word.strip_suffix('_').unwrap_or(&word);
    if !view.eq_ignore_ascii_case("ul") && !view.eq_ignore_ascii_case("ol") {
        return false;
    }
    rest[line_end + 1..].lines().next().is_some_and(|line| {
        let mut line = line.trim_start();
        loop {
            let stripped = line.strip_prefix('>').map(str::trim_start).or_else(|| {
                (line.starts_with("* ") || line.starts_with("# "))
                    .then(|| line[2..].trim_start())
            });
            match stripped {
                Some(next) => line = next,
                None => break,
            }
        }
        line.starts_with("[[")
    })
}

fn find_wikidot_flat_boundary(elements: &[Element]) -> Option<(usize, bool)> {
    elements.iter().enumerate().find_map(|(index, element)| {
        let Element::Partial(partial) = element else {
            return None;
        };
        match partial {
            PartialElement::WikidotBlockOpen(_) => Some((index, false)),
            PartialElement::WikidotBlockClose(_) => Some((index, true)),
            _ => None,
        }
    })
}

fn trim_wikidot_flat_close_space(elements: &mut Vec<Element>) {
    while let Some(Element::Text(text)) = elements.last_mut() {
        if text.chars().all(|c| c == ' ' || c == '\t') {
            elements.pop();
            continue;
        }
        let trimmed = text.trim_end_matches([' ', '\t']);
        if trimmed.len() != text.len() {
            *text = trimmed.to_owned().into();
        }
        break;
    }
}

fn parse_next_list_item<'r, 't>(
    parser: &mut Parser<'r, 't>,
    errors: &mut Vec<ParseError>,
    paragraph_safe: &mut bool,
    has_prior_items: bool,
    quote_base_indent: usize,
    unclosed_list: &mut bool,
) -> Result<ListItemStep<'t>, ParseError> {
    if at_lost_owner_close(parser) {
        return Ok(ListItemStep::End);
    }

    let parser_state = parser.get_mutable_state();
    let mut sub_parser = parser.clone();

    let Some(source_depth) = parse_list_depth(&mut sub_parser)? else {
        return Ok(ListItemStep::End);
    };
    let depth = quoted_item_indent(parser).map_or(source_depth, |indent| {
        indent.saturating_sub(quote_base_indent)
    });

    if depth > MAX_LIST_DEPTH {
        return Err(parser.make_err(ParseErrorKind::ListDepthExceeded));
    }

    let marker = sub_parser.current_slice();
    let Some(list_type) = get_list_type(sub_parser.current().token) else {
        return Ok(ListItemStep::End);
    };
    sub_parser.step()?;

    if sub_parser.current().token != Token::Whitespace {
        return Ok(ListItemStep::End);
    }
    let lone_underscore_break = parser.settings().layout.legacy()
        && sub_parser
            .look_ahead(0)
            .is_some_and(|token| token.token == Token::Underscore)
        && sub_parser.look_ahead(1).is_some_and(|token| {
            matches!(
                token.token,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
            )
        });
    let mut leading_underscore_break = false;
    if lone_underscore_break {
        if sub_parser.current_slice() == " " {
            return Ok(ListItemStep::End);
        }
        leading_underscore_break = true;
    } else {
        sub_parser.step()?;
    }
    let content_start = sub_parser.current().span_start();

    if parser.settings().layout.legacy() {
        if let Some(literal) =
            try_consume_literal_list_alignment(&mut sub_parser, depth, list_type)?
        {
            parser.update(&sub_parser);
            return Ok(ListItemStep::Item((depth, list_type, vec![literal]), false));
        }
        if let Some(lost) = try_consume_lost_owner_block(
            &mut sub_parser,
            LineOwner::List {
                depth,
                ltype: list_type,
            },
        )? {
            errors.extend(lost.errors);
            let control = lost
                .control
                .map(|control| (depth, list_type, vec![control]));
            parser.update(&sub_parser);
            if let Some(items) = lost.dissolved_run_items {
                return Ok(ListItemStep::SplitItems {
                    control,
                    items,
                    trailing: None,
                });
            }
            let mut body = lost.body;
            let run_leaf = if lost.sibling_hoisted {
                Some((depth, list_type, std::mem::take(&mut body)))
            } else {
                None
            };
            return Ok(ListItemStep::Split {
                control,
                escaped: body,
                escaped_split: None,
                escaped_safe: false,
                run_leaf,
            });
        }
    }

    let item_start = sub_parser.clone();
    let item_result = collect_list_item_elements(&mut sub_parser)?;
    let content_end = sub_parser.current().span_start();
    let (
        (mut elements, ends_run, ends_at_break, escape),
        mut item_errors,
        item_paragraph_safe,
    ) = item_result.into();
    if escape.is_none()
        && parser.settings().layout.legacy()
        && let Some((boundary, is_close)) = find_wikidot_flat_boundary(&elements)
    {
        errors.append(&mut item_errors);
        *paragraph_safe &= item_paragraph_safe;
        parser.update(&sub_parser);
        if is_close {
            if ends_run && ends_at_break {
                rewind_to_item_break(parser, item_start, content_end);
            }
            let mut escaped = elements.split_off(boundary);
            trim_wikidot_flat_close_space(&mut elements);
            if ends_at_break
                && !ends_run
                && !next_line_opens_list(parser)
                && (flat_close_left_inline_residue(&escaped)
                    || next_line_is_orphan_closer(parser))
            {
                escaped.push(Element::LineBreak);
            }
            let control = if elements.is_empty() {
                None
            } else {
                Some((depth, list_type, std::mem::take(&mut elements)))
            };
            return Ok(ListItemStep::Split {
                control,
                escaped_split: Some(vec![(
                    escaped.len(),
                    false,
                    ParagraphSplitKind::Paragraph,
                )]),
                escaped,
                escaped_safe: false,
                run_leaf: None,
            });
        }
        if matches!(
            elements.get(boundary),
            Some(Element::Partial(PartialElement::WikidotBlockOpen(
                crate::tree::WikidotBlockShell::Div { scored: true, .. },
            )))
        ) {
            if boundary > 0 {
                let mut prefix: Vec<_> = elements.drain(..boundary).collect();
                trim_wikidot_flat_close_space(&mut prefix);
                elements.splice(0..0, prefix);
            }
            if !ends_run
                && ends_at_break
                && absorb_scored_div_close_line(parser, &mut elements, errors)?
            {
                trim_space_after_scored_div_close(&mut elements);
                return Ok(ListItemStep::Item((depth, list_type, elements), false));
            }
            trim_space_after_scored_div_close(&mut elements);
            return Ok(ListItemStep::Item((depth, list_type, elements), ends_run));
        }
        let flat_collapsible_open = matches!(
            elements.get(boundary),
            Some(Element::Partial(PartialElement::WikidotBlockOpen(
                crate::tree::WikidotBlockShell::Collapsible { .. },
            )))
        );
        let mut escaped = elements.split_off(boundary);
        let open = escaped.remove(0);
        trim_wikidot_flat_close_space(&mut elements);
        let unscored_div_open = matches!(
            open,
            Element::Partial(PartialElement::WikidotBlockOpen(
                crate::tree::WikidotBlockShell::Div { scored: false, .. },
            ))
        );
        if unscored_div_open
            && ends_at_break
            && !escaped.is_empty()
            && parser.current().token != Token::LeftBlockEnd
        {
            rewind_to_item_break(parser, item_start, content_end);
        }
        elements.push(open);
        if flat_collapsible_open
            && ends_at_break
            && next_line_is_plain_continuation(&sub_parser)
            && !matches!(escaped.last(), Some(Element::LineBreak))
        {
            escaped.push(Element::LineBreak);
        }
        if escaped.is_empty() {
            return Ok(ListItemStep::Item((depth, list_type, elements), true));
        }
        let control = Some((depth, list_type, elements));
        let entries = wikidot_escape_batches(&escaped);
        return Ok(ListItemStep::Split {
            control,
            escaped_split: Some(entries),
            escaped,
            escaped_safe: false,
            run_leaf: None,
        });
    }
    if escape.is_none()
        && parser.settings().layout.legacy()
        && item_line_list_body_is_unowned(parser, content_start)
        && let Some(split) = mid_item_explicit_list_split(&elements)
        && match &split {
            MidItemExplicitListSplit::Direct { .. } => true,
            MidItemExplicitListSplit::FormatWrap { .. } => {
                item_span_has_frame_barrier(parser, content_start, content_end)
            }
        }
    {
        errors.append(&mut item_errors);
        *paragraph_safe &= item_paragraph_safe;
        parser.update(&sub_parser);
        let (mut prefix, mut rest) = match split {
            MidItemExplicitListSplit::Direct { split_at } => {
                let rest = elements.split_off(split_at);
                let prefix = std::mem::take(&mut elements);
                (prefix, rest)
            }
            MidItemExplicitListSplit::FormatWrap {
                markers,
                list_at,
                mut children,
            } => {
                let mut post = children.split_off(list_at + 1);
                let mut list = children.split_off(list_at);
                let mut pre = children;
                pre.insert(0, Element::Text(markers.0.into()));
                post.push(Element::Text(markers.1.into()));
                list.append(&mut post);
                (pre, list)
            }
        };
        while matches!(prefix.last(), Some(Element::Text(text)) if text.chars().all(|c| c.is_whitespace()))
        {
            prefix.pop();
        }
        imply_mid_item_list(rest.first_mut());
        return Ok(ListItemStep::Split {
            control: Some((depth, list_type, prefix)),
            escaped: rest,
            escaped_split: None,
            escaped_safe: false,
            run_leaf: None,
        });
    }
    if let Some(escape) = escape {
        errors.append(&mut item_errors);
        *paragraph_safe &= item_paragraph_safe;
        parser.update(&sub_parser);
        let crate::parsing::collect::SplitEscapeLayout {
            elements: flat,
            entries,
            paragraph_safe: escape_safe,
        } = escape.into_layout();
        let control = if elements
            .iter()
            .all(|element| matches!(element, Element::Delayed(_)))
        {
            None
        } else {
            Some((depth, list_type, elements))
        };
        let (offset, skip) = skip_leading_line_break_entries(&flat, &entries);
        let item_count = entries
            .iter()
            .skip(skip)
            .take_while(|(_, _, kind)| matches!(kind, ParagraphSplitKind::Item(_)))
            .count();
        if item_count == 0 {
            return Ok(ListItemStep::Split {
                control,
                escaped: flat,
                escaped_split: Some(entries),
                escaped_safe: escape_safe,
                run_leaf: None,
            });
        }
        let mut rest = flat.into_iter().skip(offset);
        let mut items = Vec::new();
        for (count, _, kind) in entries.iter().skip(skip) {
            let ParagraphSplitKind::Item(item_type) = *kind else {
                break;
            };
            let mut item_elements: Vec<Element<'t>> =
                rest.by_ref().take(*count).collect();
            while matches!(item_elements.last(), Some(Element::LineBreak)) {
                item_elements.pop();
            }
            items.push((depth, item_type, item_elements));
        }
        let rest_flat: Vec<Element<'t>> = rest.collect();
        let rest_entries: Vec<ParagraphSplitEntry> =
            entries.into_iter().skip(skip + item_count).collect();
        let trailing = split_items_trailing(rest_flat, rest_entries, escape_safe);
        return Ok(ListItemStep::SplitItems {
            control,
            items,
            trailing,
        });
    }
    let (mut elements, mut ends_run, mut item_paragraph_safe) =
        (elements, ends_run, item_paragraph_safe);
    if parser.settings().layout.legacy()
        && wikidot_item_multiline_embed_swallowed_close(
            sub_parser.full_text().inner(),
            content_start,
            content_end,
            &elements,
        )
    {
        *unclosed_list = true;
        ends_run = true;
    }
    if parser.settings().layout.legacy()
        && ends_at_break
        && item_has_unclosed_span_open(&elements)
        && absorb_empty_span_close_line(&mut sub_parser, &mut elements)?
    {
        ends_run = false;
    }
    let mut absorbed_scored_anchor_close = false;
    if parser.settings().layout.legacy()
        && !parser.discarding_hidden_body()
        && ends_at_break
        && ((parser.in_wikidot_anchor_body()
            && wikidot_innermost_anchor_before_is_scored(
                sub_parser.full_text().inner(),
                content_start,
            ))
            || (sub_parser.in_wikidot_anchor_body()
                && wikidot_has_unclosed_inline_anchor_open(&elements)
                && wikidot_innermost_anchor_before_is_scored(
                    sub_parser.full_text().inner(),
                    sub_parser.current().span_start(),
                )))
        && absorb_scored_anchor_close_line(&mut sub_parser, &mut elements)?
    {
        absorbed_scored_anchor_close = true;
        ends_run = true;
    }
    if parser.settings().layout.legacy()
        && !parser.discarding_hidden_body()
        && (ends_at_break || absorbed_scored_anchor_close)
    {
        // Live Wikidot eats the break after a paired scored close, so the
        // following line continues the item as inline text (a list marker on
        // that line stops being a marker). A line that opens with a paired
        // scored `[[span_]]`/`[[a_]]` opener joins the item the same way: the
        // opener eats the whitespace run in front of it from its first
        // newline on.
        let trailing_space_before_break = sub_parser
            .full_text()
            .inner()
            .get(content_start..content_end)
            .is_some_and(|line| {
                let line = line.trim_end_matches(['\r', '\n']);
                line.ends_with(' ') || line.ends_with('\t')
            });
        let ends_with_nested_anchor_close = sub_parser
            .full_text()
            .inner()
            .get(content_start..content_end)
            .is_some_and(|line| {
                let trimmed = line.trim_end_matches(['\r', '\n']);
                trimmed
                    .as_bytes()
                    .last_chunk::<12>()
                    .is_some_and(|tail| tail.eq_ignore_ascii_case(b"[[/a]][[/a]]"))
            });
        let line_ends_scored_anchor_close = !trailing_space_before_break
            && !ends_with_nested_anchor_close
            && wikidot_line_ends_with_scored_anchor_close(
                sub_parser.full_text().inner(),
                content_start,
                content_end,
            );
        let absorb_close = !trailing_space_before_break
            && !ends_with_nested_anchor_close
            && (ParagraphStack::wikidot_run_ends_with_scored_alias(&elements)
                || line_ends_scored_anchor_close);
        let absorb_lead =
            !absorb_close && wikidot_scored_alias_open_at_list_next_line(&sub_parser);
        let absorb_after_anchor = absorbed_scored_anchor_close
            && !wikidot_scored_anchor_trailer_is_block_stop(&sub_parser);
        let mut absorbed_escaped = Vec::new();
        maybe_absorb_wikidot_scored_alias_line(
            &mut sub_parser,
            &mut elements,
            &mut item_errors,
            &mut item_paragraph_safe,
            &mut ends_run,
            absorb_lead,
            absorb_close,
            absorb_after_anchor,
            line_ends_scored_anchor_close,
            &mut absorbed_escaped,
        )?;
        if !absorbed_escaped.is_empty() {
            errors.append(&mut item_errors);
            *paragraph_safe &= item_paragraph_safe;
            parser.update(&sub_parser);
            return Ok(ListItemStep::Split {
                control: Some((depth, list_type, elements)),
                escaped: absorbed_escaped,
                escaped_split: None,
                escaped_safe: false,
                run_leaf: None,
            });
        }
    }

    if parser.settings().layout.legacy()
        && unowned_footnote_first(&sub_parser, content_start, content_end, &elements)
    {
        if has_prior_items {
            parser.reset_mutable_state(parser_state);
            return Ok(ListItemStep::End);
        }
        let mut fallback = Vec::with_capacity(elements.len() + 1);
        fallback.push(text!(marker));
        fallback.extend(elements);
        errors.append(&mut item_errors);
        *paragraph_safe &= item_paragraph_safe;
        parser.update(&sub_parser);
        return Ok(ListItemStep::Fallback(fallback));
    }

    ends_run |= should_end_note_collapsible_list_run(
        parser.in_note(),
        sub_parser.pending_wikidot_collapsible_closer(),
        &elements,
    );

    if leading_underscore_break && wikidot_native_item_has_no_visible_body(&elements) {
        elements.push(Element::Partial(PartialElement::WikidotEmptyInlineOwner));
    }

    errors.append(&mut item_errors);
    *paragraph_safe &= item_paragraph_safe;
    parser.update(&sub_parser);
    if parser.settings().layout.legacy() {
        if let Some(split_idx) = wikidot_scored_void_split_index(&elements) {
            let mut escaped = elements.split_off(split_idx);
            if matches!(
                escaped.first(),
                Some(Element::Delayed(d)) if d.is_typography_boundary()
            ) {
                escaped.remove(0);
            }
            if escaped.last().is_some_and(is_wikidot_void_or_clear_div) {
                parser.record_wikidot_crossed_ol_anchor_bare();
            }
            return Ok(split_list_item(depth, list_type, elements, escaped));
        }
        if let Some(escaped) = wikidot_split_scored_anchor_blockquote(&mut elements) {
            return Ok(split_list_item(depth, list_type, elements, escaped));
        }
        if let Some(escaped) = wikidot_split_trailing_unscored_div(
            &mut elements,
            sub_parser.full_text().inner(),
            content_start,
            sub_parser.current().span_start(),
        ) {
            return Ok(split_list_item(depth, list_type, elements, escaped));
        }
    }
    Ok(ListItemStep::Item((depth, list_type, elements), ends_run))
}

fn control_only_empty_list_element<'t>(token: Token) -> Element<'t> {
    let ltype = get_list_type(token).unwrap_or(ListType::Bullet);
    let mut attributes = AttributeMap::new();
    attributes.insert(
        crate::tree::WIKIDOT_CONTROL_ONLY_LIST_ITEM_MARKER,
        std::borrow::Cow::Borrowed(""),
    );
    Element::List {
        ltype,
        attributes: AttributeMap::new(),
        items: Box::new(vec![ListItem::Elements {
            attributes,
            elements: Box::new(Vec::new()),
        }]),
        wikidot_explicit_block: false,
        wikidot_unclosed: false,
        wikidot_marker_head_spawn: false,
    }
}

fn split_list_item<'t>(
    depth: usize,
    list_type: ListType,
    elements: Vec<Element<'t>>,
    escaped: Vec<Element<'t>>,
) -> ListItemStep<'t> {
    ListItemStep::Split {
        control: Some((depth, list_type, elements)),
        escaped,
        escaped_split: None,
        escaped_safe: false,
        run_leaf: None,
    }
}

fn should_end_note_collapsible_list_run(
    in_note: bool,
    pending_collapsible_closer: bool,
    elements: &[Element<'_>],
) -> bool {
    in_note
        && pending_collapsible_closer
        && elements
            .iter()
            .any(|element| matches!(element, Element::Collapsible { .. }))
}

fn append_absorbed_heading_elements<'t>(
    heading_elements: Elements<'t>,
    elements: &mut Vec<Element<'t>>,
    escaped_out: &mut Option<&mut Vec<Element<'t>>>,
) {
    match heading_elements {
        Elements::None => {}
        Elements::Single(el) => elements.push(el),
        Elements::Multiple(mut list) => {
            if !list.is_empty() {
                elements.push(list.remove(0));
                if let Some(escaped) = escaped_out.as_deref_mut() {
                    escaped.extend(list);
                } else {
                    elements.extend(list);
                }
            }
        }
    }
}

fn append_crossed_container_elements<'t>(
    list: Vec<Element<'t>>,
    elements: &mut Vec<Element<'t>>,
    escaped: &mut Vec<Element<'t>>,
) {
    let mut iter = list.into_iter();
    if let Some(first_el) = iter.next() {
        if wikidot_split_crossed_container_element(first_el, elements, escaped) {
            escaped.extend(iter);
        } else {
            elements.extend(iter);
        }
    }
}

fn splice_run_leaf_body<'t>(
    elements: &mut Vec<Element<'t>>,
    at: usize,
    body: Vec<Element<'t>>,
) {
    elements.splice(at..at, body);
}

fn split_items_trailing<'t>(
    rest_flat: Vec<Element<'t>>,
    rest_entries: Vec<ParagraphSplitEntry>,
    escape_safe: bool,
) -> Option<(Vec<Element<'t>>, Vec<ParagraphSplitEntry>, bool)> {
    if rest_entries.is_empty() {
        None
    } else {
        Some((rest_flat, rest_entries, escape_safe))
    }
}

#[inline(never)]
fn wikidot_line_ends_with_scored_anchor_close(
    source: &str,
    content_start: usize,
    content_end: usize,
) -> bool {
    let Some(line) = source.get(content_start..content_end) else {
        return false;
    };
    let trimmed = line.trim_end_matches(['\r', '\n']);
    let Some((before_bytes, tail)) = trimmed.as_bytes().split_last_chunk::<6>() else {
        return false;
    };
    if !tail.eq_ignore_ascii_case(b"[[/a]]") {
        return false;
    }
    let Some(open_pos) = before_bytes
        .windows(4)
        .rposition(|window| window.eq_ignore_ascii_case(b"[[a_"))
    else {
        return false;
    };
    !before_bytes[open_pos + 4..]
        .windows(6)
        .any(|window| window.eq_ignore_ascii_case(b"[[/a]]"))
}

fn next_line_opens_list(parser: &Parser) -> bool {
    let mut probe = parser.clone();
    if probe.current().token == Token::Whitespace && probe.step().is_err() {
        return false;
    }
    matches!(
        probe.current().token,
        Token::BulletItem | Token::NumberedItem
    )
}

fn item_has_unclosed_span_open(elements: &[Element]) -> bool {
    let mut open = false;
    for element in elements {
        match element {
            Element::Partial(PartialElement::InlineSpanOpen(..)) => open = true,
            Element::Partial(PartialElement::InlineSpanClose(_)) => open = false,
            _ => {}
        }
    }
    open
}

#[inline(never)]
fn trim_space_after_scored_div_close(elements: &mut Vec<Element<'_>>) {
    let Some(close) = elements.iter().position(|element| {
        matches!(
            element,
            Element::Partial(PartialElement::WikidotBlockClose(
                crate::tree::WikidotBlockCloseKind::Div { scored: true, .. }
            ))
        )
    }) else {
        return;
    };
    if matches!(elements.get(close + 1), Some(Element::Text(text)) if text == " ") {
        elements.remove(close + 1);
    }
}

fn absorb_scored_div_close_line<'r, 't>(
    parser: &mut Parser<'r, 't>,
    elements: &mut Vec<Element<'t>>,
    errors: &mut Vec<ParseError>,
) -> Result<bool, ParseError> {
    let mut probe = parser.clone();
    if probe.current().token == Token::LineBreak {
        probe.step()?;
    }
    if probe.current().token != Token::LeftBlockEnd {
        return Ok(false);
    }
    let mut close = probe.clone();
    let Ok(name) = close.get_end_block() else {
        return Ok(false);
    };
    if !name.eq_ignore_ascii_case("div") {
        return Ok(false);
    }
    while close.current().token == Token::Whitespace {
        close.step()?;
    }
    match close.current().token {
        Token::LineBreak => {
            let mut after = close.clone();
            if after.step().is_err() || !next_line_opens_list(&after) {
                return Ok(false);
            }
        }
        Token::ParagraphBreak
        | Token::InputEnd
        | Token::LeftBlock
        | Token::LeftBlockEnd => return Ok(false),
        _ => {}
    }
    let close_conditions = [
        ParseCondition::current(Token::LineBreak),
        ParseCondition::current(Token::ParagraphBreak),
        ParseCondition::current(Token::InputEnd),
        ParseCondition::source_line_start(Token::BulletItem),
        ParseCondition::source_line_start(Token::NumberedItem),
    ];
    let result =
        collect_consume_keep_split(&mut probe, RULE_LIST, &close_conditions, &[], None)?;
    let ((extra, last, escape), step_errors, _) = result.into();
    if escape.is_some()
        || !matches!(
            last.token,
            Token::LineBreak
                | Token::ParagraphBreak
                | Token::InputEnd
                | Token::BulletItem
                | Token::NumberedItem
        )
        || !extra.iter().any(|el| {
            matches!(
                el,
                Element::Partial(PartialElement::WikidotBlockClose(
                    crate::tree::WikidotBlockCloseKind::Div { .. }
                ))
            )
        })
    {
        return Ok(false);
    }
    elements.extend(extra);
    errors.extend(step_errors);
    parser.update(&probe);
    Ok(true)
}

fn absorb_empty_span_close_line<'r, 't>(
    parser: &mut Parser<'r, 't>,
    elements: &mut Vec<Element<'t>>,
) -> Result<bool, ParseError> {
    let mut probe = parser.clone();
    if matches!(
        probe.current().token,
        Token::LineBreak | Token::ParagraphBreak
    ) {
        probe.step().expect("step past break token");
    }
    loop {
        while probe.current().token == Token::Whitespace {
            probe.step()?;
        }
        if !matches!(
            probe.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) {
            break;
        }
        probe.step().expect("step past extra break token");
    }
    if probe.current().token != Token::LeftBlockEnd {
        return Ok(false);
    }
    let close_start = probe.current().span_start();
    let mut close = probe.clone();
    let Ok(name) = close.get_end_block() else {
        return Ok(false);
    };
    if !name.eq_ignore_ascii_case("span") {
        return Ok(false);
    }
    let close_end = close.current().span_start();
    while close.current().token == Token::Whitespace {
        close.step()?;
    }
    if close.current_slice() == "\\"
        && close.look_ahead(0).is_some_and(|tok| {
            matches!(tok.token, Token::LineBreak | Token::ParagraphBreak)
        })
    {
        close.step()?;
    }
    if !matches!(
        close.current().token,
        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
    ) {
        return Ok(false);
    }
    if close.current().token == Token::LineBreak {
        close.step()?;
    }
    let source = parser.full_text().inner();
    elements.push(Element::Partial(PartialElement::InlineSpanClose(Box::new(
        source[close_start..close_end].into(),
    ))));
    parser.update(&close);
    Ok(true)
}

pub(super) fn wikidot_innermost_anchor_before_is_scored(
    source: &str,
    pos: usize,
) -> bool {
    let prefix = source.get(..pos).unwrap_or("");
    let lower = prefix.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut depth_stack: Vec<bool> = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel) = lower.get(cursor..).and_then(|rest| rest.find("[[")) {
        let start = cursor + rel;
        let rest = &lower[start + 2..];
        if let Some(after_slash) = rest.strip_prefix('/') {
            if let Some(close_rel) = after_slash.find("]]") {
                let name = after_slash[..close_rel].trim();
                if name == "a" || name == "anchor" {
                    depth_stack.pop();
                }
                cursor = start + 3 + close_rel + 2;
                continue;
            }
        } else if rest.starts_with('a') {
            let after_a = start + 3;
            let scored = bytes.get(after_a) == Some(&b'_');
            let after_flag = if scored { after_a + 1 } else { after_a };
            let valid_head = bytes.get(after_flag..after_flag + 2)
                == Some(b"]]".as_slice())
                || bytes
                    .get(after_flag)
                    .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'));
            if valid_head && let Some(end_rel) = lower[after_flag..].find("]]") {
                depth_stack.push(scored);
                cursor = after_flag + end_rel + 2;
                continue;
            }
        }
        cursor = start + 2;
    }
    depth_stack.last().copied().unwrap_or(false)
}

#[inline(never)]
fn wikidot_first_nested_anchor_chain_is_scored(slice: &str) -> bool {
    let lower = slice.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut cursor = 0usize;
    let mut depth = 0usize;
    let mut started = false;
    let mut last_opened_scored = false;
    while let Some(rel) = lower.get(cursor..).and_then(|rest| rest.find("[[")) {
        let start = cursor + rel;
        let rest = &lower[start + 2..];
        if let Some(after_slash) = rest.strip_prefix('/') {
            if let Some(close_rel) = after_slash.find("]]") {
                let name = after_slash[..close_rel].trim();
                if (name == "a" || name == "anchor") && depth > 0 {
                    depth -= 1;
                    if depth == 0 && started {
                        return last_opened_scored;
                    }
                }
                cursor = start + 3 + close_rel + 2;
                continue;
            }
        } else if rest.starts_with('a') {
            let after_a = start + 3;
            let scored = bytes.get(after_a) == Some(&b'_');
            let after_flag = if scored { after_a + 1 } else { after_a };
            let valid_head = bytes.get(after_flag..after_flag + 2)
                == Some(b"]]".as_slice())
                || bytes
                    .get(after_flag)
                    .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'));
            if valid_head && let Some(end_rel) = lower[after_flag..].find("]]") {
                started = true;
                depth += 1;
                last_opened_scored = scored;
                cursor = after_flag + end_rel + 2;
                continue;
            }
        }
        cursor = start + 2;
    }
    false
}

fn wikidot_list_suppressed_by_scored_anchor_close(source: &str, start: usize) -> bool {
    let outer_scored = wikidot_innermost_anchor_before_is_scored(source, start);
    let mut cursor = start;
    let mut saw_item = false;
    let mut last_item_line = "";
    while cursor < source.len() {
        let rest = &source[cursor..];
        let line_end = rest.find('\n').map_or(source.len(), |rel| cursor + rel);
        let line = source[cursor..line_end].trim_end_matches('\r');
        let trimmed_start = line.trim_start_matches([' ', '\t']);
        let marker_len = trimmed_start
            .bytes()
            .take_while(|b| matches!(b, b'*' | b'#'))
            .count();
        if marker_len > 0
            && trimmed_start
                .as_bytes()
                .get(marker_len)
                .is_some_and(|b| matches!(b, b' ' | b'\t'))
        {
            saw_item = true;
            last_item_line = line;
            cursor = if line_end < source.len() {
                line_end + 1
            } else {
                source.len()
            };
            continue;
        }
        break;
    }
    if !saw_item {
        return false;
    }
    if !outer_scored && !wikidot_first_nested_anchor_chain_is_scored(last_item_line) {
        return false;
    }
    let tail = source[cursor..].trim_start_matches([' ', '\t']);
    let Some(after_close) = tail
        .get(..6)
        .filter(|prefix| prefix.eq_ignore_ascii_case("[[/a]]"))
        .map(|_| &tail[6..])
    else {
        return false;
    };
    if after_close.trim().is_empty() {
        return true;
    }
    let mut rest = after_close.trim_start_matches([' ', '\t', '\r']);
    let mut newlines = 0usize;
    while let Some(next) = rest.strip_prefix('\n') {
        newlines += 1;
        rest = next.trim_start_matches([' ', '\t', '\r']);
    }
    if newlines > 2 {
        return false;
    }
    let lower = rest.to_ascii_lowercase();
    if !lower.starts_with("[[span_") {
        return false;
    }
    let Some(head_end) = lower.find("]]") else {
        return false;
    };
    let body_and_after = &lower[head_end + 2..];
    let Some(span_close) = body_and_after.find("[[/span]]") else {
        return false;
    };
    let span_body = body_and_after[..span_close].trim();
    let after_span = body_and_after[span_close + "[[/span]]".len()..].trim();
    if after_span.is_empty() {
        return true;
    }
    span_body.starts_with("[[table") && span_body.ends_with("[[/table]]")
}

fn absorb_scored_anchor_close_line<'r, 't>(
    parser: &mut Parser<'r, 't>,
    elements: &mut Vec<Element<'t>>,
) -> Result<bool, ParseError> {
    let mut probe = parser.clone();
    if matches!(
        probe.current().token,
        Token::LineBreak | Token::ParagraphBreak
    ) {
        probe.step().expect("step past break token");
    }
    while probe.current().token == Token::Whitespace {
        probe.step()?;
    }
    if probe.current().token != Token::LeftBlockEnd {
        return Ok(false);
    }
    let close_start = probe.current().span_start();
    let mut close = probe.clone();
    let Ok(name) = close.get_end_block() else {
        return Ok(false);
    };
    if !name.eq_ignore_ascii_case("a") {
        return Ok(false);
    }
    let close_end = close.current().span_start();
    while close.current().token == Token::Whitespace {
        close.step()?;
    }
    if !matches!(
        close.current().token,
        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
    ) {
        return Ok(false);
    }
    if matches!(
        close.current().token,
        Token::LineBreak | Token::ParagraphBreak
    ) {
        close.step()?;
    }
    let source = parser.full_text().inner();
    elements.push(Element::Partial(PartialElement::InlineAnchorClose(
        Box::new(source[close_start..close_end].into()),
    )));
    close.leave_wikidot_anchor_body();
    parser.update(&close);
    Ok(true)
}

fn wikidot_scored_anchor_trailer_is_block_stop(parser: &Parser<'_, '_>) -> bool {
    if parser.current().token == Token::InputEnd {
        return true;
    }
    let rest = parser
        .full_text()
        .inner()
        .get(parser.current().span_start()..)
        .unwrap_or("")
        .trim_start_matches([' ', '\t']);
    let lower = rest.to_ascii_lowercase();
    if lower.starts_with("> ") || lower.starts_with("----") {
        return true;
    }
    if lower.starts_with('+') {
        let after_plus = lower.trim_start_matches('+');
        let after_star = after_plus.strip_prefix('*').unwrap_or(after_plus);
        if after_star.starts_with([' ', '\t']) {
            return true;
        }
    }
    if let Some(after_open) = lower.strip_prefix("[[") {
        let name = after_open.strip_prefix('/').unwrap_or(after_open);
        for block in [
            "div",
            "ul",
            "ol",
            "collapsible",
            "note",
            "==",
            "=",
            ">",
            "<",
            "tabview",
        ] {
            if let Some(rem) = name.strip_prefix(block) {
                let rem = rem.strip_prefix('_').unwrap_or(rem);
                if rem.starts_with("]]") || rem.starts_with([' ', '\t', '\r', '\n']) {
                    return true;
                }
            }
        }
    }
    false
}

fn wikidot_item_multiline_embed_swallowed_close(
    source: &str,
    content_start: usize,
    content_end: usize,
    elements: &[Element<'_>],
) -> bool {
    let has_embed_result = elements.iter().any(|element| match element {
        Element::Embed(_) => true,
        Element::Container(container) => {
            container.ctype() == crate::tree::ContainerType::Div
                && container
                    .attributes()
                    .get()
                    .get("class")
                    .is_some_and(|class| class == "error-block")
        }
        _ => false,
    });
    if !has_embed_result {
        return false;
    }
    let span = source
        .get(content_start..content_end)
        .unwrap_or("")
        .trim_end_matches(['\r', '\n']);
    let lower = span.to_ascii_lowercase();
    let mut cursor = 0usize;
    while let Some(rel) = lower.get(cursor..).and_then(|rest| rest.find("[[embed")) {
        let open_pos = cursor + rel;
        if let Some(close_rel) = lower[open_pos..].find("[[/embed") {
            let inner = &lower[open_pos..open_pos + close_rel];
            if inner
                .match_indices('\n')
                .any(|(newline, _)| !inner[..newline].ends_with(" _"))
            {
                return true;
            }
            cursor = open_pos + close_rel + "[[/embed".len();
        } else {
            break;
        }
    }
    false
}

fn next_line_is_plain_continuation(parser: &Parser) -> bool {
    let mut probe = parser.clone();
    if probe.current().token == Token::LineBreak && probe.step().is_err() {
        return false;
    }
    while probe.current().token == Token::Whitespace {
        if probe.step().is_err() {
            return false;
        }
    }
    !matches!(
        probe.current().token,
        Token::LineBreak
            | Token::ParagraphBreak
            | Token::InputEnd
            | Token::Quote
            | Token::BulletItem
            | Token::NumberedItem
            | Token::LeftBlock
            | Token::LeftBlockStar
            | Token::LeftBlockEnd
            | Token::LeftComment
    )
}

fn rewind_to_item_break<'r, 't>(
    parser: &mut Parser<'r, 't>,
    mut item_start: Parser<'r, 't>,
    item_end: usize,
) {
    while item_start.current().span_end() < item_end && item_start.step().is_ok() {}
    parser.update(&item_start);
}

fn flat_close_left_inline_residue(escaped: &[Element]) -> bool {
    escaped.iter().any(|element| match element {
        Element::Partial(PartialElement::WikidotBlockClose(_)) => false,
        Element::Text(text) => text.chars().any(|c| c != ' ' && c != '\t'),
        Element::LineBreak | Element::LineBreaks(_) => false,
        _ => true,
    })
}

fn next_line_is_orphan_closer(parser: &Parser) -> bool {
    let mut probe = parser.clone();
    loop {
        match probe.current().token {
            Token::Whitespace | Token::LineBreak => {
                if probe.step().is_err() {
                    return false;
                }
            }
            Token::LeftBlockEnd => {
                return parser
                    .wikidot_block_pair_at_closer_byte(probe.current().span_start())
                    .is_none();
            }
            _ => return false,
        }
    }
}

/// Live Wikidot does not split a list at a comment-only line between items:
/// the comment line disappears and the following item continues the list. The
/// continuation only happens when the next marker is the same list kind; any
/// other next line leaves the comment to the surrounding parser.
fn skip_wikidot_list_comment_lines<'r, 't>(
    parser: &mut Parser<'r, 't>,
    depths: &[(usize, ListType, Vec<Element<'t>>)],
) -> Result<bool, ParseError> {
    if !parser.settings().layout.legacy() {
        return Ok(false);
    }
    let Some((_, last_type, _)) = depths.last() else {
        return Ok(false);
    };
    let expected = match last_type {
        ListType::Bullet => Token::BulletItem,
        ListType::Numbered => Token::NumberedItem,
        ListType::Generic => return Ok(false),
    };

    let state = parser.get_mutable_state();
    let mut candidate = parser.clone();
    let mut skipped = false;
    loop {
        let mut probe = candidate.clone();
        if probe.current().token == Token::Whitespace {
            probe.step()?;
        }
        if probe.current().token != Token::LeftComment {
            break;
        }
        if consume_valid_comment(&mut probe).is_err()
            || probe.current().token != Token::LineBreak
        {
            parser.reset_mutable_state(state);
            return Ok(false);
        }
        probe.step()?;
        candidate = probe;
        skipped = true;
    }
    if !skipped {
        parser.reset_mutable_state(state);
        return Ok(false);
    }

    let mut probe = candidate.clone();
    if probe.current().token == Token::Whitespace {
        probe.step()?;
    }
    if probe.current().token != expected {
        parser.reset_mutable_state(state);
        return Ok(false);
    }
    parser.update(&candidate);
    Ok(true)
}

fn at_lost_owner_close<'r, 't>(parser: &Parser<'r, 't>) -> bool {
    if !parser.quote_boundary_closes_body()
        || !matches!(
            parser.current().token,
            Token::BulletItem | Token::NumberedItem
        )
    {
        return false;
    }

    let mut close = parser.clone();
    if close.step().is_err() || close.current().token != Token::Whitespace {
        return false;
    }
    if close.step().is_err() {
        return false;
    }
    let Ok(name) = close.get_end_block() else {
        return false;
    };
    let owner_matches = (name.eq_ignore_ascii_case("div")
        && parser.in_wikidot_div_body())
        || (name.eq_ignore_ascii_case("collapsible") && parser.in_wikidot_collapsible());
    if !owner_matches {
        return false;
    }
    let _ = close.get_optional_space();
    matches!(
        close.current().token,
        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
    )
}

fn parse_list_depth<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<Option<usize>, ParseError> {
    let current = parser.current();
    let depth = match current.token {
        Token::Whitespace => {
            let depth = current.len();
            parser.step()?;
            depth
        }
        Token::BulletItem | Token::NumberedItem => 0,
        _ => {
            return Ok(None);
        }
    };
    Ok(Some(depth))
}

fn quoted_item_closes_body<'r, 't>(parser: &Parser<'r, 't>) -> bool {
    parser.in_quote_body()
        && list_item_marker_here(parser).is_some()
        && parser
            .look_ahead(1)
            .is_some_and(|token| token.token == Token::LeftBlockEnd)
        && {
            let mut closer = parser.clone();
            closer.step_n(2).is_ok() && closer.at_body_end_boundary()
        }
}

fn quoted_item_indent(parser: &Parser) -> Option<usize> {
    if !parser.in_quote_body() {
        return None;
    }
    parser.wikidot_quoted_list_line_indent(parser.current().span_start())
}

pub(crate) fn list_item_marker_here(parser: &Parser) -> Option<ListType> {
    let list_type = get_list_type(parser.current().token)?;
    let mut step = parser.clone();
    step.step().ok()?;
    if step.current().token != Token::Whitespace || step.current_slice().len() != 1 {
        return None;
    }
    Some(list_type)
}

pub(crate) fn collect_gate_body_list_line<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<
    'r,
    't,
    (
        Vec<Element<'t>>,
        bool,
        Option<crate::parsing::collect::CollectSplitEscape<'t>>,
    ),
> {
    parser.step()?;
    parser.step()?;
    let close_conditions = [
        ParseCondition::current(Token::LineBreak),
        ParseCondition::current(Token::ParagraphBreak),
        ParseCondition::current(Token::InputEnd),
        ParseCondition::current(Token::BulletItem),
        ParseCondition::current(Token::NumberedItem),
    ];
    let restore_line = if parser.settings().layout.legacy() {
        let previous = parser.in_wikidot_single_line_content();
        parser.set_in_wikidot_single_line_content(true);
        Some(previous)
    } else {
        None
    };
    let result =
        collect_consume_keep_split(parser, RULE_LIST, &close_conditions, &[], None);
    if let Some(previous) = restore_line {
        parser.set_in_wikidot_single_line_content(previous);
    }
    let result = result?;
    Ok(result.map(|(elements, last, escape)| {
        let ends_run = matches!(last.token, Token::ParagraphBreak | Token::InputEnd);
        (elements, ends_run, escape)
    }))
}

fn collect_list_item_elements<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<
    'r,
    't,
    (
        Vec<Element<'t>>,
        bool,
        bool,
        Option<crate::parsing::collect::CollectSplitEscape<'t>>,
    ),
> {
    // A list marker that does not begin its source line is literal text in
    // live Wikidot: `* item# item` is one item whose body reads `item# item`.
    // The preprocessor glues a comment-led continuation onto the previous
    // line, so those markers reach the collect without a break token while
    // sitting mid-line in the source.
    let close_conditions = [
        ParseCondition::current(Token::LineBreak),
        ParseCondition::current(Token::ParagraphBreak),
        ParseCondition::current(Token::InputEnd),
        ParseCondition::source_line_start(Token::BulletItem),
        ParseCondition::source_line_start(Token::NumberedItem),
        ParseCondition::QuotePreparedListMarker,
    ];

    let restore_legacy_line = parser.settings().layout.legacy();
    let previous_single_line = parser.in_wikidot_single_line_content();
    if restore_legacy_line {
        parser.set_in_wikidot_single_line_content(true);
    }
    if restore_legacy_line
        && !parser.discarding_hidden_body()
        && parser.wikidot_stack_accepts_table_cell_end()
    {
        parser.set_wikidot_list_cut_by_cell_end();
        parser.set_in_wikidot_single_line_content(previous_single_line);
        return Ok(crate::parsing::ParseSuccess::new(
            (Vec::new(), false, false, None),
            Vec::new(),
            false,
        ));
    }
    if restore_legacy_line
        && parser.native_blockquote_depth().is_some()
        && !parser.in_note()
    {
        parser.set_in_wikidot_single_line_content(previous_single_line);
        return collect_wikidot_quoted_list_item_elements(parser);
    }
    let result =
        collect_consume_keep_split(parser, RULE_LIST, &close_conditions, &[], None);
    if restore_legacy_line {
        parser.set_in_wikidot_single_line_content(previous_single_line);
    }
    let result = result?;
    Ok(result.map(|(elements, last, escape)| {
        let trailing_underscore_break = parser.settings().layout.legacy()
            && last.token == Token::ParagraphBreak
            && matches!(elements.last(), Some(Element::LineBreak))
            && parser
                .full_text()
                .inner()
                .get(..last.span_start())
                .is_some_and(|prefix| prefix.ends_with('_'));
        let ends_run = matches!(last.token, Token::InputEnd)
            || (last.token == Token::ParagraphBreak && !trailing_underscore_break);
        let ends_at_break =
            matches!(last.token, Token::LineBreak | Token::ParagraphBreak);
        (elements, ends_run, ends_at_break, escape)
    }))
}

fn collect_wikidot_quoted_list_item_elements<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<
    'r,
    't,
    (
        Vec<Element<'t>>,
        bool,
        bool,
        Option<crate::parsing::collect::CollectSplitEscape<'t>>,
    ),
> {
    let source = parser.full_text().inner();
    let here = parser.current().span_start().min(source.len());
    let line_start = source[..here].rfind('\n').map_or(0, |index| index + 1);
    let physical_depth = source[line_start..]
        .bytes()
        .take_while(|byte| *byte == b'>')
        .count();
    let required_depth = if physical_depth > 0 {
        physical_depth
    } else {
        parser.native_blockquote_depth().unwrap_or(0)
    };

    let mut elements = Vec::new();
    let mut errors = Vec::new();
    let mut paragraph_safe = true;
    let mut escape = None;
    let mut continued = false;

    loop {
        let (line_end, line_end_token) = std::iter::once(parser.current())
            .chain(parser.remaining().iter())
            .find(|token| {
                matches!(
                    token.token,
                    Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                )
            })
            .map(|token| (token.span_end(), token.token))
            .expect("tokenization always ends with input-end");
        let close_conditions = [
            ParseCondition::current(Token::LineBreak),
            ParseCondition::current(Token::ParagraphBreak),
            ParseCondition::current(Token::InputEnd),
            ParseCondition::source_line_start(Token::BulletItem),
            ParseCondition::source_line_start(Token::NumberedItem),
            ParseCondition::QuotePreparedListMarker,
            ParseCondition::AtSourceByte(line_end),
        ];

        let previous = parser.in_wikidot_single_line_content();
        parser.set_in_wikidot_single_line_content(true);
        let step = crate::parsing::collect::collect_consume_before_keep_split(
            parser,
            RULE_LIST,
            &close_conditions,
            &[],
            None,
        );
        parser.set_in_wikidot_single_line_content(previous);
        let ParseSuccess {
            item: (step_elements, last, step_escape),
            errors: step_errors,
            paragraph_safe: step_safe,
            ..
        } = step?;
        elements.extend(step_elements);
        errors.extend(step_errors);
        paragraph_safe &= step_safe;
        escape = escape.or(step_escape);

        if parser.current().span_start() >= line_end {
            if line_end_token == Token::LineBreak
                && escape.is_none()
                && matches!(elements.last(), Some(Element::LineBreak))
            {
                if advance_wikidot_quoted_list_continuation(parser, required_depth)? {
                    continued = true;
                    continue;
                }
                if parser.in_quote_body() && parser.current().token == Token::LineBreak {
                    parser.step()?;
                    return Ok(ParseSuccess::new(
                        (elements, false, true, escape),
                        errors,
                        paragraph_safe,
                    ));
                }
            }
            return Ok(ParseSuccess::new(
                (elements, true, false, escape),
                errors,
                paragraph_safe,
            ));
        }

        match last.token {
            Token::LineBreak => {
                parser.step()?;
                return Ok(ParseSuccess::new(
                    (elements, false, true, escape),
                    errors,
                    paragraph_safe,
                ));
            }
            Token::ParagraphBreak => {
                if !continued {
                    parser.step()?;
                }
                return Ok(ParseSuccess::new(
                    (elements, true, true, escape),
                    errors,
                    paragraph_safe,
                ));
            }
            _ => {
                let ends_run = last.token == Token::InputEnd;
                return Ok(ParseSuccess::new(
                    (elements, ends_run, false, escape),
                    errors,
                    paragraph_safe,
                ));
            }
        }
    }
}

fn advance_wikidot_quoted_list_continuation<'r, 't>(
    parser: &mut Parser<'r, 't>,
    required_depth: usize,
) -> Result<bool, ParseError> {
    if parser.in_quote_body() && parser.current().token != Token::Quote {
        let continues = !matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        );
        if continues {
            parser.clear_start_of_line();
        }
        return Ok(continues);
    }
    let mut probe = parser.clone();
    while probe.current().token == Token::Quote
        && probe
            .look_ahead(0)
            .is_some_and(|token| token.token == Token::LineBreak)
    {
        probe.step_n(2)?;
    }
    if probe.current().token != Token::Quote
        || probe.current_slice().len() != required_depth
    {
        return Ok(false);
    }
    probe.step()?;
    if probe.current().token != Token::Whitespace {
        return Ok(false);
    }
    probe.get_optional_space()?;
    if matches!(
        probe.current().token,
        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
    ) {
        return Ok(false);
    }
    parser.update(&probe);
    parser.clear_start_of_line();
    Ok(true)
}

fn consume_matching_quote_prefix<'r, 't>(
    parser: &mut Parser<'r, 't>,
    required_depth: usize,
) -> Result<bool, ParseError> {
    let mut probe = parser.clone();
    if probe.current().token != Token::Quote
        || probe.current_slice().len() != required_depth
    {
        return Ok(false);
    }
    probe.step()?;
    if probe.current().token != Token::Whitespace {
        return Ok(false);
    }
    probe.get_optional_space()?;
    if matches!(
        probe.current().token,
        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
    ) {
        return Ok(false);
    }
    parser.update(&probe);
    parser.clear_start_of_line();
    Ok(true)
}

fn wikidot_scored_alias_open_at_list_next_line<'r, 't>(parser: &Parser<'r, 't>) -> bool {
    if let Some(depth) = parser.native_blockquote_depth() {
        let mut probe = parser.clone();
        if !consume_matching_quote_prefix(&mut probe, depth).unwrap_or(false) {
            return false;
        }
        return crate::parsing::paragraph::wikidot_scored_alias_open_here(&probe);
    }
    crate::parsing::paragraph::wikidot_scored_alias_open_here(parser)
}

/// Live Wikidot removes the line break that follows a paired scored inline
/// close, so the next source line joins the current list item as inline text.
/// The line-start rules do not fire on the joined line: a * or # there is
/// literal, not a new list item. `absorb_lead` additionally joins a line that
/// opens with a paired scored alias opener (its own rule eats the break in
/// front of it); afterwards the closer-side loop takes over.
#[inline(never)]
fn wikidot_has_unclosed_inline_anchor_open(elements: &[Element<'_>]) -> bool {
    let mut depth = 0usize;
    for element in elements {
        match element {
            Element::Partial(PartialElement::InlineAnchorOpen(..)) => depth += 1,
            Element::Partial(PartialElement::InlineAnchorClose(_)) => {
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
    }
    depth > 0
}

/// When a list item contains a scored anchor/span that emitted a pre-Span
/// block (`HorizontalRule` or `ClearFloat`) followed by additional block-level
/// elements, Wikidot's `Horiz`/`ClearFloat` emits a blank line after the first
/// void block, terminating the list run before subsequent blocks.
#[inline(never)]
fn is_wikidot_void_or_clear_div(el: &Element<'_>) -> bool {
    matches!(el, Element::HorizontalRule | Element::ClearFloat(_))
        || matches!(
            el,
            Element::Container(c)
                if c.ctype() == crate::tree::ContainerType::Div
                    && c.attributes()
                        .get()
                        .get("style")
                        .is_some_and(|st| st.starts_with("clear:"))
        )
}

pub(crate) fn wikidot_scored_void_split_index(elements: &[Element<'_>]) -> Option<usize> {
    for idx in 1..elements.len() {
        if matches!(
            &elements[idx],
            Element::Delayed(d) if d.is_typography_boundary()
        ) && matches!(
            &elements[idx - 1],
            Element::Container(c) if matches!(c.ctype(), crate::tree::ContainerType::Header(_))
        ) && elements.get(idx + 1).is_some_and(|next| {
            is_wikidot_void_or_clear_div(next)
                || matches!(
                    next,
                    Element::Container(c) if matches!(c.ctype(), crate::tree::ContainerType::Header(_))
                )
        }) {
            return Some(idx);
        }
    }
    if let Some(first_void) = elements.iter().position(is_wikidot_void_or_clear_div)
        && elements
            .get(first_void + 1)
            .is_some_and(is_wikidot_void_or_clear_div)
    {
        return Some(first_void + 1);
    }
    None
}

/// If a scored anchor inside a list/definition item expanded into a
/// `Blockquote` container, Wikidot closes the list/deflist inside the
/// blockquote so libtidy drops the empty blockquote and moves its body
/// (and any trailing elements) outside the list.
#[inline(never)]
pub(crate) fn wikidot_split_scored_anchor_blockquote<'t>(
    elements: &mut Vec<Element<'t>>,
) -> Option<Vec<Element<'t>>> {
    let mut found = None;
    for (index, element) in elements.iter().enumerate() {
        if let Element::Container(container) = element
            && container.ctype() == crate::tree::ContainerType::Blockquote
        {
            found = Some((index, container.elements().to_vec()));
            break;
        }
    }
    let (bq_idx, mut escaped) = found?;
    let has_empty_anchor_before = elements[..bq_idx]
        .iter()
        .any(|el| matches!(el, Element::Anchor { elements, .. } if elements.is_empty()));
    if !has_empty_anchor_before {
        return None;
    }
    escaped.extend(elements.drain(bq_idx + 1..));
    elements.truncate(bq_idx);
    Some(escaped)
}

#[inline(never)]
fn wikidot_split_trailing_unscored_div<'t>(
    elements: &mut Vec<Element<'t>>,
    source: &str,
    content_start: usize,
    item_end: usize,
) -> Option<Vec<Element<'t>>> {
    if elements.len() < 2 {
        return None;
    }
    let slice = source.get(content_start..item_end)?;
    let lower = slice.to_ascii_lowercase();
    let last_div_open = lower.rfind("[[div]]")?;
    if !lower[..last_div_open].contains("\\\n") {
        return None;
    }
    match elements.last_mut() {
        Some(Element::Container(div))
            if div.ctype() == crate::tree::ContainerType::Div
                && div.attributes().get().is_empty()
                && div.elements().iter().any(|el| {
                    matches!(
                        el,
                        Element::Container(inner)
                            if inner.ctype() == crate::tree::ContainerType::Paragraph
                    )
                }) =>
        {
            let escaped = std::mem::take(div.elements_mut());
            elements.pop();
            Some(escaped)
        }
        _ => None,
    }
}

fn wikidot_unscored_crossed_container_open_here(source: &str, start: usize) -> bool {
    let Some(rest) = source.get(start..) else {
        return false;
    };
    let bytes = rest.as_bytes();
    if bytes.len() < 7 || bytes[0] != b'[' || bytes[1] != b'[' {
        return false;
    }
    let after = &rest[2..];
    for kw in ["div", "note", "collapsible"] {
        if after.len() > kw.len()
            && after.as_bytes()[..kw.len()].eq_ignore_ascii_case(kw.as_bytes())
        {
            let next = after.as_bytes()[kw.len()];
            if matches!(next, b']' | b' ' | b'\t' | b'\n' | b'\r') {
                return true;
            }
        }
    }
    false
}

#[inline(never)]
fn wikidot_split_crossed_container_element<'t>(
    element: Element<'t>,
    elements: &mut Vec<Element<'t>>,
    escaped: &mut Vec<Element<'t>>,
) -> bool {
    match element {
        Element::Container(mut container)
            if container.ctype() == crate::tree::ContainerType::Div =>
        {
            let inner = std::mem::take(container.elements_mut());
            if !container.attributes().get().is_empty() {
                elements.push(Element::Container(container));
            }
            escaped.extend(inner);
            true
        }
        Element::Container(mut container)
            if container.ctype() == crate::tree::ContainerType::Note =>
        {
            let inner = std::mem::take(container.elements_mut());
            elements.push(Element::Container(container));
            escaped.extend(inner);
            true
        }
        Element::Collapsible(mut collapsible) => {
            let inner = std::mem::take(&mut collapsible.elements);
            collapsible.unfolded_tail_start = None;
            elements.push(Element::Collapsible(collapsible));
            escaped.extend(inner);
            true
        }
        other => {
            elements.push(other);
            false
        }
    }
}

/// Pre-Span line-start block rules (`Header`, `ClearFloat`, `HorizontalRule`)
/// run before `Span`/`Anchorlink` in Wikidot PHP and emit blank lines around
/// their token. A scored alias close eats the leading newline so the single
/// block joins the list item, while the trailing blank line ends the list run.
#[inline(never)]
fn absorb_wikidot_scored_prespan_block<'r, 't>(
    parser: &mut Parser<'r, 't>,
    elements: &mut Vec<Element<'t>>,
    errors: &mut Vec<ParseError>,
    paragraph_safe: &mut bool,
    escaped_out: &mut Option<&mut Vec<Element<'t>>>,
) -> Result<Option<bool>, ParseError> {
    if !parser.settings().layout.legacy() {
        return Ok(None);
    }
    let mut probe = parser.clone();
    while matches!(
        probe.current().token,
        Token::LineBreak | Token::ParagraphBreak
    ) {
        probe.step()?;
    }
    match probe.current().token {
        Token::ClearFloatBoth | Token::ClearFloatLeft | Token::ClearFloatRight => {
            if let Ok(cf_success) =
                super::clear_float::RULE_CLEAR_FLOAT.try_consume(&mut probe)
            {
                debug_assert!(matches!(
                    probe.current().token,
                    Token::ClearFloatBoth
                        | Token::ClearFloatLeft
                        | Token::ClearFloatRight
                ));
                let _ = probe.step();
                if probe.current().token == Token::LineBreak {
                    let _ = probe.step();
                }
                parser.update(&probe);
                let (cf_elements, cf_errors, cf_safe) = cf_success.into();
                errors.extend(cf_errors);
                *paragraph_safe &= cf_safe;
                elements.extend(cf_elements);
                return Ok(Some(true));
            }
        }
        Token::TripleDash => {
            if let Ok(hr_success) =
                super::horizontal_rule::RULE_HORIZONTAL_RULE.try_consume(&mut probe)
            {
                parser.update(&probe);
                let (hr_elements, hr_errors, hr_safe) = hr_success.into();
                errors.extend(hr_errors);
                *paragraph_safe &= hr_safe;
                elements.extend(hr_elements);
                return Ok(Some(true));
            }
        }
        Token::Heading => {
            let heading_line = probe
                .full_text()
                .inner()
                .get(probe.current().span_start()..)
                .and_then(|rest| rest.split('\n').next())
                .unwrap_or("");
            if wikidot_has_unclosed_inline_anchor_open(elements)
                && heading_line.to_ascii_lowercase().contains("[[/a]]")
            {
                return Ok(Some(true));
            }
            if let Ok(heading_success) =
                super::header::RULE_HEADER.try_consume(&mut probe)
            {
                if probe.current().token == Token::LineBreak {
                    let _ = probe.step();
                }
                parser.update(&probe);
                let (heading_elements, heading_errors, heading_safe) =
                    heading_success.into();
                errors.extend(heading_errors);
                *paragraph_safe &= heading_safe;
                append_absorbed_heading_elements(heading_elements, elements, escaped_out);
                return Ok(Some(true));
            }
        }
        Token::LeftBlock => {
            if let Some(escaped) = escaped_out.as_deref_mut()
                && wikidot_unscored_crossed_container_open_here(
                    probe.full_text().inner(),
                    probe.current().span_start(),
                )
                && let Ok(block_success) =
                    super::block::RULE_BLOCK.try_consume(&mut probe)
            {
                parser.update(&probe);
                let (block_elements, block_errors, block_safe) = block_success.into();
                errors.extend(block_errors);
                *paragraph_safe &= block_safe;
                match block_elements {
                    Elements::None => {}
                    Elements::Single(el) => {
                        let is_note = matches!(
                            &el,
                            Element::Container(c)
                                if c.ctype() == crate::tree::ContainerType::Note
                        );
                        if wikidot_split_crossed_container_element(el, elements, escaped)
                            && ((parser.in_wikidot_anchor_body()
                                && parser
                                    .full_text()
                                    .inner()
                                    .get(parser.current().span_start()..)
                                    .is_some_and(|rest| {
                                        let t = rest
                                            .trim_start_matches([' ', '\t', '\r', '\n']);
                                        t.get(..6).is_some_and(|h| {
                                            h.eq_ignore_ascii_case("[[/a]]")
                                        })
                                    }))
                                || (is_note
                                    && (parser.current().token == Token::Colon
                                        || (parser.current().token == Token::LineBreak
                                            && parser.look_ahead(0).is_some_and(
                                                |tok| tok.token == Token::Colon,
                                            )))))
                        {
                            escaped.push(Element::LineBreak);
                        }
                    }
                    Elements::Multiple(list) => {
                        append_crossed_container_elements(list, elements, escaped);
                    }
                }
                return Ok(Some(true));
            }
        }
        _ => {}
    }
    Ok(None)
}

#[allow(clippy::too_many_arguments)]
fn maybe_absorb_wikidot_scored_alias_line<'r, 't>(
    parser: &mut Parser<'r, 't>,
    elements: &mut Vec<Element<'t>>,
    errors: &mut Vec<ParseError>,
    paragraph_safe: &mut bool,
    ends_run: &mut bool,
    absorb_lead: bool,
    absorb_close: bool,
    absorb_after_anchor: bool,
    line_ends_scored_anchor_close: bool,
    absorbed_escaped: &mut Vec<Element<'t>>,
) -> Result<(), ParseError> {
    if absorb_lead || absorb_close || absorb_after_anchor {
        *ends_run |= absorb_wikidot_scored_alias_line(
            parser,
            elements,
            errors,
            paragraph_safe,
            absorb_lead,
            absorb_after_anchor || line_ends_scored_anchor_close,
            Some(absorbed_escaped),
        )?;
    }
    Ok(())
}

pub(crate) fn absorb_wikidot_scored_alias_line<'r, 't>(
    parser: &mut Parser<'r, 't>,
    elements: &mut Vec<Element<'t>>,
    errors: &mut Vec<ParseError>,
    paragraph_safe: &mut bool,
    absorb_lead: bool,
    force_first: bool,
    mut escaped_out: Option<&mut Vec<Element<'t>>>,
) -> Result<bool, ParseError> {
    let mut ends_run = false;
    let mut ends_at_break;
    let mut first = true;
    let mut just_closed_scored_anchor = false;
    loop {
        let lead = absorb_lead && first;
        let forced = (force_first && first) || just_closed_scored_anchor;
        just_closed_scored_anchor = false;
        first = false;
        let prev_ends_scored =
            ParagraphStack::wikidot_run_ends_with_scored_alias(elements);
        if parser.current().token == Token::InputEnd {
            break;
        }
        let quote_depth = parser.native_blockquote_depth();
        if !lead && !forced && !prev_ends_scored {
            if quote_depth.is_none()
                && wikidot_has_unclosed_inline_anchor_open(elements)
                && wikidot_innermost_anchor_before_is_scored(
                    parser.full_text().inner(),
                    parser.current().span_start(),
                )
                && parser
                    .full_text()
                    .inner()
                    .get(parser.current().span_start()..)
                    .and_then(|rest| {
                        let trimmed = rest.trim_start_matches([' ', '\t', '\r', '\n']);
                        trimmed
                            .get(..6)
                            .filter(|head| head.eq_ignore_ascii_case("[[/a]]"))
                            .map(|_| &trimmed[6..])
                    })
                    .is_some_and(|after| !after.trim().is_empty())
                && absorb_scored_anchor_close_line(parser, elements)?
            {
                ends_run = true;
                just_closed_scored_anchor = true;
                continue;
            }
            let mut probe = parser.clone();
            if let Some(depth) = quote_depth {
                if !consume_matching_quote_prefix(&mut probe, depth)? {
                    break;
                }
            } else {
                probe.clear_start_of_line();
            }
            while probe.current().token == Token::Whitespace {
                probe.step()?;
            }
            if !crate::parsing::paragraph::wikidot_scored_alias_open_here(&probe) {
                break;
            }
        }
        if quote_depth.is_none()
            && !lead
            && !forced
            && prev_ends_scored
            && parser.current().token == Token::Quote
        {
            break;
        }
        if lead {
            let mut probe = parser.clone();
            if let Some(depth) = quote_depth {
                if !consume_matching_quote_prefix(&mut probe, depth)? {
                    break;
                }
            } else {
                probe.clear_start_of_line();
            }
            while probe.current().token == Token::Whitespace {
                probe.step()?;
            }
            if probe.current().token == Token::InputEnd
                || !crate::parsing::paragraph::wikidot_scored_alias_open_here(&probe)
            {
                break;
            }
        }
        if quote_depth.is_none()
            && (prev_ends_scored || forced)
            && let Some(handled_break) = absorb_wikidot_scored_prespan_block(
                parser,
                elements,
                errors,
                paragraph_safe,
                &mut escaped_out,
            )?
        {
            ends_run = handled_break;
            break;
        }
        if let Some(depth) = quote_depth {
            if !consume_matching_quote_prefix(parser, depth)? {
                break;
            }
        } else {
            parser.clear_start_of_line();
        }
        while parser.current().token == Token::Whitespace {
            parser.step()?;
        }
        if parser.current().token == Token::InputEnd {
            break;
        }
        let close_conditions = [
            ParseCondition::current(Token::LineBreak),
            ParseCondition::current(Token::ParagraphBreak),
            ParseCondition::current(Token::InputEnd),
        ];
        let restore_line = if parser.settings().layout.legacy() {
            let previous = parser.in_wikidot_single_line_content();
            parser.set_in_wikidot_single_line_content(true);
            Some(previous)
        } else {
            None
        };
        let result =
            collect_consume_keep_split(parser, RULE_LIST, &close_conditions, &[], None);
        if let Some(previous) = restore_line {
            parser.set_in_wikidot_single_line_content(previous);
        }
        let ParseSuccess {
            item: (mut extra, last, escape),
            errors: step_errors,
            paragraph_safe: step_safe,
            ..
        } = result?;
        if let Some(escape) = escape {
            extra.extend(escape.into_layout().elements);
        }
        errors.extend(step_errors);
        *paragraph_safe &= step_safe;
        if extra.is_empty() {
            break;
        }
        let deferred_close = matches!(extra.first(), Some(Element::Anchor { .. }))
            && extra
                .iter()
                .skip(1)
                .any(|e| matches!(e, Element::Anchor { .. }));
        elements.extend(extra);
        ends_run = deferred_close
            || matches!(last.token, Token::ParagraphBreak | Token::InputEnd);
        ends_at_break = matches!(last.token, Token::LineBreak | Token::ParagraphBreak);
        if !ends_at_break {
            break;
        }
    }
    Ok(ends_run)
}

fn wikidot_item_is_only_footnote_block(elements: &[Element]) -> bool {
    let mut saw_block = false;
    for element in elements {
        match element {
            Element::LineBreak => {}
            Element::FootnoteBlock { .. } if !saw_block => saw_block = true,
            Element::Container(container)
                if !saw_block
                    && container.ctype() == crate::tree::ContainerType::Paragraph
                    && wikidot_item_is_only_footnote_block(container.elements()) =>
            {
                saw_block = true;
            }
            _ => return false,
        }
    }
    saw_block
}

fn footnote_block_in<'t>(elements: &[Element<'t>]) -> Option<Element<'t>> {
    for element in elements {
        match element {
            block @ Element::FootnoteBlock { .. } => return Some(block.clone()),
            Element::Container(container)
                if container.ctype() == crate::tree::ContainerType::Paragraph =>
            {
                if let Some(block) = footnote_block_in(container.elements()) {
                    return Some(block);
                }
            }
            _ => {}
        }
    }
    None
}

fn apply_run_leaf_list<'t>(
    elements: &mut Vec<Element<'t>>,
    list_count: usize,
    footnote_block_count: usize,
    last_depth_entry: Option<(usize, ListType)>,
    has_gate_escape: bool,
    run_leaf: Option<(usize, ListType, Vec<Element<'t>>)>,
) {
    if !has_gate_escape {
        fuse_run_leaf_list(
            elements,
            list_count,
            footnote_block_count,
            last_depth_entry,
            run_leaf,
        );
    } else if let Some((_, _, body)) = run_leaf {
        splice_run_leaf_body(elements, list_count + footnote_block_count, body);
    }
}

fn fuse_run_leaf_list<'t>(
    elements: &mut Vec<Element<'t>>,
    list_count: usize,
    footnote_block_count: usize,
    last_depth_entry: Option<(usize, ListType)>,
    run_leaf: Option<(usize, ListType, Vec<Element<'t>>)>,
) {
    let Some((leaf_depth, leaf_ltype, mut body)) = run_leaf else {
        return;
    };
    if body.len() != 1 {
        let at = list_count + footnote_block_count;
        elements.splice(at..at, body);
        return;
    }
    let leaf = body.pop().unwrap();
    let Element::List {
        ltype: leaf_list_ltype,
        items: leaf_items,
        attributes: leaf_attributes,
        wikidot_explicit_block: false,
        wikidot_marker_head_spawn: _,
        wikidot_unclosed: false,
    } = leaf
    else {
        elements.insert(list_count + footnote_block_count, leaf);
        return;
    };
    if list_count > 0
        && footnote_block_count == 0
        && last_depth_entry == Some((leaf_depth, leaf_ltype))
        && leaf_list_ltype == leaf_ltype
        && leaf_attributes == AttributeMap::new()
        && let Element::List {
            ltype: own_ltype,
            attributes: own_attributes,
            items: own_items,
            wikidot_explicit_block: false,
            wikidot_unclosed: false,
            ..
        } = &mut elements[list_count - 1]
        && *own_ltype == leaf_ltype
        && *own_attributes == AttributeMap::new()
    {
        own_items.extend(*leaf_items);
        return;
    }
    elements.insert(
        list_count + footnote_block_count,
        Element::List {
            ltype: leaf_list_ltype,
            items: leaf_items,
            attributes: leaf_attributes,
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        },
    );
}

fn collapse_wikidot_run_element<'t>(element: Element<'t>) -> Element<'t> {
    collapse_wikidot_run_element_in(element, true)
}

fn collapse_wikidot_run_element_in<'t>(
    element: Element<'t>,
    in_run: bool,
) -> Element<'t> {
    match element {
        Element::List {
            ltype,
            items,
            attributes,
            wikidot_explicit_block,
            wikidot_marker_head_spawn,
            wikidot_unclosed,
        } => {
            let child_in_run = in_run || !wikidot_explicit_block;
            let items = items
                .into_iter()
                .map(|item| match item {
                    ListItem::Elements {
                        attributes,
                        elements,
                    } => ListItem::Elements {
                        attributes,
                        elements: Box::new(
                            elements
                                .into_iter()
                                .map(|element| {
                                    collapse_wikidot_run_element_in(element, child_in_run)
                                })
                                .collect(),
                        ),
                    },
                    ListItem::SubList { element } => ListItem::SubList {
                        element: Box::new(collapse_wikidot_run_element_in(
                            *element,
                            child_in_run,
                        )),
                    },
                })
                .collect::<Vec<_>>()
                .into();
            let list = Element::List {
                ltype,
                items,
                attributes,
                wikidot_explicit_block,
                wikidot_marker_head_spawn,
                wikidot_unclosed,
            };
            if wikidot_explicit_block && in_run {
                hoist_fuse_wikidot_run_items(list)
            } else {
                collapse_wikidot_run_list(list)
            }
        }
        Element::Partial(PartialElement::ListItem(item)) => {
            let item = match item {
                ListItem::Elements {
                    attributes,
                    elements,
                } => ListItem::Elements {
                    attributes,
                    elements: Box::new(
                        elements
                            .into_iter()
                            .map(|element| {
                                collapse_wikidot_run_element_in(element, in_run)
                            })
                            .collect(),
                    ),
                },
                other => other,
            };
            Element::Partial(PartialElement::ListItem(item))
        }
        other => other,
    }
}

fn wikidot_run_formation_present(element: &Element) -> bool {
    match element {
        Element::List {
            items,
            wikidot_explicit_block,
            ..
        } => {
            *wikidot_explicit_block
                || items.iter().any(|item| match item {
                    ListItem::Elements { elements, .. } => {
                        elements.iter().any(wikidot_run_formation_present)
                    }
                    ListItem::SubList { element } => {
                        wikidot_run_formation_present(element)
                    }
                })
        }
        Element::Partial(PartialElement::ListItem(_)) => true,
        _ => false,
    }
}

fn collapse_wikidot_run_list<'t>(element: Element<'t>) -> Element<'t> {
    let Element::List {
        ltype,
        mut items,
        attributes,
        wikidot_explicit_block,
        wikidot_marker_head_spawn,
        wikidot_unclosed,
    } = element
    else {
        return element;
    };
    if !wikidot_explicit_block {
        items = items
            .into_iter()
            .flat_map(|item| {
                let ListItem::Elements { elements, .. } = &item else {
                    return vec![item];
                };
                if elements.len() == 1
                    && let Element::List {
                        items: inner_items,
                        wikidot_explicit_block: true,
                        ..
                    } = &elements[0]
                {
                    return *inner_items.clone();
                }
                vec![item]
            })
            .collect::<Vec<_>>()
            .into();
    }
    if wikidot_explicit_block {
        return Element::List {
            ltype,
            items,
            attributes,
            wikidot_explicit_block,
            wikidot_marker_head_spawn,
            wikidot_unclosed,
        };
    }
    let formation_present = match items.as_slice() {
        [ListItem::Elements { elements, .. }] => {
            elements.first().is_some_and(wikidot_run_formation_present)
        }
        [ListItem::SubList { element }] => wikidot_run_formation_present(element),
        _ => {
            return Element::List {
                ltype,
                items,
                attributes,
                wikidot_explicit_block,
                wikidot_marker_head_spawn,
                wikidot_unclosed,
            };
        }
    };
    if !formation_present {
        return Element::List {
            ltype,
            items,
            attributes,
            wikidot_explicit_block,
            wikidot_marker_head_spawn,
            wikidot_unclosed,
        };
    }
    let inner = match items.as_mut_slice() {
        [
            ListItem::Elements {
                elements: inner_elements,
                ..
            },
        ] if inner_elements.len() == 1
            || (inner_elements.len() == 2
                && matches!(inner_elements[1], Element::LineBreak)) =>
        {
            if inner_elements.len() == 2 {
                inner_elements.pop();
            }
            inner_elements.pop()
        }
        [ListItem::SubList { element }] => Some((**element).clone()),
        _ => None,
    };
    let inner = match inner {
        Some(inner @ Element::List { .. }) => inner,
        other => {
            if let Some(other) = other {
                items.clear();
                items.push(ListItem::Elements {
                    attributes: AttributeMap::new(),
                    elements: Box::new(vec![other]),
                });
            }
            return Element::List {
                ltype,
                items,
                attributes,
                wikidot_explicit_block,
                wikidot_marker_head_spawn,
                wikidot_unclosed,
            };
        }
    };
    hoist_wikidot_run_list(ltype, inner)
}

fn hoist_wikidot_run_list<'t>(native_ltype: ListType, inner: Element<'t>) -> Element<'t> {
    let Element::List {
        ltype,
        items,
        attributes,
        wikidot_explicit_block,
        wikidot_marker_head_spawn,
        wikidot_unclosed,
    } = inner
    else {
        return inner;
    };
    if !wikidot_explicit_block {
        return collapse_wikidot_run_list(Element::List {
            ltype,
            items,
            attributes,
            wikidot_explicit_block,
            wikidot_marker_head_spawn,
            wikidot_unclosed,
        });
    }
    let items = Box::new(items.into_iter().flat_map(fuse_wikidot_run_item).collect());
    Element::List {
        ltype: native_ltype,
        items,
        attributes,
        wikidot_explicit_block,
        wikidot_marker_head_spawn,
        wikidot_unclosed,
    }
}

fn hoist_fuse_wikidot_run_items<'t>(list: Element<'t>) -> Element<'t> {
    let Element::List {
        ltype,
        items,
        attributes,
        wikidot_explicit_block,
        wikidot_marker_head_spawn,
        wikidot_unclosed,
    } = list
    else {
        return list;
    };
    Element::List {
        ltype,
        items: Box::new(items.into_iter().flat_map(fuse_wikidot_run_item).collect()),
        attributes,
        wikidot_explicit_block,
        wikidot_marker_head_spawn,
        wikidot_unclosed,
    }
}

pub(crate) fn fuse_wikidot_run_item<'t>(item: ListItem<'t>) -> Vec<ListItem<'t>> {
    if let ListItem::SubList { element } = &item
        && let Element::List {
            items,
            wikidot_explicit_block: false,
            ..
        } = &**element
        && !items.is_empty()
    {
        let mut fused = Vec::new();
        let mut matched = true;
        for inner in items.iter() {
            match inner {
                ListItem::Elements { elements, .. } if elements.len() == 1 => {
                    fused.extend(fuse_wikidot_run_item(ListItem::Elements {
                        attributes: AttributeMap::new(),
                        elements: Box::new(vec![elements[0].clone()]),
                    }));
                }
                _ => {
                    matched = false;
                    break;
                }
            }
        }
        if matched {
            return fused;
        }
    }
    let ListItem::Elements {
        attributes,
        elements,
    } = item
    else {
        return vec![item];
    };
    match elements.as_slice() {
        [
            Element::List {
                items,
                wikidot_explicit_block: false,
                ..
            },
        ] if items
            .iter()
            .all(|item| matches!(item, ListItem::Elements { .. })) =>
        {
            items.as_ref().clone()
        }
        [partial @ Element::Partial(PartialElement::ListItem(_))] => {
            let promoted = match partial {
                Element::Partial(PartialElement::ListItem(ListItem::Elements {
                    elements: inner_elements,
                    ..
                })) if inner_elements.len() == 1 => match &inner_elements[0] {
                    Element::List {
                        items: body_items,
                        wikidot_explicit_block: false,
                        ..
                    } if body_items
                        .iter()
                        .all(|item| matches!(item, ListItem::Elements { .. })) =>
                    {
                        Some(body_items.clone())
                    }
                    _ => None,
                },
                _ => None,
            };
            if let Some(items) = promoted {
                return *items;
            }
            let flattened = flatten_wikidot_run_partial(partial);
            vec![ListItem::Elements {
                attributes,
                elements: Box::new(vec![flattened.unwrap_or_else(|| partial.clone())]),
            }]
        }
        [other] => vec![ListItem::Elements {
            attributes,
            elements: Box::new(vec![other.clone()]),
        }],
        _ => vec![ListItem::Elements {
            attributes,
            elements,
        }],
    }
}

fn flatten_wikidot_run_partial<'t>(partial: &Element<'t>) -> Option<Element<'t>> {
    let Element::Partial(PartialElement::ListItem(inner)) = partial else {
        return None;
    };
    let ListItem::Elements {
        attributes,
        elements: inner_elements,
    } = inner
    else {
        return None;
    };
    let mut elements = inner_elements.clone();
    loop {
        if elements.len() != 1 {
            break;
        }
        let Element::List { items, .. } = &elements[0] else {
            break;
        };
        if items.len() != 1 {
            break;
        }
        match &items[0] {
            ListItem::Elements {
                elements: item_elements,
                ..
            } => {
                if item_elements.len() == 1
                    && let Element::Partial(PartialElement::ListItem(deeper)) =
                        &item_elements[0]
                    && let ListItem::Elements {
                        elements: deeper_elements,
                        ..
                    } = deeper
                {
                    elements = deeper_elements.clone();
                } else {
                    elements = item_elements.clone();
                }
            }
            ListItem::SubList { element } => {
                elements = Box::new(vec![(**element).clone()]);
            }
        }
    }
    if elements == *inner_elements {
        return None;
    }
    Some(Element::Partial(PartialElement::ListItem(
        ListItem::Elements {
            attributes: attributes.clone(),
            elements,
        },
    )))
}

struct WikidotLoneExplicitListScan<'t> {
    list_type: ListType,
    attribute_text: &'t str,
}

fn wikidot_lone_explicit_list_scan(
    region: &str,
) -> Option<WikidotLoneExplicitListScan<'_>> {
    let lines: Vec<&str> = region.lines().collect();
    if lines.len() < 2 {
        return None;
    }
    let first_line = lines[0].trim_end_matches(['\r', ' ', '\t']);
    let open_at = first_line.find("[[")?;
    let prefix = first_line[..open_at].trim();
    if prefix.len() != 1 || !matches!(prefix, "*" | "#") {
        return None;
    }
    let head = &first_line[open_at + 2..];
    let head_end = head.find("]]")?;
    if !head[head_end + 2..].trim().is_empty() {
        return None;
    }
    let head = &head[..head_end];
    let mut parts = head.splitn(2, |c: char| c.is_whitespace());
    let name = parts.next()?.trim_end_matches('_');
    let list_type = if name.eq_ignore_ascii_case("ol") {
        ListType::Numbered
    } else if name.eq_ignore_ascii_case("ul") {
        ListType::Bullet
    } else {
        return None;
    };
    let attribute_text = parts.next().unwrap_or("").trim();
    let last = lines.len();
    let closer = lines[last - 1].trim();
    if !closer.eq_ignore_ascii_case("[[/ol]]") && !closer.eq_ignore_ascii_case("[[/ul]]")
    {
        return None;
    }
    let body = lines[1..last - 1].join("\n");
    if !body.trim().is_empty() {
        return None;
    }
    Some(WikidotLoneExplicitListScan {
        list_type,
        attribute_text,
    })
}

struct WikidotLoneFormation<'t> {
    elements: Vec<Element<'t>>,
    paragraph_split: Option<Vec<ParagraphSplitEntry>>,
}

fn wikidot_lone_explicit_list_formation<'r, 't>(
    parser: &Parser<'r, 't>,
    entry_parser: &Parser<'r, 't>,
    depths: &[(usize, ListType, Vec<Element<'t>>)],
) -> Option<WikidotLoneFormation<'t>> {
    if depths.len() != 1 || depths[0].0 != 0 || depths[0].1 != ListType::Bullet {
        return None;
    }
    if !parser.body_end_boundaries_is_empty()
        || parser.native_blockquote_depth().is_some()
        || parser.in_note()
        || parser.in_wikidot_span_body()
        || parser.in_wikidot_scored_span_body()
        || parser.in_wikidot_size_body()
    {
        return None;
    }
    let source = parser.full_text().inner();
    let region =
        source.get(entry_parser.current().span_start()..parser.current().span_start())?;
    let scan = wikidot_lone_explicit_list_scan(region)?;
    let item_elements = &depths[0].2;
    let visible: Vec<&Element<'t>> = item_elements
        .iter()
        .filter(|element| !matches!(element, Element::LineBreak))
        .collect();
    let artifact =
        || crate::parsing::consume::wikidot_crossed_ol_tail_shell(Vec::new(), true);
    visible
        .is_empty()
        .then(|| {
            let arguments = super::block::parse_wikidot_attributes(scan.attribute_text);
            let mut attributes = arguments.to_attribute_map(parser.settings());
            super::block::retain_wikidot_html_attributes(&mut attributes);
            wikidot_lone_empty_formation(
                depths[0].1,
                scan.list_type,
                attributes,
                artifact(),
            )
        })
        .flatten()
}

fn wikidot_lone_empty_formation<'t>(
    native_type: ListType,
    list_type: ListType,
    attributes: AttributeMap<'t>,
    artifact: Element<'t>,
) -> Option<WikidotLoneFormation<'t>> {
    if !attributes.get().is_empty() {
        let empty_list = Element::List {
            ltype: list_type,
            items: Box::new(Vec::new()),
            attributes,
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let native_list = Element::List {
            ltype: native_type,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![empty_list]),
                attributes: AttributeMap::new(),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        return Some(WikidotLoneFormation {
            elements: vec![native_list, artifact],
            paragraph_split: None,
        });
    }
    let elements = if list_type == ListType::Numbered {
        vec![artifact]
    } else {
        vec![Element::LineBreak]
    };
    Some(WikidotLoneFormation {
        elements,
        paragraph_split: None,
    })
}

pub(crate) fn build_list_element(
    top_ltype: ListType,
    list: DepthList<ListType, Vec<Element>>,
) -> Option<Element> {
    let mut items = Vec::new();
    for item in list {
        match item {
            DepthItem::Item(elements) => items.push(ListItem::Elements {
                elements: Box::new(elements),
                attributes: AttributeMap::new(),
            }),
            DepthItem::List(ltype, list) => {
                let Some(sublist) = build_list_element(ltype, list) else {
                    continue;
                };
                match items.last_mut() {
                    Some(ListItem::Elements { elements, .. }) => elements.push(sublist),
                    _ => items.push(ListItem::SubList {
                        element: Box::new(sublist),
                    }),
                }
            }
        }
    }

    items.retain(|item| match item {
        ListItem::Elements { elements, .. } => {
            elements.iter().any(|element| {
                !matches!(element, Element::Delayed(delayed) if delayed.is_typography_boundary())
            }) && !wikidot_native_item_has_no_visible_body(elements)
        }
        ListItem::SubList { .. } => true,
    });
    if items.is_empty() {
        return None;
    }

    let attributes = AttributeMap::new();

    Some(Element::List {
        ltype: top_ltype,
        items: Box::new(items),
        attributes,
        wikidot_explicit_block: false,
        wikidot_marker_head_spawn: false,
        wikidot_unclosed: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use std::sync::Once;

    #[derive(Debug)]
    struct TestLogger;

    impl log::Log for TestLogger {
        fn enabled(&self, _metadata: &log::Metadata<'_>) -> bool {
            true
        }

        fn log(&self, record: &log::Record<'_>) {
            let _ = record.args().to_string();
        }

        fn flush(&self) {}
    }

    static TEST_LOGGER: TestLogger = TestLogger;
    static INIT_LOGGER: Once = Once::new();

    fn enable_test_logging() {
        INIT_LOGGER.call_once(|| {
            let _ = log::set_logger(&TEST_LOGGER);
            log::set_max_level(log::LevelFilter::Trace);
        });
    }

    fn settings() -> (PageInfo<'static>, WikitextSettings) {
        (
            PageInfo::dummy(),
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot),
        )
    }

    #[test]
    fn native_list_rejects_excessive_depth() {
        enable_test_logging();

        let (page_info, settings) = settings();
        let input = format!("{}* too deep", " ".repeat(MAX_LIST_DEPTH + 1));
        let tokenization = crate::tokenize(&input);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser
            .step()
            .expect("leading whitespace should follow input start");
        parser.set_rule(RULE_LIST);

        let error = RULE_LIST
            .try_consume(&mut parser)
            .expect_err("excessive list depth should fail");
        assert_eq!(error.kind(), ParseErrorKind::ListDepthExceeded);
    }

    #[test]
    fn native_list_rejects_inputs_without_items() {
        enable_test_logging();

        let (page_info, settings) = settings();
        let tokenization = crate::tokenize("plain");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser
            .step()
            .expect("identifier token should follow input start");
        parser.set_rule(RULE_LIST);

        let error = RULE_LIST
            .try_consume(&mut parser)
            .expect_err("plain text should not produce a list");
        assert_eq!(error.kind(), ParseErrorKind::RuleFailed);

        let tokenization = crate::tokenize("  plain");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser
            .step()
            .expect("whitespace token should follow input start");
        parser.set_rule(RULE_LIST);

        let error = RULE_LIST
            .try_consume(&mut parser)
            .expect_err("indented text without a bullet should not produce a list");
        assert_eq!(error.kind(), ParseErrorKind::RuleFailed);
    }

    #[test]
    fn native_list_rejects_an_indented_first_item_without_consuming_it() {
        enable_test_logging();

        let (page_info, settings) = settings();
        let tokenization = crate::tokenize(" * orphan\n* root");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser
            .step()
            .expect("leading whitespace should follow input start");
        parser.set_rule(RULE_LIST);

        let error = RULE_LIST
            .try_consume(&mut parser)
            .expect_err("an indented first item must remain literal");
        assert_eq!(error.kind(), ParseErrorKind::RuleFailed);
        assert_eq!(parser.current().token, Token::Whitespace);
        assert_eq!(parser.current_slice(), " ");
    }

    #[test]
    fn native_list_type_is_stable_during_each_nested_depth_activation() {
        let normalized = retain_active_nested_list_types([
            (0, ListType::Bullet, 'a'),
            (1, ListType::Numbered, 'b'),
            (2, ListType::Bullet, 'c'),
            (1, ListType::Bullet, 'd'),
            (0, ListType::Bullet, 'e'),
            (1, ListType::Bullet, 'f'),
            (0, ListType::Numbered, 'g'),
        ]);

        assert_eq!(
            normalized,
            vec![
                (0, ListType::Bullet, 'a'),
                (1, ListType::Numbered, 'b'),
                (2, ListType::Bullet, 'c'),
                (1, ListType::Numbered, 'd'),
                (0, ListType::Bullet, 'e'),
                (1, ListType::Bullet, 'f'),
                (0, ListType::Numbered, 'g'),
            ],
        );
    }

    #[test]
    fn native_list_attaches_a_sublist_to_its_parent_item() {
        let list = vec![
            DepthItem::Item(vec![text!("parent")]),
            DepthItem::List(
                ListType::Numbered,
                vec![DepthItem::Item(vec![text!("child")])],
            ),
        ];

        let built =
            build_list_element(ListType::Bullet, list).expect("expected a list element");
        assert!(matches!(
            built,
            Element::List { items, .. }
                if matches!(
                    items.as_slice(),
                    [ListItem::Elements { elements, .. }]
                        if matches!(
                            elements.as_slice(),
                            [
                                Element::Text { .. },
                                Element::List {
                                    ltype: ListType::Numbered,
                                    items: nested_items,
                                    ..
                                }
                            ] if nested_items.len() == 1
                        )
                )
        ));
    }

    #[test]
    fn native_list_stops_on_malformed_and_skips_empty_items() {
        enable_test_logging();

        let (page_info, settings) = settings();
        let tokenization = crate::tokenize("*missing-space");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser
            .step()
            .expect("bullet token should follow input start");
        parser.set_rule(RULE_LIST);

        let error = RULE_LIST
            .try_consume(&mut parser)
            .expect_err("missing post-bullet whitespace should not produce a list");
        assert_eq!(error.kind(), ParseErrorKind::RuleFailed);
        assert_eq!(parser.current().token, Token::BulletItem);
        assert_eq!(parser.current_slice(), "*");

        let tokenization = crate::tokenize("* \n* item");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser
            .step()
            .expect("bullet token should follow input start");
        parser.set_rule(RULE_LIST);

        let success = RULE_LIST
            .try_consume(&mut parser)
            .expect("list should skip the empty item and keep the non-empty item");
        assert!(matches!(
            &success.item,
            Elements::Multiple(elements)
                if matches!(
                    elements.as_slice(),
                    [Element::List { ltype: ListType::Bullet, items, .. }]
                        if matches!(
                            items.as_slice(),
                            [ListItem::Elements { elements, .. }]
                                if elements.as_slice() == [text!("item")]
                        )
                )
        ));

        let tokenization = crate::tokenize("* good\n*bad");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser
            .step()
            .expect("bullet token should follow input start");
        parser.set_rule(RULE_LIST);

        let success = RULE_LIST
            .try_consume(&mut parser)
            .expect("valid first item should produce a list");
        assert!(matches!(
            &success.item,
            Elements::Multiple(elements)
                if matches!(
                    elements.as_slice(),
                    [Element::List { items, .. }] if items.len() == 1
                )
        ));
        assert_eq!(parser.current().token, Token::BulletItem);
        assert_eq!(parser.current_slice(), "*");
    }

    #[test]
    fn native_list_retains_an_empty_item_that_owns_a_sublist() {
        enable_test_logging();

        let (page_info, settings) = settings();
        let tokenization = crate::tokenize("* \n * child\n  * grandchild\n* after");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser
            .step()
            .expect("bullet token should follow input start");
        parser.set_rule(RULE_LIST);

        let success = RULE_LIST
            .try_consume(&mut parser)
            .expect("empty parent with descendants should parse as one list run");
        assert!(matches!(
            &success.item,
            Elements::Multiple(elements)
                if matches!(
                    elements.as_slice(),
                    [Element::List { items, .. }]
                        if matches!(
                            items.as_slice(),
                            [
                                ListItem::Elements {
                                    elements: parent_elements,
                                    ..
                                },
                                ListItem::Elements {
                                    elements: after_elements,
                                    ..
                                },
                            ] if after_elements.as_slice() == [text!("after")]
                                && matches!(
                                    parent_elements.as_slice(),
                                    [Element::List { items: child_items, .. }]
                                        if matches!(
                                            child_items.as_slice(),
                                            [ListItem::Elements {
                                                elements: child_elements,
                                                ..
                                            }] if matches!(
                                                child_elements.as_slice(),
                                                [Element::Text { .. }, Element::List { .. }]
                                            )
                                        )
                                )
                        )
                )
        ));
    }

    fn leaked_parser_with_layout(
        source: &'static str,
        layout: Layout,
    ) -> Parser<'static, 'static> {
        let page_info: &'static PageInfo<'static> =
            Box::leak(Box::new(PageInfo::dummy()));
        let settings: &'static WikitextSettings = Box::leak(Box::new(
            WikitextSettings::from_mode(WikitextMode::Page, layout),
        ));
        let tokenization: &'static crate::Tokenization<'static> =
            Box::leak(Box::new(crate::tokenize(source)));
        Parser::new(tokenization, page_info, settings)
    }

    fn paragraph_element(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            elements,
            AttributeMap::new(),
        )))
    }

    fn footnote_block_element() -> Element<'static> {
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

    fn aligned_image_element() -> Element<'static> {
        Element::Image(Box::new(crate::tree::ImageElement {
            source: crate::tree::ImageSource::Direct(crate::tree::FileSource::File1 {
                file: std::borrow::Cow::Borrowed("x.png"),
            }),
            link: None,
            alignment: Some(crate::tree::FloatAlignment::parse("<").unwrap()),
            attributes: AttributeMap::new(),
            target: None,
        }))
    }

    fn scored_collapsible_element() -> Element<'static> {
        Element::Collapsible(Box::new(crate::tree::CollapsibleElement {
            elements: vec![text!("inner")],
            unfolded_tail_start: None,
            wikidot_label_spans: Vec::new(),
            wikidot_bottom_label_spans: None,
            wikidot_block_open_elements: Vec::new(),
            attributes: AttributeMap::new(),
            start_open: false,
            show_text: None,
            hide_text: None,
            show_top: false,
            show_bottom: false,
        }))
    }

    #[test]
    fn inline_space_and_aligned_image_split_shapes() {
        let mut run = vec![text!("  lead")];
        trim_leading_inline_spaces(&mut run);
        assert!(matches!(&run[0], Element::Text(t) if &**t == "lead"));

        let mut run = vec![text!("trail  ")];
        trim_trailing_inline_spaces(&mut run);
        assert!(matches!(&run[0], Element::Text(t) if &**t == "trail"));

        let mut empty_run = vec![text!(" ")];
        let mut out = Vec::new();
        flush_aligned_image_paragraph(&mut empty_run, &mut out);
        assert!(out.is_empty());

        let inner_list = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(Vec::new()),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let mut outer = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: Box::new(vec![
                    text!(" a "),
                    aligned_image_element(),
                    text!(" "),
                    aligned_image_element(),
                    text!("  b"),
                    inner_list,
                    text!("  c"),
                    aligned_image_element(),
                    text!("  d"),
                ]),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        split_wikidot_list_aligned_images(std::slice::from_mut(&mut outer));
        assert!(matches!(&outer, Element::List { .. }));
    }

    #[test]
    fn control_only_list_items_and_empty_marker_lines() {
        assert!(wikidot_empty_marker_line("* **** ", 0));

        let list = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![
                ListItem::SubList {
                    element: Box::new(Element::LineBreak),
                },
                ListItem::Elements {
                    elements: Box::new(vec![
                        Element::Delayed(
                            crate::delayed::DelayedElement::discarded_control_boundary(),
                        ),
                        Element::LineBreak,
                        text!(" "),
                    ]),
                    attributes: AttributeMap::new(),
                },
            ]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let mut elements = vec![Element::LineBreak, list];
        mark_wikidot_control_only_list_items(&mut elements);
        assert!(matches!(
            &elements[1],
            Element::List { items, .. }
                if matches!(&items[1], ListItem::Elements { attributes, elements }
                    if elements.is_empty()
                        && attributes.get().contains_key(
                            crate::tree::WIKIDOT_CONTROL_ONLY_LIST_ITEM_MARKER
                        ))
        ));
    }

    #[cfg(feature = "html")]
    #[test]
    fn wikidot_list_item_block_frame_starts_on_its_own_line() {
        use crate::render::{Render, html::HtmlRender};
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut preprocessed = input.to_owned();
            crate::preprocess_for_layout(&mut preprocessed, settings.layout);
            let tokenization = crate::tokenize(&preprocessed);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let empty_coll = concat!(
            "<div class=\"collapsible-block\">",
            "<div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;show&nbsp;block</a></div>",
            "<div class=\"collapsible-block-unfolded\" style=\"display:none\">",
            "<div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">\u{2013}&nbsp;hide&nbsp;block</a></div>",
            "<div class=\"collapsible-block-content\"></div>",
            "</div></div>",
        );

        assert_eq!(
            render("* item [[collapsible]]\nbody\n[[/collapsible]]"),
            format!("<ul>\n<li>item\n{empty_coll}</li>\n</ul><p>body</p>"),
        );
        assert_eq!(
            render("* item[[collapsible]]\nbody\n[[/collapsible]]"),
            format!("<ul>\n<li>item\n{empty_coll}</li>\n</ul><p>body</p>"),
        );
        assert_eq!(
            render("* [[collapsible]]\nbody\n[[/collapsible]]"),
            format!("<ul>\n<li>\n{empty_coll}</li>\n</ul><p>body</p>"),
        );
        assert_eq!(
            render("* item [[note]]\nbody\n[[/note]]"),
            "<ul>\n<li>item\n<div class=\"wiki-note\"></div></li>\n</ul><p>body</p>",
        );
        assert_eq!(
            render("* item [[div]]\nbody\n[[/div]]"),
            "<ul>\n<li>item</li>\n</ul><p>body</p>",
        );
    }

    #[test]
    fn flat_close_space_and_escape_batch_markers() {
        let mut elements = vec![text!("tail  ")];
        trim_wikidot_flat_close_space(&mut elements);
        assert_eq!(elements, vec![text!("tail")]);

        let mut elements = vec![text!("tail")];
        trim_wikidot_flat_close_space(&mut elements);
        assert_eq!(elements, vec![text!("tail")]);

        let open = Element::Partial(PartialElement::WikidotBlockOpen(
            crate::tree::WikidotBlockShell::Note {
                head: 0,
                outer_close_eof: false,
            },
        ));
        let close = Element::Partial(PartialElement::WikidotBlockClose(
            crate::tree::WikidotBlockCloseKind::Note { head: 0 },
        ));
        assert!(!wikidot_escape_batch_breaks_block(&open));
        assert!(!wikidot_escape_batch_breaks_block(&close));
        let table = Element::Table(Box::new(crate::tree::Table {
            table_type: crate::tree::TableType::Simple,
            attributes: AttributeMap::new(),
            rows: Vec::new(),
        }));
        assert!(wikidot_escape_batch_breaks_block(&table));

        assert_eq!(format_markers(ContainerType::Bold), Some(("**", "**")));
        assert_eq!(format_markers(ContainerType::Italics), Some(("//", "//")));
        assert_eq!(format_markers(ContainerType::Underline), Some(("__", "__")));
        assert_eq!(
            format_markers(ContainerType::Superscript),
            Some(("^^", "^^"))
        );
        assert_eq!(format_markers(ContainerType::Subscript), Some((",,", ",,")));
        assert_eq!(
            format_markers(ContainerType::Strikethrough),
            Some(("--", "--"))
        );
        assert_eq!(format_markers(ContainerType::Monospace), Some(("{{", "}}")));
        assert_eq!(format_markers(ContainerType::Paragraph), None);
    }

    #[test]
    fn scored_void_split_anchor_blockquote_and_trailing_div() {
        let heading = Element::Container(Box::new(Container::new(
            ContainerType::Header(crate::tree::Heading {
                level: crate::tree::HeadingLevel::One,
                has_toc: false,
            }),
            Vec::new(),
            AttributeMap::new(),
        )));
        let elements = vec![
            heading.clone(),
            Element::Delayed(crate::delayed::DelayedElement::typography_boundary()),
            heading,
        ];
        assert_eq!(wikidot_scored_void_split_index(&elements), Some(1));

        let mut elements = vec![
            Element::Anchor {
                target: None,
                attributes: AttributeMap::new(),
                elements: Box::new(Vec::new()),
            },
            Element::Container(Box::new(Container::new(
                ContainerType::Blockquote,
                vec![text!("q")],
                AttributeMap::new(),
            ))),
        ];
        let escaped = wikidot_split_scored_anchor_blockquote(&mut elements).unwrap();
        assert_eq!(escaped, vec![text!("q")]);

        let div = |source: &'static str| {
            Element::Container(Box::new(Container::new(
                ContainerType::Div,
                vec![paragraph_element(vec![text!(source)])],
                AttributeMap::new(),
            )))
        };
        let mut elements = vec![text!("a"), div("p")];
        assert!(
            wikidot_split_trailing_unscored_div(&mut elements, "[[div]]p[[/div]]", 0, 14)
                .is_none()
        );
        let mut elements = vec![text!("a"), div("p")];
        let split_source = "\\\n[[div]]p[[/div]]";
        assert!(
            wikidot_split_trailing_unscored_div(
                &mut elements,
                split_source,
                0,
                split_source.len(),
            )
            .is_some()
        );

        assert!(!wikidot_unscored_crossed_container_open_here("abc", 10));
        assert!(wikidot_unscored_crossed_container_open_here("[[div]]", 0));
        assert!(wikidot_unscored_crossed_container_open_here("[[NOTE]]", 0));
        assert!(wikidot_unscored_crossed_container_open_here(
            "[[collapsible]]",
            0
        ));
        assert!(!wikidot_unscored_crossed_container_open_here("[[x]]", 0));

        let mut elements = Vec::new();
        let mut escaped = Vec::new();
        let mut attrs = AttributeMap::new();
        attrs.insert("id", std::borrow::Cow::Borrowed("d"));
        let div = Element::Container(Box::new(Container::new(
            ContainerType::Div,
            vec![text!("in")],
            attrs,
        )));
        assert!(wikidot_split_crossed_container_element(
            div,
            &mut elements,
            &mut escaped
        ));
        assert_eq!(elements.len(), 1);
        assert_eq!(escaped, vec![text!("in")]);

        let mut elements = Vec::new();
        let mut escaped = Vec::new();
        let note = Element::Container(Box::new(Container::new(
            ContainerType::Note,
            vec![text!("n")],
            AttributeMap::new(),
        )));
        assert!(wikidot_split_crossed_container_element(
            note,
            &mut elements,
            &mut escaped
        ));
        assert_eq!(escaped, vec![text!("n")]);

        let mut elements = Vec::new();
        let mut escaped = Vec::new();
        assert!(wikidot_split_crossed_container_element(
            scored_collapsible_element(),
            &mut elements,
            &mut escaped
        ));
        assert_eq!(escaped, vec![text!("inner")]);

        let mut elements = Vec::new();
        let mut escaped = Vec::new();
        assert!(!wikidot_split_crossed_container_element(
            text!("other"),
            &mut elements,
            &mut escaped
        ));
        assert_eq!(elements, vec![text!("other")]);

        assert!(!wikidot_line_ends_with_scored_anchor_close("abc", 3, 1));
        assert!(!flat_close_left_inline_residue(&[Element::LineBreak]));
        assert!(flat_close_left_inline_residue(&[text!("x")]));
    }

    #[test]
    fn empty_marker_and_deep_later_item_paths() {
        let (page_info, settings) = settings();
        for source in ["* ****", "* **", "* __", "*  \n"] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            parser.step().unwrap();
            parser.set_rule(RULE_LIST);
            let _ = RULE_LIST.try_consume(&mut parser);
        }
        let input = format!("* a\n{}* deep", " ".repeat(MAX_LIST_DEPTH + 1));
        let tokenization = crate::tokenize(&input);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        parser.set_rule(RULE_LIST);
        let error = RULE_LIST
            .try_consume(&mut parser)
            .expect_err("deep later item should fail");
        assert_eq!(error.kind(), ParseErrorKind::ListDepthExceeded);
    }

    #[test]
    fn footnote_run_and_embed_helpers() {
        let block = footnote_block_element();
        assert!(wikidot_item_is_only_footnote_block(&[
            Element::LineBreak,
            block.clone(),
        ]));
        assert!(wikidot_item_is_only_footnote_block(&[paragraph_element(
            vec![block.clone()]
        ),]));
        assert!(footnote_block_in(&[paragraph_element(vec![block.clone()])]).is_some());
        assert!(
            footnote_block_in(&[
                Element::Container(Box::new(Container::new(
                    ContainerType::Div,
                    Vec::new(),
                    AttributeMap::new(),
                ))),
                paragraph_element(Vec::new()),
            ])
            .is_none()
        );

        let mut elements = Vec::new();
        fuse_run_leaf_list(
            &mut elements,
            0,
            0,
            Some((0, ListType::Bullet)),
            Some((0, ListType::Bullet, vec![text!("x")])),
        );
        assert_eq!(elements, vec![text!("x")]);

        let mut elements = vec![Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![text!("a")]),
                attributes: AttributeMap::new(),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }];
        let leaf = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![text!("b")]),
                attributes: AttributeMap::new(),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        fuse_run_leaf_list(
            &mut elements,
            1,
            0,
            Some((0, ListType::Bullet)),
            Some((0, ListType::Bullet, vec![leaf])),
        );
        assert!(matches!(
            &elements[0],
            Element::List { items, .. } if items.len() == 2
        ));

        let embed = Element::Embed(Box::new(crate::tree::Embed::Youtube {
            video_id: std::borrow::Cow::Borrowed("abc"),
        }));
        assert!(!wikidot_item_multiline_embed_swallowed_close(
            "[[embed x",
            0,
            9,
            &[embed],
        ));
    }

    #[test]
    fn run_list_collapse_and_flatten_shapes() {
        assert_eq!(
            collapse_wikidot_run_list(Element::LineBreak),
            Element::LineBreak
        );

        let explicit_inner = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![text!("x")]),
                attributes: AttributeMap::new(),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let flattened = collapse_wikidot_run_list(Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![explicit_inner.clone()]),
                attributes: AttributeMap::new(),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        });
        assert!(matches!(
            &flattened,
            Element::List { items, .. }
                if matches!(&items[0], ListItem::Elements { elements, .. }
                    if matches!(elements.as_slice(), [Element::Text(t)] if &**t == "x"))
        ));

        let with_break = collapse_wikidot_run_list(Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![explicit_inner.clone(), Element::LineBreak]),
                attributes: AttributeMap::new(),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        });
        assert!(matches!(with_break, Element::List { .. }));

        let sublist = collapse_wikidot_run_list(Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::SubList {
                element: Box::new(explicit_inner.clone()),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        });
        assert!(matches!(sublist, Element::List { .. }));

        let pushed_back = collapse_wikidot_run_list(Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![explicit_inner.clone(), text!("extra")]),
                attributes: AttributeMap::new(),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        });
        assert!(matches!(
            &pushed_back,
            Element::List { items, .. } if items.len() == 1
        ));

        assert_eq!(
            hoist_wikidot_run_list(ListType::Bullet, Element::LineBreak),
            Element::LineBreak
        );
        assert_eq!(
            hoist_fuse_wikidot_run_items(Element::LineBreak),
            Element::LineBreak
        );

        let empty = fuse_wikidot_run_item(ListItem::Elements {
            elements: Box::new(Vec::new()),
            attributes: AttributeMap::new(),
        });
        assert!(matches!(
            &empty[..],
            [ListItem::Elements { elements, .. }] if elements.is_empty()
        ));

        let flatten_non_partial = flatten_wikidot_run_partial(&Element::LineBreak);
        assert!(flatten_non_partial.is_none());
        let flatten_non_elements = flatten_wikidot_run_partial(&Element::Partial(
            PartialElement::ListItem(ListItem::SubList {
                element: Box::new(Element::LineBreak),
            }),
        ));
        assert!(flatten_non_elements.is_none());

        let partial_from =
            |inner: ListItem<'static>| Element::Partial(PartialElement::ListItem(inner));
        let deep = partial_from(ListItem::Elements {
            elements: Box::new(vec![text!("deep")]),
            attributes: AttributeMap::new(),
        });
        let nested_item = ListItem::Elements {
            elements: Box::new(vec![deep]),
            attributes: AttributeMap::new(),
        };
        let nested_list = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![nested_item]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let flattened_deep =
            flatten_wikidot_run_partial(&partial_from(ListItem::Elements {
                elements: Box::new(vec![nested_list]),
                attributes: AttributeMap::new(),
            }))
            .unwrap();
        assert!(matches!(
            &flattened_deep,
            Element::Partial(PartialElement::ListItem(ListItem::Elements {
                elements,
                ..
            })) if matches!(elements.as_slice(), [Element::Text(t)] if &**t == "deep")
        ));

        let shallow_list = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![text!("inner")]),
                attributes: AttributeMap::new(),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let shallow = flatten_wikidot_run_partial(&partial_from(ListItem::Elements {
            elements: Box::new(vec![shallow_list]),
            attributes: AttributeMap::new(),
        }))
        .unwrap();
        assert!(matches!(
            &shallow,
            Element::Partial(PartialElement::ListItem(ListItem::Elements {
                elements,
                ..
            })) if matches!(elements.as_slice(), [Element::Text(t)] if &**t == "inner")
        ));

        let sub_list = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::SubList {
                element: Box::new(Element::LineBreak),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let from_sublist =
            flatten_wikidot_run_partial(&partial_from(ListItem::Elements {
                elements: Box::new(vec![sub_list]),
                attributes: AttributeMap::new(),
            }))
            .unwrap();
        assert!(matches!(
            &from_sublist,
            Element::Partial(PartialElement::ListItem(ListItem::Elements {
                elements,
                ..
            })) if matches!(elements.as_slice(), [Element::LineBreak])
        ));

        let multi_item_list = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(Vec::new()),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let unchanged = flatten_wikidot_run_partial(&partial_from(ListItem::Elements {
            elements: Box::new(vec![multi_item_list]),
            attributes: AttributeMap::new(),
        }));
        assert!(unchanged.is_none());
    }

    #[test]
    fn comment_skip_gate_collect_and_continuation_states() {
        let mut parser = leaked_parser_with_layout("x", Layout::Wikidot);
        assert!(matches!(
            skip_wikidot_list_comment_lines(&mut parser, &[]),
            Ok(false)
        ));
        let depths = vec![(0, ListType::Generic, Vec::new())];
        assert!(matches!(
            skip_wikidot_list_comment_lines(&mut parser, &depths),
            Ok(false)
        ));

        let mut parser = leaked_parser_with_layout("* body\nnext", Layout::Wikidot);
        parser.step().unwrap();
        let success = collect_gate_body_list_line(&mut parser).unwrap();
        assert!(matches!(
            success.item,
            (elements, false, _)
                if matches!(elements.first(), Some(Element::Text(t)) if &**t == "body")
        ));

        let mut parser = leaked_parser_with_layout("* body\nnext", Layout::Wikijump);
        parser.step().unwrap();
        let success = collect_gate_body_list_line(&mut parser).unwrap();
        assert!(!success.item.1);

        let mut parser = leaked_parser_with_layout(">x", Layout::Wikidot);
        parser.step().unwrap();
        assert!(matches!(
            advance_wikidot_quoted_list_continuation(&mut parser, 1),
            Ok(false)
        ));

        let mut parser = leaked_parser_with_layout("> \n", Layout::Wikidot);
        parser.step().unwrap();
        assert!(matches!(
            advance_wikidot_quoted_list_continuation(&mut parser, 1),
            Ok(false)
        ));

        let mut parser = leaked_parser_with_layout("> x", Layout::Wikidot);
        parser.step().unwrap();
        assert!(matches!(
            advance_wikidot_quoted_list_continuation(&mut parser, 1),
            Ok(true)
        ));
    }

    #[test]
    fn absorb_close_helpers_decline_wrong_names() {
        let mut parser = leaked_parser_with_layout("[[/]]", Layout::Wikidot);
        while parser.current().token != Token::LeftBlockEnd
            && parser.current().token != Token::InputEnd
        {
            parser.step().unwrap();
        }
        let mut elements = Vec::new();
        let mut errors = Vec::new();
        assert!(
            !absorb_scored_div_close_line(&mut parser, &mut elements, &mut errors)
                .unwrap()
        );

        let mut parser = leaked_parser_with_layout("[[/div]]", Layout::Wikidot);
        while parser.current().token != Token::LeftBlockEnd
            && parser.current().token != Token::InputEnd
        {
            parser.step().unwrap();
        }
        let mut elements = Vec::new();
        assert!(!absorb_scored_anchor_close_line(&mut parser, &mut elements).unwrap());

        let mut parser = leaked_parser_with_layout("[[/span]]\n", Layout::Wikidot);
        while parser.current().token != Token::LeftBlockEnd
            && parser.current().token != Token::InputEnd
        {
            parser.step().unwrap();
        }
        let mut elements = Vec::new();
        assert!(absorb_empty_span_close_line(&mut parser, &mut elements).unwrap());
        assert_eq!(elements.len(), 1);
    }

    #[test]
    fn scored_prespan_and_alias_absorb_paths() {
        let mut parser = leaked_parser_with_layout("x", Layout::Wikijump);
        let mut elements = Vec::new();
        let mut errors = Vec::new();
        let mut paragraph_safe = true;
        let mut escaped_out: Option<&mut Vec<Element<'static>>> = None;
        let result = absorb_wikidot_scored_prespan_block(
            &mut parser,
            &mut elements,
            &mut errors,
            &mut paragraph_safe,
            &mut escaped_out,
        );
        assert!(matches!(result, Ok(None)));

        let mut parser = leaked_parser_with_layout("\n~~~~\n", Layout::Wikidot);
        while parser.current().token != Token::LineBreak
            && parser.current().token != Token::InputEnd
        {
            parser.step().unwrap();
        }
        let mut elements = Vec::new();
        let mut errors = Vec::new();
        let mut paragraph_safe = true;
        let mut escaped_out: Option<&mut Vec<Element<'static>>> = None;
        let result = absorb_wikidot_scored_prespan_block(
            &mut parser,
            &mut elements,
            &mut errors,
            &mut paragraph_safe,
            &mut escaped_out,
        );
        assert!(matches!(result, Ok(Some(true))));
        assert!(matches!(elements.as_slice(), [Element::ClearFloat(_)]));

        let mut parser = leaked_parser_with_layout("\n+ Heading\n", Layout::Wikidot);
        while parser.current().token != Token::LineBreak
            && parser.current().token != Token::InputEnd
        {
            parser.step().unwrap();
        }
        let mut elements = Vec::new();
        let mut errors = Vec::new();
        let mut paragraph_safe = true;
        let mut escaped_out: Option<&mut Vec<Element<'static>>> = None;
        let result = absorb_wikidot_scored_prespan_block(
            &mut parser,
            &mut elements,
            &mut errors,
            &mut paragraph_safe,
            &mut escaped_out,
        );
        assert!(matches!(result, Ok(Some(true))));
        assert!(matches!(
            elements.as_slice(),
            [Element::Container(container)]
                if matches!(container.ctype(), ContainerType::Header(_))
        ));

        let mut parser = leaked_parser_with_layout("", Layout::Wikidot);
        while parser.current().token != Token::InputEnd {
            parser.step().unwrap();
        }
        let mut elements = Vec::new();
        let mut errors = Vec::new();
        let mut paragraph_safe = true;
        let result = absorb_wikidot_scored_alias_line(
            &mut parser,
            &mut elements,
            &mut errors,
            &mut paragraph_safe,
            false,
            true,
            None,
        );
        assert!(matches!(result, Ok(false)));

        for layout in [Layout::Wikijump, Layout::Wikidot] {
            let mut parser = leaked_parser_with_layout("text", layout);
            parser.step().unwrap();
            let mut elements = Vec::new();
            let mut errors = Vec::new();
            let mut paragraph_safe = true;
            let result = absorb_wikidot_scored_alias_line(
                &mut parser,
                &mut elements,
                &mut errors,
                &mut paragraph_safe,
                false,
                true,
                None,
            );
            assert!(result.is_ok());
        }
    }

    #[test]
    fn scored_anchor_trailer_and_suppression_gates() {
        let parser = leaked_parser_with_layout("+x", Layout::Wikidot);
        assert!(!wikidot_scored_anchor_trailer_is_block_stop(&parser));
        let parser = leaked_parser_with_layout("+* x", Layout::Wikidot);
        assert!(wikidot_scored_anchor_trailer_is_block_stop(&parser));
        let parser = leaked_parser_with_layout("[[divx", Layout::Wikidot);
        assert!(!wikidot_scored_anchor_trailer_is_block_stop(&parser));
        let parser = leaked_parser_with_layout("[[/div]]", Layout::Wikidot);
        assert!(wikidot_scored_anchor_trailer_is_block_stop(&parser));

        let source = "[[a_]]\n* item\n[[/a]]\n\n\n\nrest";
        assert!(!wikidot_list_suppressed_by_scored_anchor_close(source, 7));
        let source = "[[a_]]\n* item\n[[/a]]  ";
        assert!(wikidot_list_suppressed_by_scored_anchor_close(source, 7));
    }

    #[test]
    fn next_line_predicates_and_logger_methods() {
        let mut parser = leaked_parser_with_layout("a\n  b", Layout::Wikidot);
        while parser.current().token != Token::LineBreak
            && parser.current().token != Token::InputEnd
        {
            parser.step().unwrap();
        }
        assert!(next_line_is_plain_continuation(&parser));

        let logger = TestLogger;
        assert!(<TestLogger as log::Log>::enabled(
            &logger,
            &log::Metadata::builder()
                .target("test")
                .level(log::Level::Info)
                .build()
        ));
        <TestLogger as log::Log>::flush(&logger);
    }

    #[test]
    fn native_list_paragraph_break_starts_a_sibling_run() {
        enable_test_logging();

        let (page_info, settings) = settings();
        let tokenization = crate::tokenize("* first\n\n* second");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser
            .step()
            .expect("bullet token should follow input start");
        parser.set_rule(RULE_LIST);

        let success = RULE_LIST
            .try_consume(&mut parser)
            .expect("first list run should parse");
        assert!(matches!(
            &success.item,
            Elements::Multiple(elements)
                if matches!(
                    elements.as_slice(),
                    [Element::List { items, .. }] if items.len() == 1
                )
        ));
        assert_eq!(parser.current().token, Token::BulletItem);
        assert_eq!(parser.current_slice(), "*");

        let tokenization = crate::tokenize("* first\n* second");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser
            .step()
            .expect("bullet token should follow input start");
        parser.set_rule(RULE_LIST);
        let success = RULE_LIST
            .try_consume(&mut parser)
            .expect("contiguous list run should parse");
        assert!(matches!(
            &success.item,
            Elements::Multiple(elements)
                if matches!(
                    elements.as_slice(),
                    [Element::List { items, .. }] if items.len() == 2
                )
        ));
    }

    #[test]
    fn aligned_image_edges_and_control_only_visible_item() {
        let inner_list = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(Vec::new()),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let mut outer = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: Box::new(vec![
                    inner_list.clone(),
                    aligned_image_element(),
                    text!("lead  "),
                ]),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        split_wikidot_list_aligned_images(std::slice::from_mut(&mut outer));
        let mut trailing = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: Box::new(vec![
                    aligned_image_element(),
                    inner_list,
                    text!("tail"),
                ]),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        split_wikidot_list_aligned_images(std::slice::from_mut(&mut trailing));
        assert!(matches!(outer, Element::List { .. }));
        assert!(matches!(trailing, Element::List { .. }));

        let mut visible = vec![Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![
                    Element::Delayed(
                        crate::delayed::DelayedElement::discarded_control_boundary(),
                    ),
                    text!("shown"),
                ]),
                attributes: AttributeMap::new(),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }];
        mark_wikidot_control_only_list_items(&mut visible);
        assert!(matches!(
            &visible[0],
            Element::List { items, .. }
                if matches!(&items[0], ListItem::Elements { elements, .. }
                    if elements.as_slice() == vec![
                        Element::Delayed(
                            crate::delayed::DelayedElement::discarded_control_boundary()
                        ),
                        text!("shown"),
                    ])
        ));
    }

    #[test]
    fn footnote_only_list_and_control_marker_parse_shapes() {
        for source in [
            "* \n[[footnote]]f[[/footnote]]",
            "# \n[[footnote]]f[[/footnote]]",
            "* a\n[[footnote]]f[[/footnote]]",
            "* a\n* [[footnote]]f[[/footnote]]",
            "* \n",
            "* \u{1}",
        ] {
            let (page_info, settings) = settings();
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            parser.step().unwrap();
            parser.set_rule(RULE_LIST);
            assert!(RULE_LIST.try_consume(&mut parser).is_ok());
        }
    }

    #[test]
    fn residual_absorb_and_container_helper_paths() {
        assert!(
            wikidot_split_scored_anchor_blockquote(&mut vec![text!("plain")]).is_none()
        );
        let mut blockquote_only = vec![Element::Container(Box::new(Container::new(
            ContainerType::Blockquote,
            vec![text!("q")],
            AttributeMap::new(),
        )))];
        assert!(wikidot_split_scored_anchor_blockquote(&mut blockquote_only).is_none());
        assert_eq!(blockquote_only.len(), 1);
        assert!(!wikidot_unscored_crossed_container_open_here("[[divx]]", 0));

        let mut parser = leaked_parser_with_layout("[[/div]]\nplain", Layout::Wikidot);
        while parser.current().token != Token::LeftBlockEnd
            && parser.current().token != Token::InputEnd
        {
            parser.step().unwrap();
        }
        let mut elements = Vec::new();
        let mut errors = Vec::new();
        assert!(
            !absorb_scored_div_close_line(&mut parser, &mut elements, &mut errors)
                .unwrap()
        );

        let mut parser = leaked_parser_with_layout("[[/span]]\\\r\nx", Layout::Wikidot);
        while parser.current().token != Token::LeftBlockEnd
            && parser.current().token != Token::InputEnd
        {
            parser.step().unwrap();
        }
        let mut elements = Vec::new();
        assert!(absorb_empty_span_close_line(&mut parser, &mut elements).unwrap());
        assert_eq!(elements.len(), 1);
    }

    #[test]
    fn prespan_block_and_malformed_close_edges() {
        let mut parser = leaked_parser_with_layout(
            "\n\u{5b}\u{5b}div\u{5d}\u{5d}x\u{5b}\u{5b}/div\u{5d}\u{5d}\n",
            Layout::Wikidot,
        );
        while parser.current().token != Token::LineBreak
            && parser.current().token != Token::InputEnd
        {
            parser.step().unwrap();
        }
        let mut elements = Vec::new();
        let mut errors = Vec::new();
        let mut paragraph_safe = true;
        let mut escaped = Vec::new();
        let mut escaped_out = Some(&mut escaped);
        let result = absorb_wikidot_scored_prespan_block(
            &mut parser,
            &mut elements,
            &mut errors,
            &mut paragraph_safe,
            &mut escaped_out,
        );
        assert!(matches!(result, Ok(Some(true))));

        for source in [
            "\u{5b}\u{5b}/div",
            "\u{5b}\u{5b}/div\n",
            "\u{5b}\u{5b}/ ]]\n",
            "\u{5b}\u{5b}/div ]]\n",
        ] {
            let source: &'static str = Box::leak(source.to_owned().into_boxed_str());
            let mut parser = leaked_parser_with_layout(source, Layout::Wikidot);
            while parser.current().token != Token::LeftBlockEnd
                && parser.current().token != Token::InputEnd
            {
                parser.step().unwrap();
            }
            let mut elements = Vec::new();
            let mut errors = Vec::new();
            let result =
                absorb_scored_div_close_line(&mut parser, &mut elements, &mut errors);
            assert!(matches!(result, Ok(false)));
        }
    }

    #[test]
    fn native_list_extra_control_and_footnote_shapes() {
        let (page_info, settings) = settings();
        for source in [
            "* \u{1}\n",
            "# \u{1}\n",
            "* \u{1}\n* next",
            "* a\n* b\n\u{5b}\u{5b}footnote\u{5d}\u{5d}f\u{5b}\u{5b}/footnote\u{5d}\u{5d}",
            "* \u{5b}\u{5b}footnote\u{5d}\u{5d}f\u{5b}\u{5b}/footnote\u{5d}\u{5d}",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            parser.step().unwrap();
            parser.set_rule(RULE_LIST);
            assert!(RULE_LIST.try_consume(&mut parser).is_ok());
        }
    }

    #[test]
    fn full_parse_list_shapes_smoke() {
        let (page_info, settings) = settings();
        for source in [
            "* a\n\u{5b}\u{5b}footnote\u{5d}\u{5d}f\u{5b}\u{5b}/footnote\u{5d}\u{5d}",
            "* a\n* b\n\u{5b}\u{5b}footnote\u{5d}\u{5d}f\u{5b}\u{5b}/footnote\u{5d}\u{5d}",
            "\u{5b}\u{5b}note\u{5d}\u{5d}\n* \u{5b}\u{5b}collapsible\u{5d}\u{5d}x\u{5b}\u{5b}/collapsible\u{5d}\u{5d}\n\u{5b}\u{5b}/note\u{5d}\u{5d}",
            "* \u{1}\n* next",
            "* ****\n",
            "* a \u{5b}\u{5b}span_\u{5d}\u{5d}x\u{5b}\u{5b}/span\u{5d}\u{5d}\nb",
            "> * quoted",
            "* a\n  * b\n* c",
            "# a\n# b",
            "* \u{5b}\u{5b}ul\u{5d}\u{5d}x\u{5b}\u{5b}/ul\u{5d}\u{5d}",
        ] {
            let tokenization = crate::tokenize(source);
            let (_tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
        }
    }

    #[test]
    fn split_items_iftags_control_and_trailing_shapes() {
        let (page_info, settings) = settings();
        let source = "* pre \u{5b}\u{5b}iftags -foo\u{5d}\u{5d}\n* a\n* b\nplain\n\u{5b}\u{5b}/iftags\u{5d}\u{5d}\nafter";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        parser.set_rule(RULE_LIST);
        let success = RULE_LIST.try_consume(&mut parser).unwrap();
        let split = success.paragraph_split.expect("gate escape split");
        assert!(split.len() >= 2);
        let elements: &[Element] = success.item.as_ref();
        assert!(
            elements
                .iter()
                .any(|el| matches!(el, Element::Text(t) if &**t == "plain"))
        );
        assert!(
            elements
                .iter()
                .any(|el| matches!(el, Element::Text(t) if &**t == "after"))
        );

        let source = "* \u{5b}\u{5b}iftags -foo\u{5d}\u{5d}\n\na\n\nb\n\u{5b}\u{5b}/iftags\u{5d}\u{5d}";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        parser.set_rule(RULE_LIST);
        let success = RULE_LIST.try_consume(&mut parser).unwrap();
        assert!(success.paragraph_split.is_some());
        assert!(
            success
                .item
                .as_ref()
                .iter()
                .all(|el| !matches!(el, Element::List { .. }))
        );
    }

    #[test]
    fn control_only_marker_line_marks_empty_boundary() {
        let (page_info, settings) = settings();
        let tokenization = crate::tokenize("* ****\n");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        parser.set_rule(RULE_LIST);
        let success = RULE_LIST.try_consume(&mut parser).unwrap();
        assert!(success.item.as_ref().is_empty());
        assert!(parser.take_wikidot_empty_list_marker_boundary());
    }

    #[test]
    fn footnote_list_edges_enter_outer_and_empty_item_paths() {
        let (page_info, settings) = settings();
        let source = "\u{5b}\u{5b}footnote\u{5d}\u{5d}x\u{5b}\u{5b}/footnote\u{5d}\u{5d}";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        parser.set_rule(RULE_LIST);
        assert!(RULE_LIST.try_consume(&mut parser).is_err());

        let source = "* a\n * \n\u{5b}\u{5b}footnote\u{5d}\u{5d}f\u{5b}\u{5b}/footnote\u{5d}\u{5d}";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        parser.set_rule(RULE_LIST);
        assert!(RULE_LIST.try_consume(&mut parser).is_ok());
    }

    #[test]
    fn note_collapsible_pending_closer_ends_list_run() {
        let (page_info, settings) = settings();
        let source = "* \u{5b}\u{5b}collapsible\u{5d}\u{5d}\nx\n\u{5b}\u{5b}/collapsible\u{5d}\u{5d}\n* next";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        parser.set_note_flag(true);
        parser.set_pending_wikidot_collapsible_closer(true);
        parser.set_rule(RULE_LIST);
        let success = RULE_LIST.try_consume(&mut parser).unwrap();
        let elements = success.item.as_ref();
        assert!(matches!(
            elements.first(),
            Some(Element::List { items, .. })
                if matches!(
                    &items[0],
                    ListItem::Elements { elements, .. }
                        if elements
                            .iter()
                            .any(|el| matches!(el, Element::Collapsible(_)))
                )
        ));
        assert_eq!(parser.current().token, Token::BulletItem);
    }

    #[test]
    fn scored_alias_line_breaks_after_trailing_whitespace() {
        let mut parser = leaked_parser_with_layout(" ", Layout::Wikidot);
        parser.step().unwrap();
        let mut elements = Vec::new();
        let mut errors = Vec::new();
        let mut paragraph_safe = true;
        let result = absorb_wikidot_scored_alias_line(
            &mut parser,
            &mut elements,
            &mut errors,
            &mut paragraph_safe,
            false,
            true,
            None,
        );
        assert!(matches!(result, Ok(false)));
    }

    #[test]
    fn prespan_block_none_and_multiple_paths() {
        let mut parser = leaked_parser_with_layout(
            "\u{5b}\u{5b}div\u{5d}\u{5d}x\u{5b}\u{5b}/div\u{5d}\u{5d}",
            Layout::Wikidot,
        );
        parser.step().unwrap();
        parser.enter_exhibited_body();
        let mut elements = Vec::new();
        let mut errors = Vec::new();
        let mut paragraph_safe = true;
        let mut escaped = Vec::new();
        let mut escaped_out = Some(&mut escaped);
        let result = absorb_wikidot_scored_prespan_block(
            &mut parser,
            &mut elements,
            &mut errors,
            &mut paragraph_safe,
            &mut escaped_out,
        );
        assert!(matches!(result, Ok(Some(true))));
        assert!(elements.is_empty());
        assert!(escaped.is_empty());

        let source =
            "\n\u{5b}\u{5b}collapsible\u{5d}\u{5d}x\u{5b}\u{5b}/collapsible\u{5d}\u{5d}";
        let mut parser = leaked_parser_with_layout(source, Layout::Wikidot);
        while parser.current().token != Token::LineBreak
            && parser.current().token != Token::InputEnd
        {
            parser.step().unwrap();
        }
        let mut elements = Vec::new();
        let mut errors = Vec::new();
        let mut paragraph_safe = true;
        let mut escaped = Vec::new();
        let mut escaped_out = Some(&mut escaped);
        let result = absorb_wikidot_scored_prespan_block(
            &mut parser,
            &mut elements,
            &mut errors,
            &mut paragraph_safe,
            &mut escaped_out,
        );
        assert!(matches!(result, Ok(Some(true))));
        assert!(matches!(elements.first(), Some(Element::Collapsible(_))));
        assert!(!escaped.is_empty());

        for source in [
            "\n+ \u{5b}\u{5b}footnote\u{5d}\u{5d}f\u{5b}\u{5b}/footnote\u{5d}\u{5d}\n",
            "\n+ H\u{1}x\n",
            "\n+ H\n+ I",
        ] {
            let source: &'static str = Box::leak(source.to_owned().into_boxed_str());
            let mut parser = leaked_parser_with_layout(source, Layout::Wikidot);
            while parser.current().token != Token::LineBreak
                && parser.current().token != Token::InputEnd
            {
                parser.step().unwrap();
            }
            let mut elements = Vec::new();
            let mut errors = Vec::new();
            let mut paragraph_safe = true;
            let mut escaped = Vec::new();
            let mut escaped_out = Some(&mut escaped);
            let result = absorb_wikidot_scored_prespan_block(
                &mut parser,
                &mut elements,
                &mut errors,
                &mut paragraph_safe,
                &mut escaped_out,
            );
            assert!(matches!(result, Ok(Some(true))));
        }
    }

    #[test]
    fn absorb_scored_div_close_rejects_non_wikidot_list_tail() {
        let source = "\u{5b}\u{5b}/div\u{5d}\u{5d}\n* x";
        let mut parser = leaked_parser_with_layout(source, Layout::Wikidot);
        while parser.current().token != Token::LeftBlockEnd
            && parser.current().token != Token::InputEnd
        {
            parser.step().unwrap();
        }
        let mut elements = Vec::new();
        let mut errors = Vec::new();
        let result =
            absorb_scored_div_close_line(&mut parser, &mut elements, &mut errors);
        assert!(matches!(result, Ok(false)));

        let mut heading_parser =
            leaked_parser_with_layout("+ heading\nnext", Layout::Wikidot);
        while heading_parser.current().token != Token::Heading
            && heading_parser.current().token != Token::InputEnd
        {
            heading_parser.step().unwrap();
        }
        let mut heading_elements = Vec::new();
        let mut heading_errors = Vec::new();
        let mut paragraph_safe = true;
        let mut escaped = Vec::new();
        let mut escaped_out = Some(&mut escaped);
        let heading_result = absorb_wikidot_scored_prespan_block(
            &mut heading_parser,
            &mut heading_elements,
            &mut heading_errors,
            &mut paragraph_safe,
            &mut escaped_out,
        );
        assert!(matches!(heading_result, Ok(Some(true))));
        assert!(
            heading_elements
                .iter()
                .any(|el| matches!(el, Element::Container(_)))
        );
    }

    #[test]
    fn collapse_wikidot_run_list_keeps_explicit_lists() {
        let element = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![text!("x")]),
                attributes: AttributeMap::new(),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let result = collapse_wikidot_run_list(element.clone());
        assert_eq!(result, element);
    }

    #[test]
    fn control_only_and_trailing_unscored_div_split() {
        let mut empty_parser = leaked_parser_with_layout("* \n", Layout::Wikidot);
        empty_parser.step().unwrap();
        empty_parser.set_rule(RULE_LIST);
        let empty = RULE_LIST.try_consume(&mut empty_parser).unwrap();
        assert!(empty.item.as_ref().is_empty());
        assert!(empty_parser.take_wikidot_empty_list_marker_boundary());

        let mut parser = leaked_parser_with_layout("* \x01\n", Layout::Wikidot);
        parser.step().unwrap();
        parser.set_rule(RULE_LIST);
        let control = RULE_LIST.try_consume(&mut parser);
        assert!(control.is_ok());

        let mut split_parser = leaked_parser_with_layout(
            "* a\\\n[[div]]\np1\n\np2\n[[/div]]",
            Layout::Wikidot,
        );
        split_parser.step().unwrap();
        split_parser.set_rule(RULE_LIST);
        let split = RULE_LIST.try_consume(&mut split_parser);
        assert!(split.is_ok());
    }

    #[test]
    fn control_only_empty_and_split_item_helpers() {
        let bullet = control_only_empty_list_element(Token::BulletItem);
        assert!(matches!(
            bullet,
            Element::List {
                ltype: ListType::Bullet,
                items,
                wikidot_explicit_block: false,
                wikidot_unclosed: false,
                wikidot_marker_head_spawn: false,
                ..
            } if matches!(
                items.as_slice(),
                [ListItem::Elements { attributes, elements }]
                    if elements.is_empty()
                        && attributes
                            .get()
                            .contains_key(crate::tree::WIKIDOT_CONTROL_ONLY_LIST_ITEM_MARKER)
            )
        ));
        let numbered = control_only_empty_list_element(Token::NumberedItem);
        assert!(matches!(
            numbered,
            Element::List {
                ltype: ListType::Numbered,
                ..
            }
        ));
        let step =
            split_list_item(1, ListType::Bullet, vec![text!("a")], vec![text!("b")]);
        assert!(matches!(
            step,
            ListItemStep::Split {
                control: Some((1, ListType::Bullet, _)),
                escaped,
                escaped_split: None,
                escaped_safe: false,
                run_leaf: None,
            } if escaped == [text!("b")]
        ));
    }

    #[test]
    fn note_collapsible_list_run_helper_checks_all_flags() {
        let with_collapsible = vec![scored_collapsible_element()];
        assert!(should_end_note_collapsible_list_run(
            true,
            true,
            &with_collapsible,
        ));
        assert!(!should_end_note_collapsible_list_run(
            false,
            true,
            &with_collapsible,
        ));
        assert!(!should_end_note_collapsible_list_run(
            true,
            false,
            &with_collapsible,
        ));
        assert!(!should_end_note_collapsible_list_run(
            true,
            true,
            &[text!("plain")],
        ));
    }

    #[test]
    fn append_heading_and_crossed_container_helpers() {
        let mut elements = Vec::new();
        let mut escaped = Vec::new();
        let mut escaped_out = Some(&mut escaped);
        append_absorbed_heading_elements(Elements::None, &mut elements, &mut escaped_out);
        assert!(elements.is_empty());

        append_absorbed_heading_elements(
            Elements::Single(text!("h")),
            &mut elements,
            &mut escaped_out,
        );
        assert_eq!(elements, vec![text!("h")]);

        append_absorbed_heading_elements(
            Elements::Multiple(Vec::new()),
            &mut elements,
            &mut escaped_out,
        );
        assert_eq!(elements, vec![text!("h")]);

        append_absorbed_heading_elements(
            Elements::Multiple(vec![text!("a"), text!("b")]),
            &mut elements,
            &mut escaped_out,
        );
        assert_eq!(elements, vec![text!("h"), text!("a")]);
        assert_eq!(escaped, vec![text!("b")]);

        let mut no_escape: Option<&mut Vec<Element<'static>>> = None;
        append_absorbed_heading_elements(
            Elements::Multiple(vec![text!("c"), text!("d")]),
            &mut elements,
            &mut no_escape,
        );
        assert_eq!(
            elements,
            vec![text!("h"), text!("a"), text!("c"), text!("d")]
        );

        let mut crossed_elements = Vec::new();
        let mut crossed_escaped = Vec::new();
        append_crossed_container_elements(
            Vec::new(),
            &mut crossed_elements,
            &mut crossed_escaped,
        );
        assert!(crossed_elements.is_empty());

        append_crossed_container_elements(
            vec![text!("x"), text!("y")],
            &mut crossed_elements,
            &mut crossed_escaped,
        );
        assert_eq!(crossed_elements, vec![text!("x"), text!("y")]);
        assert!(crossed_escaped.is_empty());
    }

    #[test]
    fn splice_run_leaf_and_split_items_trailing_helpers() {
        let mut elements = vec![text!("a"), text!("d")];
        splice_run_leaf_body(&mut elements, 1, vec![text!("b"), text!("c")]);
        assert_eq!(
            elements,
            vec![text!("a"), text!("b"), text!("c"), text!("d")]
        );
        assert!(split_items_trailing(vec![text!("r")], Vec::new(), true).is_none());
        let entry = (1, true, ParagraphSplitKind::Paragraph);
        let trailing = split_items_trailing(vec![text!("r")], vec![entry], false);
        assert!(matches!(
            trailing,
            Some((flat, entries, false)) if flat == [text!("r")] && entries == [entry]
        ));
    }

    #[test]
    fn absorb_close_line_helpers_step_past_breaks() {
        let mut span_parser =
            leaked_parser_with_layout("\n \n[[/span]]", Layout::Wikidot);
        span_parser.step().unwrap();
        let mut span_elements = Vec::new();
        assert!(matches!(
            absorb_empty_span_close_line(&mut span_parser, &mut span_elements),
            Ok(true)
        ));

        let mut anchor_parser = leaked_parser_with_layout("\n[[/a]]", Layout::Wikidot);
        anchor_parser.step().unwrap();
        let mut anchor_elements = Vec::new();
        assert!(matches!(
            absorb_scored_anchor_close_line(&mut anchor_parser, &mut anchor_elements),
            Ok(true)
        ));
    }

    #[test]
    fn batch41_list_trailing_div_split_and_control_only() {
        for source in [
            "* a\\\nb\n[[div]]\np1\n\np2\n[[/div]]",
            "* a\\\n[[div]]\n\np1\n\np2\n\n[[/div]]",
            "* \x01\n",
            "* \x01",
        ] {
            let mut parser = leaked_parser_with_layout(source, Layout::Wikidot);
            parser.step().unwrap();
            parser.set_rule(RULE_LIST);
            let _ = RULE_LIST.try_consume(&mut parser);
        }

        for source in ["\n+ h\n+ h2\n", "\n+ h\n"] {
            let mut parser = leaked_parser_with_layout(source, Layout::Wikidot);
            while parser.current().token != Token::LineBreak
                && parser.current().token != Token::InputEnd
            {
                parser.step().unwrap();
            }
            let mut elements = Vec::new();
            let mut errors = Vec::new();
            let mut paragraph_safe = true;
            let mut escaped_out: Option<&mut Vec<Element<'static>>> = None;
            let _ = absorb_wikidot_scored_prespan_block(
                &mut parser,
                &mut elements,
                &mut errors,
                &mut paragraph_safe,
                &mut escaped_out,
            );
        }
    }

    #[test]
    fn batch42_list_control_only_empty_and_heading_double_break() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let control_source = "* \x01\n";
        let control_tokens = crate::tokenize(control_source).with_tokens(vec![
            crate::parsing::ExtractedToken::new(Token::InputStart, "", 0..0),
            crate::parsing::ExtractedToken::new(Token::BulletItem, "*", 0..1),
            crate::parsing::ExtractedToken::new(Token::Whitespace, " ", 1..2),
            crate::parsing::ExtractedToken::new(Token::LineBreak, "\n", 3..4),
            crate::parsing::ExtractedToken::new(Token::InputEnd, "", 4..4),
        ]);
        let mut control_parser = Parser::new(&control_tokens, &page_info, &settings);
        control_parser.step().unwrap();
        control_parser.set_rule(RULE_LIST);
        let control = RULE_LIST.try_consume(&mut control_parser).unwrap();
        assert!(matches!(
            control.item.as_ref(),
            [Element::List { items, .. }]
                if matches!(
                    items.as_slice(),
                    [ListItem::Elements { attributes, elements }]
                        if elements.is_empty()
                            && attributes
                                .get()
                                .contains_key(crate::tree::WIKIDOT_CONTROL_ONLY_LIST_ITEM_MARKER)
                )
        ));

        let heading_source = "\n+ h\n\n";
        let heading_tokens = crate::tokenize(heading_source).with_tokens(vec![
            crate::parsing::ExtractedToken::new(Token::InputStart, "", 0..0),
            crate::parsing::ExtractedToken::new(Token::LineBreak, "\n", 0..1),
            crate::parsing::ExtractedToken::new(Token::Heading, "+", 1..2),
            crate::parsing::ExtractedToken::new(Token::Whitespace, " ", 2..3),
            crate::parsing::ExtractedToken::new(Token::Identifier, "h", 3..4),
            crate::parsing::ExtractedToken::new(Token::LineBreak, "\n", 4..5),
            crate::parsing::ExtractedToken::new(Token::LineBreak, "\n", 5..6),
            crate::parsing::ExtractedToken::new(Token::InputEnd, "", 6..6),
        ]);
        let mut heading_parser = Parser::new(&heading_tokens, &page_info, &settings);
        heading_parser.step().unwrap();
        let mut elements = Vec::new();
        let mut errors = Vec::new();
        let mut paragraph_safe = true;
        let mut escaped_out: Option<&mut Vec<Element<'_>>> = None;
        let handled = absorb_wikidot_scored_prespan_block(
            &mut heading_parser,
            &mut elements,
            &mut errors,
            &mut paragraph_safe,
            &mut escaped_out,
        );
        assert!(matches!(handled, Ok(Some(true))));
        assert_eq!(heading_parser.current().token, Token::InputEnd);
    }

    #[test]
    fn batch47_list_trailing_unscored_div_split() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "* a\\\n[[div]]\np1\n\np2\n[[/div]]\n";
        let base = crate::tokenize(source);
        let tokens: Vec<_> = base
            .tokens()
            .iter()
            .cloned()
            .map(|mut tok| {
                if tok.token == Token::LineBreak && tok.slice_in(source) == "\\\n" {
                    tok.token = Token::Whitespace;
                }
                tok
            })
            .collect();
        let tokenization = base.with_tokens(tokens);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        parser.set_rule(RULE_LIST);
        let res = RULE_LIST.try_consume(&mut parser);
        assert!(res.is_ok());
    }

    #[test]
    fn maybe_absorb_wikidot_scored_alias_line_propagates_eof_b55() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let base = crate::tokenize(" ");
        let tokens: Vec<_> = base
            .tokens()
            .iter()
            .filter(|tok| tok.token != Token::InputEnd)
            .cloned()
            .collect();
        let tokenization = base.with_tokens(tokens);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        let mut elements = Vec::new();
        let mut errors = Vec::new();
        let mut paragraph_safe = true;
        let mut ends_run = false;
        let mut escaped = Vec::new();
        let err = maybe_absorb_wikidot_scored_alias_line(
            &mut parser,
            &mut elements,
            &mut errors,
            &mut paragraph_safe,
            &mut ends_run,
            true,
            false,
            false,
            false,
            &mut escaped,
        )
        .unwrap_err();
        assert_eq!(err.kind(), ParseErrorKind::EndOfInput);
    }
}

#[test]
fn apply_run_leaf_list_covers_gate_escape_and_none() {
    let mut elements = Vec::new();
    apply_run_leaf_list(&mut elements, 0, 0, None, false, None);
    assert!(elements.is_empty());

    let mut elements = Vec::new();
    apply_run_leaf_list(&mut elements, 0, 0, None, true, None);
    assert!(elements.is_empty());

    let mut elements = Vec::new();
    apply_run_leaf_list(
        &mut elements,
        0,
        0,
        None,
        true,
        Some((1, ListType::Bullet, vec![text!("x")])),
    );
    assert_eq!(elements.len(), 1);
}

#[test]
fn crossed_container_prefix_handles_multibyte_text() {
    assert!(!wikidot_unscored_crossed_container_open_here(
        "[[a漢字]]",
        0
    ));
    assert!(wikidot_unscored_crossed_container_open_here("[[DiV]]", 0));
}

#[cfg(test)]
fn leaked_parser_without_input_end(source: &'static str) -> Parser<'static, 'static> {
    let page_info: &'static crate::data::PageInfo<'static> =
        Box::leak(Box::new(crate::data::PageInfo::dummy()));
    let settings: &'static crate::settings::WikitextSettings =
        Box::leak(Box::new(crate::settings::WikitextSettings::from_mode(
            crate::settings::WikitextMode::Page,
            crate::layout::Layout::Wikidot,
        )));
    let base = crate::tokenize(source);
    let tokens: Vec<_> = base
        .tokens()
        .iter()
        .filter(|tok| tok.token != Token::InputEnd)
        .cloned()
        .collect();
    let tokenization: &'static crate::Tokenization<'static> =
        Box::leak(Box::new(base.with_tokens(tokens)));
    Parser::new(tokenization, page_info, settings)
}

#[test]
fn native_list_marker_covers_concrete_and_generic_types() {
    assert_eq!(native_list_marker(ListType::Bullet), Some("*"));
    assert_eq!(native_list_marker(ListType::Numbered), Some("#"));
    assert_eq!(native_list_marker(ListType::Generic), None);
}

#[test]
fn scored_anchor_close_scan_accepts_multibyte_prefixes() {
    let source = "漢字[[a_x]]本文[[/a]]";
    assert!(wikidot_line_ends_with_scored_anchor_close(
        source,
        0,
        source.len()
    ));
    let nested = "[[a_x]][[/a]][[/a]]";
    assert!(!wikidot_line_ends_with_scored_anchor_close(
        nested,
        0,
        nested.len()
    ));
}

#[test]
fn trailing_unscored_div_declines_non_div_tail_after_source_match() {
    let source = "\\\n[[div]]p[[/div]]";
    let mut elements = vec![text!("a"), text!("b")];
    assert!(
        wikidot_split_trailing_unscored_div(&mut elements, source, 0, source.len())
            .is_none()
    );
    assert_eq!(elements, vec![text!("a"), text!("b")]);
}

#[test]
fn format_wrapped_mid_item_list_splits_with_frame_barrier() {
    let (page_info, settings) = (
        crate::data::PageInfo::dummy(),
        crate::settings::WikitextSettings::from_mode(
            crate::settings::WikitextMode::Page,
            crate::layout::Layout::Wikidot,
        ),
    );
    let source = "* **[[div]]x[[/div]] [[ol]]\n[[li]]b[[/li]]\n[[/ol]]**";
    let tokenization = crate::tokenize(source);
    let mut parser = Parser::new(&tokenization, &page_info, &settings);
    parser.step().unwrap();
    parser.set_rule(RULE_LIST);
    assert!(RULE_LIST.try_consume(&mut parser).is_ok());
}

#[test]
fn lookahead_helpers_decline_truncated_token_streams() {
    let mut parser = leaked_parser_without_input_end(" ");
    parser.step().unwrap();
    assert_eq!(parser.current().token, Token::Whitespace);
    assert!(!next_line_opens_list(&parser));
    assert!(!next_line_is_orphan_closer(&parser));

    let mut parser = leaked_parser_without_input_end("\n");
    parser.step().unwrap();
    assert_eq!(parser.current().token, Token::LineBreak);
    assert!(!next_line_is_plain_continuation(&parser));
    let mut elements = Vec::new();
    let mut errors = Vec::new();
    let err = absorb_scored_div_close_line(&mut parser, &mut elements, &mut errors)
        .unwrap_err();
    assert_eq!(err.kind(), ParseErrorKind::EndOfInput);
    let err = absorb_wikidot_scored_prespan_block(
        &mut parser,
        &mut elements,
        &mut errors,
        &mut true,
        &mut None,
    )
    .unwrap_err();
    assert_eq!(err.kind(), ParseErrorKind::EndOfInput);

    let mut parser = leaked_parser_without_input_end("\n ");
    parser.step().unwrap();
    assert!(!next_line_is_plain_continuation(&parser));

    let mut parser = leaked_parser_without_input_end(" ");
    parser.step().unwrap();
    let mut elements = Vec::new();
    let err = absorb_empty_span_close_line(&mut parser, &mut elements).unwrap_err();
    assert_eq!(err.kind(), ParseErrorKind::EndOfInput);
    let err = absorb_scored_anchor_close_line(&mut parser, &mut elements).unwrap_err();
    assert_eq!(err.kind(), ParseErrorKind::EndOfInput);

    let mut parser = leaked_parser_without_input_end("[[/div]] ");
    parser.step().unwrap();
    let mut elements = Vec::new();
    let mut errors = Vec::new();
    let err = absorb_scored_div_close_line(&mut parser, &mut elements, &mut errors)
        .unwrap_err();
    assert_eq!(err.kind(), ParseErrorKind::EndOfInput);

    let mut parser = leaked_parser_without_input_end("* ");
    parser.step().unwrap();
    parser.set_quote_boundary_closes_body(true);
    assert!(!at_lost_owner_close(&parser));
}

#[test]
fn fuse_and_collapse_cover_non_singleton_and_sublist_shapes() {
    let mixed = fuse_wikidot_run_item(ListItem::SubList {
        element: Box::new(Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![
                ListItem::Elements {
                    elements: Box::new(vec![text!("a")]),
                    attributes: AttributeMap::new(),
                },
                ListItem::SubList {
                    element: Box::new(Element::LineBreak),
                },
            ]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }),
    });
    assert_eq!(mixed.len(), 1);

    let multi = fuse_wikidot_run_item(ListItem::Elements {
        elements: Box::new(vec![text!("a"), text!("b")]),
        attributes: AttributeMap::new(),
    });
    assert_eq!(multi.len(), 1);

    let nested = fuse_wikidot_run_item(ListItem::Elements {
        elements: Box::new(vec![Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![text!("n")]),
                attributes: AttributeMap::new(),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }]),
        attributes: AttributeMap::new(),
    });
    assert_eq!(nested.len(), 1);

    let partial = fuse_wikidot_run_item(ListItem::Elements {
        elements: Box::new(vec![Element::Partial(PartialElement::ListItem(
            ListItem::Elements {
                elements: Box::new(vec![text!("p")]),
                attributes: AttributeMap::new(),
            },
        ))]),
        attributes: AttributeMap::new(),
    });
    assert_eq!(partial.len(), 1);

    let collapsed = collapse_wikidot_run_list(Element::List {
        ltype: ListType::Bullet,
        items: Box::new(vec![
            ListItem::Elements {
                elements: Box::new(vec![text!("a")]),
                attributes: AttributeMap::new(),
            },
            ListItem::Elements {
                elements: Box::new(vec![text!("b")]),
                attributes: AttributeMap::new(),
            },
        ]),
        attributes: AttributeMap::new(),
        wikidot_explicit_block: false,
        wikidot_marker_head_spawn: false,
        wikidot_unclosed: false,
    });
    assert!(matches!(collapsed, Element::List { items, .. } if items.len() == 2));
}

#[test]
fn wikidot_list_run_flattening_and_escape_batch_edges() {
    let explicit = Element::List {
        ltype: ListType::Bullet,
        items: Box::new(vec![ListItem::Elements {
            elements: Box::new(vec![text!("nested")]),
            attributes: AttributeMap::new(),
        }]),
        attributes: AttributeMap::new(),
        wikidot_explicit_block: true,
        wikidot_marker_head_spawn: false,
        wikidot_unclosed: false,
    };
    let native = Element::List {
        ltype: ListType::Bullet,
        items: Box::new(vec![ListItem::Elements {
            elements: Box::new(vec![
                explicit.clone(),
                Element::LineBreak,
                explicit.clone(),
            ]),
            attributes: AttributeMap::new(),
        }]),
        attributes: AttributeMap::new(),
        wikidot_explicit_block: false,
        wikidot_marker_head_spawn: false,
        wikidot_unclosed: false,
    };
    assert_eq!(
        flatten_wikidot_run_list_element(native),
        vec![explicit.clone(), explicit.clone()]
    );

    let escaped = vec![text!("before"), Element::HorizontalRule, text!("after")];
    assert_eq!(
        wikidot_escape_batches(&escaped),
        vec![
            (1, true, ParagraphSplitKind::Paragraph),
            (1, false, ParagraphSplitKind::Paragraph),
            (1, true, ParagraphSplitKind::Paragraph),
        ]
    );

    let (offset, skipped) = skip_leading_line_break_entries(
        &[Element::LineBreak, Element::LineBreak, text!("item")],
        &[
            (1, true, ParagraphSplitKind::Paragraph),
            (1, true, ParagraphSplitKind::Paragraph),
            (1, true, ParagraphSplitKind::Item(ListType::Numbered)),
        ],
    );
    assert_eq!((offset, skipped), (2, 2));

    let unexplicit = Element::List {
        ltype: ListType::Numbered,
        items: Box::new(vec![ListItem::Elements {
            elements: Box::new(vec![text!("native")]),
            attributes: AttributeMap::new(),
        }]),
        attributes: AttributeMap::new(),
        wikidot_explicit_block: false,
        wikidot_marker_head_spawn: false,
        wikidot_unclosed: false,
    };
    assert_eq!(
        hoist_wikidot_run_list(ListType::Bullet, unexplicit.clone()),
        unexplicit
    );
}
