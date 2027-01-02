/*
 * parsing/rule/impls/block/blocks/list/crossed_tail.rs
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
use crate::parsing::wikidot_scored::ScoredConstruct;
use crate::parsing::wikidot_visibility::is_wikidot_hr_line;

pub(super) fn wikidot_rest_starts_with_container_close(
    parser: &Parser<'_, '_>,
    pos: usize,
) -> bool {
    let Some(rest) = parser.full_text().inner().get(pos..) else {
        return false;
    };
    let trimmed = rest.trim_start_matches([' ', '\t', '\r', '\n']);
    (parser.body_end_boundary_accepts("div")
        && trimmed.get(..8).is_some_and(|prefix| {
            ScoredConstruct::Div.match_closer_at(prefix, 0).is_some()
        }))
        || (parser.body_end_boundary_accepts("note")
            && trimmed
                .get(..9)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[/note]]")))
        || (parser.body_end_boundary_accepts("collapsible")
            && trimmed
                .get(..16)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[/collapsible]]")))
        || (parser.body_end_boundary_accepts("tab")
            && trimmed
                .get(..8)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[/tab]]")))
}

pub(super) fn wikidot_rest_starts_with_immediate_bare_close(
    parser: &Parser<'_, '_>,
    pos: usize,
) -> bool {
    let Some(rest) = parser.full_text().inner().get(pos..) else {
        return false;
    };
    let trimmed = rest.trim_start_matches([' ', '\t', '\r', '\n']);
    wikidot_rest_starts_with_container_close(parser, pos)
        || (parser.body_end_boundary_accepts("tab")
            && trimmed
                .get(..8)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[/tab]]")))
}

pub(super) fn wikidot_remainder_starts_with_loose_li_tail(remainder: &str) -> bool {
    let trimmed = remainder.trim_start_matches([' ', '\t', '\r', '\n']);
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    !(lower.starts_with("[[/ul")
        || lower.starts_with("[[/ol")
        || lower.starts_with("[[li]]")
        || lower.starts_with("[[li ")
        || lower.starts_with("[[li\t")
        || lower.starts_with("[[li\n")
        || lower.starts_with("[[li\r"))
}

pub(super) struct WikidotBorrowedListCloserGuard<'t>(
    std::rc::Rc<crate::parsing::parser::ParserShared<'t>>,
);

impl<'t> WikidotBorrowedListCloserGuard<'t> {
    pub(super) fn push(parser: &Parser<'_, 't>) -> Self {
        parser
            .shared
            .store
            .cursor
            .borrow_mut()
            .wikidot_borrowed_list_closers
            .push((0, false));
        Self(std::rc::Rc::clone(&parser.shared))
    }
}

impl Drop for WikidotBorrowedListCloserGuard<'_> {
    fn drop(&mut self) {
        self.0
            .store
            .cursor
            .borrow_mut()
            .wikidot_borrowed_list_closers
            .pop();
    }
}

pub(super) fn wikidot_record_parent_borrowed_list_closer(parser: &Parser<'_, '_>) {
    let mut cursor = parser.shared.store.cursor.borrow_mut();
    let stack = &mut cursor.wikidot_borrowed_list_closers;
    let len = stack.len();
    if len >= 2 {
        stack[len - 2].0 += 1;
    }
}

pub(super) fn wikidot_take_borrowed_list_closer(parser: &Parser<'_, '_>) -> bool {
    let mut cursor = parser.shared.store.cursor.borrow_mut();
    if let Some((count, in_continuation)) =
        cursor.wikidot_borrowed_list_closers.last_mut()
        && *count > 0
    {
        *count -= 1;
        *in_continuation = true;
        return true;
    }
    false
}

pub(super) fn wikidot_in_borrowed_continuation(parser: &Parser<'_, '_>) -> bool {
    parser
        .shared
        .store
        .cursor
        .borrow()
        .wikidot_borrowed_list_closers
        .iter()
        .any(|&(_, in_continuation)| in_continuation)
}

pub(super) fn wikidot_list_opener_survives_closer_accounting<'r, 't>(
    parser: &Parser<'r, 't>,
    opener_start: usize,
) -> bool {
    let (openers, closers) = parser.wikidot_list_accounting();
    let split = opener_start.min(parser.full_text().inner().len());
    let closers_before = closers.partition_point(|&start| start + 7 <= split);
    let openers_before = openers.partition_point(|&start| start + 5 <= split);
    let open_lists = openers_before.saturating_sub(closers_before);
    let closers_after = closers.len() - closers.partition_point(|&start| start < split);
    closers_after > open_lists
}

pub(super) fn wikidot_remaining_list_closers_ahead<'r, 't>(
    parser: &Parser<'r, 't>,
) -> usize {
    let stop_signature = parser.hard_body_end_stop_signature();
    if let Some(closers) = parser.wikidot_list_closer_scan_outcome(false, false) {
        return closers;
    }
    let mut scan = parser.clone();
    let mut closers = 0usize;
    let mut trace: Vec<(usize, usize)> = Vec::new();
    loop {
        if scan.current().token == Token::InputEnd || scan.at_hard_body_end_boundary() {
            break;
        }
        trace.push((scan.current().span_start(), closers));
        let before = scan.current().span_start();
        if scan.current().token == Token::LeftBlockEnd {
            let mut probe = scan.clone();
            if let Ok(name) = probe.get_end_block() {
                if !name.ends_with('_')
                    && (name.eq_ignore_ascii_case("ul")
                        || name.eq_ignore_ascii_case("ol"))
                {
                    closers += 1;
                }
                scan.update(&probe);
                if scan.current().span_start() != before {
                    continue;
                }
            }
        }
        match scan.step() {
            Ok(_) if scan.current().span_start() != before => {}
            Ok(_) | Err(_) => break,
        }
    }
    for (position, closers_before) in trace {
        parser.cache_wikidot_list_closer_scan_at(
            position,
            false,
            false,
            stop_signature.clone(),
            closers - closers_before,
        );
    }
    closers
}

pub(super) fn wikidot_stopped_at_enclosing_collapsible_close<'r, 't>(
    parser: &Parser<'r, 't>,
) -> bool {
    if parser.current().token != Token::LeftBlockEnd {
        return false;
    }
    let mut probe = parser.clone();
    probe.get_end_block().is_ok_and(|name| {
        if name.ends_with('_')
            || !(name.eq_ignore_ascii_case("collapsible")
                || name.eq_ignore_ascii_case("div")
                || name.eq_ignore_ascii_case("note"))
        {
            return false;
        }
        if parser.body_end_boundary_accepts(&name.to_ascii_lowercase()) {
            return true;
        }
        let start = parser.current().span_start();
        parser
            .wikidot_block_pair_at_closer_byte(start)
            .is_some_and(|pair| pair.head_byte < start && pair.closer_byte == start)
    })
}

pub(super) fn split_wikidot_never_close_nested_list<'t>(
    element: &mut Element<'t>,
) -> Option<Vec<Element<'t>>> {
    let Element::List {
        ltype,
        items,
        wikidot_unclosed,
        ..
    } = element
    else {
        return None;
    };
    let mut found = None;
    for (idx, item) in items.iter_mut().enumerate() {
        let ListItem::Elements { elements, .. } = item else {
            continue;
        };
        let Some(list_pos) = elements
            .iter()
            .position(|child| matches!(child, Element::List { .. }))
        else {
            continue;
        };
        let mut tail = elements.split_off(list_pos);
        let mut trailing_breaks = 0u32;
        while let Some(last) = tail.last() {
            match last {
                Element::LineBreak => {
                    trailing_breaks = trailing_breaks.saturating_add(1);
                    tail.pop();
                }
                Element::LineBreaks(count) => {
                    trailing_breaks = trailing_breaks.saturating_add(count.get());
                    tail.pop();
                }
                _ => break,
            }
        }
        if trailing_breaks == 1 {
            tail.push(Element::LineBreak);
        } else if let Some(count) = std::num::NonZeroU32::new(trailing_breaks) {
            tail.push(Element::LineBreaks(count));
        }
        found = Some((idx, tail));
        break;
    }
    let (item_idx, mut tail) = found?;
    if item_idx + 1 < items.len() {
        tail.push(Element::List {
            ltype: *ltype,
            items: Box::new(items.split_off(item_idx + 1)),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        });
    }
    *wikidot_unclosed = false;
    Some(tail)
}

pub(super) fn split_wikidot_never_close_paragraph<'t>(
    element: &mut Element<'t>,
    had_tail: bool,
) -> Option<Vec<Element<'t>>> {
    let Element::List {
        ltype,
        items,
        wikidot_unclosed,
        ..
    } = element
    else {
        return None;
    };
    let item_count = items.len();
    if item_count <= 1 {
        return None;
    }
    let mut found = None;
    for (idx, item) in items.iter_mut().enumerate() {
        if idx + 1 >= item_count {
            continue;
        }
        let ListItem::Elements { elements, .. } = item else {
            continue;
        };
        let Some(para_pos) = elements.iter().position(|child| {
            matches!(
                child,
                Element::Container(container)
                    if container.ctype() == ContainerType::Paragraph
            )
        }) else {
            continue;
        };
        let split = elements.split_off(para_pos);
        let mut tail = Vec::new();
        for mut child in split {
            if !had_tail
                && let Element::Container(ref mut container) = child
                && container.ctype() == ContainerType::Paragraph
            {
                tail.append(container.elements_mut());
            } else {
                tail.push(child);
            }
        }
        found = Some((idx, tail));
        break;
    }
    let (item_idx, mut tail) = found?;
    tail.push(Element::List {
        ltype: *ltype,
        items: Box::new(items.split_off(item_idx + 1)),
        attributes: AttributeMap::new(),
        wikidot_explicit_block: true,
        wikidot_marker_head_spawn: false,
        wikidot_unclosed: !had_tail,
    });
    *wikidot_unclosed = false;
    Some(tail)
}

pub(super) fn wikidot_rest_starts_with_blank_explicit_list(
    source: &str,
    pos: usize,
) -> bool {
    let Some(rest) = source.get(pos..) else {
        return false;
    };
    let Some(after_first_nl) = rest.strip_prefix('\n') else {
        return false;
    };
    let after_spaces = after_first_nl.trim_start_matches([' ', '\t']);
    let Some(after_second_nl) = after_spaces.strip_prefix('\n') else {
        return false;
    };
    let Some(after_open) = after_second_nl.strip_prefix("[[") else {
        return false;
    };
    let Some(close) = after_open.find("]]") else {
        return false;
    };
    let tag = after_open[..close].split_whitespace().next().unwrap_or("");
    matches!(
        tag.to_ascii_lowercase().as_str(),
        "ul" | "ul_" | "ol" | "ol_"
    )
}

pub(super) fn split_wikidot_upper_cell_blank_paragraph<'t>(
    element: &mut Element<'t>,
) -> Option<Vec<Element<'t>>> {
    let Element::List {
        items,
        wikidot_explicit_block,
        ..
    } = element
    else {
        return None;
    };
    for item in items.iter_mut() {
        let ListItem::Elements { elements, .. } = item else {
            continue;
        };
        let Some(para_idx) = elements.iter().position(|child| {
            matches!(
                child,
                Element::Container(container)
                    if container.ctype() == ContainerType::Paragraph
            )
        }) else {
            continue;
        };
        let trailing = elements.split_off(para_idx);
        while matches!(
            elements.last(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        ) {
            elements.pop();
        }
        *wikidot_explicit_block = false;
        return Some(trailing);
    }
    None
}

pub(super) fn wikidot_list_closer_residual_is_ignored(
    parser: &Parser<'_, '_>,
    quoted: bool,
) -> bool {
    let inner = parser.full_text().inner();
    let rest = inner.get(parser.current().span_start()..).unwrap_or("");
    let residual = if quoted {
        rest.split('\n').next().unwrap_or("")
    } else {
        rest
    };
    !residual.is_empty() && residual.chars().all(|c| c == ' ' || c == '\t')
}

pub(super) fn wikidot_list_items_have_blank_line(items: &[ListItem<'_>]) -> bool {
    items.iter().any(|item| match item {
        ListItem::Elements {
            elements,
            attributes,
        } => {
            attributes
                .get()
                .contains_key(WIKIDOT_LIST_ITEM_BLANK_LINE_MARKER)
                || elements.iter().any(|el| {
                    matches!(
                        el,
                        Element::Container(container)
                            if container.ctype() == ContainerType::Paragraph
                                && !container.has_internal_flag(
                                    WikidotInternalFlags::DEFLIST_TAIL_INLINE_PARAGRAPH,
                                )
                    )
                })
        }
        ListItem::SubList { element } => match &**element {
            Element::List { items, .. } => wikidot_list_items_have_blank_line(items),
            _ => false,
        },
    })
}

pub(super) fn wikidot_tail_lead_space(parser: &Parser) -> bool {
    let mut padding = false;
    for token in std::iter::once(parser.current()).chain(parser.remaining()) {
        match token.token {
            Token::Whitespace => padding = true,
            Token::LineBreak | Token::ParagraphBreak => padding = false,
            Token::InputEnd => return false,
            _ => return padding,
        }
    }
    false
}

pub(super) fn wikidot_source_ends_with_list_close(
    source: &str,
    pos: usize,
    block_rule: &BlockRule,
) -> bool {
    let mut tail = &source[..pos];
    if let Some(stripped) = tail.strip_suffix("]]]") {
        tail = stripped;
    } else if let Some(stripped) = tail.strip_suffix("]]") {
        tail = stripped;
    } else {
        return false;
    }
    tail = tail.trim_end_matches([' ', '\t']);
    if let Some(stripped) = tail.strip_suffix('_') {
        tail = stripped;
    }
    let names: &[&str] = if block_rule.is_list_container() {
        &["ul", "ol"]
    } else {
        block_rule.accepts_names
    };
    names.iter().any(|name| {
        tail.split_at_checked(tail.len().saturating_sub(name.len()))
            .is_some_and(|(before_name, written)| {
                written.eq_ignore_ascii_case(name)
                    && before_name.trim_end_matches([' ', '\t']).ends_with("[[/")
            })
    })
}

pub(super) fn wikidot_blank_after_position(source: &str, from: usize) -> bool {
    let rest = source.get(from..).unwrap_or("");
    let Some(after_first_nl) = rest
        .trim_start_matches([' ', '\t'])
        .strip_prefix("\r\n")
        .or_else(|| rest.trim_start_matches([' ', '\t']).strip_prefix('\n'))
    else {
        return false;
    };
    after_first_nl
        .trim_start_matches([' ', '\t'])
        .starts_with(['\n', '\r'])
}

pub(super) fn record_wikidot_explicit_list_end(parser: &Parser) {
    if parser.settings().layout.legacy() {
        parser.record_wikidot_explicit_list_end(parser.current().span_start());
    }
}

pub(super) fn post_list_blank_gap(parser: &Parser<'_, '_>, list_end: usize) -> bool {
    let source = parser.full_text().inner();
    let between = source.get(list_end..parser.current().span_start());
    let Some(between) = between else {
        return false;
    };
    if !between
        .bytes()
        .all(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
    {
        return false;
    }
    let mut rest = parser.remaining().iter().map(|token| token.token);
    let mut cur = parser.current().token;
    while cur == Token::Whitespace {
        let Some(next) = rest.next() else {
            return false;
        };
        cur = next;
    }
    if cur == Token::LineBreak {
        let mut next = rest.next();
        while next == Some(Token::Whitespace) {
            next = rest.next();
        }
        if next != Some(Token::ParagraphBreak) {
            return false;
        }
    } else if cur != Token::ParagraphBreak {
        return false;
    }
    let mut next = rest.next();
    while next == Some(Token::Whitespace) {
        next = rest.next();
    }
    !matches!(
        next,
        None | Some(
            Token::LineBreak
                | Token::ParagraphBreak
                | Token::InputEnd
                | Token::LeftBlock
                | Token::LeftBlockStar
                | Token::LeftBlockEnd
                | Token::RightBlock
                | Token::Heading
                | Token::Equals
                | Token::Quote
                | Token::TableColumn
                | Token::TableColumnTitle
                | Token::TableColumnCenter
                | Token::TableColumnRight
        )
    )
}

pub(super) fn maybe_stamp_post_list_blank_gap(
    parser: &Parser<'_, '_>,
    element: &mut Element<'_>,
    list_end: usize,
) {
    if !parser.settings().layout.legacy() {
        return;
    }
    let Element::List {
        wikidot_explicit_block: true,
        attributes,
        ..
    } = element
    else {
        return;
    };
    if post_list_blank_gap(parser, list_end) {
        attributes.insert(WIKIDOT_POST_LIST_BLANK_GAP_MARKER, Cow::Borrowed(""));
    }
}

pub(super) fn wikidot_after_list_is_adjacent_split_lead_explicit_list(
    rest: &str,
) -> bool {
    let s = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'))
        .unwrap_or(rest);
    if s.starts_with('\n') || s.starts_with("\r\n") {
        return false;
    }
    let s = s.trim_start_matches([' ', '\t']);
    let Some(after_open) = s.strip_prefix("[[") else {
        return false;
    };
    let Some(close_idx) = after_open.find("]]") else {
        return false;
    };
    let tag_inner = &after_open[..close_idx];
    if tag_inner.contains('\n') {
        return false;
    }
    let list_tag = tag_inner
        .trim()
        .to_ascii_lowercase()
        .split_ascii_whitespace()
        .next()
        .unwrap_or("")
        .to_owned();
    if !matches!(list_tag.as_str(), "ul" | "ol" | "ul_" | "ol_") {
        return false;
    }
    let mut body = &after_open[close_idx + 2..];
    body = body
        .strip_prefix("\r\n")
        .or_else(|| body.strip_prefix('\n'))
        .unwrap_or(body);
    let body = body.trim_start_matches([' ', '\t']);
    let Some(after_li_open) = body.strip_prefix("[[") else {
        return false;
    };
    let Some(li_close_idx) = after_li_open.find("]]") else {
        return false;
    };
    let li_tag_inner = &after_li_open[..li_close_idx];
    if li_tag_inner.contains('\n') {
        return false;
    }
    let li_tag = li_tag_inner
        .trim()
        .to_ascii_lowercase()
        .split_ascii_whitespace()
        .next()
        .unwrap_or("")
        .to_owned();
    if li_tag != "li" {
        return false;
    }
    let li_body = &after_li_open[li_close_idx + 2..];
    let li_body = li_body
        .strip_prefix("\r\n")
        .or_else(|| li_body.strip_prefix('\n'))
        .unwrap_or(li_body);
    let mut seen_lead = false;
    for raw_line in li_body.split('\n') {
        let line = raw_line.trim_end_matches('\r');
        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("[[/li")
            || lower.starts_with("[[/ul")
            || lower.starts_with("[[/ol")
        {
            break;
        }
        if lower.contains("[[code") {
            return false;
        }
        if trimmed.is_empty() {
            continue;
        }
        let plus_count = line.bytes().take_while(|&b| b == b'+').count();
        let is_heading = (1..=6).contains(&plus_count)
            && line
                .as_bytes()
                .get(plus_count)
                .is_some_and(|&b| b == b' ' || b == b'\t');
        let hr_trimmed = line.trim_end_matches([' ', '\t']);
        let is_hr = is_wikidot_hr_line(hr_trimmed);
        if is_heading || is_hr {
            return seen_lead;
        }
        seen_lead = true;
    }
    false
}

pub(super) fn wikidot_after_list_is_adjacent_blank_li_explicit_list(rest: &str) -> bool {
    let s = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'))
        .unwrap_or(rest);
    if s.starts_with('\n') || s.starts_with("\r\n") {
        return false;
    }
    let s = s.trim_start_matches([' ', '\t']);
    let Some(after_open) = s.strip_prefix("[[") else {
        return false;
    };
    let Some(close_idx) = after_open.find("]]") else {
        return false;
    };
    let tag_inner = &after_open[..close_idx];
    if tag_inner.contains('\n') {
        return false;
    }
    let list_tag = tag_inner
        .trim()
        .to_ascii_lowercase()
        .split_ascii_whitespace()
        .next()
        .unwrap_or("")
        .to_owned();
    if !matches!(list_tag.as_str(), "ul" | "ol" | "ul_" | "ol_") {
        return false;
    }
    let body = &after_open[close_idx + 2..];
    let body = body
        .strip_prefix("\r\n")
        .or_else(|| body.strip_prefix('\n'))
        .unwrap_or(body);
    let body = body.trim_start_matches([' ', '\t']);
    let Some(after_li_open) = body.strip_prefix("[[") else {
        return false;
    };
    let Some(li_close_idx) = after_li_open.find("]]") else {
        return false;
    };
    let li_tag_inner = &after_li_open[..li_close_idx];
    if li_tag_inner.contains('\n') {
        return false;
    }
    let li_tag = li_tag_inner
        .trim()
        .to_ascii_lowercase()
        .split_ascii_whitespace()
        .next()
        .unwrap_or("")
        .to_owned();
    if li_tag != "li" {
        return false;
    }
    let li_body = &after_li_open[li_close_idx + 2..];
    let li_body = li_body
        .strip_prefix("\r\n")
        .or_else(|| li_body.strip_prefix('\n'))
        .unwrap_or(li_body);
    let mut seen_lead = false;
    let mut seen_blank = false;
    for raw_line in li_body.split('\n') {
        let line = raw_line.trim_end_matches('\r');
        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("[[/li")
            || lower.starts_with("[[/ul")
            || lower.starts_with("[[/ol")
        {
            break;
        }
        if trimmed.is_empty() {
            if seen_lead {
                seen_blank = true;
            }
            continue;
        }
        if seen_blank {
            return true;
        }
        seen_lead = true;
    }
    false
}

pub(super) fn wikidot_after_list_is_eof_or_break_block(rest: &str) -> bool {
    if rest.trim().is_empty() {
        return true;
    }
    let mut s = rest;
    let mut newlines = 0;
    while newlines < 2 {
        if let Some(next) = s.strip_prefix("\r\n").or_else(|| s.strip_prefix('\n')) {
            s = next;
            newlines += 1;
        } else {
            break;
        }
    }
    if newlines == 0 {
        return false;
    }
    let line = s.split('\n').next().unwrap_or("").trim_end_matches('\r');
    let plus_count = line.bytes().take_while(|&b| b == b'+').count();
    if (1..=6).contains(&plus_count)
        && line
            .as_bytes()
            .get(plus_count)
            .is_some_and(|&b| b == b' ' || b == b'\t')
    {
        return true;
    }
    let trimmed = line.trim_end_matches([' ', '\t']);
    is_wikidot_hr_line(trimmed)
}

pub(super) fn wikidot_content_follows(source: &str, tokens: &[ExtractedToken]) -> bool {
    let mut in_comment = false;
    let mut in_block_end = false;
    let mut comment_tail_dashes = false;
    for extracted in tokens {
        if in_block_end {
            if extracted.token == Token::RightBlock {
                in_block_end = false;
            }
            continue;
        }
        if in_comment {
            if comment_tail_dashes && extracted.token == Token::RightBracket {
                in_comment = false;
                comment_tail_dashes = false;
            } else {
                comment_tail_dashes = extracted.slice_in(source).ends_with("--");
            }
            continue;
        }
        match extracted.token {
            Token::InputEnd => return false,
            Token::LineBreak | Token::ParagraphBreak | Token::Whitespace => {}
            Token::LeftComment => in_comment = true,
            Token::LeftBlockEnd => in_block_end = true,
            Token::Other if extracted.slice_in(source).trim().is_empty() => {}
            _ => return true,
        }
    }
    false
}

pub(super) fn wikidot_explicit_list_ends_with_simple_table(
    element: &Element<'_>,
) -> bool {
    let Element::List { items, .. } = element else {
        return false;
    };
    let Some(ListItem::Elements {
        elements,
        attributes,
    }) = items.last()
    else {
        return false;
    };
    let is_none_item = attributes
        .get()
        .get("style")
        .is_some_and(|style| style.starts_with("list-style: none"));
    if is_none_item {
        return matches!(
            elements.last(),
            Some(Element::Table(table)) if table.table_type == TableType::Simple
        );
    }
    if items.len() == 1
        && elements.len() == 1
        && matches!(elements.first(), Some(Element::List { .. }))
    {
        return wikidot_explicit_list_ends_with_simple_table(&elements[0]);
    }
    false
}

pub(super) fn wikidot_scored_row_tail_close_at_eof(
    source: &str,
    opener_start: usize,
    list_end: usize,
    list_type: ListType,
) -> bool {
    if list_end != source.len() {
        return false;
    }
    let close = if list_type == ListType::Numbered {
        "[[/ol]]"
    } else {
        "[[/ul]]"
    };
    let pattern = format!("[[/li]]{close}");
    let body = &source[opener_start..list_end];
    body.lines().any(|line| {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if !line.starts_with("||") {
            return false;
        }
        let lower = line.to_ascii_lowercase();
        let pipe = lower.rfind("||").unwrap_or(0);
        pipe != 0
            && lower
                .get(2..pipe)
                .is_some_and(|cell| !cell.trim().is_empty())
            && lower[pipe + 2..] == pattern
    })
}
pub(super) fn reshape_wikidot_scored_row_tail_close(element: &mut Element<'_>) -> bool {
    let mut reshaped = false;
    if let Element::List {
        items,
        wikidot_unclosed,
        ..
    } = element
        && let [ListItem::Elements { elements, .. }] = items.as_mut_slice()
        && let Some((table_idx, joined_rows)) = elements.iter().enumerate().rev().find_map(
            |(index, element)| match element {
                Element::Table(table) if table.table_type == TableType::Simple => Some((
                    index,
                    table.rows.iter().any(|row| {
                        row.cells.iter().any(|cell| {
                            matches!(
                                cell.elements.as_slice(),
                                [Element::Text(text)] if text.eq_ignore_ascii_case("[[/li]]")
                            )
                        })
                    }),
                )),
                _ => None,
            },
        )
    {
        let tail_slice = &elements[table_idx + 1..];
        if let Some(email_idx) = tail_slice
            .iter()
            .rposition(|element| matches!(element, Element::EmailDescribed { .. }))
            && !tail_slice[email_idx + 1..]
                .iter()
                .any(|element| !element.is_whitespace())
        {
            let has_intermediate = tail_slice[..email_idx]
                .iter()
                .any(|element| !element.is_whitespace());
            let mut tail = elements.split_off(table_idx + 1);
            *wikidot_unclosed = true;
            if joined_rows || has_intermediate {
                let email = tail.swap_remove(email_idx);
                elements.push(Element::Container(Box::new(Container::new(
                    ContainerType::Paragraph,
                    vec![email],
                    AttributeMap::new(),
                ))));
            }
            reshaped = true;
        }
    }
    reshaped
}

pub(super) fn wikidot_remainder_after_list_close(remainder: &str) -> Option<&str> {
    let mut probe = remainder.trim_start_matches([' ', '\t']);
    if probe
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[/li]]"))
    {
        probe = probe[7..].trim_start_matches([' ', '\t']);
    }
    if let Some(after_nl) = probe
        .strip_prefix("\r\n")
        .or_else(|| probe.strip_prefix('\n'))
    {
        probe = after_nl.trim_start_matches([' ', '\t']);
    }
    if ScoredConstruct::List.match_closer_at(probe, 0).is_some()
        || probe
            .get(..7)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[/ol]]"))
    {
        Some(&probe[7..])
    } else {
        None
    }
}

/// Byte offset just past the advanced-table close tail when the source
/// line at `pos` consists solely of `[[/cell]]` (or `[[/hcell]]`) followed
/// by `[[/row]]`, with only spaces and tabs around or between them.
fn wikidot_table_close_tail_line_end(source: &str, pos: usize) -> Option<usize> {
    let rest = source.get(pos..)?;
    let line = rest.split('\n').next()?;
    let line = line.strip_suffix('\r').unwrap_or(line);
    let trimmed = line.trim_end_matches([' ', '\t']);
    let mut probe = trimmed.trim_start_matches([' ', '\t']);
    if probe
        .get(..9)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[/cell]]"))
    {
        probe = &probe[9..];
    } else if probe
        .get(..10)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[/hcell]]"))
    {
        probe = &probe[10..];
    } else {
        return None;
    }
    probe = probe.trim_start_matches([' ', '\t']);
    if !probe
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[/row]]"))
    {
        return None;
    }
    if !probe[8..].trim_start_matches([' ', '\t']).is_empty() {
        return None;
    }
    Some(pos + trimmed.len())
}

/// When an explicit list is closed by a closer on a native list item line
/// and the rest of that line is exactly the advanced-table close tail
/// (`[[/cell]]` then `[[/row]]`), live keeps the tail inside the list's
/// last item: the table head stayed literal, so the closers are item text,
/// and the following line forms its own paragraph. Consume the tail tokens
/// and append them to the last item; returns whether the tail was absorbed.
/// The caller keeps this out of advanced table cell bodies, where the same
/// source text is a real close rather than literal text.
pub(super) fn absorb_wikidot_table_close_tail_on_closer_line<'r, 't>(
    parser: &mut ParserWrap<'_, 'r, 't>,
    items: &mut [ListItem<'t>],
) -> bool {
    let Some(ListItem::Elements { elements, .. }) = items.last_mut() else {
        return false;
    };
    let pos = parser.current().span_start();
    let Some(content_end) =
        wikidot_table_close_tail_line_end(parser.full_text().inner(), pos)
    else {
        return false;
    };
    // The line-end predicate has already established that the line holds
    // only the two closers and spaces or tabs, so every token starting
    // before `content_end` is a closer piece or whitespace, and stepping
    // past them can only fail at the input end, which lies at or past
    // `content_end`.
    let mut tail: Vec<&ExtractedToken> = vec![parser.current()];
    tail.extend(
        parser
            .remaining()
            .iter()
            .take_while(|token| token.span_start() < content_end),
    );
    for _ in &tail {
        let _ = parser.step();
    }
    elements.extend(
        tail.iter()
            .map(|token| Element::Text(Cow::Borrowed(parser.token_slice(token)))),
    );
    true
}

pub(super) fn restore_wikidot_pipe_table_swallowed_literal_li_tail<'t>(
    items: &mut [ListItem<'t>],
    list_source: &str,
    content_follows: bool,
) -> bool {
    let Some(ListItem::Elements {
        elements: item_elements,
        ..
    }) = items.last_mut()
    else {
        return false;
    };
    if !matches!(
        item_elements.last(),
        Some(Element::Table(table)) if table.table_type == TableType::Simple
    ) {
        return false;
    }
    let lower = list_source.to_ascii_lowercase();
    let Some(close_pos) = lower.rfind("[[/li]]") else {
        return false;
    };
    let before_close = list_source[..close_pos].trim_end_matches([' ', '\t', '\r', '\n']);
    let last_line_before = before_close.rsplit('\n').next().unwrap_or("").trim();
    if !(last_line_before.len() >= 4
        && last_line_before.starts_with("||")
        && last_line_before.ends_with("||"))
    {
        return false;
    }
    let mut tail =
        list_source[close_pos + "[[/li]]".len()..].trim_matches([' ', '\t', '\r', '\n']);
    let tail_lower_trim = tail.to_ascii_lowercase();
    let tail_stripped = tail_lower_trim
        .strip_suffix("[[/ol]]")
        .or_else(|| tail_lower_trim.strip_suffix("[[/ul]]"));
    if let Some(stripped) = tail_stripped
        && let Some(head) = tail.get(..stripped.len())
    {
        tail = head.trim_end_matches([' ', '\t', '\r', '\n']);
    }
    if tail.is_empty() {
        return false;
    }
    let tail_lower = tail.to_ascii_lowercase();
    let Some(after_li) = tail_lower.strip_prefix("[[li") else {
        return false;
    };
    let Some(&next_byte) = after_li.as_bytes().first() else {
        return false;
    };
    if !matches!(next_byte, b']' | b'_' | b' ' | b'\t') {
        return false;
    }
    let mut tail_elements = Vec::new();
    for (line_idx, line) in tail.split('\n').enumerate() {
        if line_idx > 0 {
            tail_elements.push(Element::LineBreak);
        }
        let cleaned = line.trim_end_matches([' ', '\t', '\r']);
        if !cleaned.is_empty() {
            tail_elements.push(Element::Text(Cow::Owned(cleaned.to_owned())));
        }
    }
    if content_follows {
        item_elements.push(Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            tail_elements,
            AttributeMap::new(),
        ))));
    } else {
        item_elements.extend(tail_elements);
    }
    true
}

pub(super) fn wikidot_next_list_close(
    source: &str,
    start: usize,
    block_rule: &BlockRule,
) -> Option<usize> {
    let bytes = source.as_bytes();
    let names: &[&str] = if block_rule.is_list_container() {
        &["ul", "ol"]
    } else {
        block_rule.accepts_names
    };
    let mut nested_depth = 0usize;
    let mut pos = start;
    while pos + 2 < bytes.len() {
        if bytes[pos] == b'[' && bytes[pos + 1] == b'[' {
            let closing = bytes.get(pos + 2) == Some(&b'/');
            let mut cursor = pos + if closing { 3 } else { 2 };
            while matches!(bytes.get(cursor), Some(b' ' | b'\t' | b'\n' | b'\r')) {
                cursor += 1;
            }
            if closing && matches!(bytes.get(cursor), Some(b'_')) {
                cursor += 1;
            }
            let name_start = cursor;
            while matches!(bytes.get(cursor), Some(byte) if byte.is_ascii_alphanumeric())
            {
                cursor += 1;
            }
            if cursor > name_start {
                let name = &source[name_start..cursor];
                if names
                    .iter()
                    .any(|accepted| accepted.eq_ignore_ascii_case(name))
                {
                    if closing {
                        while matches!(
                            bytes.get(cursor),
                            Some(b' ' | b'\t' | b'\n' | b'\r' | b'_')
                        ) {
                            cursor += 1;
                        }
                        if source[cursor..].starts_with("]]") {
                            if nested_depth == 0 {
                                return Some(pos);
                            }
                            nested_depth -= 1;
                            pos = cursor + 2;
                            continue;
                        }
                    } else {
                        let after = &source[cursor..];
                        let after = after.strip_prefix('_').unwrap_or(after);
                        if after.starts_with("]]")
                            || after
                                .as_bytes()
                                .first()
                                .is_some_and(u8::is_ascii_whitespace)
                        {
                            nested_depth += 1;
                        }
                    }
                }
            }
        }
        pos += 1;
    }
    None
}

pub(super) fn wikidot_scored_table_tail_swallows_page_tail(
    element: &Element<'_>,
    source: &str,
    opener_start: usize,
    list_end: usize,
    list_type: ListType,
) -> bool {
    let Element::List { items, .. } = element else {
        return false;
    };
    let Some(ListItem::Elements { elements, .. }) = items.last() else {
        return false;
    };
    if !matches!(
        elements.last(),
        Some(Element::Table(table)) if table.table_type == TableType::Simple
    ) {
        return false;
    }
    let closer = match list_type {
        ListType::Bullet => "[[/ul]]",
        ListType::Numbered => "[[/ol]]",
        _ => return false,
    };
    let Some(region) = source.get(opener_start..list_end) else {
        return false;
    };
    let mut row_line: Option<&str> = None;
    let mut row_line_end = 0usize;
    let mut offset = 0usize;
    for line in region.split('\n') {
        if line
            .trim_end_matches(['\r'])
            .trim_start_matches([' ', '\t'])
            .starts_with("||")
        {
            row_line = Some(line.trim_end_matches(['\r']));
            row_line_end = offset + line.len();
        }
        offset += line.len() + 1;
    }
    let Some(row) = row_line else {
        return false;
    };
    let last_pipes = row.rfind("||").unwrap_or_default();
    let tail = row[last_pipes + 2..].trim().to_ascii_lowercase();
    if tail != closer && tail != format!("[[/li]]{closer}") {
        return false;
    }
    if !region[row_line_end..].chars().all(|c| c.is_whitespace()) {
        return false;
    }
    let rest = source
        .get(opener_start + row_line_end..)
        .unwrap_or_default();
    let Some(first_content) = rest.find(|c: char| !c.is_whitespace()) else {
        return false;
    };
    if rest[..first_content].matches('\n').count() < 2 {
        return false;
    }
    let tail_line = rest[first_content..].trim_end();
    !tail_line.is_empty()
        && !tail_line.contains('\n')
        && !tail_line.starts_with("[[")
        && !tail_line.starts_with('>')
        && !tail_line.starts_with('*')
        && !tail_line.starts_with('#')
        && !tail_line.starts_with("||")
        && !tail_line.starts_with('+')
        && !tail_line.starts_with("----")
        && (!tail_line.starts_with(':') || tail_line.contains(" : "))
}

pub(super) fn wikidot_crossed_table_tail_has_following_pipe_row(
    source: &str,
    opener_start: usize,
    list_end: usize,
    list_type: ListType,
) -> bool {
    let closer = if list_type == ListType::Numbered {
        "[[/ol]]"
    } else {
        "[[/ul]]"
    };
    let region = source.get(opener_start..list_end).unwrap_or_default();
    let region = region.trim_end_matches([' ', '\t', '\r', '\n']);
    let line_start = region.rfind('\n').map_or(0, |idx| idx + 1);
    let last_line = region[line_start..].trim_start_matches([' ', '\t']);
    if !last_line.starts_with("||") {
        return false;
    }
    let last_pipes = last_line.rfind("||").unwrap_or_default();
    let tail = last_line[last_pipes + 2..].trim().to_ascii_lowercase();
    let rest = source.get(list_end..).unwrap_or_default();
    let rest = rest.trim_start_matches([' ', '\t']);
    let rest = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'))
        .unwrap_or(rest);
    tail == format!("[[/li]]{closer}") && rest.starts_with("||")
}

pub(super) fn wikidot_explicit_list_crossed_explicit_table(
    source: &str,
    opener_start: usize,
    list_end: usize,
    list_type: ListType,
    items: &[ListItem<'_>],
) -> bool {
    wikidot_explicit_list_crossed_explicit_table_impl(
        source,
        opener_start,
        list_end,
        list_type,
        items,
    )
}

pub(super) fn wikidot_rest_starts_with_footnote_close(
    source: &str,
    list_end: usize,
) -> bool {
    let rest = source
        .get(list_end..)
        .unwrap_or("")
        .trim_start_matches([' ', '\t', '\r', '\n']);
    rest.get(..13)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[/footnote]]"))
}

pub(super) fn try_consume_wikidot_post_table_unclosed_list_tail<'r, 't>(
    parser: &mut Parser<'r, 't>,
    opener_start: usize,
) -> Option<Elements<'t>> {
    let source = parser.full_text().inner();
    let before = source
        .get(..opener_start)?
        .trim_end_matches([' ', '\t', '\r', '\n']);
    let close_table_start = before.len().checked_sub("[[/table]]".len())?;
    ScoredConstruct::Table.match_closer_at(before, close_table_start)?;
    let before_lower = before.to_ascii_lowercase();
    let table_start = before_lower.rfind("[[table")?;
    let table_slice = &before_lower[table_start..];
    let mut open_list_stack: Vec<bool> = Vec::new();
    let mut open_lis = 0usize;
    let mut pos = 0usize;
    let tbytes = table_slice.as_bytes();
    while pos + 2 < tbytes.len() {
        if tbytes[pos] == b'['
            && tbytes[pos + 1] == b'['
            && let Some(rel) = table_slice[pos + 2..].find("]]")
        {
            let inner = &table_slice[pos + 2..pos + 2 + rel];
            let word = inner.split_whitespace().next().unwrap_or("");
            let closing = word.starts_with('/');
            let base = word.trim_start_matches('/').trim_end_matches('_');
            if base == "ul" || base == "ol" {
                if closing {
                    open_list_stack.pop();
                } else {
                    open_list_stack.push(base == "ol");
                }
            } else if base == "li" {
                if closing {
                    open_lis = open_lis.saturating_sub(1);
                } else {
                    open_lis += 1;
                }
            }
            pos += 2 + rel + 2;
            continue;
        }
        pos += 1;
    }
    if open_list_stack.is_empty() || open_lis == 0 {
        return None;
    }
    let unclosed_is_ol = open_list_stack.last().copied().unwrap_or(false);

    let after = source.get(opener_start..)?;
    let after_lower = after.to_ascii_lowercase();
    let mut openers_after = 0usize;
    let mut closers_after = 0usize;
    let mut last_close_end = 0usize;
    let mut apos = 0usize;
    let abytes = after_lower.as_bytes();
    while apos + 2 < abytes.len() {
        if abytes[apos] == b'['
            && abytes[apos + 1] == b'['
            && let Some(rel) = after_lower[apos + 2..].find("]]")
        {
            let inner = &after_lower[apos + 2..apos + 2 + rel];
            let word = inner.split_whitespace().next().unwrap_or("");
            let closing = word.starts_with('/');
            let base = word.trim_start_matches('/').trim_end_matches('_');
            if base == "ul" || base == "ol" {
                if closing {
                    closers_after += 1;
                    last_close_end = apos + 2 + rel + 2;
                } else {
                    openers_after += 1;
                }
            }
            apos += 2 + rel + 2;
            continue;
        }
        apos += 1;
    }
    if openers_after != 1 || closers_after != 1 || last_close_end == 0 {
        return None;
    }
    if !after[last_close_end..].trim().is_empty() {
        return None;
    }

    let block_text = &after[..last_close_end];
    let mut out: Vec<Element<'t>> = Vec::new();
    let mut emitted_crossed_ol_repair = false;
    for raw_line in block_text.lines() {
        let trimmed = raw_line.trim();
        if trimmed.eq_ignore_ascii_case("[[/ol]]")
            || trimmed.eq_ignore_ascii_case("[[/ul]]")
        {
            continue;
        }
        let mut line = raw_line.trim_end_matches('\r');
        let had_li_close = line
            .len()
            .checked_sub(7)
            .and_then(|start| line.get(start..))
            .is_some_and(|tail| tail.eq_ignore_ascii_case("[[/li]]"));
        if had_li_close && let Some(stripped) = line.get(..line.len() - 7) {
            line = stripped;
        }
        if !line.is_empty() {
            out.push(Element::Text(Cow::Owned(line.to_owned())));
            if had_li_close && unclosed_is_ol && !emitted_crossed_ol_repair {
                emitted_crossed_ol_repair = true;
                let mut item_attrs = AttributeMap::new();
                item_attrs.insert("style", Cow::Borrowed("list-style: none"));
                out.push(Element::List {
                    ltype: ListType::Bullet,
                    items: Box::new(vec![ListItem::Elements {
                        elements: Box::new(vec![Element::LineBreak]),
                        attributes: item_attrs,
                    }]),
                    attributes: AttributeMap::new(),
                    wikidot_explicit_block: false,
                    wikidot_marker_head_spawn: false,
                    wikidot_unclosed: true,
                });
            } else {
                out.push(Element::LineBreak);
            }
        }
    }
    let target_end = opener_start + last_close_end;
    while parser.current().token != Token::InputEnd
        && parser.current().span_start() < target_end
    {
        if parser.step().is_err() {
            break;
        }
    }
    Some(Elements::Multiple(out))
}

pub(super) fn wikidot_explicit_list_crossed_explicit_table_impl(
    source: &str,
    opener_start: usize,
    list_end: usize,
    list_type: ListType,
    items: &[ListItem<'_>],
) -> bool {
    if !matches!(
        items.last(),
        Some(ListItem::Elements { elements, .. })
            if matches!(elements.last(), Some(Element::Table { .. }))
    ) {
        return false;
    }
    let Some(body) = source.get(opener_start..list_end) else {
        return false;
    };
    let body_lower = body.to_ascii_lowercase();
    let Some(table_open) = body_lower.rfind("[[table") else {
        return false;
    };
    let tail_from_table = source
        .get(opener_start.saturating_add(table_open)..)
        .unwrap_or("");
    let tail_lower = tail_from_table.to_ascii_lowercase();
    let Some(table_close) = tail_lower.find("[[/table]]") else {
        return false;
    };
    let close_tag = match list_type {
        ListType::Bullet => "[[/ul]]",
        ListType::Numbered => "[[/ol]]",
        ListType::Generic => return false,
    };
    let inside_table = &tail_lower[..table_close];
    if !inside_table.contains(close_tag) {
        return false;
    }
    let after_table_end =
        (opener_start + table_open + table_close + "[[/table]]".len()).min(list_end);
    let after_table = source
        .get(after_table_end..list_end)
        .unwrap_or("")
        .to_ascii_lowercase();
    !after_table.contains(close_tag)
}

pub(super) fn wikidot_explicit_ul_closed_inside_blockquote(
    source: &str,
    opener_start: usize,
    list_end: usize,
    list_type: ListType,
    items: &mut [ListItem<'_>],
) -> bool {
    if list_type != ListType::Bullet {
        return false;
    }
    let Some(body) = source.get(opener_start..list_end) else {
        return false;
    };
    let last_line = body.rsplit('\n').next().unwrap_or("");
    let trimmed_line = last_line.trim_start();
    if !trimmed_line.starts_with('>') {
        return false;
    }
    let closer_text = trimmed_line.trim_start_matches('>').trim();
    if !closer_text.eq_ignore_ascii_case("[[/ul]]") {
        return false;
    }
    let Some(ListItem::Elements { elements, .. }) = items.last_mut() else {
        return false;
    };
    let Some(Element::Container(container)) = elements.last_mut() else {
        return false;
    };
    if container.ctype() != ContainerType::Blockquote {
        return false;
    }
    if !matches!(
        container.elements().last(),
        Some(Element::List {
            ltype: ListType::Bullet,
            ..
        })
    ) {
        return false;
    }
    container.elements_mut().push(Element::LineBreak);
    true
}

pub(super) fn explicit_list_depth_delta(line: &str) -> i32 {
    let lowered = line.to_ascii_lowercase();
    let mut delta = 0i32;
    let mut index = 0usize;
    while let Some(offset) = lowered[index..].find("[[") {
        let start = index + offset;
        let rest = &lowered[start..];
        let closer = rest.starts_with("[[/");
        if closer {
            if rest.starts_with("[[/ul]]") || rest.starts_with("[[/ol]]") {
                delta -= 1;
                index = start + 7;
                continue;
            }
        } else if rest.starts_with("[[ul]]") || rest.starts_with("[[ol]]") {
            delta += 1;
            index = start + 6;
            continue;
        }
        index = start + 2;
    }
    delta
}

pub(super) fn wikidot_li_closer_line_is_quote_prefix(body: &str) -> bool {
    let tail = body.trim_end_matches([' ', '\t']);
    if tail.ends_with('\n') {
        return false;
    }
    let Some(newline) = tail.rfind('\n') else {
        return false;
    };
    let after = &tail[newline + 1..];
    !after.is_empty() && after.bytes().all(|byte| byte == b'>')
}

pub(super) fn post_list_run_has_content(run: &[Element]) -> bool {
    run.iter().any(|element| match element {
        Element::LineBreak | Element::LineBreaks(_) => false,
        Element::Delayed(delayed) if delayed.is_suppression_seam() => false,
        Element::Text(text) => !text.trim().is_empty(),
        Element::Partial(_) => false,
        _ => true,
    })
}

pub(super) fn line_is_single_literal_div_note_pair(line: &str) -> bool {
    let line = line.trim();
    if line.is_empty() {
        return false;
    }
    let lower = line.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("[[") else {
        return false;
    };
    let Some((opener_inner, after_opener)) = rest.split_once("]]") else {
        return false;
    };
    let tag = opener_inner.split_whitespace().next().unwrap_or("");
    if tag != "div" && tag != "note" {
        return false;
    }
    if opener_inner.contains('[') || opener_inner.contains(']') {
        return false;
    }
    let closer = format!("[[/{tag}]]");
    let Some((between, after)) = after_opener.split_once(&closer) else {
        return false;
    };
    if between.contains("[[") || between.contains("]]") {
        return false;
    }
    after.trim().is_empty()
}

pub(super) fn collect_pair_span_text(element: &Element, out: &mut String) -> bool {
    match element {
        Element::Text(content) | Element::Raw(content) => {
            out.push_str(content);
            true
        }
        Element::LineBreak | Element::LineBreaks(_) => {
            out.push('\n');
            true
        }
        Element::Container(container) if element.paragraph_safe() => container
            .elements()
            .iter()
            .all(|inner| collect_pair_span_text(inner, out)),
        _ => false,
    }
}

pub(super) fn post_table_run_is_pair_span(segment: &[Element], from: usize) -> bool {
    let mut text = String::new();
    let mut index = from;
    while index < segment.len() && segment[index].paragraph_safe() {
        if !collect_pair_span_text(&segment[index], &mut text) {
            return false;
        }
        index += 1;
    }
    let trimmed = text.trim();
    if trimmed.len() >= 4 && trimmed.starts_with("**") && trimmed.ends_with("**") {
        return true;
    }
    contains_same_name_block_pair(&text)
}

pub(super) fn contains_same_name_block_pair(text: &str) -> bool {
    let mut index = 0;
    while let Some(found) = text[index..].find("[[") {
        let open = index + found;
        let after = open + 2;
        if text[after..].starts_with('/') {
            index = after;
            continue;
        }
        let Some(end) = text[after..].find("]]") else {
            break;
        };
        let name = &text[after..after + end];
        if !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
        {
            let mut closer = String::from("[[/");
            closer.push_str(name);
            closer.push_str("]]");
            if text[after + end + 2..].contains(&closer) {
                return true;
            }
        }
        index = after + end + 2;
    }
    false
}

pub(super) fn post_list_run_is_bare_literal_pair(run: &[Element]) -> bool {
    let mut text = String::new();
    for element in run {
        match element {
            Element::Text(content) | Element::Raw(content) => {
                text.push_str(content);
            }
            Element::LineBreak | Element::LineBreaks(_) => text.push('\n'),
            Element::Delayed(delayed) if delayed.is_suppression_seam() => {}
            _ => return false,
        }
    }
    let mut saw_pair = false;
    for line in text.split('\n') {
        if line.trim().is_empty() {
            continue;
        }
        if !line_is_single_literal_div_note_pair(line) {
            return false;
        }
        saw_pair = true;
    }
    saw_pair
}

#[derive(Copy, Clone)]
pub(super) struct PostListInlineWrapContext {
    pub(super) formation_present: bool,
    pub(super) in_cell: bool,
    pub(super) doc_final: DocFinalSignals,
    pub(super) segment_is_last: bool,
    pub(super) terminated_at_cross_close: bool,
    pub(super) run_followed_by_blank: bool,
    pub(super) followed_by_loose_tail: bool,
}

pub(super) fn wrap_inline_line_after_list(
    segment: &mut Vec<Element>,
    ctx: PostListInlineWrapContext,
) {
    let PostListInlineWrapContext {
        formation_present,
        in_cell,
        doc_final,
        segment_is_last,
        terminated_at_cross_close,
        run_followed_by_blank,
        followed_by_loose_tail,
    } = ctx;
    let mut index = 0;
    while index < segment.len() {
        let after_table = matches!(
            segment[index],
            Element::Table(ref table) if table.table_type == TableType::Simple
        );
        let after_deflist = !followed_by_loose_tail
            && !in_cell
            && segment_is_last
            && !terminated_at_cross_close
            && matches!(segment[index], Element::DefinitionList(_));
        if !after_table
            && !after_deflist
            && !matches!(
                segment[index],
                Element::List {
                    wikidot_explicit_block: false,
                    ..
                }
            )
        {
            index += 1;
            continue;
        }
        if after_table || after_deflist {
            let mut run_end = index + 1;
            while run_end < segment.len() && segment[run_end].paragraph_safe() {
                run_end += 1;
            }
            if run_end != segment.len()
                || (after_table && post_table_run_is_pair_span(segment, index + 1))
            {
                index += 1;
                continue;
            }
        }
        let start = index + 1;
        if start >= segment.len() || !segment[start].paragraph_safe() {
            index += 1;
            continue;
        }
        let mut end = start;
        while end < segment.len() && segment[end].paragraph_safe() {
            end += 1;
        }
        // A post-list run is live-bare only when nothing else follows it
        // in the item (the run reaches the end of the final segment) and
        // the item's trailing chunk is the document-final chunk (probes
        // muse-probe-g3x*: trailing text after the enclosing close, or a
        // further list line in the body, flips the same cell to a
        // paragraph).
        let run_is_item_final = segment_is_last && end == segment.len();
        // A plain run in a cross-terminated item is not the item's real
        // final run: live keeps it bare (probe
        // muse-probe-x88f-g1-hash-after-text). A blank line between the
        // run and the item closer flips it to a paragraph even when the
        // chunk is document-final (probes muse-probe-plainrun-*).
        let plain_run_gate = doc_final.plain
            && run_is_item_final
            && !terminated_at_cross_close
            && !run_followed_by_blank;
        let mut run: Vec<Element> = segment.drain(start..end).collect();
        let deep_paragraph = !run.is_empty()
            && deep_marker_head(&run[0])
            && !segment_has_block_marker(&run)
            && (formation_present
                || matches!(
                    segment.get(start),
                    Some(Element::List {
                        wikidot_explicit_block: false,
                        ..
                    })
                ));
        if !deep_paragraph && !in_cell && post_list_run_is_bare_literal_pair(&run) {
            // Live glues consecutive literal lines (bl-two has no inner
            // break), keeping only the trailing break.
            let mut trailing = 0;
            for element in run.iter().rev() {
                if matches!(element, Element::LineBreak | Element::LineBreaks(_)) {
                    trailing += 1;
                } else {
                    break;
                }
            }
            let keep_from = run.len().saturating_sub(trailing);
            let mut bare: Vec<Element> = Vec::with_capacity(run.len());
            for (offset, element) in run.into_iter().enumerate() {
                if offset < keep_from
                    && matches!(element, Element::LineBreak | Element::LineBreaks(_))
                {
                    continue;
                }
                bare.push(element);
            }
            segment.splice(start..start, bare);
            index = start + 1;
            continue;
        }
        let bare_run = if after_deflist {
            false
        } else if segment_has_block_marker(&run) {
            doc_final.literal && run_is_item_final
        } else {
            plain_run_gate
        };
        if !deep_paragraph && ((!in_cell && bare_run) || !post_list_run_has_content(&run))
        {
            segment.splice(start..start, run);
            index = start + 1;
            continue;
        }
        if deep_paragraph {
            while matches!(run.last(), Some(Element::LineBreak)) {
                run.pop();
            }
        }
        // Outside a table cell, a post-list run that is not the item's
        // final run in the document-final chunk is paragraph-wrapped,
        // whether or not it carries a literal block marker (e.g. a lone
        // `[[/hidden]]` line, or a plain continuation line after a list).
        // Inside an advanced table cell, live paragraph-wraps every
        // post-list text run (LP42: tail/zzz/pre**/midlexer shapes).
        segment.insert(
            start,
            Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                run,
                AttributeMap::new(),
            ))),
        );
        if after_deflist && run_followed_by_blank {
            stamp_wikidot_deflist_tail_blank(&mut segment[start]);
        }
        index = start + 1;
    }
}

