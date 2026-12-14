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
use crate::parsing::wikidot_block_shapes::find_ascii_case_insensitive;
use crate::parsing::{Parser, Token};
use crate::tree::{Container, ContainerType, Element, PartialElement};

#[inline(never)]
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

#[inline(never)]
fn wikidot_parse_standalone_empty_inline_at(line: &str, pos: usize) -> Option<usize> {
    let rest = line.get(pos..)?;
    if rest.starts_with("@<>@") {
        return Some(pos + 4);
    }
    if !rest.starts_with("[[") {
        return None;
    }
    let (tag, close_tag) = if rest
        .get(2..6)
        .is_some_and(|s| s.eq_ignore_ascii_case("span"))
        && matches!(rest.as_bytes().get(6), Some(b']' | b' ' | b'\t' | b'_'))
    {
        ("span", "[[/span]]")
    } else if rest
        .get(2..6)
        .is_some_and(|s| s.eq_ignore_ascii_case("size"))
        && matches!(rest.as_bytes().get(6), Some(b']' | b' ' | b'\t'))
    {
        ("size", "[[/size]]")
    } else {
        return None;
    };
    let _ = tag;
    let open_end = rest.find("]]")? + 2;
    let after_open = rest.get(open_end..)?;
    let close_rel = find_ascii_case_insensitive(after_open, close_tag)?;
    if !after_open[..close_rel]
        .bytes()
        .all(|b| matches!(b, b' ' | b'\t'))
    {
        return None;
    }
    Some(pos + open_end + close_rel + close_tag.len())
}

#[inline(never)]
fn wikidot_line_has_spaced_empty_inlines(line: &str) -> bool {
    let bytes = line.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t') {
        pos += 1;
    }
    if pos >= bytes.len() {
        return false;
    }
    let mut count = 0usize;
    let mut saw_space_between = false;
    while pos < bytes.len() {
        let Some(next) = wikidot_parse_standalone_empty_inline_at(line, pos) else {
            return false;
        };
        count += 1;
        pos = next;
        let ws_start = pos;
        while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t') {
            pos += 1;
        }
        if pos < bytes.len() && pos > ws_start {
            saw_space_between = true;
        }
    }
    count >= 2 && saw_space_between
}

#[inline(never)]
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

#[inline(never)]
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

#[inline(never)]
pub(super) fn wikidot_element_has_no_visible_output(element: &Element<'_>) -> bool {
    match element {
        Element::Text(text) => text
            .bytes()
            .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n')),
        Element::Raw(raw) => raw.is_empty(),
        Element::Delayed(delayed) => delayed.is_discarded_control_boundary(),
        Element::Partial(
            PartialElement::InlineSpanOpen(..)
            | PartialElement::InlineSpanClose(_)
            | PartialElement::InlineSizeOpen(..)
            | PartialElement::InlineSizeClose(_)
            | PartialElement::WikidotEmptyInlineOwner,
        ) => true,
        Element::Container(container)
            if matches!(
                container.ctype(),
                ContainerType::Paragraph | ContainerType::Span | ContainerType::Size
            ) =>
        {
            container
                .elements()
                .iter()
                .all(wikidot_element_has_no_visible_output)
        }
        _ => false,
    }
}

#[inline(never)]
pub(super) fn wikidot_div_swallowed_inline_closer_prefix(raw_body: &str) -> Option<&str> {
    let trimmed_end = raw_body.trim_end_matches([' ', '\t', '\r', '\n']);
    let open_rel = find_ascii_case_insensitive(trimmed_end, "[[div")?;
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
    let tail = &after_open[..after_open.len() - 2];
    let close_rel = find_ascii_case_insensitive(tail, "[[/div]]")?;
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
