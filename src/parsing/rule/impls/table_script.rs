/*
 * parsing/rule/impls/table_script.rs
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

use super::prelude::*;
use crate::parsing::collect::is_table_column_token;
use crate::tree::{AttributeMap, Container};

pub(super) struct CellCrossingScript<'t> {
    pub(super) element: Element<'t>,
    pub(super) closer: Token,
    pub(super) errors: Vec<ParseError>,
}

pub(super) fn try_consume_cell_crossing_script<'r, 't>(
    parser: &mut Parser<'r, 't>,
    searched_until: &mut usize,
) -> Result<Option<CellCrossingScript<'t>>, ParseError> {
    let delimiter = match parser.current_slice().as_bytes() {
        [b',', b',', ..] => b',',
        [b'^', b'^', ..] => b'^',
        _ => return Ok(None),
    };
    let source = parser.full_text().inner();
    let open = parser.current().span_start();
    if open < *searched_until || !script_crosses_cell(source, open, searched_until) {
        return Ok(None);
    }

    let body_start = open + 2;
    let mut body = Vec::new();
    let mut errors = Vec::new();
    let mut paragraph_break = false;
    let opener_end = parser.current().span_end();
    parser.step()?;
    if opener_end > body_start {
        body.push(text!(&source[body_start..opener_end]));
    }
    loop {
        let (token, next) = parser.next_two_tokens();
        if cell_ends_at(token)
            || (token == Token::Whitespace && next.is_none_or(cell_ends_at))
        {
            break;
        }
        body.extend(consume(parser)?.chain(&mut errors, &mut paragraph_break));
    }

    let (ctype, closer) = if delimiter == b',' {
        (ContainerType::Subscript, Token::Subscript)
    } else {
        (ContainerType::Superscript, Token::Superscript)
    };
    Ok(Some(CellCrossingScript {
        element: Element::Container(Box::new(Container::new(
            ctype,
            body,
            AttributeMap::new(),
        ))),
        closer,
        errors,
    }))
}

fn cell_ends_at(token: Token) -> bool {
    is_table_column_token(token)
        || matches!(
            token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        )
}

fn script_crosses_cell(source: &str, open: usize, searched_until: &mut usize) -> bool {
    let bytes = source.as_bytes();
    let delimiter = bytes[open];
    let run_length = |start: usize| {
        bytes[start..]
            .iter()
            .take_while(|&&byte| byte == delimiter)
            .count()
    };
    let opener_run = run_length(open);
    if opener_run > 3
        || bytes
            .get(open + 2)
            .is_none_or(|byte| matches!(byte, b' ' | b'\t' | b'\n'))
    {
        return false;
    }

    let mut crossed = false;
    let mut after_space = false;
    let mut index = open + opener_run;
    while index < bytes.len() {
        match bytes[index] {
            b'|' if bytes.get(index + 1) == Some(&b'|') => {
                crossed = true;
                after_space = false;
                index += 2;
            }
            b'\n' if bytes[index..].starts_with(b"\n||") => index += 1,
            b'\n' | b'@' | b'`' | b'[' => break,
            byte if byte == delimiter => {
                let run = run_length(index);
                if run >= 2 + usize::from(after_space) {
                    return crossed && (opener_run == 3 || run >= 3);
                }
                after_space = false;
                index += run;
            }
            byte => {
                after_space = matches!(byte, b' ' | b'\t');
                index += 1;
            }
        }
    }
    *searched_until = index;
    false
}