fn stamp_wikidot_deflist_tail_blank(element: &mut Element<'_>) {
    if let Element::Container(container) = element {
        container.set_internal_flag(WikidotInternalFlags::DEFLIST_TAIL_BLANK_PARAGRAPH);
    }
}

pub(super) fn wikidot_after_list_close_is_footnote_end(after_close: &str) -> bool {
    after_close
        .trim_start_matches([' ', '\t', '\r', '\n'])
        .get(..13)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[/footnote]]"))
}

pub(super) struct NeverCloseTailOutcome {
    pub(super) unclosed: bool,
    pub(super) swallowed_break: bool,
    pub(super) had_tail: bool,
    pub(super) had_post_close_tail: bool,
    pub(super) absorbed_scored: bool,
    pub(super) close_upper_in_cell_blank: bool,
    pub(super) list_end: usize,
    pub(super) fused_close: bool,
    pub(super) closer_line_marker: Option<char>,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn apply_wikidot_never_close_tail<'r, 't>(
    parser: &mut Parser<'r, 't>,
    block_rule: &BlockRule,
    opener_start: usize,
    flag_score: bool,
    nested: bool,
    quote_context_body: bool,
    closer_has_same_line_residual: bool,
    outcome: &mut NeverCloseTailOutcome,
    elements: &mut Vec<Element<'t>>,
    errors: &mut Vec<ParseError>,
) -> Result<Option<ParseResult<'r, 't, Elements<'t>>>, ParseError> {
    if parser.wikidot_li_collect_inside_item()
        || (nested && wikidot_enclosing_explicit_list_is_upper(parser))
    {
        if parser.wikidot_li_collect_inside_item() {
            let full = parser.full_text().inner();
            let body_slice = full
                .get(opener_start..outcome.list_end)
                .unwrap_or("")
                .trim_end_matches([' ', '\t', '\r']);
            let had_blank_before_close = body_slice
                .len()
                .checked_sub(7)
                .filter(|&idx| body_slice.is_char_boundary(idx))
                .and_then(|idx| {
                    let tail = &body_slice[idx..];
                    (tail.eq_ignore_ascii_case("[[/ul]]")
                        || tail.eq_ignore_ascii_case("[[/ol]]"))
                    .then(|| &body_slice[..idx])
                })
                .is_some_and(|before_close| {
                    before_close.ends_with("\n\n") || before_close.ends_with("\r\n\r\n")
                });
            let had_blank_after_close =
                wikidot_blank_after_position(full, parser.current().span_start());
            parser
                .shared
                .store
                .cursor
                .borrow()
                .wikidot_flattened_upper_meta
                .set((flag_score, had_blank_before_close, had_blank_after_close));
        } else {
            parser
                .shared
                .store
                .cursor
                .borrow()
                .wikidot_upper_last_absorbed_scored
                .set(flag_score);
        }
        strip_newlines(elements);
        if outcome.fused_close {
            elements.push(text!("]"));
        }
        return Ok(Some(
            ok!(false; std::mem::take(elements), std::mem::take(errors)),
        ));
    }
    let has_items = elements
        .iter()
        .any(|element| matches!(element, Element::Partial(PartialElement::ListItem(_))));
    if has_items {
        let close_upper_before_container = !nested
            && wikidot_rest_starts_with_container_close(
                parser,
                parser.current().span_start(),
            );
        let close_upper_as_sibling = !nested
            && flag_score
            && !parser.in_footnote()
            && !parser.in_wikidot_advanced_table_cell_body()
            && parser.body_end_boundaries_is_empty()
            && wikidot_rest_starts_with_blank_explicit_list(
                parser.full_text().inner(),
                parser.current().span_start(),
            );
        outcome.close_upper_in_cell_blank = !nested
            && flag_score
            && parser.in_wikidot_advanced_table_cell_body()
            && elements.iter().any(|element| {
                matches!(
                    element,
                    Element::Partial(PartialElement::ListItem(ListItem::Elements {
                        elements,
                        ..
                    })) if elements.iter().any(|child| {
                        matches!(
                            child,
                            Element::Container(container)
                                if container.ctype() == ContainerType::Paragraph
                        )
                    })
                )
            });
        let footnote_upper = !close_upper_as_sibling
            && !outcome.close_upper_in_cell_blank
            && !close_upper_before_container
            && parser.in_footnote()
            && wikidot_source_ends_with_list_close(
                parser.full_text().inner(),
                parser.current().span_start(),
                block_rule,
            );
        let align_upper_stop = ["<", "=", ">", "=="]
            .into_iter()
            .find(|&sym| parser.body_end_boundary_accepts(sym));
        let div_upper = !close_upper_as_sibling
            && !outcome.close_upper_in_cell_blank
            && !close_upper_before_container
            && !footnote_upper
            && !nested
            && ((flag_score && parser.body_end_boundary_accepts("div"))
                || align_upper_stop.is_some())
            && wikidot_rest_starts_with_blank_explicit_list(
                parser.full_text().inner(),
                parser.current().span_start(),
            );
        if footnote_upper || div_upper {
            let stop_block = if footnote_upper {
                "footnote"
            } else {
                align_upper_stop.unwrap_or("div")
            };
            let stop_close_marker = format!("[[/{stop_block}]]");
            let saved_depth = parser.wikidot_li_pairing_depth();
            parser.set_wikidot_li_pairing_depth(0);
            let mut saw_blank_before_align_tail = false;
            while parser.current().token != Token::InputEnd {
                if parser.current().token == Token::LeftBlockEnd {
                    let tail =
                        &parser.full_text().inner()[parser.current().span_start()..];
                    if tail.get(..stop_close_marker.len()).is_some_and(|prefix| {
                        prefix.eq_ignore_ascii_case(&stop_close_marker)
                    }) {
                        break;
                    }
                }
                if matches!(
                    parser.current().token,
                    Token::LineBreak | Token::ParagraphBreak | Token::Whitespace
                ) {
                    if !flag_score
                        && align_upper_stop.is_some()
                        && parser.current().token == Token::ParagraphBreak
                        && !outcome.had_post_close_tail
                    {
                        saw_blank_before_align_tail = true;
                    }
                    if parser.step().is_err() {
                        break;
                    }
                    continue;
                }
                if saw_blank_before_align_tail {
                    saw_blank_before_align_tail = false;
                    if let Some(Element::Partial(PartialElement::ListItem(
                        ListItem::Elements {
                            elements: item_els, ..
                        },
                    ))) = elements.iter_mut().rfind(|el| {
                        matches!(
                            el,
                            Element::Partial(PartialElement::ListItem(
                                ListItem::Elements { .. }
                            ))
                        )
                    }) {
                        item_els.push(Element::LineBreak);
                    }
                }
                let step_before = parser.current().span_start();
                let Ok(segment) = crate::parsing::consume::consume(parser) else {
                    break;
                };
                let (el, errs, _) = segment.into();
                match el {
                    Elements::None => {}
                    Elements::Single(e) => {
                        if !e.is_whitespace() {
                            outcome.had_tail = true;
                            outcome.had_post_close_tail = true;
                        }
                        elements.push(e);
                    }
                    Elements::Multiple(es) => {
                        if es.iter().any(|e| !e.is_whitespace()) {
                            outcome.had_tail = true;
                            outcome.had_post_close_tail = true;
                        }
                        elements.extend(es);
                    }
                }
                errors.extend(errs);
                if parser.current().span_start() == step_before {
                    break;
                }
            }
            parser.set_wikidot_li_pairing_depth(saved_depth);
        }
        parser
            .shared
            .store
            .cursor
            .borrow()
            .wikidot_upper_last_absorbed_scored
            .set(false);
        let paragraph_tail = !nested
            && !quote_context_body
            && !close_upper_as_sibling
            && !outcome.close_upper_in_cell_blank
            && !close_upper_before_container
            && !footnote_upper
            && !div_upper
            && !wikidot_paragraph_tail_has_list_marker(
                parser.full_text().inner(),
                parser.current().span_start(),
            );
        if paragraph_tail {
            absorb_wikidot_paragraph_tail(parser, outcome, flag_score, elements, errors);
        }
        while !paragraph_tail
            && !close_upper_as_sibling
            && !outcome.close_upper_in_cell_blank
            && !close_upper_before_container
            && !footnote_upper
            && !div_upper
            && wikidot_source_ends_with_list_close(
                parser.full_text().inner(),
                parser.current().span_start(),
                block_rule,
            )
        {
            let close_byte = wikidot_next_list_close(
                parser.full_text().inner(),
                parser.current().span_start(),
                block_rule,
            );
            if let Some(close_byte) = close_byte {
                parser.set_wikidot_literal_list_close_at(close_byte);
            }
            let before = parser.current().span_start();
            let blank_after_swallowed_close =
                wikidot_blank_after_position(parser.full_text().inner(), before);
            let prev_cross = parser.set_wikidot_li_cross_list_close(true);
            let segment_result = if quote_context_body {
                parser.get_body_elements_with_literal_quote_context(
                    block_rule,
                    false,
                    BlockBodyStart::NextPhysicalLine,
                    None,
                )
            } else {
                parser.get_body_elements(block_rule, false)
            };
            parser.set_wikidot_li_cross_list_close(prev_cross);
            if let Some(close_byte) = close_byte {
                parser.clear_wikidot_literal_list_close_at(close_byte);
            }
            let segment = segment_result?;
            let (segment_elements, segment_errors, _) = segment.into();
            let had_loose_after_last_item = elements
                .iter()
                .rposition(|element| {
                    matches!(element, Element::Partial(PartialElement::ListItem(_)))
                })
                .is_some_and(|last_item_idx| {
                    elements[last_item_idx + 1..]
                        .iter()
                        .any(|element| !element.is_whitespace())
                });
            if segment_elements
                .iter()
                .any(|element| !element.is_whitespace())
            {
                outcome.had_tail = true;
                outcome.had_post_close_tail = true;
                if blank_after_swallowed_close && !flag_score {
                    maybe_push_swallowed_close_break(
                        elements,
                        &segment_elements,
                        had_loose_after_last_item,
                        &mut outcome.swallowed_break,
                    );
                }
            }
            let moved = parser.current().span_start() != before;
            elements.extend(segment_elements);
            errors.extend(segment_errors);
            if !moved {
                break;
            }
        }
        outcome.absorbed_scored = parser
            .shared
            .store
            .cursor
            .borrow()
            .wikidot_upper_last_absorbed_scored
            .replace(false);
        if !outcome.had_tail
            && let Some(last_item_idx) = elements.iter().rposition(|element| {
                matches!(element, Element::Partial(PartialElement::ListItem(_)))
            })
        {
            outcome.had_tail = elements[last_item_idx + 1..]
                .iter()
                .any(|element| !element.is_whitespace());
        }
        if !close_upper_as_sibling
            && !outcome.close_upper_in_cell_blank
            && !close_upper_before_container
            && !div_upper
        {
            outcome.unclosed = true;
            outcome.list_end = parser.current().span_start();
            outcome.fused_close = false;
            outcome.closer_line_marker = None;
        }
    } else {
        strip_newlines(elements);
        if outcome.fused_close {
            elements.push(text!("]"));
        }
        if flag_score {
            let mut marker_attrs = AttributeMap::new();
            marker_attrs.insert(
                crate::parsing::inline_format::WIKIDOT_LIST_SCORED_BARE_BRIDGE_MARKER,
                Cow::Borrowed(""),
            );
            let container = Element::Container(Box::new(Container::new(
                ContainerType::Span,
                std::mem::take(elements),
                marker_attrs,
            )));
            return Ok(Some(
                ok!(closer_has_same_line_residual; container, std::mem::take(errors)),
            ));
        }
        if !closer_has_same_line_residual {
            elements.push(Element::LineBreak);
        }
        return Ok(Some(
            ok!(closer_has_same_line_residual; std::mem::take(elements), std::mem::take(errors)),
        ));
    }
    Ok(None)
}

