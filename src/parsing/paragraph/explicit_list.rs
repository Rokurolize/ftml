/*
 * parsing/paragraph/explicit_list.rs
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

use super::*;

pub(crate) fn set_wikidot_pipe_swallowed_list_close(
    parser: &Parser<'_, '_>,
    source_len: usize,
    close_start: usize,
    close_end: usize,
) {
    parser
        .shared
        .store
        .cursor
        .borrow()
        .wikidot_pipe_swallowed_list_close
        .set(Some((source_len, close_start, close_end)));
}

pub(super) fn consume_wikidot_pipe_swallowed_list_close(
    parser: &mut Parser<'_, '_>,
) -> Result<bool, ParseError> {
    if !parser.settings().layout.legacy() || parser.discarding_hidden_body() {
        return Ok(false);
    }
    let source_len = parser.full_text().inner().len();
    let Some((saved_len, close_start, close_end)) = parser
        .shared
        .store
        .cursor
        .borrow()
        .wikidot_pipe_swallowed_list_close
        .get()
    else {
        return Ok(false);
    };
    if saved_len != source_len {
        parser
            .shared
            .store
            .cursor
            .borrow()
            .wikidot_pipe_swallowed_list_close
            .set(None);
        return Ok(false);
    }
    let matches_here = parser.current().span_start() == close_start
        || (parser.current().token == Token::LineBreak
            && parser
                .look_ahead(0)
                .is_some_and(|tok| tok.span_start() == close_start));
    if !matches_here {
        return Ok(false);
    }
    parser
        .shared
        .store
        .cursor
        .borrow()
        .wikidot_pipe_swallowed_list_close
        .set(None);
    while parser.current().token != Token::InputEnd
        && parser.current().span_start() < close_end
    {
        parser.step()?;
    }
    Ok(true)
}

pub(super) fn wikidot_unscored_explicit_list_bare_lead_at_boundary(
    full_text: &str,
    rule_start: usize,
    after_start: usize,
) -> bool {
    let Some(before) = full_text.get(..rule_start) else {
        return false;
    };
    let consumed = full_text.get(rule_start..after_start).unwrap_or("");
    let rest = full_text.get(after_start..).unwrap_or("");
    let at_eof = rest.bytes().all(|b| b == b'\n');
    if !before.ends_with('\n') {
        return false;
    }
    if consumed.contains("\n\n") || consumed.contains("\r\n\r\n") {
        return false;
    }
    let Some(before_nl) = before.strip_suffix('\n') else {
        unreachable!();
    };
    if before_nl.ends_with('\n') {
        return false;
    }
    let Some(prev_nl) = before_nl.rfind('\n') else {
        return false;
    };
    if before_nl[..prev_nl].trim().is_empty() {
        return false;
    }
    if at_eof {
        return true;
    }
    let consumed_trailing_nls =
        consumed.bytes().rev().take_while(|&b| b == b'\n').count();
    let rest_leading_nls = rest.bytes().take_while(|&b| b == b'\n').count();
    let total_nls = consumed_trailing_nls + rest_leading_nls;
    if total_nls != 1 {
        return false;
    }
    let next_line = rest[rest_leading_nls..].split('\n').next().unwrap_or("");
    let next_line = next_line.strip_suffix('\r').unwrap_or(next_line);
    let is_heading = {
        let pluses = next_line.bytes().take_while(|&b| b == b'+').count();
        (1..=6).contains(&pluses)
            && next_line.as_bytes().get(pluses).is_some_and(|&b| b == b' ')
            && !next_line[pluses + 1..].trim().is_empty()
    };
    let is_horiz = {
        let trimmed = next_line.trim_end_matches([' ', '\t']);
        trimmed.len() >= 4 && trimmed.bytes().all(|b| b == b'-')
    };
    is_heading || is_horiz
}

/// Whether a block in the same Wikidot paragraph chunk follows an explicit
/// list in a block body. The Paragraph rule cuts chunks at blank lines and
/// leaves a chunk that holds a block unwrapped, so the text before the list
/// stays bare. List tags take the blank line after them along, except the
/// closer of an unscored outer list; a simple table takes the one before it.
pub(super) fn wikidot_explicit_list_joins_following_block(
    parser: &Parser<'_, '_>,
    body_rule: Rule,
    rule_start: usize,
    scored: bool,
) -> bool {
    let source = parser.full_text().inner();
    let after_start = parser.current().span_start();
    let consumed = &source[rule_start..after_start];
    let rest = &source[after_start..];
    let list = consumed.trim_end_matches('\n');
    let blank_in_item = list.match_indices("\n\n").any(|(blank, _)| {
        let name = list[..blank]
            .rsplit_once("[[")
            .and_then(|(_, tag)| tag.strip_suffix("]]"))
            .and_then(|tag| tag.trim_start_matches('/').split([' ', '_']).next());
        !name.is_some_and(|name| {
            ["ul", "ol", "li"]
                .iter()
                .any(|list_name| name.eq_ignore_ascii_case(list_name))
        })
    });
    if blank_in_item {
        return false;
    }
    let follower = rest.trim_start_matches('\n');
    let breaks = consumed.len() - list.len() + rest.len() - follower.len();
    let line = follower.split('\n').next().unwrap_or("");
    let head = line
        .strip_prefix("[[")
        .and_then(|head| head.split([' ', ']']).next())
        .map(|name| name.trim_end_matches('_').to_ascii_lowercase());
    let block = match head.as_deref() {
        Some("div") => true,
        Some("note") => body_rule.name() != "block-note",
        Some("collapsible") => body_rule.name() != "block-collapsible",
        _ => {
            let level = line.bytes().take_while(|byte| *byte == b'+').count();
            let heading = (1..=6).contains(&level) && line[level..].starts_with(' ');
            let rule = line.len() >= 4 && line.bytes().all(|byte| byte == b'-');
            heading || rule || (line.starts_with("> ") && !parser.in_quote_body())
        }
    };
    if scored {
        block && (1..=2).contains(&breaks)
    } else {
        (block && breaks == 1) || (line.starts_with("||") && breaks == 2)
    }
}

/// The allocation-model counterpart to the boundary heuristic above:
/// live keeps the prose lead before an unscored explicit list wrapped in
/// its own paragraph when the list is not tight with the lead. That is
/// the case when a blank line inside the list block splits its run, or
/// when an item holds a block (div/note/blockquote/heading/align,
/// collapsible, code, rule, separator) after item text: the same shapes
/// the post-hoc dissolver refuses to dissolve (refcorr361 cv06/cw08/
/// cw20/cw24). An item that *starts* with a block stays bare
/// (inner-block pins), as does an item holding only a table/tabview.
pub(super) fn wikidot_unscored_explicit_list_lead_stays_wrapped(
    full_text: &str,
    rule_start: usize,
    after_start: usize,
    elements: &Elements<'_>,
) -> bool {
    let consumed = full_text.get(rule_start..after_start).unwrap_or("");
    let block_follows = full_text
        .get(after_start..)
        .is_some_and(|after| after.starts_with("[[div"));
    if upper_list_absorbs_paragraph_tail(consumed)
        && !block_follows
        && !consumed.contains("[[image")
    {
        return true;
    }
    let blank_line_splits_list =
        if inline_list_ends_page(full_text, rule_start, after_start) {
            consumed
                .split_once("]]")
                .is_some_and(|(_, body)| body.trim_ascii_start().contains("\n\n"))
        } else {
            consumed.contains("\n\n") || consumed.contains("\r\n\r\n")
        };
    if blank_line_splits_list {
        return true;
    }
    let list = match elements {
        Elements::Single(element) => Some(element),
        Elements::Multiple(elements) => elements.iter().rev().find(|element| {
            matches!(
                element,
                Element::List {
                    wikidot_explicit_block: true,
                    ..
                }
            )
        }),
        Elements::None => None,
    };
    let Some(list) = list else {
        return false;
    };
    // A table/tabview sitting loose inside an item dissolves the lead
    // in any item position (d446 p6/q2/q3); that gather-time rule wins
    // over the wrapped-lead shapes below. A table shielded by a
    // nondissolving container (e.g. the align wrapper of `[[=]]`) does
    // not count: live keeps the lead wrapped there (refcorr352 ac04).
    if explicit_list_holds_loose_table_tabview(list) {
        return false;
    }
    explicit_list_holds_nondissolving_block(list)
        && (!explicit_list_starts_with_block(list) || opener_has_trailing_blank(consumed))
}

fn upper_list_absorbs_paragraph_tail(consumed: &str) -> bool {
    (consumed.starts_with("[[OL") || consumed.starts_with("[[UL"))
        && consumed
            .rsplit_once("[[/")
            .and_then(|(_, closer)| closer.split_once("]]"))
            .is_some_and(|(name, tail)| {
                (name.eq_ignore_ascii_case("ol") || name.eq_ignore_ascii_case("ul"))
                    && !tail.trim_ascii().is_empty()
            })
}

fn inline_list_ends_page(full_text: &str, rule_start: usize, after_start: usize) -> bool {
    full_text
        .get(..rule_start)
        .is_some_and(|before| !before.is_empty() && !before.ends_with('\n'))
        && full_text
            .get(after_start..)
            .is_some_and(|after| after.trim_ascii().is_empty())
}

fn opener_has_trailing_blank(list_source: &str) -> bool {
    list_source
        .split_once("]]")
        .is_some_and(|(_, after)| after.starts_with([' ', '\t']))
}

/// REFCORR359: a definition list inside an explicit list item keeps the
/// pre-list lead bare on live Wikidot (the PHP Paragraph rule never wraps
/// a run holding a deflist), unless the deflist is shielded inside a
/// blockquote that follows item text. An item whose first element is a
/// blockquote holding the deflist also dissolves the lead.
pub(super) fn explicit_list_deflist_dissolves_lead(elements: &Elements<'_>) -> bool {
    let list = match elements {
        Elements::Single(element) => Some(element),
        Elements::Multiple(elements) => elements.iter().rev().find(|element| {
            matches!(
                element,
                Element::List {
                    wikidot_explicit_block: true,
                    ..
                }
            )
        }),
        Elements::None => None,
    };
    list.is_some_and(explicit_list_element_deflist_dissolves_lead)
}

/// REFCORR352 (aa06): a scored explicit list whose first item is a
/// loose markerless item holding content opens a fresh paragraph
/// context on live Wikidot, so a prose lead before such a list keeps
/// its own paragraph; a scored list opening directly with an explicit
/// item leaves the lead glued (refcorr359 control).
pub(super) fn explicit_list_holds_block(elements: &Elements<'_>) -> bool {
    elements.as_ref().iter().any(|element| {
        matches!(
            element,
            Element::List { items, .. } if items.iter().any(|item| matches!(
                item,
                ListItem::Elements { elements, .. } if elements.iter().any(|element| match element {
                    Element::List { .. } => true,
                    Element::Container(container) => matches!(
                        container.ctype(),
                        ContainerType::Div | ContainerType::Blockquote | ContainerType::Header(_)
                    ),
                    _ => false,
                })
            ))
        )
    })
}

pub(super) fn explicit_list_begins_with_loose_item(elements: &Elements<'_>) -> bool {
    let list = match elements {
        Elements::Single(element) => Some(element),
        Elements::Multiple(elements) => elements.iter().rev().find(|element| {
            matches!(
                element,
                Element::List {
                    wikidot_explicit_block: true,
                    ..
                }
            )
        }),
        Elements::None => None,
    };
    let Some(Element::List { items, .. }) = list else {
        return false;
    };
    match items.first() {
        Some(ListItem::Elements {
            elements,
            attributes,
        }) => {
            attributes
                .get()
                .get("style")
                .is_some_and(|style| style.starts_with("list-style: none"))
                && elements.iter().any(|element| {
                    !matches!(element, Element::LineBreak | Element::LineBreaks(_))
                })
        }
        _ => false,
    }
}

pub(super) fn explicit_list_element_deflist_dissolves_lead(
    element: &Element<'_>,
) -> bool {
    let Element::List { items, .. } = element else {
        return false;
    };
    items.iter().any(explicit_list_item_deflist_dissolves)
}

fn explicit_list_item_deflist_dissolves(item: &ListItem<'_>) -> bool {
    match item {
        ListItem::Elements { elements, .. } => {
            if elements
                .iter()
                .any(|e| explicit_list_element_holds_unshielded_deflist(e, false))
            {
                return true;
            }
            let first = elements
                .iter()
                .find(|e| !matches!(e, Element::LineBreak | Element::LineBreaks(_)));
            match first {
                Some(Element::Container(container))
                    if container.ctype() == ContainerType::Blockquote =>
                {
                    container
                        .elements()
                        .iter()
                        .any(explicit_list_element_holds_deflist)
                }
                _ => false,
            }
        }
        ListItem::SubList { element } => {
            explicit_list_element_holds_unshielded_deflist(element, false)
        }
    }
}

fn explicit_list_element_holds_deflist(element: &Element<'_>) -> bool {
    match element {
        Element::DefinitionList(_) => true,
        Element::Container(container) => container
            .elements()
            .iter()
            .any(explicit_list_element_holds_deflist),
        Element::List { items, .. } => items.iter().any(|item| match item {
            ListItem::Elements { elements, .. } => {
                elements.iter().any(explicit_list_element_holds_deflist)
            }
            ListItem::SubList { element } => explicit_list_element_holds_deflist(element),
        }),
        Element::Anchor { elements, .. } => {
            elements.iter().any(explicit_list_element_holds_deflist)
        }
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            elements.iter().any(explicit_list_element_holds_deflist)
        }
        _ => false,
    }
}

fn explicit_list_element_holds_unshielded_deflist(
    element: &Element<'_>,
    in_blockquote: bool,
) -> bool {
    match element {
        Element::DefinitionList(_) => !in_blockquote,
        Element::Container(container) => {
            let in_blockquote =
                in_blockquote || container.ctype() == ContainerType::Blockquote;
            container
                .elements()
                .iter()
                .any(|e| explicit_list_element_holds_unshielded_deflist(e, in_blockquote))
        }
        Element::List { items, .. } => items.iter().any(|item| match item {
            ListItem::Elements { elements, .. } => elements.iter().any(|e| {
                explicit_list_element_holds_unshielded_deflist(e, in_blockquote)
            }),
            ListItem::SubList { element } => {
                explicit_list_element_holds_unshielded_deflist(element, in_blockquote)
            }
        }),
        Element::Anchor { elements, .. } => elements
            .iter()
            .any(|e| explicit_list_element_holds_unshielded_deflist(e, in_blockquote)),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            elements
                .iter()
                .any(|e| explicit_list_element_holds_unshielded_deflist(e, in_blockquote))
        }
        _ => false,
    }
}

fn explicit_list_holds_loose_table_tabview(element: &Element<'_>) -> bool {
    let Element::List {
        wikidot_explicit_block: true,
        items,
        ..
    } = element
    else {
        return false;
    };
    items
        .iter()
        .any(explicit_list_item_holds_loose_table_tabview)
}

fn explicit_list_item_holds_loose_table_tabview(item: &ListItem<'_>) -> bool {
    match item {
        ListItem::Elements { elements, .. } => elements
            .iter()
            .any(explicit_list_element_holds_loose_table_tabview),
        ListItem::SubList { element } => {
            explicit_list_element_holds_loose_table_tabview(element)
        }
    }
}

fn explicit_list_element_holds_loose_table_tabview(element: &Element<'_>) -> bool {
    match element {
        Element::Table(_) | Element::TabView(_) => true,
        Element::Container(container) => {
            // A nondissolving container shields the table: the lead is
            // kept by the container rule, not dissolved by the table.
            !matches!(
                container.ctype(),
                ContainerType::Div
                    | ContainerType::Note
                    | ContainerType::Blockquote
                    | ContainerType::Header(_)
                    | ContainerType::Align(_)
            ) && container
                .elements()
                .iter()
                .any(explicit_list_element_holds_loose_table_tabview)
        }
        Element::Collapsible { .. } | Element::Code { .. } => false,
        Element::List { items, .. } => items
            .iter()
            .any(explicit_list_item_holds_loose_table_tabview),
        Element::Anchor { elements, .. } => elements
            .iter()
            .any(explicit_list_element_holds_loose_table_tabview),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            elements
                .iter()
                .any(explicit_list_element_holds_loose_table_tabview)
        }
        _ => false,
    }
}

fn explicit_list_holds_nondissolving_block(element: &Element<'_>) -> bool {
    let Element::List {
        wikidot_explicit_block: true,
        items,
        ..
    } = element
    else {
        return false;
    };
    items
        .iter()
        .any(explicit_list_item_holds_nondissolving_block)
}

fn explicit_list_item_holds_nondissolving_block(item: &ListItem<'_>) -> bool {
    match item {
        ListItem::Elements { elements, .. } => elements
            .iter()
            .any(explicit_list_element_holds_nondissolving_block),
        ListItem::SubList { element } => {
            explicit_list_element_holds_nondissolving_block(element)
        }
    }
}

fn explicit_list_element_holds_nondissolving_block(element: &Element<'_>) -> bool {
    match element {
        Element::Container(container) => {
            matches!(
                container.ctype(),
                ContainerType::Div
                    | ContainerType::Note
                    | ContainerType::Blockquote
                    | ContainerType::Header(_)
                    | ContainerType::Align(_)
            ) || container
                .elements()
                .iter()
                .any(explicit_list_element_holds_nondissolving_block)
        }
        Element::Collapsible { .. }
        | Element::Code { .. }
        | Element::HorizontalRule
        | Element::ContentSeparator => true,
        Element::List { items, .. } => items
            .iter()
            .any(explicit_list_item_holds_nondissolving_block),
        Element::Anchor { elements, .. } => elements
            .iter()
            .any(explicit_list_element_holds_nondissolving_block),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            elements
                .iter()
                .any(explicit_list_element_holds_nondissolving_block)
        }
        _ => false,
    }
}

fn explicit_list_starts_with_block(element: &Element<'_>) -> bool {
    let Element::List {
        wikidot_explicit_block: true,
        items,
        ..
    } = element
    else {
        return false;
    };
    items.iter().any(explicit_list_item_starts_with_block)
}

/// Whether any item of the gathered explicit list starts with a block
/// element (heading, rule, math, image, code, div, ...): live keeps the
/// pre-list lead bare for those shapes (opus-med-1 cc/size/li family).
pub(super) fn explicit_list_elements_start_with_block(elements: &Elements<'_>) -> bool {
    let list = match elements {
        Elements::Single(element) => Some(element),
        Elements::Multiple(elements) => elements.iter().rev().find(|element| {
            matches!(
                element,
                Element::List {
                    wikidot_explicit_block: true,
                    ..
                }
            )
        }),
        Elements::None => None,
    };
    list.is_some_and(explicit_list_starts_with_block)
}

fn explicit_list_item_starts_with_block(item: &ListItem<'_>) -> bool {
    match item {
        ListItem::Elements { elements, .. } => elements
            .first()
            .is_some_and(explicit_list_element_starts_with_block),
        ListItem::SubList { element } => explicit_list_element_starts_with_block(element),
    }
}

fn explicit_list_element_starts_with_block(element: &Element<'_>) -> bool {
    match element {
        Element::Container(container) => {
            matches!(
                container.ctype(),
                ContainerType::Div
                    | ContainerType::Note
                    | ContainerType::Blockquote
                    | ContainerType::Header(_)
            ) || container
                .elements()
                .first()
                .is_some_and(explicit_list_element_starts_with_block)
        }
        Element::List { items, .. } => {
            items.iter().any(explicit_list_item_starts_with_block)
        }
        Element::Code(_)
        | Element::Collapsible { .. }
        | Element::HorizontalRule
        | Element::ContentSeparator
        | Element::Math(_)
        | Element::Image(_) => true,
        Element::Anchor { elements, .. } => elements
            .first()
            .is_some_and(explicit_list_element_starts_with_block),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            elements
                .first()
                .is_some_and(explicit_list_element_starts_with_block)
        }
        _ => false,
    }
}

/// REFCORR204 (#473): when a root scored explicit list (`[[ul_]]`/`[[ol_]]`)
/// has a non-pipe prose lead and is followed across 1-2 newlines by trailing
/// prose (rather than EOF or a block rule such as `----`), live Wikidot keeps
/// the preceding prose wrapped in `<p>...</p>` while leaving the trailing prose
/// bare.
pub(super) fn wikidot_note_head_eaten_by_scored_anchor(
    source: &str,
    opener_start: usize,
) -> bool {
    let Some(rest) = source.get(opener_start..) else {
        return false;
    };
    let Some(head) = rest.get(.."[[note]]".len()) else {
        return false;
    };
    if !head.eq_ignore_ascii_case("[[note]]") {
        return false;
    }
    let after_head = &rest["[[note]]".len()..];
    let Some(after_nl) = after_head
        .strip_prefix("\r\n")
        .or_else(|| after_head.strip_prefix('\n'))
    else {
        return false;
    };
    let Some(prefix) = after_nl.get(..4) else {
        return false;
    };
    if !prefix.eq_ignore_ascii_case("[[a_")
        || !matches!(after_nl.as_bytes().get(4), Some(b']' | b' ' | b'\t'))
    {
        return false;
    }
    after_nl.to_ascii_lowercase().contains("[[/a]]")
}

pub(super) fn wikidot_scored_explicit_list_span_end(text: &str) -> Option<usize> {
    let head = text.get(..5)?;
    if !(head.eq_ignore_ascii_case("[[ul_") || head.eq_ignore_ascii_case("[[ol_")) {
        return None;
    }
    if !matches!(text.as_bytes().get(5), Some(b']' | b' ' | b'\t')) {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut depth = 0usize;
    let mut cursor = 0usize;
    while cursor < bytes.len() {
        if bytes[cursor] == b'['
            && bytes.get(cursor + 1) == Some(&b'[')
            && let Some(close_rel) = lower[cursor + 2..].find("]]")
        {
            let inner = lower[cursor + 2..cursor + 2 + close_rel].trim();
            let word = inner.split_ascii_whitespace().next().unwrap_or("");
            let after_tag = cursor + 2 + close_rel + 2;
            let closing = word.starts_with('/');
            let base = word.trim_start_matches('/').trim_end_matches('_');
            if base == "ul" || base == "ol" {
                if closing {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return Some(after_tag);
                    }
                } else {
                    depth += 1;
                }
            }
            cursor = after_tag;
            continue;
        }
        cursor += 1;
    }
    None
}

pub(super) fn wikidot_scored_explicit_list_has_trailing_prose(
    full_text: &str,
    rule_start: usize,
    after_start: usize,
) -> bool {
    let Some(before) = full_text.get(..rule_start) else {
        return false;
    };
    let trimmed_before = before.trim_end_matches([' ', '\t', '\r', '\n']);
    if trimmed_before.is_empty() {
        return false;
    }
    let prev_line = trimmed_before.rsplit('\n').next().unwrap_or(trimmed_before);
    if prev_line.contains("||") {
        return false;
    }

    let mut cur_start = rule_start;
    let mut cur_after = after_start;
    let after_nl = loop {
        let consumed = full_text.get(cur_start..cur_after).unwrap_or("");
        let rest = full_text.get(cur_after..).unwrap_or("");
        let consumed_trailing_nls =
            consumed.bytes().rev().take_while(|&b| b == b'\n').count();
        let rest_leading_nls = rest.bytes().take_while(|&b| b == b'\n').count();
        let total_nls = consumed_trailing_nls + rest_leading_nls;
        if !(1..=2).contains(&total_nls) {
            return false;
        }
        let candidate = &rest[rest_leading_nls..];
        if let Some(span_len) = wikidot_scored_explicit_list_span_end(candidate) {
            cur_start = cur_after + rest_leading_nls;
            cur_after = cur_start + span_len;
            continue;
        }
        break candidate;
    };
    let next_line = after_nl.split('\n').next().unwrap_or("");
    let next_line = next_line.strip_suffix('\r').unwrap_or(next_line);
    let trimmed = next_line.trim_end_matches([' ', '\t']);
    if trimmed.is_empty() {
        return false;
    }
    // Block starters that do not join as trailing prose.
    if trimmed.len() >= 4 && trimmed.bytes().all(|b| b == b'-') {
        return false;
    }
    let pluses = next_line.bytes().take_while(|&b| b == b'+').count();
    if (1..=6).contains(&pluses) {
        let after_pluses = &next_line[pluses..];
        if after_pluses.starts_with(' ') || after_pluses.starts_with("* ") {
            return false;
        }
    }
    if next_line.starts_with('>')
        || next_line.starts_with("= ")
        || next_line.starts_with(": ")
        || next_line.starts_with("||")
    {
        return false;
    }
    if next_line.starts_with("[[/") {
        let lower = next_line.to_ascii_lowercase();
        if !lower.starts_with("[[/blockquote]]")
            && !lower.starts_with("[[/cell]]")
            && !lower.starts_with("[[/hcell]]")
        {
            return false;
        }
    }
    let trimmed_start = next_line.trim_start_matches(' ');
    if trimmed_start.starts_with("* ") || trimmed_start.starts_with("# ") {
        return false;
    }
    if next_line.starts_with("[[") {
        let lower = next_line.to_ascii_lowercase();
        let is_inline = lower.starts_with("[[[")
            || lower.starts_with("[[$")
            || lower.starts_with("[[span")
            || lower.starts_with("[[size")
            || lower.starts_with("[[a ")
            || lower.starts_with("[[a]")
            || lower.starts_with("[[/blockquote]]")
            || lower.starts_with("[[/cell]]")
            || lower.starts_with("[[/hcell]]")
            || (lower.starts_with("[[a_")
                && wikidot_after_scored_anchor_has_trailing_text(after_nl));
        if !is_inline {
            return false;
        }
    }
    // REFCORR244 (#651): a trailing unscored [[ul]]/[[ol]] closing at EOF
    // keeps the prior root lead bare (no <p> wrap).
    if let Some((_, rest_after_next)) = after_nl.split_once('\n') {
        let rest_trimmed = rest_after_next.trim_start_matches([' ', '\t']);
        let lower_rest = rest_trimmed.to_ascii_lowercase();
        let close_tag = if lower_rest.starts_with("[[ul]]")
            || lower_rest.starts_with("[[ul ")
        {
            Some("[[/ul]]")
        } else if lower_rest.starts_with("[[ol]]") || lower_rest.starts_with("[[ol ") {
            Some("[[/ol]]")
        } else {
            None
        };
        if let Some(close_tag) = close_tag
            && let Some(close_pos) = lower_rest.rfind(close_tag)
            && rest_trimmed[close_pos + close_tag.len()..]
                .trim()
                .is_empty()
        {
            return false;
        }
    }
    true
}

pub(crate) fn wikidot_after_scored_anchor_has_trailing_text(after_nl: &str) -> bool {
    let trimmed_start = after_nl.trim_start_matches([' ', '\t']);
    let Some(head) = trimmed_start.get(..4) else {
        return false;
    };
    if !head.eq_ignore_ascii_case("[[a_")
        || !trimmed_start
            .as_bytes()
            .get(4)
            .is_some_and(|&b| b == b' ' || b == b'\t' || b == b']')
    {
        return false;
    }
    let line_end = trimmed_start.find('\n').unwrap_or(trimmed_start.len());
    let line = &trimmed_start[..line_end];
    let Some(close_rel) = line.to_ascii_lowercase().find("[[/a]]") else {
        return false;
    };
    let same_line_tail = line[close_rel + 6..].trim_matches([' ', '\t', '\r']);
    if !same_line_tail.is_empty() {
        return true;
    }
    let Some(next_lines) = trimmed_start.get(line_end + 1..) else {
        return false;
    };
    let next_line = next_lines.split('\n').next().unwrap_or("");
    !next_line.trim_matches([' ', '\t', '\r']).is_empty()
}

pub(super) fn wikidot_explicit_list_has_scored_anchor_trailing_text(
    full_text: &str,
    rule_start: usize,
    after_start: usize,
) -> bool {
    let consumed = full_text.get(rule_start..after_start).unwrap_or("");
    let rest = full_text.get(after_start..).unwrap_or("");
    let consumed_trailing_nls =
        consumed.bytes().rev().take_while(|&b| b == b'\n').count();
    let rest_leading_nls = rest.bytes().take_while(|&b| b == b'\n').count();
    let total_nls = consumed_trailing_nls + rest_leading_nls;
    (1..=2).contains(&total_nls)
        && wikidot_after_scored_anchor_has_trailing_text(&rest[rest_leading_nls..])
}

pub(super) fn wikidot_handle_continued_block_boundary(
    parser: &mut Parser<'_, '_>,
    stack: &mut ParagraphStack<'_>,
) -> bool {
    if wikidot_continued_div_is_demoted(parser) && parser.step().is_ok() {
        parser.clear_start_of_line();
        return true;
    }
    stack.mark_wikidot_continued_block_boundary();
    false
}

pub(super) fn wikidot_continued_div_is_demoted(parser: &Parser<'_, '_>) -> bool {
    let Some(after) = parser
        .full_text()
        .inner()
        .get(parser.current().span_end()..)
    else {
        return false;
    };
    let Some(nl) = after.find('\n') else {
        return false;
    };
    let head = after[..nl].trim_end_matches([' ', '\t', '\r']);
    if !head
        .get(..5)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[div"))
        || !matches!(head.as_bytes().get(5), Some(b' ' | b'\t' | b']'))
        || !head.ends_with("]]")
    {
        return false;
    }
    let body = &after[nl + 1..];
    let scored_child = (body
        .get(..4)
        .is_some_and(|p| p.eq_ignore_ascii_case("[[a_"))
        && matches!(body.as_bytes().get(4), Some(b' ' | b'\t' | b']')))
        || (body
            .get(..7)
            .is_some_and(|p| p.eq_ignore_ascii_case("[[span_"))
            && matches!(body.as_bytes().get(7), Some(b' ' | b'\t' | b']')));
    scored_child || !body.to_ascii_lowercase().contains("[[/div]]")
}

pub(super) fn wikidot_scored_explicit_list_should_suppress_pre_dissolve(
    full_text: &str,
    rule_start: usize,
    after_start: usize,
) -> bool {
    match wikidot_explicit_list_anchor_wrapper_score(full_text, rule_start, after_start) {
        Some(true) => false,
        Some(false) => true,
        None => {
            wikidot_scored_explicit_list_has_internal_blank(
                full_text.get(rule_start..after_start).unwrap_or(""),
            ) || wikidot_scored_explicit_list_has_horizontal_rule(
                full_text.get(rule_start..after_start).unwrap_or(""),
            ) || wikidot_scored_explicit_list_has_trailing_prose(
                full_text,
                rule_start,
                after_start,
            )
        }
    }
}

/// A horizontal rule inside a scored list's item splits the item into
/// paragraph segments on live, which leaves a paragraph boundary in
/// the enclosing run: the pre-list lead stays wrapped, like the
/// internal-blank case (refcorr363 cq04).
pub(super) fn wikidot_scored_explicit_list_has_horizontal_rule(
    list_source: &str,
) -> bool {
    let Some(head_close) = list_source.find("]]") else {
        return false;
    };
    let rest = &list_source[head_close + 2..];
    let lower = rest.to_ascii_lowercase();
    let body_end = lower
        .rfind("[[/ul]]")
        .or_else(|| lower.rfind("[[/ol]]"))
        .unwrap_or(rest.len());
    rest[..body_end].split('\n').any(|line| {
        let line = line.strip_suffix('\r').unwrap_or(line);
        line.len() >= 4 && line.bytes().all(|b| b == b'-')
    })
}

/// REFCORR274 (#764) & REFCORR278 (#781): when a scored explicit list
/// (`[[ul_]]`/`[[ol_]]`) is wrapped directly inside an empty `[[a_ ...]]\n...\n[[/a]]`
/// (scored) vs `[[a ...]]\n...\n[[/a]]` (unscored), live Wikidot leaves the
/// scored `<a ...></a>` bare and wraps the unscored `<p><a ...></a></p>`.
pub(super) fn wikidot_explicit_list_anchor_wrapper_score(
    full_text: &str,
    rule_start: usize,
    after_start: usize,
) -> Option<bool> {
    let before = full_text.get(..rule_start)?;
    let before_nl = before
        .strip_suffix("\r\n")
        .or_else(|| before.strip_suffix('\n'))?;
    let prev_line = before_nl
        .rsplit('\n')
        .next()
        .unwrap_or(before_nl)
        .trim_matches([' ', '\t', '\r']);
    let lower = prev_line.to_ascii_lowercase();
    if !(lower.ends_with("]]") && !lower.contains("[[/a]]")) {
        return None;
    }
    let scored = if lower.starts_with("[[a_")
        && matches!(lower.as_bytes().get(4), Some(b' ' | b'\t' | b']'))
    {
        true
    } else if lower.starts_with("[[a")
        && matches!(lower.as_bytes().get(3), Some(b' ' | b'\t' | b']'))
    {
        false
    } else {
        return None;
    };
    let rest = full_text
        .get(after_start..)?
        .trim_start_matches([' ', '\t', '\r', '\n']);
    if !rest
        .get(..6)
        .is_some_and(|head| head.eq_ignore_ascii_case("[[/a]]"))
    {
        return None;
    }
    if scored && !rest[6..].trim_matches([' ', '\t', '\r', '\n']).is_empty() {
        return None;
    }
    Some(scored)
}

pub(super) fn wikidot_scored_explicit_list_has_internal_blank(list_source: &str) -> bool {
    let Some(head_close) = list_source.find("]]") else {
        return false;
    };
    let rest = &list_source[head_close + 2..];
    let lower = rest.to_ascii_lowercase();
    let body_end = lower
        .rfind("[[/ul]]")
        .or_else(|| lower.rfind("[[/ol]]"))
        .unwrap_or(rest.len());
    let body = rest[..body_end].trim_matches([' ', '\t', '\r', '\n']);
    let mut saw_content = false;
    let mut saw_blank = false;
    for line in body.split('\n') {
        let trimmed = line.trim_matches([' ', '\t', '\r']);
        if trimmed.is_empty() {
            if saw_content {
                saw_blank = true;
            }
        } else {
            if saw_blank {
                return true;
            }
            saw_content = true;
        }
    }
    false
}

pub(super) fn wikidot_explicit_list_score<'r, 't>(parser: &Parser<'r, 't>) -> Option<bool>
where
    'r: 't,
{
    if !parser.settings().layout.legacy() || parser.current().token != Token::LeftBlock {
        return None;
    }

    let mut probe = parser.clone();
    probe.get_block_name(false).ok().and_then(
        |crate::parsing::rule::impls::block::BlockHeadName {
             name,
             had_segment: segment,
             ..
         }| {
            let (view, scored) = match name.strip_suffix('_') {
                Some(stripped) => (stripped, true),
                None => (name.as_ref(), false),
            };
            ((view.eq_ignore_ascii_case("ol") || view.eq_ignore_ascii_case("ul"))
                && probe.head_word_view_is_actionable(
                    matches!(name, Cow::Borrowed(_)),
                    segment,
                    view,
                ))
            .then_some(scored)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn div_container() -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Div,
            Vec::new(),
            AttributeMap::new(),
        )))
    }

    #[test]
    fn lead_stays_wrapped_predicates_reject_non_list_shapes() {
        let text = "lead\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]";
        // No gathered elements: there is no list to inspect.
        assert!(!wikidot_unscored_explicit_list_lead_stays_wrapped(
            text,
            5,
            34,
            &Elements::None,
        ));
        // A lone non-list element is not a list either.
        assert!(!wikidot_unscored_explicit_list_lead_stays_wrapped(
            text,
            5,
            34,
            &Elements::Single(Element::LineBreak),
        ));
        // The list predicates all reject a non-list element.
        assert!(!explicit_list_holds_loose_table_tabview(
            &Element::LineBreak
        ));
        assert!(!explicit_list_holds_nondissolving_block(
            &Element::LineBreak
        ));
        assert!(!explicit_list_starts_with_block(&Element::LineBreak));
    }

    #[test]
    fn starts_with_block_recognises_heading_and_rule_items() {
        // An item starting with a heading or a horizontal rule keeps the
        // pre-list lead bare, like code/div items (opus-med-1 cc/size/li).
        let heading = Element::Container(Box::new(Container::new(
            ContainerType::Header(crate::tree::Heading {
                level: crate::tree::HeadingLevel::One,
                has_toc: true,
            }),
            Vec::new(),
            AttributeMap::new(),
        )));
        assert!(explicit_list_element_starts_with_block(&heading));
        assert!(explicit_list_element_starts_with_block(
            &Element::HorizontalRule
        ));
        assert!(explicit_list_element_starts_with_block(
            &Element::ContentSeparator
        ));
        let list = explicit_list_element(vec![item_element(vec![heading])]);
        assert!(explicit_list_elements_start_with_block(&Elements::Single(
            list
        )));
        assert!(!explicit_list_elements_start_with_block(&Elements::None));
    }

    #[test]
    fn starts_with_block_sees_through_sublist_and_anchor() {
        let sub = ListItem::SubList {
            element: Box::new(div_container()),
        };
        assert!(explicit_list_item_starts_with_block(&sub));
        let anchor = Element::Anchor {
            target: None,
            attributes: AttributeMap::new(),
            elements: Box::new(vec![div_container()]),
        };
        assert!(explicit_list_element_starts_with_block(&anchor));
    }

    #[test]
    fn holds_deflist_sees_through_anchor() {
        let anchor = Element::Anchor {
            target: None,
            attributes: AttributeMap::new(),
            elements: Box::new(vec![deflist_element()]),
        };
        assert!(explicit_list_element_holds_deflist(&anchor));
        let anchor = Element::Anchor {
            target: None,
            attributes: AttributeMap::new(),
            elements: Box::new(vec![Element::Text(std::borrow::Cow::Borrowed("x"))]),
        };
        assert!(!explicit_list_element_holds_deflist(&anchor));
    }

    fn deflist_element() -> Element<'static> {
        Element::DefinitionList(vec![crate::tree::DefinitionListItem {
            key_string: std::borrow::Cow::Borrowed("a"),
            key_elements: vec![Element::Text(std::borrow::Cow::Borrowed("a"))],
            value_elements: vec![Element::Text(std::borrow::Cow::Borrowed("b"))],
        }])
    }

    fn explicit_list_element(items: Vec<ListItem<'static>>) -> Element<'static> {
        Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(items),
            wikidot_explicit_block: true,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }
    }

    fn item_element(elements: Vec<Element<'static>>) -> ListItem<'static> {
        ListItem::Elements {
            attributes: AttributeMap::new(),
            elements: Box::new(elements),
        }
    }

    fn blockquote_element(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Blockquote,
            elements,
            AttributeMap::new(),
        )))
    }

    #[test]
    fn deflist_dissolves_lead_predicates() {
        // No elements and non-list elements never dissolve.
        assert!(!explicit_list_deflist_dissolves_lead(&Elements::None));
        assert!(!explicit_list_deflist_dissolves_lead(&Elements::Single(
            Element::LineBreak
        )));
        assert!(!explicit_list_element_deflist_dissolves_lead(
            &Element::LineBreak
        ));
        // A plain deflist in an item dissolves.
        let plain = explicit_list_element(vec![item_element(vec![
            Element::Text(std::borrow::Cow::Borrowed("k")),
            Element::LineBreak,
            deflist_element(),
        ])]);
        assert!(explicit_list_deflist_dissolves_lead(&Elements::Single(
            plain
        )));
        // A deflist shielded inside a blockquote after item text does not.
        let shielded = explicit_list_element(vec![item_element(vec![
            Element::Text(std::borrow::Cow::Borrowed("k")),
            blockquote_element(vec![deflist_element()]),
        ])]);
        assert!(!explicit_list_element_deflist_dissolves_lead(&shielded));
        // An item whose first element is a blockquote holding the deflist
        // dissolves, however the deflist is nested inside the blockquote.
        let first_bq = explicit_list_element(vec![item_element(vec![
            blockquote_element(vec![deflist_element()]),
        ])]);
        assert!(explicit_list_element_deflist_dissolves_lead(&first_bq));
        let first_bq_color = explicit_list_element(vec![item_element(vec![
            blockquote_element(vec![Element::Color(Box::new(ColorElement {
                color: std::borrow::Cow::Borrowed("red"),
                background: false,
                elements: vec![deflist_element()],
                attributes: AttributeMap::new(),
            }))]),
        ])]);
        assert!(explicit_list_element_deflist_dissolves_lead(
            &first_bq_color
        ));
        let first_bq_list =
            explicit_list_element(vec![item_element(vec![blockquote_element(vec![
                explicit_list_element(vec![item_element(vec![deflist_element()])]),
            ])])]);
        assert!(explicit_list_element_deflist_dissolves_lead(&first_bq_list));
        let first_bq_sub = explicit_list_element(vec![item_element(vec![
            blockquote_element(vec![explicit_list_element(vec![ListItem::SubList {
                element: Box::new(deflist_element()),
            }])]),
        ])]);
        assert!(explicit_list_element_deflist_dissolves_lead(&first_bq_sub));
        // Unshielded deflists are also seen through sublists, colors,
        // anchors, and nested lists inside the item.
        let sub = explicit_list_element(vec![ListItem::SubList {
            element: Box::new(explicit_list_element(vec![item_element(vec![
                deflist_element(),
            ])])),
        }]);
        assert!(explicit_list_element_deflist_dissolves_lead(&sub));
        let colored = explicit_list_element(vec![item_element(vec![Element::Color(
            Box::new(ColorElement {
                color: std::borrow::Cow::Borrowed("red"),
                background: false,
                elements: vec![deflist_element()],
                attributes: AttributeMap::new(),
            }),
        )])]);
        assert!(explicit_list_element_deflist_dissolves_lead(&colored));
        let anchored = explicit_list_element(vec![item_element(vec![Element::Anchor {
            target: None,
            attributes: AttributeMap::new(),
            elements: Box::new(vec![deflist_element()]),
        }])]);
        assert!(explicit_list_element_deflist_dissolves_lead(&anchored));
    }

    fn loose_item_element(elements: Vec<Element<'static>>) -> ListItem<'static> {
        let mut attributes = AttributeMap::new();
        attributes.insert("style", std::borrow::Cow::Borrowed("list-style: none"));
        ListItem::Elements {
            attributes,
            elements: Box::new(elements),
        }
    }

    #[test]
    fn begins_with_loose_item_predicates() {
        assert!(!explicit_list_begins_with_loose_item(&Elements::None));
        assert!(!explicit_list_begins_with_loose_item(&Elements::Single(
            Element::LineBreak
        )));
        assert!(!explicit_list_begins_with_loose_item(&Elements::Multiple(
            vec![Element::LineBreak]
        )));
        let sub_first = explicit_list_element(vec![ListItem::SubList {
            element: Box::new(div_container()),
        }]);
        assert!(!explicit_list_begins_with_loose_item(&Elements::Single(
            sub_first
        )));
        let plain_first = explicit_list_element(vec![item_element(vec![Element::Text(
            std::borrow::Cow::Borrowed("a"),
        )])]);
        assert!(!explicit_list_begins_with_loose_item(&Elements::Single(
            plain_first
        )));
        let empty_loose =
            explicit_list_element(vec![loose_item_element(vec![Element::LineBreak])]);
        assert!(!explicit_list_begins_with_loose_item(&Elements::Single(
            empty_loose
        )));
        let loose = explicit_list_element(vec![loose_item_element(vec![Element::Text(
            std::borrow::Cow::Borrowed("plain"),
        )])]);
        assert!(explicit_list_begins_with_loose_item(&Elements::Single(
            loose
        )));
        let loose_multiple =
            explicit_list_element(vec![loose_item_element(vec![Element::Text(
                std::borrow::Cow::Borrowed("plain"),
            )])]);
        assert!(explicit_list_begins_with_loose_item(&Elements::Multiple(
            vec![
                Element::Text(std::borrow::Cow::Borrowed("intro")),
                loose_multiple,
            ]
        )));
    }

    #[test]
    fn scored_list_horizontal_rule_detection() {
        // A rule line inside the list body counts.
        assert!(wikidot_scored_explicit_list_has_horizontal_rule(
            "[[ol_]]\n[[li]]a\n----\nb[[/li]]\n[[/ol]]"
        ));
        // Longer rules count too.
        assert!(wikidot_scored_explicit_list_has_horizontal_rule(
            "[[ul_]]\n[[li]]a\n------\nb[[/li]]\n[[/ul]]"
        ));
        // The rule parser itself requires the dash token at a physical
        // line start and rejects trailing whitespace in Wikidot layout,
        // so an indented or trailing-spaced dash line is not a rule
        // (live captures wpr-cap3119-02 and wpr-cap3119-03).
        assert!(!wikidot_scored_explicit_list_has_horizontal_rule(
            "[[ol_]]\n[[li]]a\n    ----\nb[[/li]]\n[[/ol]]"
        ));
        assert!(!wikidot_scored_explicit_list_has_horizontal_rule(
            "[[ol_]]\n[[li]]a\n---- \nb[[/li]]\n[[/ol]]"
        ));
        assert!(!wikidot_scored_explicit_list_has_horizontal_rule(
            "[[ul_]]\n[[li]]a\n  ------  \nb[[/li]]\n[[/ul]]"
        ));
        // No rule line: plain items, a strikethrough-looking line, and
        // a short dash run do not count.
        assert!(!wikidot_scored_explicit_list_has_horizontal_rule(
            "[[ol_]]\n[[li]]a\nb[[/li]]\n[[/ol]]"
        ));
        assert!(!wikidot_scored_explicit_list_has_horizontal_rule(
            "[[ol_]]\n[[li]]a -- b[[/li]]\n[[/ol]]"
        ));
        assert!(!wikidot_scored_explicit_list_has_horizontal_rule(
            "[[ol_]]\n[[li]]a\n---\nb[[/li]]\n[[/ol]]"
        ));
        // A rule after the list close is outside the body.
        assert!(!wikidot_scored_explicit_list_has_horizontal_rule(
            "[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]\n----"
        ));
        // A source with no block head at all is rejected.
        assert!(!wikidot_scored_explicit_list_has_horizontal_rule("----"));
    }

    fn wikidot_parser<'r, 't>(
        tokenization: &'r crate::tokenizer::Tokenization<'t>,
        page_info: &'r crate::data::PageInfo<'t>,
        settings: &'r crate::settings::WikitextSettings,
    ) -> Parser<'r, 't> {
        Parser::new(tokenization, page_info, settings)
    }

    #[test]
    fn swallowed_list_close_mismatched_source_clears_state() {
        let page_info = crate::data::PageInfo::dummy();
        let settings = crate::settings::WikitextSettings::from_mode(
            crate::settings::WikitextMode::Page,
            crate::layout::Layout::Wikidot,
        );
        let tokenization = crate::tokenize("abc");
        let mut parser = wikidot_parser(&tokenization, &page_info, &settings);
        set_wikidot_pipe_swallowed_list_close(&parser, 999, 0, 0);
        assert!(!consume_wikidot_pipe_swallowed_list_close(&mut parser).unwrap());
        assert!(!consume_wikidot_pipe_swallowed_list_close(&mut parser).unwrap());
    }

    #[test]
    fn boundary_heuristics_reject_out_of_range_and_blank_consumed_spans() {
        assert!(!wikidot_unscored_explicit_list_bare_lead_at_boundary(
            "x", 10, 10
        ));
        assert!(!wikidot_unscored_explicit_list_bare_lead_at_boundary(
            "x\nab\n\ncd\n",
            2,
            7,
        ));
    }

    #[test]
    fn note_head_and_span_end_helpers_reject_malformed_inputs() {
        assert!(!wikidot_note_head_eaten_by_scored_anchor("abc", 10));
        assert!(!wikidot_note_head_eaten_by_scored_anchor("[[note", 0));
        assert!(!wikidot_note_head_eaten_by_scored_anchor("[[div]]\n", 0));
        assert!(wikidot_scored_explicit_list_span_end("[[ul_x").is_none());
        let list = "[[ul_]]\n[[/ul]]";
        assert_eq!(
            wikidot_scored_explicit_list_span_end(list),
            Some(list.len()),
        );
        let nested = "[[ul_]]\n[[ul]]\n[[/ul]]\n[[/ul]]";
        assert_eq!(
            wikidot_scored_explicit_list_span_end(nested),
            Some(nested.len()),
        );
    }

    #[test]
    fn trailing_prose_and_anchor_tail_helpers_cover_heading_and_same_line_tails() {
        assert!(!wikidot_scored_explicit_list_has_trailing_prose(
            "abc", 10, 10
        ));
        let heading_follow = "lead\n[[ul_]]\n+ item";
        assert!(!wikidot_scored_explicit_list_has_trailing_prose(
            heading_follow,
            5,
            12,
        ));
        let plus_no_space = "lead\n[[ul_]]\n+item";
        assert!(wikidot_scored_explicit_list_has_trailing_prose(
            plus_no_space,
            5,
            12,
        ));
        assert!(wikidot_after_scored_anchor_has_trailing_text(
            "[[a_]]x[[/a]] tail"
        ));
    }

    #[test]
    fn demoted_div_rejects_out_of_range_span_and_anchor_wrapper_reports_unscored() {
        let page_info = crate::data::PageInfo::dummy();
        let settings = crate::settings::WikitextSettings::from_mode(
            crate::settings::WikitextMode::Page,
            crate::layout::Layout::Wikidot,
        );
        let tokenization = crate::tokenize("abc");
        let mut tokens = tokenization.tokens().to_vec();
        tokens[0].set_span(9..9);
        let custom = tokenization.with_tokens(tokens);
        let parser = wikidot_parser(&custom, &page_info, &settings);
        assert!(!wikidot_continued_div_is_demoted(&parser));

        let text = "[[a]]\n[[ul_]]\n[[/ul]]\n[[/a]]";
        let rule_start = text.find("[[ul_]]").unwrap();
        let after_start = text.find("\n[[/a]]").unwrap();
        assert!(wikidot_scored_explicit_list_should_suppress_pre_dissolve(
            text,
            rule_start,
            after_start,
        ));
    }

    #[test]
    fn internal_blank_detection_rejects_missing_close_and_sees_blank_after_content() {
        assert!(!wikidot_scored_explicit_list_has_internal_blank("no close"));
        assert!(wikidot_scored_explicit_list_has_internal_blank(
            "[[ul_]]\na\n\nb\n[[/ul]]"
        ));
        assert!(!wikidot_scored_explicit_list_has_internal_blank(
            "[[ul_]]\n\na\n[[/ul]]"
        ));
        assert!(!wikidot_scored_explicit_list_has_internal_blank("[[ul_]]"));
    }
}
