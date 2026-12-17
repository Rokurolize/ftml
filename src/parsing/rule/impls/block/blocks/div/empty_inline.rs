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