pub(super) struct CrossedTailFlags {
    pub(super) mid_list_table_unclosed: bool,
    pub(super) crossed_explicit_table_unclosed: bool,
    pub(super) crossed_blockquote_ul_unclosed: bool,
    pub(super) opener_on_list_item_line: bool,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn apply_wikidot_crossed_tail_flags<'r, 't>(
    parser: &mut Parser<'r, 't>,
    opener_start: usize,
    list_end: usize,
    wikidot: bool,
    nested: bool,
    flag_score: bool,
    list_type: ListType,
    content_follows: bool,
    items: &mut Vec<ListItem<'t>>,
) -> Result<CrossedTailFlags, ParseError> {
    let restored_literal_li_tail = if wikidot && flag_score {
        restore_wikidot_pipe_table_swallowed_literal_li_tail(
            items,
            &parser.full_text().inner()[opener_start..list_end],
            content_follows,
        )
    } else {
        false
    };
    let mid_list_table_unclosed = if wikidot {
        crate::parsing::rule::impls::table::wikidot_mid_list_swallow_on_list_close(
            parser, list_end,
        )? && !restored_literal_li_tail
    } else {
        false
    };
    let crossed_explicit_table_unclosed = wikidot
        && !nested
        && !flag_score
        && !parser.at_wikidot_crossed_table_div_end()
        && wikidot_explicit_list_crossed_explicit_table(
            parser.full_text().inner(),
            opener_start,
            list_end,
            list_type,
            items,
        );
    let crossed_blockquote_ul_unclosed = wikidot
        && !nested
        && !flag_score
        && parser.native_blockquote_depth().is_none()
        && wikidot_explicit_ul_closed_inside_blockquote(
            parser.full_text().inner(),
            opener_start,
            list_end,
            list_type,
            items,
        );

    let opener_on_list_item_line = wikidot
        && crate::parsing::rule::impls::line_owner::list_item_line_marker(
            parser.full_text().inner(),
            opener_start,
        )
        .is_some();
    Ok(CrossedTailFlags {
        mid_list_table_unclosed,
        crossed_explicit_table_unclosed,
        crossed_blockquote_ul_unclosed,
        opener_on_list_item_line,
    })
}

fn wikidot_paragraph_tail(source: &str, pos: usize) -> &str {
    let rest = source.get(pos..).unwrap_or("");
    let text_start = rest.len() - rest.trim_start_matches([' ', '\t', '\r', '\n']).len();
    let mut end = text_start;
    for line in rest[text_start..].split_inclusive('\n') {
        if line.trim().is_empty() {
            break;
        }
        end += line.len();
    }
    &rest[..end]
}
pub(super) fn wikidot_list_joins_block_run(source: &str, opener_start: usize) -> bool {
    const BLOCK_TAGS: [&str; 9] = [
        "[[/div]]",
        "[[/note]]",
        "[[/code]]\n",
        "[[/collapsible]]",
        "[[/tabview]]",
        "[[/gallery]]",
        "[[/table]]",
        "[[/math]]\n",
        "[[image",
    ];
    let lead = source.get(..opener_start).unwrap_or("");
    let line = lead.rsplit('\n').next().unwrap_or("");
    let marker = line.trim_start_matches(' ');
    let heading = line.trim_start_matches('+');
    let heading_marker = heading.len() < line.len()
        && heading
            .strip_prefix('*')
            .unwrap_or(heading)
            .starts_with(' ');
    if heading_marker
        || line.starts_with('>')
        || marker.starts_with("* ")
        || marker.starts_with("# ")
    {
        return true;
    }
    let run_start = lead
        .rmatch_indices('\n')
        .map(|(index, _)| index + 1)
        .find(|&start| {
            let line = lead[start..].split('\n').next().unwrap_or("");
            start < lead.len() && line.trim().is_empty()
                || ["> ", "* ", "# ", "+", "||", ": "]
                    .iter()
                    .any(|marker| line.starts_with(marker))
        })
        .unwrap_or(0);
    let run = lead[run_start..].to_ascii_lowercase();
    BLOCK_TAGS.iter().any(|tag| run.contains(tag))
        || run.split_once('\n').is_some_and(|(first, _)| {
            ["+ ", "* ", "# ", "> "]
                .iter()
                .any(|marker| first.starts_with(marker))
                && ["[[ul]]", "[[ol]]", "[[ul_]]", "[[ol_]]"]
                    .iter()
                    .any(|opener| first.ends_with(opener))
        })
}
pub(super) fn wikidot_page_ends_in_scored_inline(source: &str) -> bool {
    let page = source.trim_end().as_bytes();
    [
        (b"[[span".as_slice(), b"[[/span]]".as_slice()),
        (b"[[a", b"[[/a]]"),
    ]
    .iter()
    .any(|(opener, closer)| {
        page.len()
            .checked_sub(closer.len())
            .is_some_and(|body| page[body..].eq_ignore_ascii_case(closer))
            && page
                .windows(opener.len())
                .rposition(|window| window.eq_ignore_ascii_case(opener))
                .is_some_and(|index| page.get(index + opener.len()) == Some(&b'_'))
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum UpperListFollower {
    Nothing,
    Block,
    BlockAfterBreak,
}

pub(super) fn wikidot_upper_list_follower(
    source: &str,
    list_end: usize,
) -> UpperListFollower {
    let rest = source.get(list_end..).unwrap_or("");
    if rest.trim().is_empty() {
        UpperListFollower::Nothing
    } else if rest.strip_prefix('\n').is_some_and(|line| {
        line.trim_start_matches('\n').len() == line.len() && line.starts_with('[')
    }) {
        UpperListFollower::BlockAfterBreak
    } else {
        UpperListFollower::Block
    }
}

fn wikidot_paragraph_tail_has_list_marker(source: &str, pos: usize) -> bool {
    let tail = wikidot_paragraph_tail(source, pos);
    tail.match_indices("[[").any(|(index, _)| {
        let name = &tail.as_bytes()[index + 2..];
        let name = name.strip_prefix(b"/").unwrap_or(name);
        name.get(..2).is_some_and(|name| {
            [b"ul", b"ol", b"li"]
                .iter()
                .any(|list| name.eq_ignore_ascii_case(*list))
        })
    })
}

fn absorb_wikidot_paragraph_tail<'r, 't>(
    parser: &mut Parser<'r, 't>,
    outcome: &mut NeverCloseTailOutcome,
    flag_score: bool,
    elements: &mut Vec<Element<'t>>,
    errors: &mut Vec<ParseError>,
) {
    let list_end = parser.current().span_start();
    let blank_after_close =
        wikidot_blank_after_position(parser.full_text().inner(), list_end);
    let mut probe = parser.clone();
    while (matches!(
        probe.current().token,
        Token::LineBreak | Token::ParagraphBreak
    ) || (probe.current().token == Token::Whitespace
        && probe.current().span_start() != list_end))
        && probe.step().is_ok()
    {}
    let spaced = parser
        .full_text()
        .inner()
        .get(list_end..probe.current().span_start())
        .is_some_and(|gap| gap.ends_with([' ', '\t']));
    let mut tail = Vec::new();
    loop {
        if matches!(
            probe.current().token,
            Token::InputEnd | Token::ParagraphBreak
        ) || at_enclosing_block_end(&probe)
        {
            break;
        }
        let mut next = probe.clone();
        let Some(segment) = crate::parsing::consume::consume(&mut next)
            .ok()
            .filter(|segment| segment.paragraph_safe)
        else {
            break;
        };
        let (item, segment_errors, _) = segment.into();
        probe.update(&next);
        tail.extend(item);
        errors.extend(segment_errors);
        if !matches!(tail.last(), Some(Element::LineBreak)) {
            parser.update(&probe);
        }
    }
    while matches!(tail.last(), Some(Element::LineBreak)) {
        tail.pop();
    }
    if tail.iter().all(Element::is_whitespace) {
        return;
    }
    if blank_after_close && !flag_score {
        let had_loose_after_last_item = elements
            .iter()
            .rposition(|element| {
                matches!(element, Element::Partial(PartialElement::ListItem(_)))
            })
            .is_some_and(|index| {
                elements[index + 1..]
                    .iter()
                    .any(|element| !element.is_whitespace())
            });
        maybe_push_swallowed_close_break(
            elements,
            &tail,
            had_loose_after_last_item,
            &mut outcome.swallowed_break,
        );
    } else if spaced {
        elements.push(text!(" "));
    }
    elements.append(&mut tail);
    outcome.had_tail = true;
    outcome.had_post_close_tail = true;
}

fn at_enclosing_block_end<'r, 't>(parser: &Parser<'r, 't>) -> bool {
    parser.current().token == Token::LeftBlockEnd
        && parser
            .clone()
            .get_end_block()
            .is_ok_and(|name| parser.body_end_boundary_accepts(&name))
}

fn maybe_push_swallowed_close_break<'t>(
    elements: &mut Vec<Element<'t>>,
    segment_elements: &[Element<'t>],
    had_loose_after_last_item: bool,
    swallowed_break: &mut bool,
) {
    if had_loose_after_last_item {
        if !matches!(
            elements.last(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        ) && !matches!(
            segment_elements.first(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        ) {
            elements.push(Element::LineBreak);
        }
    } else {
        *swallowed_break = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::parser::Parser;
    use crate::parsing::rule::impls::block::blocks::BLOCK_DIV;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn leaked_parser(source: &'static str) -> Parser<'static, 'static> {
        leaked_parser_with_tokens(source, crate::tokenize(source).tokens().to_vec())
    }

    fn leaked_parser_with_tokens(
        source: &'static str,
        tokens: Vec<crate::parsing::ExtractedToken>,
    ) -> Parser<'static, 'static> {
        let page_info: &'static PageInfo<'static> =
            Box::leak(Box::new(PageInfo::dummy()));
        let settings: &'static WikitextSettings = Box::leak(Box::new(
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot),
        ));
        let tokenization: &'static crate::Tokenization<'static> =
            Box::leak(Box::new(crate::tokenize(source).with_tokens(tokens)));
        Parser::new(tokenization, page_info, settings)
    }

    fn tok(
        token: Token,
        slice: &'static str,
        span: std::ops::Range<usize>,
    ) -> crate::parsing::ExtractedToken {
        crate::parsing::ExtractedToken::new(token, slice, span)
    }

    fn table_simple() -> Element<'static> {
        Element::Table(Box::new(crate::tree::Table {
            table_type: TableType::Simple,
            attributes: AttributeMap::new(),
            rows: Vec::new(),
        }))
    }

    fn table_item() -> ListItem<'static> {
        ListItem::Elements {
            elements: Box::new(vec![Element::Text(Cow::Borrowed("a")), table_simple()]),
            attributes: AttributeMap::new(),
        }
    }

    fn explicit_list(items: Vec<ListItem<'static>>) -> Element<'static> {
        Element::List {
            ltype: ListType::Bullet,
            items: Box::new(items),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }
    }

    fn plain_list(items: Vec<ListItem<'static>>) -> Element<'static> {
        Element::List {
            ltype: ListType::Bullet,
            items: Box::new(items),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }
    }

    #[test]
    fn rest_close_predicates_and_borrowed_closers() {
        let parser = leaked_parser("[[/tab]]");
        assert!(!wikidot_rest_starts_with_container_close(&parser, 999));
        assert!(!wikidot_rest_starts_with_immediate_bare_close(&parser, 999));
        let mut parser = parser;
        parser.push_body_end_boundary(&["tab"], true);
        assert!(wikidot_rest_starts_with_immediate_bare_close(&parser, 0));
        assert!(!wikidot_remainder_starts_with_loose_li_tail("   "));
        assert!(wikidot_remainder_starts_with_loose_li_tail("loose"));

        let parser = leaked_parser("x");
        let _guard = WikidotBorrowedListCloserGuard::push(&parser);
        {
            let _inner = WikidotBorrowedListCloserGuard::push(&parser);
            wikidot_record_parent_borrowed_list_closer(&parser);
        }
        assert!(wikidot_take_borrowed_list_closer(&parser));
        assert!(wikidot_in_borrowed_continuation(&parser));
    }

    #[test]
    fn remaining_closers_and_split_helpers() {
        let mut parser = leaked_parser("[[/ul]]\n[[/ol]]");
        parser.step().unwrap();
        assert_eq!(wikidot_remaining_list_closers_ahead(&parser), 2);

        assert_eq!(
            split_wikidot_never_close_nested_list(&mut Element::LineBreak),
            None
        );
        assert_eq!(
            split_wikidot_never_close_paragraph(&mut Element::LineBreak, false),
            None
        );

        let nested = plain_list(Vec::new());
        let mut outer = explicit_list(vec![ListItem::Elements {
            elements: Box::new(vec![
                nested.clone(),
                Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap()),
            ]),
            attributes: AttributeMap::new(),
        }]);
        let tail = split_wikidot_never_close_nested_list(&mut outer).unwrap();
        assert_eq!(tail.len(), 2);
        assert!(matches!(
            &outer,
            Element::List {
                wikidot_unclosed: false,
                ..
            }
        ));

        assert!(!wikidot_rest_starts_with_blank_explicit_list("abc", 10));
        assert!(wikidot_rest_starts_with_blank_explicit_list(
            "\n\n[[ul]]",
            0
        ));

        assert_eq!(
            split_wikidot_upper_cell_blank_paragraph(&mut Element::LineBreak),
            None
        );
        let paragraph = Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::Text(Cow::Borrowed("p"))],
            AttributeMap::new(),
        )));
        let mut upper = explicit_list(vec![
            ListItem::SubList {
                element: Box::new(Element::LineBreak),
            },
            ListItem::Elements {
                elements: Box::new(vec![
                    Element::Text(Cow::Borrowed("x")),
                    Element::LineBreak,
                    paragraph,
                ]),
                attributes: AttributeMap::new(),
            },
        ]);
        let trailing = split_wikidot_upper_cell_blank_paragraph(&mut upper).unwrap();
        assert_eq!(trailing.len(), 1);
        assert!(matches!(
            &upper,
            Element::List {
                wikidot_explicit_block: false,
                ..
            }
        ));

