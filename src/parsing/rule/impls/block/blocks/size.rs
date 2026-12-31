/*
 * parsing/rule/impls/block/blocks/size.rs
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
use crate::parsing::ParagraphSplitKind;
use crate::tree::AttributeMap;
use crate::tree::PartialElement;
use std::borrow::Cow;
use std::collections::HashMap;

pub const BLOCK_SIZE: BlockRule = BlockRule {
    kind: BlockKind::Size,
    name: "block-size",
    accepts_names: &["size"],
    accepts_star: false,
    accepts_score: false,
    accepts_newlines_outside_body: false,
    parse_fn,
};

fn parse_size_argument<'r, 't>(
    parser: &Parser<'r, 't>,
    value: Option<Cow<'t, str>>,
) -> Result<String, ParseError> {
    match value.as_deref() {
        Some(size)
            if parser.settings().layout.legacy()
                && wikidot_size_value(size).is_none() =>
        {
            Err(parser.make_err(ParseErrorKind::BlockMalformedArguments))
        }
        Some(size) if parser.settings().layout.legacy() => {
            Ok(format!("font-size:{};", wikidot_size_value(size).unwrap()))
        }
        Some(size) => Ok(format!("font-size: {};", safe_size_value(size))),
        None => Err(parser.make_err(ParseErrorKind::BlockMissingArguments)),
    }
}

fn wikidot_size_value(size: &str) -> Option<&str> {
    let size = size.trim_matches(wikidot_size_whitespace_char);
    if matches!(
        size,
        "xx-small"
            | "x-small"
            | "small"
            | "medium"
            | "large"
            | "x-large"
            | "xx-large"
            | "smaller"
            | "larger"
    ) {
        return Some(size);
    }
    for suffix in ["%", "px", "em"] {
        if let Some(number) = size.strip_suffix(suffix)
            && !number.is_empty()
            && number.len() <= 5
            && number
                .bytes()
                .all(|byte| byte.is_ascii_digit() || byte == b'.')
        {
            return Some(size);
        }
    }
    None
}

fn safe_size_value(size: &str) -> &str {
    let size = size.trim();
    if !size.is_empty() && crate::parsing::rule::impls::color::is_safe_color(size) {
        size
    } else {
        "inherit"
    }
}

fn wikidot_ascii_case_eq(bytes: &[u8], start: usize, text: &[u8]) -> bool {
    bytes
        .get(start..start + text.len())
        .is_some_and(|slice| slice.eq_ignore_ascii_case(text))
}

fn wikidot_size_whitespace(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

fn wikidot_size_whitespace_char(character: char) -> bool {
    matches!(
        character,
        ' ' | '\t' | '\n' | '\r' | '\u{000b}' | '\u{000c}' | '\0'
    )
}

fn wikidot_size_closer_at(source: &str, start: usize) -> Option<usize> {
    wikidot_ascii_case_eq(source.as_bytes(), start, b"[[/size]]").then_some(start + 9)
}

fn wikidot_size_aligned_image_line(line: &str) -> bool {
    let Some(rest) = line.strip_prefix("[[") else {
        return false;
    };
    let rest = rest
        .strip_prefix('f')
        .or_else(|| rest.strip_prefix('F'))
        .unwrap_or(rest);
    let Some(rest) = rest
        .strip_prefix('=')
        .or_else(|| rest.strip_prefix('<'))
        .or_else(|| rest.strip_prefix('>'))
    else {
        return false;
    };
    rest.len() > 5
        && rest.as_bytes()[..5].eq_ignore_ascii_case(b"image")
        && rest.as_bytes()[5].is_ascii_whitespace()
}

fn wikidot_size_horiz_line(line: &str) -> bool {
    let trimmed = line.trim_end_matches([' ', '\t']);
    trimmed.len() >= 4 && trimmed.bytes().all(|byte| byte == b'-')
}

fn wikidot_size_blockquote_line(line: &str) -> bool {
    let rest = line.trim_start_matches('>');
    rest.len() < line.len() && (rest.is_empty() || rest.starts_with(' '))
}

fn wikidot_size_block_boundary_line(line: &str) -> bool {
    line.starts_with("= ")
        || wikidot_size_horiz_line(line)
        || wikidot_size_blockquote_line(line)
        || wikidot_size_aligned_image_line(line)
}

fn wikidot_size_empty_raw_units(body: &str) -> Option<usize> {
    if !body.contains("@@") {
        return None;
    }
    let lines: Vec<&str> = body
        .split('\n')
        .map(|line| line.trim_end_matches('\r'))
        .collect();
    let mut seen_visible = false;
    let mut empty_raw_after_visible = false;
    let mut visible_after_empty_raw = false;
    let mut units_seen = 0usize;
    let mut in_para = false;
    let mut idx = 0usize;
    while idx < lines.len() {
        let line = lines[idx];
        let empty_raw_step = if line == "@@@@" {
            Some(1usize)
        } else if line == "@@" && lines.get(idx + 1) == Some(&"@@") {
            Some(2usize)
        } else {
            None
        };
        if let Some(step) = empty_raw_step {
            if seen_visible {
                let mut next = idx + step;
                while next < lines.len() && lines[next].trim().is_empty() {
                    next += 1;
                }
                if next < lines.len() && wikidot_size_block_boundary_line(lines[next]) {
                    return (units_seen > 0).then_some(units_seen);
                }
                empty_raw_after_visible = true;
            }
            idx += step;
            continue;
        }
        if empty_raw_after_visible {
            if line.trim().is_empty() && visible_after_empty_raw {
                return (units_seen > 0).then_some(units_seen);
            }
            if wikidot_size_block_boundary_line(line) {
                return (units_seen > 0).then_some(units_seen);
            }
        }
        if line.trim().is_empty() {
            in_para = false;
        } else if wikidot_size_aligned_image_line(line) {
            in_para = false;
            units_seen += 1;
            visible_after_empty_raw |= empty_raw_after_visible;
            seen_visible = true;
        } else if line.starts_with("= ")
            || wikidot_size_horiz_line(line)
            || wikidot_size_blockquote_line(line)
        {
            in_para = false;
        } else {
            if !in_para {
                units_seen += 1;
                in_para = true;
            }
            visible_after_empty_raw |= empty_raw_after_visible;
            seen_visible = true;
        }
        idx += 1;
    }
    None
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct WikidotSizeOpenerScan {
    block_end: Option<usize>,
    shadow_status: WikidotSizeShadowStatus,
    demoted: bool,
    valid: bool,
    has_later_closer: bool,
}

impl WikidotSizeOpenerScan {
    pub(crate) fn block_end(self) -> Option<usize> {
        self.block_end
    }

    fn shadow_status(self) -> WikidotSizeShadowStatus {
        self.shadow_status
    }

    pub(crate) fn demoted(self) -> bool {
        self.demoted
    }

    pub(crate) fn valid(self) -> bool {
        self.valid
    }

    fn has_later_closer(self) -> bool {
        self.has_later_closer
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WikidotSizeShadowStatus {
    OutsideInvalid,
    InsideOperative,
    InsideDemoted,
}

#[derive(Debug, Default)]
pub(crate) struct WikidotSizeScan {
    openers: HashMap<usize, WikidotSizeOpenerScan>,
}

impl WikidotSizeScan {
    pub(crate) fn compute(source: &str) -> Self {
        let bytes = source.as_bytes();
        let mut bracket_positions = Vec::new();
        let mut right_brackets = Vec::new();
        for (index, byte) in bytes.iter().enumerate() {
            crate::work::record_work(1);
            if *byte == b']' {
                right_brackets.push(index);
            }
            if *byte == b'[' && bytes.get(index + 1) == Some(&b'[') {
                bracket_positions.push(index);
            }
        }

        #[derive(Clone, Copy)]
        enum TokenKind {
            Opener { body_start: usize, valid: bool },
            Closer,
            Other,
        }

        struct ScanToken {
            start: usize,
            kind: TokenKind,
        }

        let mut raw_ranges: Vec<std::ops::Range<usize>> = Vec::new();
        if source.contains('@') {
            raw_ranges.extend(
                crate::wikidot_raw_escape::raw_escapes(source)
                    .into_iter()
                    .map(|escape| escape.start..escape.end),
            );
        }
        if source.contains("``") {
            raw_ranges.extend(
                crate::wikidot_raw_escape::rawold_escapes(source)
                    .into_iter()
                    .map(|escape| escape.start..escape.end),
            );
        }
        raw_ranges.sort_unstable_by_key(|range| range.start);
        crate::work::record_work(raw_ranges.len());

        let mut tokens = Vec::with_capacity(bracket_positions.len());
        let mut right_index = 0usize;
        let mut raw_index = 0usize;
        for start in bracket_positions {
            crate::work::record_work(1);
            while raw_ranges
                .get(raw_index)
                .is_some_and(|range| range.end <= start)
            {
                crate::work::record_work(1);
                raw_index += 1;
            }
            if raw_ranges
                .get(raw_index)
                .is_some_and(|range| range.start <= start)
            {
                tokens.push(ScanToken {
                    start,
                    kind: TokenKind::Other,
                });
                continue;
            }
            let mut kind = TokenKind::Other;
            if wikidot_size_closer_at(source, start).is_some() {
                kind = TokenKind::Closer;
            } else if wikidot_ascii_case_eq(bytes, start, b"[[size")
                && bytes
                    .get(start + 6)
                    .is_some_and(|byte| wikidot_size_whitespace(*byte))
            {
                while right_brackets
                    .get(right_index)
                    .is_some_and(|position| *position <= start + 6)
                {
                    crate::work::record_work(1);
                    right_index += 1;
                }
                if let Some(first_right) = right_brackets.get(right_index).copied() {
                    let argument_start = start + 7;
                    if first_right > argument_start
                        && bytes.get(first_right + 1) == Some(&b']')
                    {
                        let argument = &source[argument_start..first_right];
                        kind = TokenKind::Opener {
                            body_start: first_right + 2,
                            valid: wikidot_size_value(argument).is_some(),
                        };
                    }
                }
            }
            tokens.push(ScanToken { start, kind });
        }

        fn bracket_index_at_or_after(positions: &[usize], position: usize) -> usize {
            crate::work::record_work(usize::BITS as usize + 1);
            positions.partition_point(|start| *start < position)
        }

        let has_invalid = tokens
            .iter()
            .any(|token| matches!(token.kind, TokenKind::Opener { valid: false, .. }));
        let mut demoted = vec![false; tokens.len()];
        if !has_invalid {
            let mut closers_after = vec![0usize; tokens.len() + 1];
            for index in (0..tokens.len()).rev() {
                crate::work::record_work(1);
                let closer = matches!(tokens[index].kind, TokenKind::Closer);
                closers_after[index] = closers_after[index + 1] + usize::from(closer);
            }
            let mut open = 0usize;
            for (index, token) in tokens.iter().enumerate() {
                crate::work::record_work(1);
                match token.kind {
                    TokenKind::Opener { .. } => {
                        let remaining = closers_after[index + 1];
                        if remaining > open {
                            open += 1;
                        } else if remaining > 0 {
                            demoted[index] = true;
                        }
                    }
                    TokenKind::Closer => {
                        open = open.saturating_sub(1);
                    }
                    TokenKind::Other => {}
                }
            }
        }

        let positions: Vec<usize> = tokens.iter().map(|token| token.start).collect();
        let token_count = tokens.len();
        let mut body_scan_end: Vec<Option<usize>> = vec![None; token_count + 1];
        let mut block_end_by_index = vec![None; token_count];
        for index in (0..token_count).rev() {
            crate::work::record_work(1);
            let token = &tokens[index];
            let scan = match token.kind {
                TokenKind::Closer => Some(token.start + 9),
                TokenKind::Other => body_scan_end[index + 1],
                TokenKind::Opener { body_start, .. } => {
                    let mut scan = body_scan_end[index + 1];
                    let body_index = bracket_index_at_or_after(&positions, body_start);
                    if let Some(block_end) = body_scan_end[body_index] {
                        block_end_by_index[index] = Some(block_end);
                        let rest_index = bracket_index_at_or_after(&positions, block_end);
                        if let Some(rest_end) = body_scan_end[rest_index] {
                            scan = Some(rest_end);
                        }
                    }
                    scan
                }
            };
            body_scan_end[index] = scan;
        }

        let last_closer_start = tokens.iter().rev().find_map(|token| {
            matches!(token.kind, TokenKind::Closer).then_some(token.start)
        });
        let mut openers = HashMap::new();
        let mut active_invalid = Vec::new();
        for (index, token) in tokens.iter().enumerate() {
            let TokenKind::Opener { valid, .. } = token.kind else {
                continue;
            };
            crate::work::record_work(1);
            while active_invalid.last().is_some_and(|end| *end <= token.start) {
                crate::work::record_work(1);
                active_invalid.pop();
            }
            let target_end = block_end_by_index[index];
            let shadow_status = match active_invalid.last().copied() {
                None => WikidotSizeShadowStatus::OutsideInvalid,
                Some(container_end)
                    if target_end.is_some_and(|end| end < container_end) =>
                {
                    WikidotSizeShadowStatus::InsideOperative
                }
                Some(_) => WikidotSizeShadowStatus::InsideDemoted,
            };
            openers.insert(
                token.start,
                WikidotSizeOpenerScan {
                    block_end: target_end,
                    shadow_status,
                    demoted: demoted[index],
                    valid,
                    has_later_closer: target_end
                        .zip(last_closer_start)
                        .is_some_and(|(end, last)| end <= last),
                },
            );
            if !valid && let Some(end) = target_end {
                crate::work::record_work(1);
                active_invalid.push(end);
            }
        }

        WikidotSizeScan { openers }
    }

    pub(crate) fn opener(&self, start: usize) -> WikidotSizeOpenerScan {
        self.openers
            .get(&start)
            .copied()
            .unwrap_or(WikidotSizeOpenerScan {
                block_end: None,
                shadow_status: WikidotSizeShadowStatus::OutsideInvalid,
                demoted: false,
                valid: false,
                has_later_closer: false,
            })
    }
}

fn wikidot_size_closer_in_table_row_suffix(
    source: &str,
    closer_start: usize,
    closer_end: usize,
) -> Option<usize> {
    let line_start = source[..closer_start]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let line_end = source[closer_end..]
        .find('\n')
        .map_or(source.len(), |offset| closer_end + offset);
    let before = &source[line_start..closer_start];
    let after = &source[closer_end..line_end];
    let trimmed = before.trim_start_matches([' ', '\t']);
    if trimmed.starts_with("||")
        && trimmed.matches("||").count() >= 2
        && !after.contains("||")
    {
        Some(line_start)
    } else {
        None
    }
}

fn wikidot_shadow_head_elements<'t>(head: &str) -> Vec<Element<'t>> {
    let mut ranges: Vec<std::ops::Range<usize>> = Vec::new();
    if head.contains('@') {
        ranges.extend(
            crate::wikidot_raw_escape::raw_escapes(head)
                .into_iter()
                .map(|escape| escape.start..escape.end),
        );
    }
    if head.contains("``") {
        ranges.extend(
            crate::wikidot_raw_escape::rawold_escapes(head)
                .into_iter()
                .map(|escape| escape.start..escape.end),
        );
    }
    ranges.sort_unstable_by_key(|range| range.start);
    let mut elements = Vec::new();
    let mut cursor = 0;
    fn collapse_horizontal_spaces(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut in_space = false;
        for ch in text.chars() {
            if matches!(ch, ' ' | '\t') {
                if !in_space {
                    out.push(' ');
                    in_space = true;
                }
            } else {
                out.push(ch);
                in_space = false;
            }
        }
        out
    }

    fn push_shadow_text<'t>(elements: &mut Vec<Element<'t>>, text: &str) {
        for (index, line) in text.split('\n').enumerate() {
            if index > 0 {
                elements.push(Element::LineBreak);
            }
            let line = line.strip_suffix('\r').unwrap_or(line);
            if !line.is_empty() {
                elements
                    .push(Element::Text(Cow::Owned(collapse_horizontal_spaces(line))));
            }
        }
    }

    for range in ranges {
        if range.start < cursor {
            continue;
        }
        if range.start > cursor {
            push_shadow_text(&mut elements, &head[cursor..range.start]);
        }
        let body = &head[range.start + 2..range.end - 2];
        if head[range.start..].starts_with("@<") {
            let decoded = crate::parsing::rule::impls::decode_semicolon_entities(body);
            elements.push(Element::AngleRaw(Cow::Owned(decoded.into_owned())));
        } else if head[range.start..].starts_with("@@") {
            elements.push(Element::Raw(Cow::Owned(body.to_owned())));
        } else {
            elements.push(Element::Text(Cow::Owned(body.to_owned())));
        }
        cursor = range.end;
    }
    if cursor < head.len() {
        push_shadow_text(&mut elements, &head[cursor..]);
    }
    if elements.is_empty() {
        push_shadow_text(&mut elements, head);
    }
    elements
}

fn wikidot_shadow_size_open_elements<'t>(head_source: Cow<'t, str>) -> Elements<'t> {
    let mut elements = wikidot_shadow_head_elements(&head_source);
    for _ in 0..2 {
        elements.push(Element::Partial(PartialElement::InlineSizeOpen(Box::new(
            (
                Box::new(Cow::Borrowed("")),
                Box::new(Cow::Borrowed("")),
                None,
            ),
        ))));
        elements.push(Element::Partial(PartialElement::InlineSizeClose(Box::new(
            Cow::Borrowed(""),
        ))));
    }
    Elements::Multiple(elements)
}

fn wikidot_steps_to_scored_explicit_list<'r, 't>(
    parser: &Parser<'r, 't>,
) -> Option<usize> {
    let mut probe = parser.clone();
    let mut steps = 0usize;
    if probe.current().token == Token::Whitespace {
        probe.step().ok()?;
        steps += 1;
    }
    if probe.current().token == Token::LineBreak && probe.current_slice() != "\\" {
        probe.step().ok()?;
        steps += 1;
    }
    crate::parsing::consume::wikidot_scored_explicit_list_at_current(&probe)
        .then_some(steps)
}

fn wikidot_blank_separated_from_explicit_list(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> bool {
    let source = parser.full_text().inner();
    let ends = parser.wikidot_explicit_list_ends_between(0, opener_start);
    let Some(&last_end) = ends.last() else {
        return false;
    };
    let Some(gap) = source.get(last_end..opener_start) else {
        return false;
    };
    let mut newlines = 0usize;
    for byte in gap.bytes() {
        match byte {
            b'\n' => newlines += 1,
            b' ' | b'\t' | b'\r' => {}
            _ => return false,
        }
    }
    newlines >= 2
}

fn parse_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Parsing size block (name '{name}', in-head {in_head})");
    assert!(!flag_star, "Size doesn't allow star flag");
    assert!(!flag_score, "Size doesn't allow score flag");
    assert_block_name(&BLOCK_SIZE, name);

    let scan = parser.wikidot_size_opener_scan(opener_start);
    let spanning_breaks = parser.settings().layout.legacy()
        && (scan.valid() || (parser.in_wikidot_size_body() && scan.has_later_closer()));
    let size_result = if spanning_breaks {
        parser.get_head_value_resolved_spanning_breaks(
            &BLOCK_SIZE,
            in_head,
            parse_size_argument,
        )
    } else {
        parser.get_head_value_resolved(&BLOCK_SIZE, in_head, parse_size_argument)
    };
    let head_source = super::span::wikidot_head_source(parser, opener_start);

    if parser.settings().layout.legacy()
        && parser.wikidot_size_opener_scan(opener_start).demoted()
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.settings().layout.legacy() {
        let scan = parser.wikidot_size_opener_scan(opener_start);
        let structurally_closed = scan.block_end().is_some();
        let malformed = matches!(
            &size_result,
            Err(error) if error.kind() == ParseErrorKind::BlockMalformedArguments
        );
        let shadow_status = scan.shadow_status();
        if shadow_status == WikidotSizeShadowStatus::InsideDemoted && !malformed {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        let shadowed = match shadow_status {
            WikidotSizeShadowStatus::InsideOperative => true,
            WikidotSizeShadowStatus::InsideDemoted => false,
            WikidotSizeShadowStatus::OutsideInvalid => {
                malformed && parser.in_wikidot_size_body()
            }
        };
        if structurally_closed && shadowed && !head_source.is_empty() {
            if parser.in_wikidot_size_body() {
                parser.enter_wikidot_size_body();
            }
            return ok!(wikidot_shadow_size_open_elements(head_source));
        }
    }

    let size = size_result?;

    if parser.settings().layout.legacy() {
        let has_close = parser.has_body_end_block(&BLOCK_SIZE);
        let post_footnoteblock_close = !has_close
            && parser.in_footnote()
            && parser.has_footnote_block()
            && scan.block_end().is_some();
        if !has_close && !post_footnoteblock_close {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        if let Some(block_end) = parser.wikidot_size_opener_scan(opener_start).block_end()
            && let Some(closer_start) = block_end.checked_sub(9)
            && let Some(table_line_start) = wikidot_size_closer_in_table_row_suffix(
                parser.full_text().inner(),
                closer_start,
                block_end,
            )
            && parser.current().token == Token::LineBreak
            && parser.current().span_end() == table_line_start
        {
            parser.step()?;
            let mut attributes = AttributeMap::new();
            attributes.insert("style", Cow::Owned(size));
            return ok!(
                false;
                Element::Container(Box::new(Container::new(
                    ContainerType::Size,
                    vec![Element::LineBreak],
                    attributes,
                )))
            );
        }
        parser.enter_wikidot_size_body();
        let leading_style = size.clone();
        let empty_raw_units = parser
            .wikidot_size_opener_scan(opener_start)
            .block_end()
            .and_then(|block_end| block_end.checked_sub(9))
            .and_then(|closer_start| {
                let source = parser.full_text().inner();
                let body_start = parser.current().span_start();
                source
                    .get(body_start..closer_start)
                    .and_then(wikidot_size_empty_raw_units)
            });
        let size_open = Element::Partial(PartialElement::InlineSizeOpen(Box::new((
            Box::new(Cow::Owned(size)),
            Box::new(head_source),
            empty_raw_units.and_then(|u| u32::try_from(u).ok()),
        ))));
        let leading_break_separator = parser.current().token == Token::Whitespace
            && parser
                .look_ahead(0)
                .is_some_and(|token| token.token == Token::LineBreak)
            && {
                let source = parser.full_text().inner();
                source[..parser.current().span_start()]
                    .rfind("]]")
                    .map(|close| close + 2)
                    .is_some_and(|body_start| {
                        source[body_start..].starts_with(super::is_ascii_separator)
                            && !super::follows_separator_or_line_start(
                                &source[..opener_start],
                            )
                    })
            };
        if leading_break_separator {
            return ok!(Elements::Multiple(vec![text!(" "), size_open]));
        }
        if parser.current().token == Token::ParagraphBreak
            && wikidot_blank_separated_from_explicit_list(parser, opener_start)
        {
            let mut attributes = AttributeMap::new();
            attributes.insert("style", Cow::Owned(leading_style));
            let leading_breaks = Element::Container(Box::new(Container::new(
                ContainerType::Size,
                vec![Element::LineBreak, Element::LineBreak],
                attributes,
            )));
            parser.step()?;
            let mut success = ParseSuccess::new(
                Elements::Multiple(vec![leading_breaks, size_open]),
                Vec::new(),
                true,
            );
            success.paragraph_split = Some(vec![
                (1, true, ParagraphSplitKind::Paragraph),
                (1, true, ParagraphSplitKind::Paragraph),
            ]);
            return Ok(success);
        }
        if !parser.in_footnote()
            && let Some(steps) = wikidot_steps_to_scored_explicit_list(parser)
        {
            for _ in 0..steps {
                parser.step()?;
            }
            let mut success =
                ParseSuccess::new(Elements::Single(size_open), Vec::new(), true);
            success.paragraph_split = Some(vec![
                (1, true, ParagraphSplitKind::Paragraph),
                (0, true, ParagraphSplitKind::Paragraph),
            ]);
            return Ok(success);
        }
        return ok!(size_open);
    }

    let body = parser.get_body_element_segments(&BLOCK_SIZE)?;
    let (segments, errors, paragraph_safe) = body.into();

    let mut attributes = AttributeMap::new();
    attributes.insert("style", Cow::Owned(size));

    let (elements, paragraph_split) = parser.wrap_body_segments(
        segments,
        ContainerType::Size,
        attributes,
        paragraph_safe,
    );

    let mut success =
        success_elements_with_paragraph_safety(paragraph_safe, elements, errors)
            .expect("size block success");
    success.paragraph_split = paragraph_split;
    Ok(success)
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn render_wikidot(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn wikidot_size_space_before_final_close_is_dropped() {
        assert_eq!(
            render_wikidot("[[size 120%]]x [[/size]]"),
            "<p><span style=\"font-size:120%;\">x</span></p>"
        );
    }

    #[test]
    fn size_block_requires_size_argument() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[size]]text[[/size]]");
        let (_tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(
            errors
                .iter()
                .any(|error| error.kind() == ParseErrorKind::BlockMissingArguments)
        );
    }

    #[test]
    fn size_block_wraps_body_with_style_attribute() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[size 80%]]small[[/size]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(tree.elements.len(), 1);
        let paragraph =
            crate::test::element_container(&tree.elements[0]).expect("paragraph");
        assert_eq!(paragraph.ctype(), ContainerType::Paragraph);
        assert_eq!(paragraph.elements().len(), 1);
        let size = crate::test::element_container(&paragraph.elements()[0])
            .expect("size container");
        assert_eq!(size.ctype(), ContainerType::Size);
        assert_eq!(
            size.attributes()
                .get()
                .get("style")
                .map(|value| value.as_ref()),
            Some("font-size:80%;"),
        );
        assert_eq!(size.elements(), &[text!("small")]);
    }

    #[test]
    fn wikidot_size_scope_crosses_structural_blocks_without_wrapping_them() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let input = concat!(
            "[[size larger]]\n",
            "[[div class=\"outer\"]]\n",
            "header\n",
            "[[div class=\"links\"]]\n",
            "[https://example.com/a A][https://example.com/b B]\n",
            "[[/div]]\n",
            "[[div class=\"content\"]]\n",
            "[[/size]]\n",
            "body\n",
            "[[/div]]\n",
            "[[/div]]\n",
        );
        let tokenization = crate::tokenize(input);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(html.contains("<div class=\"outer\">"), "{html}");
        assert!(
            html.contains("<span style=\"font-size:larger;\">header</span>"),
            "{html}"
        );
        assert!(
            html.contains("<div class=\"links\"><p><span style=\"font-size:larger;\"><a"),
            "{html}"
        );
        assert!(
            html.contains("<div class=\"content\"><p><br />\nbody</p>"),
            "{html}"
        );
        assert!(!html.contains("font-size:larger;\">body"), "{html}");
        assert!(
            !html.contains("<span style=\"font-size: larger;\"><div"),
            "{html}"
        );
    }

    #[test]
    fn unmatched_wikidot_size_scope_remains_literal() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[size larger]]text");
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert_eq!(html, "<p>[[size larger]]text</p>");
    }

    #[test]
    fn rejected_wikidot_size_preserves_literal_closer_spelling() {
        for (source, expected) in [
            (
                "[[SIZE]]v7 body[[/SIZE]]",
                "<p>[[SIZE]]v7 body[[/SIZE]]</p>",
            ),
            (
                "[[SiZe]]mixed case[[/sIzE]]",
                "<p>[[SiZe]]mixed case[[/sIzE]]</p>",
            ),
            (
                "[[ SIZE ]]spaced opener[[/ SIZE ]]",
                "<p>[[ SIZE ]]spaced opener[<a href=\"/\">SIZE</a> ]</p>",
            ),
            (
                "[[SIZE_]]scored variant[[/SIZE_]]",
                "<p>[[SIZE_]]scored variant[[/SIZE_]]</p>",
            ),
            (
                r"[[SIZE bad\ value]]escaped head[[/SiZe]]",
                r"<p>[[SIZE bad\ value]]escaped head[[/SiZe]]</p>",
            ),
        ] {
            assert_eq!(render_wikidot(source), expected, "{source:?}");
        }
    }

    #[test]
    fn rejected_size_candidates_do_not_rewrite_later_valid_closers() {
        let source = concat!(
            "[[SIZE]]outer ",
            "[[size 80%]]valid[[/size]]",
            " tail[[/SIZE]] ",
            "[[size 90%]]later[[/size]]",
        );
        assert_eq!(
            render_wikidot(source),
            concat!(
                "<p>[[SIZE]]outer ",
                "<span style=\"font-size:80%;\">valid</span>",
                " tail[[/SIZE]] ",
                "<span style=\"font-size:90%;\">later</span>",
                "</p>",
            ),
        );
    }

    #[test]
    fn rejected_size_closer_preservation_stays_bounded() {
        const ROW_COUNT: usize = 2_048;
        let source = "[[SIZE]]body[[/SiZe]]\n".repeat(ROW_COUNT);
        crate::reset_work();
        let html = render_wikidot(&source);
        assert!(
            crate::work_within_linear_bound(256, 4096),
            "work {} exceeded linear bound for {} input bytes",
            crate::work_units(),
            crate::input_bytes(),
        );
        assert_eq!(html.matches("[[SIZE]]body[[/SiZe]]").count(), ROW_COUNT);
    }

    #[test]
    fn wikidot_size_scan_stays_bounded_for_nested_and_repeated_sizes() {
        const DEPTH: usize = 512;
        let cases = [
            (
                "nested valid",
                format!(
                    "{}x{}",
                    "[[size 120%]]".repeat(DEPTH),
                    "[[/size]]".repeat(DEPTH),
                ),
            ),
            (
                "nested malformed",
                format!(
                    "{}x{}",
                    "[[size bad]]".repeat(DEPTH),
                    "[[/size]]".repeat(DEPTH),
                ),
            ),
            ("repeated valid", "[[size 120%]]x[[/size]]".repeat(DEPTH)),
            ("repeated malformed", "[[size bad]]x[[/size]]".repeat(DEPTH)),
        ];
        for (name, source) in cases {
            crate::reset_work();
            crate::work::observe_input(source.len());
            let scan = WikidotSizeScan::compute(&source);
            assert!(
                crate::work_within_linear_bound(16, 4096),
                "{name}: work {} exceeded linear bound for {} input bytes",
                crate::work_units(),
                crate::input_bytes(),
            );
            assert_eq!(scan.openers.len(), DEPTH, "{name}");
        }
    }

    #[test]
    fn invalid_wikidot_size_scopes_claim_their_closers() {
        for (source, expected) in [
            (
                "[[size bad]]outer [[size 120%]]inner[[/size]]",
                "<p>[[size bad]]outer [[size 120%]]inner[[/size]]</p>",
            ),
            (
                "[[size 120%]]a [[size bad]]b [[size 150%]]c[[/size]]d[[/size]]e[[/size]]",
                "<p><span style=\"font-size:120%;\">a [[size bad]]b [[size 150%]]c[[/size]]d[[/size]]e</span></p>",
            ),
            (
                "[[size bad]]outer **bold** [[size 120%]]inner[[/size]]",
                "<p>[[size bad]]outer <strong>bold</strong> [[size 120%]]inner[[/size]]</p>",
            ),
            (
                "[[size bad]]x[[/size]] [[size 120%]]y[[/size]]",
                "<p>[[size bad]]x[[/size]] <span style=\"font-size:120%;\">y</span></p>",
            ),
        ] {
            assert_eq!(render_wikidot(source), expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_invalid_size_with_residual_bracket_does_not_duplicate() {
        for (source, expected) in [
            ("[[size]]x[[/size]]]", "<p>[[size]]x[[/size]]]</p>"),
            ("[[size bad]]x[[/size]]]", "<p>[[size bad]]x[[/size]]]</p>"),
            ("[[size]]x[[/size]]]]", "<p>[[size]]x[[/size]]]]</p>"),
            (
                "[[size bad]]x[[/size]]]]",
                "<p>[[size bad]]x[[/size]]]]</p>",
            ),
            (
                "[[size 120%]]x[[/size]]]",
                "<p><span style=\"font-size:120%;\">x</span>]</p>",
            ),
            ("[[size]]x[[/size]]", "<p>[[size]]x[[/size]]</p>"),
            ("[[size bad]]x[[/size]]", "<p>[[size bad]]x[[/size]]</p>"),
            (
                "[[size 120%]][[size bad]]x[[/size]]][[/size]]",
                "<p><span style=\"font-size:120%;\">[[size bad]]x[[/size]]]</span></p>",
            ),
            (
                "[[size 120%]][[size]]x[[/size]]][[/size]]",
                "<p><span style=\"font-size:120%;\">[[size]]x</span>][[/size]]</p>",
            ),
            ("[[size]]x[[/size_]]]", "<p>[[size]]x[[/size_]]]</p>"),
            ("[[/size]]]", "<p>[[/size]]]</p>"),
            ("[[/size_]]]", "<p>[[/size_]]]</p>"),
            ("[[/span]]]", "<p>[[/span]]]</p>"),
            ("[[/span_]]]", "<p>[[/span_]]]</p>"),
            ("[[/a_]]]", "<p>[[/a_]]]</p>"),
            ("[[span]]x[[/span_]]]", "<p>[[span]]x[[/span_]]]</p>"),
            (
                "[[size 120%]]x[[/size_]]]",
                "<p>[[size 120%]]x[[/size_]]]</p>",
            ),
            ("[[size    ]]text[[/size]]", "<p>[[size ]]text[[/size]]</p>"),
            (
                "[[size 20px]]\n|| a || b ||[[/size]]",
                "<span style=\"font-size:20px;\"><br /></span><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
            ),
            (
                "[[size 20px]]\n|| a || b ||\n[[/size]]",
                "<span style=\"font-size:20px;\"><br /></span><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
            ),
        ] {
            assert_eq!(render_wikidot(source), expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_size_after_blank_separated_explicit_list() {
        assert_eq!(
            render_wikidot(
                "[[ul_]]\n[[li_]]a[[/li]]\n[[/ul]]\n\n[[size 120%]][[a_ href=\"#x\"]]b[[/a]][[/size]]",
            ),
            "<ul>\n<li style=\"list-style: none\">[[li_]]a[[/li]]</li>\n</ul><span style=\"font-size:120%;\"><a href=\"#x\">b</a></span>",
        );
        assert_eq!(
            render_wikidot(
                "[[ol_]]\n[[li_]]a[[/li]]\n[[/ol]]\n\n[[size 120%]][[a_ href=\"#x\"]]b[[/a]][[/size]]",
            ),
            "<ol>\n<li style=\"list-style: none\">[[li_]]a[[/li]]</li>\n</ol><span style=\"font-size:120%;\"><a href=\"#x\">b</a></span>",
        );
        assert_eq!(
            render_wikidot(
                "[[ul]][[li]]a[[/li]][[/ul]]\n\n[[size 14px]]\n\nb\n[[/size]]"
            ),
            "<ul>\n<li>a</li>\n</ul><br />\n<span style=\"font-size:14px;\"><br />\n<br /></span><p><span style=\"font-size:14px;\">b<br /></span></p>",
        );
        assert_eq!(
            render_wikidot(
                "[[ol]][[li]]a[[/li]][[/ol]]\n\n[[size 14px]]\n\nb\n[[/size]]"
            ),
            "<ol>\n<li>a</li>\n</ol><br />\n<span style=\"font-size:14px;\"><br />\n<br /></span><p><span style=\"font-size:14px;\">b<br /></span></p>",
        );
        assert_eq!(
            render_wikidot("[[size 14px]]\n\nb\n[[/size]]"),
            "<p><span style=\"font-size:14px;\">b<br /></span></p>",
        );
    }

    #[test]
    fn wikidot_size_opener_leading_and_trailing_newlines_are_accepted() {
        // Live-backed REFCORR94 (#2448, superseding refcorr93 i2395-size-leading-nl /
        // i2395-size-trailing-nl): leading/trailing newlines around a valid size
        // argument are accepted, while an internal newline remains invalid and shadows
        // a following valid size opener.
        assert_eq!(
            render_wikidot("[[size \n2em]]x[[/size]]"),
            "<p><span style=\"font-size:2em;\">x</span></p>",
        );
        assert_eq!(
            render_wikidot("[[size 2em\n]]x[[/size]]"),
            "<p><span style=\"font-size:2em;\">x</span></p>",
        );
        assert_eq!(
            render_wikidot("[[size 2\nem]]outer [[size 120%]]inner[[/size]]"),
            "<p>[[size 2<br />\nem]]outer [[size 120%]]inner[[/size]]</p>",
        );
    }

    #[test]
    fn wikidot_refcorr172_anchor_size_tabview_stays_bare_while_controls_stay_wrapped() {
        fn normalize_tabview_id(html: String) -> String {
            if let Some(start) = html.find("id=\"wiki-tabview-")
                && let Some(end_rel) = html[start + 4..].find('"')
            {
                let end = start + 4 + end_rel;
                return format!(
                    "{}id=\"wiki-tabview-0\"{}",
                    &html[..start],
                    &html[end + 1..]
                );
            }
            html
        }

        assert_eq!(
            normalize_tabview_id("<div></div>".to_owned()),
            "<div></div>"
        );
        assert_eq!(
            normalize_tabview_id(render_wikidot(
                "[[# mark1]]\n[[size 120%]]\n[[tabview]]\n[[tab A]]\none\n[[/tab]]\n[[/tabview]]\n[[/size]]",
            )),
            concat!(
                "<a name=\"mark1\"></a><br />\n",
                "<span style=\"font-size:120%;\"><br /></span>",
                "<div id=\"wiki-tabview-0\" class=\"yui-navset\">",
                "<ul class=\"yui-nav\"><li class=\"selected\"><span style=\"font-size:120%;\"><a href=\"javascript:;\"><em>A</em></a></span></li></ul>",
                "<div class=\"yui-content\"><div id=\"wiki-tab-0-0\"><p><span style=\"font-size:120%;\">one</span></p></div></div>",
                "</div><span style=\"font-size:120%;\"><br /></span>",
            ),
        );

        // i365-anchor-tabview
        assert_eq!(
            normalize_tabview_id(render_wikidot(
                "[[# mark1]]\n[[tabview]]\n[[tab A]]\none\n[[/tab]]\n[[/tabview]]",
            )),
            concat!(
                "<a name=\"mark1\"></a><br />\n",
                "<div id=\"wiki-tabview-0\" class=\"yui-navset\">",
                "<ul class=\"yui-nav\"><li class=\"selected\"><a href=\"javascript:;\"><em>A</em></a></li></ul>",
                "<div class=\"yui-content\"><div id=\"wiki-tab-0-0\"><p>one</p></div></div>",
                "</div>",
            ),
        );

        // ctrl-anchor-size-div
        assert_eq!(
            render_wikidot(
                "[[# mark1]]\n[[size 120%]]\n[[div]]\none\n[[/div]]\n[[/size]]",
            ),
            "<p><a name=\"mark1\"></a><br /></p><div><p><span style=\"font-size:120%;\">one</span></p></div><span style=\"font-size:120%;\"><br /></span>",
        );

        // ctrl-anchor-size-ul
        assert_eq!(
            render_wikidot(
                "[[# mark1]]\n[[size 120%]]\n[[ul]]\n[[li]]one[[/li]]\n[[/ul]]\n[[/size]]",
            ),
            "<p><a name=\"mark1\"></a><br />\n<span style=\"font-size:120%;\"><br /></span></p><ul>\n<li><span style=\"font-size:120%;\">one</span></li>\n</ul>",
        );

        // ctrl-anchor-size-collapsible
        assert_eq!(
            render_wikidot(
                "[[# mark1]]\n[[size 120%]]\n[[collapsible show=\"o\" hide=\"c\"]]\none\n[[/collapsible]]\n[[/size]]",
            ),
            concat!(
                "<p><a name=\"mark1\"></a><br /></p>",
                "<div class=\"collapsible-block\">",
                "<div class=\"collapsible-block-folded\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">o</a></span></div>",
                "<div class=\"collapsible-block-unfolded\" style=\"display:none\">",
                "<div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">c</a></span></div>",
                "<div class=\"collapsible-block-content\"><p><span style=\"font-size:120%;\">one</span></p></div>",
                "</div></div><span style=\"font-size:120%;\"><br /></span>",
            ),
        );
    }

    #[test]
    fn wikidot_css_module_inside_scope_keeps_empty_scope() {
        // Census c/cp/cl size|span/css: live keeps the empty scope around
        // the extracted CSS module, between paragraphs, not inside one.
        assert_eq!(
            render_wikidot(
                "[[size 90%]]\n[[module CSS]]\n.a { color: red; }\n[[/module]]\n[[/size]]",
            ),
            "<span style=\"font-size:90%;\"></span>",
        );
        assert_eq!(
            render_wikidot(
                "Before\n\n[[span class=\"w\"]]\n[[module CSS]]\n.a { color: red; }\n[[/module]]\n[[/span]]\n\nAfter",
            ),
            "<p>Before</p><span class=\"w\"></span><p>After</p>",
        );
    }

    #[test]
    fn wikidot_tabview_heading_tail_keeps_bare_break() {
        // Census cc/size|span/tab/h1: a heading inside the tabview kills
        // the crossing scope and live ends with a bare break; a paragraph
        // tab keeps the wrapped segment (anchor pin above).
        let html = render_wikidot(
            "[[size 90%]]\n[[tabview]]\n[[tab T]]\n+ Heading one\n[[/tab]]\n[[/tabview]]\n[[/size]]",
        );
        assert!(html.ends_with("</div><br />\n"), "{html}");
        let html = render_wikidot(
            "[[span class=\"w\"]]\n[[tabview]]\n[[tab T]]\n+ Heading one\n[[/tab]]\n[[/tabview]]\n[[/span]]",
        );
        assert!(html.ends_with("</div><br />\n"), "{html}");
    }

    #[test]
    fn wikidot_heading_format_label_inside_scope() {
        // cn/scp-foundation-und-kis minimized shape, live-verified: the
        // outermost crossing scope wraps the label span, format inside.
        assert_eq!(
            render_wikidot("[[size 130%]]\n++* __Title__\n[[/size]]"),
            "<h2><span style=\"font-size:130%;\"><span><span style=\"text-decoration: underline;\">Title</span></span></span></h2>",
        );
    }

    #[test]
    fn wikidot_refcorr59_and_62_size_empty_raw_boundaries() {
        const S: &str = "<span style=\"font-size:120%;\">";
        const IA: &str =
            "<img src=\"https://example.com/a.jpg\" alt=\"a.jpg\" class=\"image\">";
        const IB: &str =
            "<img src=\"https://example.com/b.jpg\" alt=\"b.jpg\" class=\"image\">";
        for (src, want) in [
            (
                "[[size 120%]]\nalpha\n----\nbeta\n[[/size]]",
                format!("<p>{S}<br />\nalpha</span></p><hr><p>{S}beta<br /></span></p>"),
            ),
            (
                "[[size 120%]]\nalpha\n@@@@\n----\nbeta\n[[/size]]",
                format!("<p>{S}<br />\nalpha<br /></span></p><hr><p>beta<br /></p>"),
            ),
            (
                "[[size 120%]]\nalpha\n@@\n@@\n----\nbeta\n[[/size]]",
                format!("<p>{S}<br />\nalpha<br /></span></p><hr><p>beta<br /></p>"),
            ),
            (
                "[[size 120%]]\nalpha\n@@@@\n> q\n[[/size]]",
                format!(
                    "<p>{S}<br />\nalpha<br /></span></p><blockquote><p>q</p></blockquote>"
                ),
            ),
            (
                "[[size 120%]]\nalpha\n@@\n@@\n> q\n[[/size]]",
                format!(
                    "<p>{S}<br />\nalpha<br /></span></p><blockquote><p>q</p></blockquote>"
                ),
            ),
            (
                "[[size 120%]]\n----\n[[image https://example.com/a.jpg]]\n@@@@\n[[=image https://example.com/b.jpg]]\n\n> q\n[[/size]]",
                format!(
                    "<hr>{S}{IA}<br /></span><div class=\"image-container aligncenter\">{IB}</div><blockquote><p>q</p></blockquote>"
                ),
            ),
            (
                "[[size 120%]]\n----\n[[image https://example.com/a.jpg]]\n[[=image https://example.com/b.jpg]]\n\n> q\n[[/size]]",
                format!(
                    "<hr>{S}{IA}</span><div class=\"image-container aligncenter\">{S}{IB}</span></div><blockquote><p>{S}q</span></p></blockquote>"
                ),
            ),
            (
                "[[size 120%]]\n----\n[[=image https://example.com/a.jpg]]\n@@@@\n[[image https://example.com/b.jpg]]\n\n> q\n[[/size]]",
                format!(
                    "<hr><div class=\"image-container aligncenter\">{S}{IA}</span></div>{S}<br />\n{IB}</span><blockquote><p>q</p></blockquote>"
                ),
            ),
            (
                "[[size 120%]]\np1\n@@\n@@\np2\n\np3\n[[/size]]",
                format!("<p>{S}<br />\np1<br />\n<br />\np2</span></p><p>p3<br /></p>"),
            ),
            (
                "[[size 120%]]\np1\n@@\np2\n\np3\n[[/size]]",
                format!(
                    "<p>{S}<br />\np1<br />\n@@<br />\np2</span></p><p>{S}p3<br /></span></p>"
                ),
            ),
        ] {
            assert_eq!(render_wikidot(src), want, "input: {src:?}");
        }
    }

    #[test]
    fn wikidot_size_invalid_arg_inline_and_nested_mid_newline_parity() {
        for (source, expected) in [
            (
                "[[size **a**]]x[[/size]]",
                "<p>[[size <strong>a</strong>]]x[[/size]]</p>",
            ),
            (
                "[[size 120%]]a [[size 2\nem]]b[[/size]] c[[/size]]",
                "<p><span style=\"font-size:120%;\">a [[size 2<br />\nem]]b[[/size]] c</span></p>",
            ),
        ] {
            assert_eq!(render_wikidot(source), expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_refcorr192_i435_and_refcorr108_ak089() {
        for (name, source, expected) in [
            (
                "i435-min-01-a-span-size-ws-b",
                "a\n[[span_]][[size 120%]]  [[/size]][[/span]]\nb",
                "<p>a b</p>",
            ),
            (
                "i435-min-02-div-span-size-ws-anchor",
                "[[div_]]x[[/div]]\n[[span_]][[size 120%]]  [[/size]][[/span]]\n[[a_ href=\"https://example.com\"]]y[[/a]]",
                "[[div_]]x[[/div]] <a href=\"https://example.com\">y</a>",
            ),
            (
                "i435-var-01-unscored-span-size-ws",
                "a[[span]][[size 120%]]  [[/size]][[/span]]b",
                "<p>a b</p>",
            ),
            (
                "i435-ctrl-01-standalone-span-size-ws",
                "[[span_]][[size 120%]]  [[/size]][[/span]]",
                "",
            ),
            (
                "refcorr108::ak-089",
                "[[size 120\x0b%]]x[[/size]]",
                "<p>[[size 120%]]x[[/size]]</p>",
            ),
        ] {
            assert_eq!(render_wikidot(source), expected, "{name}");
        }
    }

    #[test]
    fn wikidot_refcorr206_i478_size_scored_explicit_list() {
        for (name, source, expected) in [
            (
                "i478-witness",
                "[[size 120%]]\n[[ul_]]\n[[li]]one[[/li]]\n[[/ul]]\n[[/size]]",
                "<ul>\n<li><span style=\"font-size:120%;\">one</span></li>\n</ul>",
            ),
            (
                "i478-var-ol-scored",
                "[[size 120%]]\n[[ol_]]\n[[li]]one[[/li]]\n[[li]]two[[/li]]\n[[/ol]]\n[[/size]]",
                "<ol>\n<li><span style=\"font-size:120%;\">one</span></li>\n<li><span style=\"font-size:120%;\">two</span></li>\n</ol>",
            ),
            (
                "i478-ctrl-blank-line",
                "[[size 120%]]\n\n[[ul_]]\n[[li]]one[[/li]]\n[[/ul]]\n[[/size]]",
                "<ul>\n<li><span style=\"font-size:120%;\">one</span></li>\n</ul>",
            ),
            (
                "i478-ctrl-unscored-ul",
                "[[size 120%]]\n[[ul]]\n[[li]]one[[/li]]\n[[/ul]]\n[[/size]]",
                "<p><span style=\"font-size:120%;\"><br /></span></p><ul>\n<li><span style=\"font-size:120%;\">one</span></li>\n</ul>",
            ),
            (
                "i478-var-same-line",
                "[[size 120%]][[ul_]]\n[[li]]one[[/li]]\n[[/ul]]\n[[/size]]",
                "<ul>\n<li><span style=\"font-size:120%;\">one</span></li>\n</ul>",
            ),
            (
                "i478-var-trailing-space",
                "[[size 120%]] \n[[ul_]]\n[[li]]one[[/li]]\n[[/ul]]\n[[/size]]",
                "<ul>\n<li><span style=\"font-size:120%;\">one</span></li>\n</ul>",
            ),
            (
                "i478-ctrl-unclosed-scored-ul",
                "[[size 120%]]\n[[ul_]]\n[[li]]one[[/li]]\n[[/size]]",
                "<p><span style=\"font-size:120%;\"><br />\n[[ul_]]<br />\n[[li]]one[[/li]]<br /></span></p>",
            ),
        ] {
            assert_eq!(render_wikidot(source), expected, "{name}");
        }
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_size_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::Parser;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn empty_raw_units_cover_blank_skips_boundaries_and_aligned_images() {
        assert_eq!(wikidot_size_empty_raw_units("plain"), None);
        assert_eq!(
            wikidot_size_empty_raw_units("text\n@@@@\n\n= heading"),
            Some(1)
        );
        assert_eq!(
            wikidot_size_empty_raw_units("text\n@@@@\nmore\n= heading"),
            Some(1)
        );
        assert_eq!(
            wikidot_size_empty_raw_units("text\n@@@@\nmore\n[[=image foo]]"),
            Some(1)
        );
        assert_eq!(
            wikidot_size_empty_raw_units("text\n@@\n@@\nmore\n----"),
            Some(1)
        );
    }

    #[test]
    fn shadow_head_elements_cover_raw_angle_rawold_and_overlap_ranges() {
        let elements =
            wikidot_shadow_head_elements("a @@raw@@ b @<x&semi;y>@ c ``old`` d\n@@\n@@");
        assert!(!elements.is_empty());
        assert!(
            elements
                .iter()
                .any(|element| matches!(element, Element::Raw(_)))
        );
        assert!(
            elements
                .iter()
                .any(|element| matches!(element, Element::AngleRaw(_)))
        );
        let overlapping = wikidot_shadow_head_elements("``@@x@@``");
        assert!(!overlapping.is_empty());
        let plain = wikidot_shadow_head_elements("  spaced\ttext  ");
        assert_eq!(plain.len(), 1);
    }

    #[test]
    fn blank_separated_explicit_list_requires_a_previous_list_end() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[size 1em]]x[[/size]]");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!wikidot_blank_separated_from_explicit_list(&parser, 0));
        assert!(wikidot_size_whitespace(b' '));
        assert!(!wikidot_size_whitespace(b'x'));
        assert!(wikidot_size_whitespace_char('\u{000c}'));
        assert!(wikidot_size_closer_at("x[[/size]]", 1).is_some());
        assert!(wikidot_size_closer_at("x", 0).is_none());
        assert!(wikidot_size_horiz_line("----"));
        assert!(!wikidot_size_horiz_line("---"));
        assert!(wikidot_size_blockquote_line("> x"));
        assert!(!wikidot_size_blockquote_line(">x"));
        assert!(wikidot_size_aligned_image_line("[[f=image foo]]"));
        assert!(!wikidot_size_aligned_image_line("[[image foo]]"));
        assert!(wikidot_size_block_boundary_line("= x"));
        assert!(!wikidot_size_block_boundary_line("plain"));
    }
}

#[cfg(test)]
mod targeted_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::Parser;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn size_empty_raw_and_shadow_head_edges() {
        assert_eq!(wikidot_size_empty_raw_units("@@@@\nfoo"), None);
        assert_eq!(wikidot_size_empty_raw_units("@@\n@@\nfoo"), None);
        assert_eq!(
            wikidot_size_empty_raw_units("text\n@@@@\n[[=image foo]]"),
            Some(1)
        );
        assert_eq!(
            wikidot_size_empty_raw_units("text\n@@@@\nmore\n[[=image foo]]"),
            Some(1)
        );
        assert_eq!(
            wikidot_size_empty_raw_units("text\n@@@@\n\n= heading"),
            Some(1)
        );
        assert!(wikidot_shadow_head_elements("").is_empty());
        assert_eq!(
            wikidot_shadow_head_elements("a\tb"),
            vec![Element::Text(Cow::Owned("a b".to_owned()))]
        );
    }

    #[test]
    fn size_blank_separated_list_end_outside_source_range() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("x");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        parser.record_wikidot_explicit_list_end(5);
        assert!(!wikidot_blank_separated_from_explicit_list(&parser, 5));
    }
}
