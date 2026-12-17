/*
 * parsing/rule/impls/block/blocks/div/empty_inline.rs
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

use super::{BLOCK_DIV, wikidot_div_body_end_ahead, wikidot_div_head_attributes};
use crate::parsing::rule::impls::block::Arguments;
use crate::parsing::wikidot_scan::SourceCursor;
use crate::parsing::wikidot_visibility::wikidot_element_has_no_visible_output;
use crate::parsing::{Parser, Token};
use crate::tree::{Container, ContainerType, Element};

pub(super) fn try_parse_wikidot_nested_empty_inline_div<'r, 't>(
    parser: &mut Parser<'r, 't>,
    arguments: &mut Arguments<'t>,
    opener_start: usize,
) -> Option<Element<'t>>
where
    'r: 't,
{
    if !parser
        .wikidot_block_pair_at_head_byte(opener_start)
        .is_some_and(|pair| {
            !pair.exhibited && pair.closer_byte == parser.current().span.start
        })
    {
        return None;
    }
    let mut close = parser.clone();
    if !close
        .get_end_block()
        .is_ok_and(|name| name.eq_ignore_ascii_case("div"))
    {
        return None;
    }
    let mut after = close.clone();
    let _ = after.get_optional_space();
    if !matches!(
        after.current().token,
        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
    ) || !wikidot_div_body_end_ahead(&close, &BLOCK_DIV)
    {
        return None;
    }
    parser.update(&close);
    let mut attributes = wikidot_div_head_attributes(parser, arguments);
    arguments.insert_explicit_empty_marker(&mut attributes);
    Some(Element::Container(Container::new(
        ContainerType::Div,
        Vec::new(),
        attributes,
    )))
}

fn wikidot_parse_standalone_empty_inline_at(
    line: &str,
    pos: usize,
) -> Option<(usize, bool)> {
    let rest = line.get(pos..)?;
    let cursor = SourceCursor::new(line, pos)?;
    if cursor.starts_with_ci("@<>@") {
        return Some((pos + 4, false));
    }
    if cursor.starts_with_ci("@@@@") {
        return Some((pos + 4, false));
    }
    let close_tag = if cursor.starts_with_ci("[[span")
        && matches!(rest.as_bytes().get(6), Some(b']' | b' ' | b'\t' | b'_'))
    {
        "[[/span]]"
    } else if cursor.starts_with_ci("[[size")
        && matches!(rest.as_bytes().get(6), Some(b']' | b' ' | b'\t'))
    {
        "[[/size]]"
    } else {
        return None;
    };
    let open_end = rest.find("]]")? + 2;
    // The body may hold nested empty-inline units (refcorr351 h07): scan
    // units and spaces until the matching close tag.
    let mut next = pos + open_end;
    let mut internal_ws = false;
    loop {
        let inner = SourceCursor::new(line, next)?;
        if inner.starts_with_ci(close_tag) {
            return Some((next + close_tag.len(), internal_ws));
        }
        let mut ws_cursor = SourceCursor::new(line, next)?;
        if ws_cursor.skip_inline_ws() > 0 {
            internal_ws = true;
            next = ws_cursor.pos();
            continue;
        }
        let (unit_end, unit_ws) = wikidot_parse_standalone_empty_inline_at(line, next)?;
        internal_ws |= unit_ws;
        next = unit_end;
    }
}

fn wikidot_line_has_spaced_empty_inlines(line: &str) -> bool {
    let mut cursor = SourceCursor::from_start(line);
    cursor.skip_inline_ws();
    if cursor.is_eof() {
        return false;
    }
    let mut count = 0usize;
    let mut saw_space_between = false;
    let mut last_had_internal_ws = false;
    while !cursor.is_eof() {
        let Some((next, internal_ws)) =
            wikidot_parse_standalone_empty_inline_at(line, cursor.pos())
        else {
            return false;
        };
        count += 1;
        last_had_internal_ws = internal_ws;
        let Some(mut next_cursor) = SourceCursor::new(line, next) else {
            return false;
        };
        if next_cursor.skip_inline_ws() > 0 && !next_cursor.is_eof() {
            saw_space_between = true;
        }
        cursor = next_cursor;
    }
    // REFCORR351 (live captures h01): two or more empty inlines keep the
    // paragraph when a space sits between them or inside the last one; a
    // space inside an earlier unit alone does not (h01 segment 3).
    count >= 2 && (saw_space_between || last_had_internal_ws)
}

pub(super) fn wikidot_div_preserves_spaced_empty_inline_paragraph(
    raw_body: &str,
) -> bool {
    let mut saw_any_non_blank = false;
    for raw_line in raw_body.lines() {
        let line = raw_line.trim_end_matches('\r');
        if line.bytes().all(|b| matches!(b, b' ' | b'\t')) {
            continue;
        }
        saw_any_non_blank = true;
        if !wikidot_line_has_spaced_empty_inlines(line) {
            return false;
        }
    }
    saw_any_non_blank
}

pub(super) fn wikidot_is_control_only_empty_paragraph(element: &Element<'_>) -> bool {
    let Element::Container(container) = element else {
        return false;
    };
    if container.ctype() != ContainerType::Paragraph {
        return false;
    }
    let attrs = container.attributes().get();
    attrs.len() == 1
        && attrs.contains_key(crate::tree::WIKIDOT_CONTROL_ONLY_PARAGRAPH_MARKER)
        && container
            .elements()
            .iter()
            .all(wikidot_element_has_no_visible_output)
}

pub(super) fn wikidot_div_swallowed_inline_closer_prefix(raw_body: &str) -> Option<&str> {
    let trimmed_end = raw_body.trim_end_matches([' ', '\t', '\r', '\n']);
    let open_rel = SourceCursor::from_start(trimmed_end).find_ci("[[div")?;
    let after_open = trimmed_end.get(open_rel + 5..)?;
    if !after_open
        .as_bytes()
        .first()
        .is_some_and(|b| matches!(b, b' ' | b'\t'))
    {
        return None;
    }
    if !after_open.ends_with("]]") {
        return None;
    }
    let tail = after_open.strip_suffix("]]")?;
    let close_rel = SourceCursor::from_start(tail).find_ci("[[/div]]")?;
    // Must swallow `[[/div]]` before any `]]` (unclosed nested opener prefix)
    // and carry no `="` attribute pair so Pass 2 vanishes the swallowed div.
    if tail[..close_rel].contains("]]") || tail.contains("=\"") {
        return None;
    }
    // Must end with a newline before the outer `[[/div]]`.
    let after_close_brackets = raw_body.get(open_rel + 5 + after_open.len()..)?;
    if !after_close_brackets.contains('\n') {
        return None;
    }
    Some(raw_body[..open_rel].trim_end_matches([' ', '\t']))
}