        assert!(!wikidot_list_items_have_blank_line(&[ListItem::SubList {
            element: Box::new(Element::LineBreak),
        }]));
    }

    #[test]
    fn list_close_predicates_and_adjacent_lists() {
        assert!(wikidot_source_ends_with_list_close(
            "[[/ul_]]", 8, &BLOCK_UL
        ));
        assert!(wikidot_source_ends_with_list_close(
            "[[/ul]]]", 8, &BLOCK_UL
        ));
        assert!(wikidot_source_ends_with_list_close("[[/li]]", 7, &BLOCK_LI));
        assert!(!wikidot_source_ends_with_list_close("[[/€]]", 8, &BLOCK_LI));
        assert!(!wikidot_source_ends_with_list_close(
            "[[/ul]]", 7, &BLOCK_DIV
        ));

        assert!(!wikidot_after_list_is_adjacent_split_lead_explicit_list(
            "[[ul]]\n[[li]]text\n[[code]]x[[/li]]"
        ));
        assert!(wikidot_after_list_is_adjacent_blank_li_explicit_list(
            "[[ul]]\n[[li]]text\n\nmore[[/li]]"
        ));
        assert!(!wikidot_explicit_list_ends_with_simple_table(
            &Element::LineBreak
        ));
    }

    #[test]
    fn restore_pipe_table_literal_li_tail_shapes() {
        let mut items = vec![table_item()];
        assert!(restore_wikidot_pipe_table_swallowed_literal_li_tail(
            &mut items,
            "|| a ||\n[[/li]]\n[[li]]x\n[[/ul]]",
            false,
        ));
        let mut items = vec![table_item()];
        assert!(!restore_wikidot_pipe_table_swallowed_literal_li_tail(
            &mut items,
            "|| a ||\n[[/li]][[li",
            false,
        ));
        let mut items = vec![table_item()];
        assert!(!restore_wikidot_pipe_table_swallowed_literal_li_tail(
            &mut items,
            "|| a ||\n[[/li]][[li!x",
            false,
        ));
        let mut items = vec![table_item()];
        assert!(!restore_wikidot_pipe_table_swallowed_literal_li_tail(
            &mut items,
            "|| a ||\n[[/li]]\n[[li]]x\n[[/li]]",
            false,
        ));
    }

    #[test]
    fn next_list_close_token_shapes() {
        assert_eq!(wikidot_next_list_close("[[/li]]", 0, &BLOCK_LI), Some(0));
        assert_eq!(wikidot_next_list_close("[[/ ul]]", 0, &BLOCK_UL), Some(0));
        assert_eq!(wikidot_next_list_close("[[/_ul]]", 0, &BLOCK_UL), Some(0));
        assert_eq!(wikidot_next_list_close("[[/ul_]]", 0, &BLOCK_UL), Some(0));
        assert_eq!(wikidot_next_list_close("[[/ul]]", 0, &BLOCK_DIV), None);
    }

    #[test]
    fn post_table_unclosed_list_tail_shapes() {
        let before = "[[table]][[ul]][[li]]a[[/table]]";
        let trailing_source: &'static str =
            Box::leak(format!("{before}[[ul]][[/ul]]x").into_boxed_str());
        let mut parser = leaked_parser(trailing_source);
        assert!(
            try_consume_wikidot_post_table_unclosed_list_tail(&mut parser, before.len())
                .is_none()
        );

        let ok_source: &'static str =
            Box::leak(format!("{before}[[ul]]text[[/ul]]").into_boxed_str());
        let mut parser = leaked_parser(ok_source);
        let result =
            try_consume_wikidot_post_table_unclosed_list_tail(&mut parser, before.len());
        assert!(matches!(
            result,
            Some(Elements::Multiple(items)) if items.len() >= 2
        ));
    }

    #[test]
    fn crossed_explicit_table_and_blockquote_shapes() {
        let items = vec![table_item()];
        assert!(!wikidot_explicit_list_crossed_explicit_table_impl(
            "abc",
            5,
            1,
            ListType::Bullet,
            &items,
        ));
        let crossed_source = "[[ul]] x [[table]] [[/table]]";
        assert!(!wikidot_explicit_list_crossed_explicit_table_impl(
            crossed_source,
            0,
            crossed_source.len(),
            ListType::Generic,
            &items,
        ));
        let mut sub_items = vec![ListItem::SubList {
            element: Box::new(Element::LineBreak),
        }];
        assert!(!wikidot_explicit_ul_closed_inside_blockquote(
            "[[ul]]\n> [[/ul]]",
            5,
            1,
            ListType::Bullet,
            &mut sub_items,
        ));
        assert!(!wikidot_explicit_ul_closed_inside_blockquote(
            "[[ul]]\n> [[/ul]]",
            0,
            16,
            ListType::Bullet,
            &mut sub_items,
        ));
    }

    #[test]
    fn literal_div_note_pair_and_pair_span_text() {
        assert!(!line_is_single_literal_div_note_pair("   "));
        assert!(line_is_single_literal_div_note_pair("[[div]]x[[/div]]"));
        let segment = [Element::Text(Cow::Borrowed("**bold**"))];
        assert!(post_table_run_is_pair_span(&segment, 0));
    }

    #[test]
    fn wrap_inline_line_pops_deep_paragraph_trailing_break() {
        let mut segment = vec![
            plain_list(vec![ListItem::Elements {
                elements: Box::new(vec![Element::Text(Cow::Borrowed("a"))]),
                attributes: AttributeMap::new(),
            }]),
            Element::Text(Cow::Borrowed("**deep**")),
            Element::LineBreak,
        ];
        wrap_inline_line_after_list(
            &mut segment,
            PostListInlineWrapContext {
                formation_present: true,
                in_cell: false,
                doc_final: DocFinalSignals {
                    literal: false,
                    plain: false,
                },
                segment_is_last: true,
                terminated_at_cross_close: false,
                run_followed_by_blank: false,
                followed_by_loose_tail: false,
            },
        );
        assert_eq!(segment.len(), 2);
        assert!(matches!(
            &segment[1],
            Element::Container(container) if container.ctype() == ContainerType::Paragraph
        ));
    }

    #[test]
    fn stamp_deflist_tail_blank_flags_container() {
        let mut element = Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            Vec::new(),
            AttributeMap::new(),
        )));
        stamp_wikidot_deflist_tail_blank(&mut element);
        assert!(matches!(
            &element,
            Element::Container(container)
                if container.has_internal_flag(
                    WikidotInternalFlags::DEFLIST_TAIL_BLANK_PARAGRAPH
                )
        ));
    }

    fn never_close_outcome(list_end: usize) -> NeverCloseTailOutcome {
        NeverCloseTailOutcome {
            unclosed: false,
            swallowed_break: false,
            had_tail: false,
            had_post_close_tail: false,
            absorbed_scored: false,
            close_upper_in_cell_blank: false,
            list_end,
            fused_close: false,
            closer_line_marker: None,
        }
    }

    fn partial_item_element() -> Element<'static> {
        Element::Partial(PartialElement::ListItem(ListItem::Elements {
            elements: Box::new(vec![text!("item")]),
            attributes: AttributeMap::new(),
        }))
    }

    #[test]
    fn never_close_post_list_tail_consumes_remainder() {
        let source = "[[/ul]]x";
        for quote_context_body in [true, false] {
            let mut parser = leaked_parser(source);
            while parser.current().span_start() < 7
                && parser.current().token != Token::InputEnd
            {
                let _ = parser.step();
            }
            let mut outcome = never_close_outcome(7);
            let mut elements = vec![partial_item_element()];
            let mut errors = Vec::new();
            let result = apply_wikidot_never_close_tail(
                &mut parser,
                &BLOCK_UL,
                0,
                false,
                false,
                quote_context_body,
                false,
                &mut outcome,
                &mut elements,
                &mut errors,
            );
            assert!(matches!(result, Ok(None)));
            assert_eq!(elements.len(), 2);
        }

        let source = "[[/ul]]\n\nx";
        for quote_context_body in [true, false] {
            let mut parser = leaked_parser(source);
            while parser.current().span_start() < 7
                && parser.current().token != Token::InputEnd
            {
                let _ = parser.step();
            }
            let mut outcome = never_close_outcome(7);
            let mut elements = vec![partial_item_element(), text!("loose")];
            let mut errors = Vec::new();
            let result = apply_wikidot_never_close_tail(
                &mut parser,
                &BLOCK_UL,
                0,
                false,
                false,
                quote_context_body,
                false,
                &mut outcome,
                &mut elements,
                &mut errors,
            );
            assert!(matches!(result, Ok(None)));
        }
    }

    #[test]
    fn never_close_alignment_tail_stamps_break() {
        let source = "[[/ul]]\n\n[[ul]]";
        let mut parser = leaked_parser(source);
        while parser.current().span_start() < 7
            && parser.current().token != Token::InputEnd
        {
            let _ = parser.step();
        }
        parser.push_body_end_boundary(&["<"], true);
        let mut outcome = never_close_outcome(7);
        let mut elements = vec![partial_item_element()];
        let mut errors = Vec::new();
        let result = apply_wikidot_never_close_tail(
            &mut parser,
            &BLOCK_UL,
            0,
            false,
            false,
            false,
            false,
            &mut outcome,
            &mut elements,
            &mut errors,
        );
        assert!(matches!(result, Ok(None)));
        assert!(matches!(
            &elements[0],
            Element::Partial(PartialElement::ListItem(ListItem::Elements {
                elements,
                ..
            })) if elements.iter().any(|el| matches!(el, Element::LineBreak))
        ));
    }

    #[test]
    fn post_list_blank_gap_shapes() {
        let parser = leaked_parser("abc");
        assert!(!post_list_blank_gap(&parser, 100));

        let mut parser = leaked_parser("a\n \n\nb");
        while parser.current().token != Token::LineBreak
            && parser.current().token != Token::InputEnd
        {
            parser.step().unwrap();
        }
        let list_end = parser.current().span_start();
        assert!(post_list_blank_gap(&parser, list_end));

        let mut parser = leaked_parser("a\nb");
        while parser.current().token != Token::LineBreak
            && parser.current().token != Token::InputEnd
        {
            parser.step().unwrap();
        }
        let list_end = parser.current().span_start();
        assert!(!post_list_blank_gap(&parser, list_end));
    }

    #[test]
    fn scored_table_tail_swallow_shape_gates() {
        let table_list = Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(vec![ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: Box::new(vec![Element::Table(Box::new(crate::tree::Table {
                    table_type: TableType::Simple,
                    attributes: AttributeMap::new(),
                    rows: Vec::new(),
                }))]),
            }]),
            wikidot_explicit_block: true,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        };
        let row_source = "|| x ||[[/ul]]";
        assert!(wikidot_scored_table_tail_swallows_page_tail(
            &table_list,
            "|| x ||[[/ul]]\n\ntail",
            0,
            row_source.len(),
            ListType::Bullet,
        ));
        assert!(!wikidot_scored_table_tail_swallows_page_tail(
            &Element::LineBreak,
            "|| x ||[[/ul]]\n\ntail",
            0,
            row_source.len(),
            ListType::Bullet,
        ));
        let sub_list = Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(vec![ListItem::SubList {
                element: Box::new(Element::LineBreak),
            }]),
            wikidot_explicit_block: true,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        };
        assert!(!wikidot_scored_table_tail_swallows_page_tail(
            &sub_list,
            "|| x ||[[/ul]]\n\ntail",
            0,
            row_source.len(),
            ListType::Bullet,
        ));
        assert!(!wikidot_scored_table_tail_swallows_page_tail(
            &table_list,
            "|| x ||[[/ul]]\n\ntail",
            0,
            row_source.len(),
            ListType::Generic,
        ));
        assert!(!wikidot_scored_table_tail_swallows_page_tail(
            &table_list,
            "abc",
            10,
            5,
            ListType::Bullet,
        ));
        assert!(!wikidot_scored_table_tail_swallows_page_tail(
            &table_list,
            "[[li]]x[[/li]]",
            0,
            14,
            ListType::Bullet,
        ));
        assert!(!wikidot_scored_table_tail_swallows_page_tail(
            &table_list,
            "|| x ||[[/ul]]\nzz\n",
            0,
            18,
            ListType::Bullet,
        ));
        assert!(!wikidot_scored_table_tail_swallows_page_tail(
            &table_list,
            "|| x ||[[/ul]]\n\n",
            0,
            row_source.len(),
            ListType::Bullet,
        ));
        assert!(!wikidot_scored_table_tail_swallows_page_tail(
            &table_list,
            "|| x ||[[/ul]]\ntail",
            0,
            row_source.len(),
            ListType::Bullet,
        ));
    }

    #[test]
    fn table_close_tail_line_end_shapes() {
        assert_eq!(
            wikidot_table_close_tail_line_end("[[/cell]][[/row]]", 0),
            Some(17)
        );
        assert_eq!(
            wikidot_table_close_tail_line_end("[[/hcell]][[/row]]", 0),
            Some(18)
        );
        assert_eq!(
            wikidot_table_close_tail_line_end("[[/CELL]] [[/ROW]]", 0),
            Some(18)
        );
        assert_eq!(
            wikidot_table_close_tail_line_end("  [[/cell]]\t[[/row]]  ", 0),
            Some(20)
        );
        assert_eq!(
            wikidot_table_close_tail_line_end("[[/cell]][[/row]]\n[[/table]]", 0),
            Some(17)
        );
        assert_eq!(
            wikidot_table_close_tail_line_end("abc [[/cell]][[/row]]", 4),
            Some(21)
        );
        assert_eq!(wikidot_table_close_tail_line_end("", 0), None);
        assert_eq!(wikidot_table_close_tail_line_end("[[/cell]]", 0), None);
        assert_eq!(wikidot_table_close_tail_line_end("[[/row]]", 0), None);
        assert_eq!(
            wikidot_table_close_tail_line_end("[[/row]][[/cell]]", 0),
            None
        );
        assert_eq!(
            wikidot_table_close_tail_line_end("[[/cell]]x[[/row]]", 0),
            None
        );
        assert_eq!(
            wikidot_table_close_tail_line_end("[[/cell]][[/row]] tail", 0),
            None
        );
    }

    #[test]
    fn list_items_have_blank_line_ignores_synthetic_deflist_inline_paragraph() {
        let mut synthetic =
            Container::new(ContainerType::Paragraph, Vec::new(), AttributeMap::new());
        synthetic.set_internal_flag(WikidotInternalFlags::DEFLIST_TAIL_INLINE_PARAGRAPH);
        assert!(!wikidot_list_items_have_blank_line(&[ListItem::Elements {
            elements: Box::new(vec![Element::Container(Box::new(synthetic))]),
            attributes: AttributeMap::new(),
        }]));

        let mut blank =
            Container::new(ContainerType::Paragraph, Vec::new(), AttributeMap::new());
        blank.set_internal_flag(WikidotInternalFlags::DEFLIST_TAIL_BLANK_PARAGRAPH);
        assert!(wikidot_list_items_have_blank_line(&[ListItem::Elements {
            elements: Box::new(vec![Element::Container(Box::new(blank))]),
            attributes: AttributeMap::new(),
        }]));
    }

    #[test]
    fn borrowed_closer_record_without_outer_guard_is_noop() {
        let parser = leaked_parser("x");
        wikidot_record_parent_borrowed_list_closer(&parser);
        let _guard = WikidotBorrowedListCloserGuard::push(&parser);
        wikidot_record_parent_borrowed_list_closer(&parser);
        assert!(!wikidot_take_borrowed_list_closer(&parser));
    }

    #[test]
    fn adjacent_blank_li_with_leading_empty_line_is_rejected() {
        assert!(!wikidot_after_list_is_adjacent_blank_li_explicit_list(
            "[[ul]]\n[[li]]\n\nmore[[/li]]"
        ));
    }

    #[test]
    fn literal_li_tail_rejects_unscored_reopened_li_close() {
        let mut items = vec![table_item()];
        assert!(!restore_wikidot_pipe_table_swallowed_literal_li_tail(
            &mut items,
            "|| a ||\n[[/li]]\n[[li]]x[[/LI]]\n[[/ul]]",
            false,
        ));
    }

    #[test]
    fn post_table_unclosed_list_tail_skips_blank_line() {
        let before = "[[table]][[ul]][[li]]a[[/table]]";
        let source: &'static str =
            Box::leak(format!("{before}[[ul]]\n\nx[[/ul]]").into_boxed_str());
        let mut parser = leaked_parser(source);
        let result =
            try_consume_wikidot_post_table_unclosed_list_tail(&mut parser, before.len());
        assert!(matches!(result, Some(Elements::Multiple(_))));
    }

    #[test]
    fn wrap_inline_line_drops_leading_break_before_literal_pair() {
        let mut segment = vec![
            plain_list(vec![ListItem::Elements {
                elements: Box::new(vec![Element::Text(Cow::Borrowed("a"))]),
                attributes: AttributeMap::new(),
            }]),
            Element::LineBreak,
            Element::Text(Cow::Borrowed("[[div]]x[[/div]]")),
        ];
        wrap_inline_line_after_list(
            &mut segment,
            PostListInlineWrapContext {
                formation_present: false,
                in_cell: false,
                doc_final: DocFinalSignals {
                    literal: true,
                    plain: false,
                },
                segment_is_last: true,
                terminated_at_cross_close: false,
                run_followed_by_blank: false,
                followed_by_loose_tail: false,
            },
        );
        assert_eq!(segment.len(), 2);
        assert!(matches!(&segment[1], Element::Text(t) if &**t == "[[div]]x[[/div]]"));
    }

    #[test]
    fn stamp_deflist_tail_blank_ignores_non_container() {
        let mut element = Element::LineBreak;
        stamp_wikidot_deflist_tail_blank(&mut element);
        assert!(matches!(element, Element::LineBreak));
    }

    #[test]
    fn never_close_tail_align_and_loose_item_edges() {
        let source = "\n\n\u{5b}\u{5b}ul\u{5d}\u{5d}\u{5b}\u{5b}/ul\u{5d}\u{5d}\u{5b}\u{5b}/=\u{5d}\u{5d}";
        let mut parser = leaked_parser(source);
        parser.push_body_end_boundary(&["="], true);
        parser.step().unwrap();
        let mut elements = vec![Element::Partial(PartialElement::ListItem(
            ListItem::Elements {
                elements: Box::new(vec![Element::Text(Cow::Borrowed("item"))]),
                attributes: AttributeMap::new(),
            },
        ))];
        let mut errors = Vec::new();
        let mut outcome = NeverCloseTailOutcome {
            unclosed: false,
            swallowed_break: false,
            had_tail: false,
            had_post_close_tail: false,
            absorbed_scored: false,
            close_upper_in_cell_blank: false,
            list_end: 0,
            fused_close: false,
            closer_line_marker: None,
        };
        let result = apply_wikidot_never_close_tail(
            &mut parser,
            &BLOCK_UL,
            0,
            false,
            false,
            false,
            false,
            &mut outcome,
            &mut elements,
            &mut errors,
        );
        assert!(result.is_ok());
        assert!(matches!(
            &elements[0],
            Element::Partial(PartialElement::ListItem(ListItem::Elements {
                elements,
                ..
            })) if elements.iter().any(|el| matches!(el, Element::LineBreak))
        ));

        let source = "\n\n\u{5b}\u{5b}ul\u{5d}\u{5d}\u{5b}\u{5b}/ul\u{5d}\u{5d}\u{5b}\u{5b}/=\u{5d}\u{5d}";
        let mut parser = leaked_parser(source);
        parser.push_body_end_boundary(&["="], true);
        parser.step().unwrap();
        let mut elements = vec![Element::Partial(PartialElement::ListItem(
            ListItem::SubList {
                element: Box::new(Element::Text(Cow::Borrowed("sub"))),
            },
        ))];
        let mut errors = Vec::new();
        let mut outcome = NeverCloseTailOutcome {
            unclosed: false,
            swallowed_break: false,
            had_tail: false,
            had_post_close_tail: false,
            absorbed_scored: false,
            close_upper_in_cell_blank: false,
            list_end: 0,
            fused_close: false,
            closer_line_marker: None,
        };
        let result = apply_wikidot_never_close_tail(
            &mut parser,
            &BLOCK_UL,
            0,
            false,
            false,
            false,
            false,
            &mut outcome,
            &mut elements,
            &mut errors,
        );
        assert!(result.is_ok());

        let source = "\u{5b}\u{5b}ul\u{5d}\u{5d}\u{5b}\u{5b}/ul\u{5d}\u{5d} \n  \n\u{5b}\u{5b}ul\u{5d}\u{5d}x\u{5b}\u{5b}/ul\u{5d}\u{5d}";
        let after_close = "\u{5b}\u{5b}ul\u{5d}\u{5d}\u{5b}\u{5b}/ul\u{5d}\u{5d}".len();
        let mut parser = leaked_parser(source);
        while parser.current().span_start() < after_close
            && parser.current().token != Token::InputEnd
        {
            parser.step().unwrap();
        }
        let mut elements = vec![
            Element::Partial(PartialElement::ListItem(ListItem::Elements {
                elements: Box::new(vec![Element::Text(Cow::Borrowed("item"))]),
                attributes: AttributeMap::new(),
            })),
            Element::Text(Cow::Borrowed("loose")),
        ];
        let mut errors = Vec::new();
        let mut outcome = NeverCloseTailOutcome {
            unclosed: false,
            swallowed_break: false,
            had_tail: false,
            had_post_close_tail: false,
            absorbed_scored: false,
            close_upper_in_cell_blank: false,
            list_end: after_close,
            fused_close: false,
            closer_line_marker: None,
        };
        let result = apply_wikidot_never_close_tail(
            &mut parser,
            &BLOCK_UL,
            0,
            false,
            false,
            false,
            false,
            &mut outcome,
            &mut elements,
            &mut errors,
        );
        assert!(result.is_ok());
        let loose = elements
            .iter()
            .position(|el| matches!(el, Element::Text(t) if &**t == "loose"))
            .unwrap();
        assert!(matches!(elements[loose + 1], Element::LineBreak));
    }

    #[test]
    fn maybe_push_swallowed_close_break_covers_all_branches() {
        let mut elements = vec![Element::Text(Cow::Borrowed("a"))];
        let mut swallowed = false;
        maybe_push_swallowed_close_break(
            &mut elements,
            &[Element::Text(Cow::Borrowed("b"))],
            false,
            &mut swallowed,
        );
        assert!(swallowed);
        assert_eq!(elements.len(), 1);

        swallowed = false;
        maybe_push_swallowed_close_break(
            &mut elements,
            &[Element::Text(Cow::Borrowed("b"))],
            true,
            &mut swallowed,
        );
        assert!(!swallowed);
        assert!(matches!(elements.last(), Some(Element::LineBreak)));

        let len_with_break = elements.len();
        maybe_push_swallowed_close_break(
            &mut elements,
            &[Element::Text(Cow::Borrowed("b"))],
            true,
            &mut swallowed,
        );
        assert_eq!(elements.len(), len_with_break);
    }

    #[test]
    fn never_close_tail_breaks_when_consume_exceeds_recursion_limit() {
        let source = "\n\n\u{5b}\u{5b}ul\u{5d}\u{5d}x\u{5b}\u{5b}/ul\u{5d}\u{5d}\u{5b}\u{5b}/=\u{5d}\u{5d}";
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new_with_recursion_limit_and_user_info(
            &tokenization,
            &page_info,
            &settings,
            0,
            &crate::render::SHARED_HANDLE,
        );
        parser.push_body_end_boundary(&["="], true);
        parser.step().unwrap();
        let mut elements = vec![partial_item_element()];
        let mut errors = Vec::new();
        let mut outcome = never_close_outcome(0);
        let result = apply_wikidot_never_close_tail(
            &mut parser,
            &BLOCK_UL,
            0,
            false,
            false,
            false,
            false,
            &mut outcome,
            &mut elements,
            &mut errors,
        );
        assert!(result.is_ok());
        assert!(!outcome.had_post_close_tail);
        assert_eq!(elements.len(), 1);
    }

    #[test]
    fn never_close_tail_breaks_on_zero_progress_consume_b51() {
        let source = "\n\n[[ul]]x[[/ul]][[/=]]";
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let base = crate::tokenize(source);
        let tokens = vec![
            crate::parsing::ExtractedToken::new(Token::InputStart, "", 0..0),
            crate::parsing::ExtractedToken::new(Token::ParagraphBreak, "\n\n", 0..2),
            crate::parsing::ExtractedToken::new(Token::Identifier, "", 2..2),
            crate::parsing::ExtractedToken::new(Token::LeftBlockEnd, "[[/", 2..5),
            crate::parsing::ExtractedToken::new(Token::Identifier, "=", 5..6),
            crate::parsing::ExtractedToken::new(Token::RightBlock, "]]", 6..8),
            crate::parsing::ExtractedToken::new(Token::InputEnd, "", 8..8),
        ];
        let tokenization = base.with_tokens(tokens);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.push_body_end_boundary(&["="], true);
        parser.step().unwrap();
        let mut elements = vec![partial_item_element()];
        let mut errors = Vec::new();
        let mut outcome = never_close_outcome(0);
        let result = apply_wikidot_never_close_tail(
            &mut parser,
            &BLOCK_UL,
            0,
            false,
            false,
            false,
            false,
            &mut outcome,
            &mut elements,
            &mut errors,
        );
        assert!(result.is_ok());
        assert!(!outcome.had_post_close_tail);
        assert_eq!(elements.len(), 2);
    }

    #[test]
    fn remaining_closers_stop_on_stalled_or_exhausted_scan() {
        let stalled = leaked_parser_with_tokens(
            "[[/ul]]",
            vec![
                tok(Token::LeftBlockEnd, "[[/", 0..3),
                tok(Token::Identifier, "ul", 3..5),
                tok(Token::RightBlock, "]]", 5..7),
                tok(Token::Identifier, "x", 0..1),
                tok(Token::InputEnd, "", 7..7),
            ],
        );
        assert_eq!(wikidot_remaining_list_closers_ahead(&stalled), 1);

        let exhausted =
            leaked_parser_with_tokens("x", vec![tok(Token::Identifier, "x", 0..1)]);
        assert_eq!(wikidot_remaining_list_closers_ahead(&exhausted), 0);

        let stuck_close = leaked_parser_with_tokens(
            "[[/ul]]",
            vec![
                tok(Token::LeftBlockEnd, "", 0..0),
                tok(Token::Identifier, "", 0..0),
                tok(Token::RightBlock, "", 0..0),
                tok(Token::InputEnd, "", 0..0),
            ],
        );
        assert_eq!(wikidot_remaining_list_closers_ahead(&stuck_close), 0);
    }

    #[test]
    fn split_helpers_cover_remaining_items_and_skips() {
        let nested = plain_list(Vec::new());
        let mut outer = explicit_list(vec![
            ListItem::SubList {
                element: Box::new(Element::LineBreak),
            },
            ListItem::Elements {
                elements: Box::new(vec![nested, Element::LineBreak]),
                attributes: AttributeMap::new(),
            },
            ListItem::Elements {
                elements: Box::new(vec![Element::Text(Cow::Borrowed("rest"))]),
                attributes: AttributeMap::new(),
            },
        ]);
        let tail = split_wikidot_never_close_nested_list(&mut outer).unwrap();
        assert!(matches!(tail.last(), Some(Element::List { .. })));

        let nested = plain_list(Vec::new());
        let mut no_break = explicit_list(vec![ListItem::Elements {
            elements: Box::new(vec![nested]),
            attributes: AttributeMap::new(),
        }]);
        let tail = split_wikidot_never_close_nested_list(&mut no_break).unwrap();
        assert!(matches!(tail.first(), Some(Element::List { .. })));

        let paragraph = Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::Text(Cow::Borrowed("p"))],
            AttributeMap::new(),
        )));
        let mut para_list = explicit_list(vec![
            ListItem::SubList {
                element: Box::new(Element::LineBreak),
            },
            ListItem::Elements {
                elements: Box::new(vec![
                    Element::Text(Cow::Borrowed("a")),
                    paragraph.clone(),
                ]),
                attributes: AttributeMap::new(),
            },
            ListItem::Elements {
                elements: Box::new(vec![Element::Text(Cow::Borrowed("b"))]),
                attributes: AttributeMap::new(),
            },
        ]);
        let split = split_wikidot_never_close_paragraph(&mut para_list, true).unwrap();
        assert!(split.iter().any(|el| matches!(el, Element::List { .. })));

        let mut unwrap_list = explicit_list(vec![
            ListItem::Elements {
                elements: Box::new(vec![
                    Element::Text(Cow::Borrowed("a")),
                    paragraph.clone(),
                ]),
                attributes: AttributeMap::new(),
            },
            ListItem::Elements {
                elements: Box::new(vec![Element::Text(Cow::Borrowed("b"))]),
                attributes: AttributeMap::new(),
            },
        ]);
        let unwrapped =
            split_wikidot_never_close_paragraph(&mut unwrap_list, false).unwrap();
        assert!(
            unwrapped
                .iter()
                .any(|el| matches!(el, Element::Text(text) if &**text == "p"))
        );

        let mut last_only = explicit_list(vec![
            ListItem::Elements {
                elements: Box::new(vec![Element::Text(Cow::Borrowed("a"))]),
                attributes: AttributeMap::new(),
            },
            ListItem::Elements {
                elements: Box::new(vec![paragraph]),
                attributes: AttributeMap::new(),
            },
        ]);
        assert_eq!(
            split_wikidot_never_close_paragraph(&mut last_only, false),
            None
        );

        let mut no_para = explicit_list(vec![ListItem::Elements {
            elements: Box::new(vec![Element::Text(Cow::Borrowed("x"))]),
            attributes: AttributeMap::new(),
        }]);
        assert_eq!(split_wikidot_upper_cell_blank_paragraph(&mut no_para), None);
    }

    #[test]
    fn tail_lead_space_and_blank_gap_end_without_sentinel() {
        let spaced = leaked_parser_with_tokens(
            " x",
            vec![
                tok(Token::Whitespace, " ", 0..1),
                tok(Token::Identifier, "x", 1..2),
            ],
        );
        assert!(wikidot_tail_lead_space(&spaced));

        let exhausted =
            leaked_parser_with_tokens(" ", vec![tok(Token::Whitespace, " ", 0..1)]);
        assert!(!wikidot_tail_lead_space(&exhausted));

        let broken = leaked_parser_with_tokens(
            "\nx",
            vec![
                tok(Token::LineBreak, "\n", 0..1),
                tok(Token::Identifier, "x", 1..2),
            ],
        );
        assert!(!wikidot_tail_lead_space(&broken));

        let gap = leaked_parser_with_tokens(
            "\n\nx",
            vec![
                tok(Token::LineBreak, "\n", 0..1),
                tok(Token::ParagraphBreak, "\n", 1..2),
                tok(Token::Identifier, "x", 2..3),
            ],
        );
        assert!(post_list_blank_gap(&gap, 0));

        let whitespace_only =
            leaked_parser_with_tokens(" ", vec![tok(Token::Whitespace, " ", 0..1)]);
        assert!(!post_list_blank_gap(&whitespace_only, 0));
    }

    #[test]
    fn literal_div_note_pair_rejects_incomplete_shapes() {
        assert!(!line_is_single_literal_div_note_pair("plain"));
        assert!(!line_is_single_literal_div_note_pair("[[div"));
        assert!(!line_is_single_literal_div_note_pair("[[span]]x[[/span]]"));
        assert!(!line_is_single_literal_div_note_pair("[[[div]]x[[/div]]"));
        assert!(!line_is_single_literal_div_note_pair("[[div]]x"));
        assert!(!line_is_single_literal_div_note_pair(
            "[[div]] [[x]] [[/div]]"
        ));
        assert!(!line_is_single_literal_div_note_pair("[[div]]x[[/div]] y"));
        assert!(line_is_single_literal_div_note_pair("[[note]]x[[/note]]"));
        assert!(line_is_single_literal_div_note_pair("[[div]][[/div]]"));
    }

    #[test]
    fn post_table_and_never_close_stop_when_tokens_exhaust() {
        let before = "[[table]][[ul]][[li]]a[[/table]]";
        let source: &'static str =
            Box::leak(format!("{before}[[ul]]text[[/ul]]").into_boxed_str());
        let mut tokens = crate::tokenize(source).tokens().to_vec();
        tokens.pop();
        let mut parser = leaked_parser_with_tokens(source, tokens);
        let result =
            try_consume_wikidot_post_table_unclosed_list_tail(&mut parser, before.len());
        assert!(result.is_some());

        let source = "[[/ul]]\n\n[[ul]]";
        let mut tokens = crate::tokenize(source).tokens().to_vec();
        let break_at = tokens
            .iter()
            .position(|token| token.token == Token::ParagraphBreak)
            .expect("blank line after closer");
        tokens.truncate(break_at + 1);
        let mut parser = leaked_parser_with_tokens(source, tokens);
        while parser.current().span_start() < 7 {
            parser.step().unwrap();
        }
        parser.push_body_end_boundary(&["<"], true);
        let mut outcome = never_close_outcome(7);
        let mut elements = vec![partial_item_element()];
        let mut errors = Vec::new();
        let result = apply_wikidot_never_close_tail(
            &mut parser,
            &BLOCK_UL,
            0,
            false,
            false,
            false,
            false,
            &mut outcome,
            &mut elements,
            &mut errors,
        );
        assert!(result.is_ok());
    }

    #[test]
    fn crossed_table_and_blockquote_cover_success_shapes() {
        let items = vec![table_item()];
        let source = "[[ul]][[table]]x[[/ul]][[/table]]";
        assert!(wikidot_explicit_list_crossed_explicit_table_impl(
            source,
            0,
            source.len(),
            ListType::Bullet,
            &items,
        ));

        let mut quote_items = vec![ListItem::Elements {
            elements: Box::new(vec![Element::Container(Box::new(Container::new(
                ContainerType::Blockquote,
                vec![plain_list(vec![ListItem::Elements {
                    elements: Box::new(vec![Element::Text(Cow::Borrowed("q"))]),
                    attributes: AttributeMap::new(),
                }])],
                AttributeMap::new(),
            )))]),
            attributes: AttributeMap::new(),
        }];
        assert!(wikidot_explicit_ul_closed_inside_blockquote(
            "[[ul]]\n> [[/ul]]",
            0,
            16,
            ListType::Bullet,
            &mut quote_items,
        ));
    }
}
