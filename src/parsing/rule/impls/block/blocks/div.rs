/*
 * parsing/rule/impls/block/blocks/div.rs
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

use super::BLOCK_ANCHOR;
use super::BLOCK_SPAN;
use super::prelude::*;
use super::{
    consume_wikidot_flat_head_break, merge_adjacent_native_lists,
    restore_crossed_li_terminated_body_break, trim_wikidot_trailing_explicit_list_break,
    unwrap_wikidot_paragraph_after_explicit_list,
    wikidot_eject_after_lost_owner_collapsible, wikidot_flat_pair_for_head,
    wikidot_scan_pairs_head,
};
use crate::delayed::DelayedElement;
use crate::parsing::collect::elide_comments_from_literal;
use crate::parsing::consume::consume;
use crate::parsing::discard_wikidot_controls;
use crate::parsing::parser::block_pairs::WikidotBlockKind;
use crate::parsing::rule::impls::block::parser::BlockBodyStart;
use crate::parsing::wikidot_block_shapes::find_ascii_case_insensitive;
use crate::settings::WikitextMode;
use crate::tree::{
    AcceptsPartial, AttributeMap, ContainerType, ListItem, PartialElement,
    WikidotBlockShell,
};
use std::borrow::Cow;

const WIKIJUMP_DIV_FAILURE_CACHE: &str = "wikijump-div-parse-failure";

fn wikidot_div_heading_closer_in_nested_anchor_list(
    source: &str,
    opener_start: usize,
    closer_byte: usize,
) -> bool {
    let Some(between) = source.get(opener_start..closer_byte) else {
        return false;
    };
    let Some(after) = source.get(closer_byte..) else {
        return false;
    };
    let has_list_open = (find_ascii_case_insensitive(between, "[[ul").is_some()
        || find_ascii_case_insensitive(between, "[[ol").is_some())
        && find_ascii_case_insensitive(between, "[[li").is_some();
    if !has_list_open {
        return false;
    }
    let Some(first_anchor) = find_ascii_case_insensitive(between, "[[a") else {
        return false;
    };
    let after_first_anchor = &between[first_anchor + 3..];
    let Some(blank_pos) = after_first_anchor.find("\n\n") else {
        return false;
    };
    if find_ascii_case_insensitive(&after_first_anchor[blank_pos + 2..], "[[a").is_none()
    {
        return false;
    }
    let Some(li_close) = find_ascii_case_insensitive(after, "[[/li]]") else {
        return false;
    };
    let after_li = &after[li_close + 7..];
    let Some(list_close) = find_ascii_case_insensitive(after_li, "[[/ul]]")
        .or_else(|| find_ascii_case_insensitive(after_li, "[[/ol]]"))
    else {
        return false;
    };
    find_ascii_case_insensitive(&after_li[list_close + 7..], "[[/div]]").is_some()
}

fn wikidot_attributed_inner_div_spends_outer_close(
    source: &str,
    head_end: usize,
) -> bool {
    fn line_opener_is_attributed(bytes: &[u8], mut index: usize) -> Option<usize> {
        while matches!(bytes.get(index), Some(b' ' | b'\t')) {
            index += 1;
        }
        if !bytes
            .get(index..index + 5)
            .is_some_and(|slice| slice.eq_ignore_ascii_case(b"[[div"))
            || !matches!(bytes.get(index + 5), Some(b' ' | b'\t' | b']'))
        {
            return None;
        }
        let mut end = index + 5;
        while end + 1 < bytes.len() && !(bytes[end] == b']' && bytes[end + 1] == b']') {
            if bytes[end] == b'\n' || bytes[end] == b'\r' {
                return None;
            }
            end += 1;
        }
        if end + 1 >= bytes.len() {
            return None;
        }
        let bare = index + 5 == end;
        let line_tail = &bytes[end + 2..]
            .iter()
            .take_while(|byte| **byte != b'\n' && **byte != b'\r')
            .copied()
            .collect::<Vec<_>>();
        let trailing = line_tail.iter().any(|byte| !byte.is_ascii_whitespace());
        let closes_on_line = line_tail
            .windows(8)
            .any(|window| window.eq_ignore_ascii_case(b"[[/div]]"));
        (!bare && trailing && !closes_on_line).then_some(end + 2)
    }

    let bytes = source.as_bytes();
    let mut index = head_end;
    let mut inner_open = 0usize;
    let mut spent_inner_close = false;
    let mut line_start = true;
    while index < bytes.len() {
        if line_start && let Some(next) = line_opener_is_attributed(bytes, index) {
            inner_open += 1;
            index = next;
            line_start = false;
            continue;
        }
        if bytes
            .get(index..index + 8)
            .is_some_and(|slice| slice.eq_ignore_ascii_case(b"[[/div]]"))
        {
            if inner_open == 0 {
                return false;
            }
            inner_open -= 1;
            spent_inner_close = true;
            index += 8;
            continue;
        }
        line_start = bytes[index] == b'\n';
        index += 1;
    }
    inner_open > 0 || spent_inner_close
}

pub const BLOCK_DIV: BlockRule = BlockRule {
    kind: BlockKind::Div,
    name: "block-div",
    accepts_names: &["div"],
    accepts_star: false,
    accepts_score: true,
    accepts_newlines_outside_body: true,
    parse_fn,
};

fn wikidot_div_head_started_physical_line<'r, 't>(
    parser: &Parser<'r, 't>,
    body_start: BlockBodyStart,
) -> bool
where
    'r: 't,
{
    let source = parser.full_text().inner();
    let head_end = parser.current().span.start;
    let head_line_end = if body_start == BlockBodyStart::NextPhysicalLine {
        source[..head_end].trim_end_matches(['\r', '\n']).len()
    } else {
        head_end
    };
    let (line_start, _) = parser.wikidot_lf_line_bounds(head_line_end);
    let physical_line_end = if body_start == BlockBodyStart::NextPhysicalLine {
        head_line_end
    } else {
        parser.wikidot_lf_line_bounds(head_end).1
    };
    wikidot_line_head_resolves_to_div(&source[line_start..physical_line_end])
}

fn wikidot_line_head_resolves_to_div(line: &str) -> bool {
    let mut trimmed = line.trim_start_matches([' ', '\t']);
    let mut stripped_join = false;
    while trimmed
        .get(..8)
        .is_some_and(|head| head.eq_ignore_ascii_case("[[/div]]"))
        && trimmed[8..].starts_with("[[")
    {
        trimmed = &trimmed[8..];
        stripped_join = true;
    }
    if stripped_join {
        if !trimmed
            .get(..5)
            .is_some_and(|head| head.eq_ignore_ascii_case("[[div"))
        {
            return false;
        }
        let Some(head_end) = trimmed.find("]]") else {
            return false;
        };
        return trimmed[head_end + 2..]
            .chars()
            .all(|ch| matches!(ch, ' ' | '\t'));
    }
    if trimmed
        .get(..5)
        .is_some_and(|head| head.eq_ignore_ascii_case("[[div"))
    {
        return true;
    }
    let mut rest = trimmed;
    if !rest.starts_with("[[") {
        return false;
    }
    rest = &rest[2..];
    let mut name = String::new();
    loop {
        if let Some(after) = rest.strip_prefix("[!--") {
            let Some(end) = after.find("--]") else {
                return false;
            };
            rest = &after[end + 3..];
            continue;
        }
        if rest.starts_with("[[") {
            let inner = &rest[2..];
            let keyword = ["iftags", "ifcategory"].into_iter().find(|kw| {
                inner.len() > kw.len()
                    && inner
                        .get(..kw.len())
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(kw))
                    && !matches!(inner.as_bytes()[kw.len()], b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.')
            });
            let Some(keyword) = keyword else {
                return false;
            };
            let closer = if keyword == "iftags" {
                "[[/iftags]]"
            } else {
                "[[/ifcategory]]"
            };
            let Some(head_end) = inner.find("]]") else {
                return false;
            };
            let after_head = &inner[head_end + 2..];
            let Some(close_pos) = find_ascii_case_insensitive(after_head, closer) else {
                return false;
            };
            rest = &after_head[close_pos + closer.len()..];
            continue;
        }
        let mut chars = rest.chars();
        match chars.next() {
            Some(ch) if ch.is_alphanumeric() || matches!(ch, '-' | '.') => {
                name.push(ch);
                rest = chars.as_str();
            }
            _ => break,
        }
    }
    if !name.eq_ignore_ascii_case("div") {
        return false;
    }
    let rest = rest.strip_prefix(['_', '=']).unwrap_or(rest);
    let Some(head_end) = rest.find("]]") else {
        return false;
    };
    rest[head_end + 2..]
        .chars()
        .all(|ch| matches!(ch, ' ' | '\t'))
}

fn wikidot_div_head_fuses_later_closed_footnote(
    source: &str,
    opener_start: usize,
    head_end: usize,
) -> bool {
    const OPEN: &str = "[[footnote]]";
    const CLOSE: &str = "[[/footnote]]";
    let Some(head_close) = source
        .get(opener_start + 5..)
        .and_then(|rest| rest.find("]]"))
    else {
        return false;
    };
    let head_close_at = opener_start + 5 + head_close;
    if source[opener_start + 5..head_close_at].trim().is_empty() {
        return false;
    }
    let after_head = head_close_at + 2;
    let Some(tail) = source.get(after_head..head_end) else {
        return false;
    };
    if !tail
        .trim_matches([' ', '\t', '\r', '\n'])
        .eq_ignore_ascii_case(OPEN)
    {
        return false;
    }
    let Some(closer) = find_ascii_case_insensitive(&source[head_end..], CLOSE)
        .map(|offset| head_end + offset)
    else {
        return false;
    };
    let head_line_start = source[..opener_start]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let closer_line_start = source[..closer].rfind('\n').map_or(0, |index| index + 1);
    closer_line_start > head_line_start
        && source[closer_line_start..closer].trim().is_empty()
}

fn wikidot_inline_bare_div_close_crosses_collapsible(
    source: &str,
    head_end: usize,
) -> bool {
    let rest = &source[head_end..];
    let Some(div_close) = find_ascii_case_insensitive(rest, "[[/div]]") else {
        return false;
    };
    find_ascii_case_insensitive(rest, "[[/collapsible]]")
        .is_some_and(|close| close < div_close)
}

fn wikidot_div_head_then_closed_footnote(source: &str, opener_start: usize) -> bool {
    const OPEN: &str = "[[footnote]]";
    const FOOTNOTE_CLOSE: &str = "[[/footnote]]";
    const DIV_CLOSE: &str = "[[/div]]";
    let Some(head_size) = source
        .get(opener_start + 5..)
        .and_then(|rest| rest.find("]]"))
    else {
        return false;
    };
    let head = &source[opener_start + 5..opener_start + 5 + head_size];
    if !head.contains("=\"") {
        return false;
    }
    let after_head = opener_start + 5 + head_size + 2;
    let first = source[after_head..]
        .char_indices()
        .find_map(|(offset, ch)| (!ch.is_whitespace()).then_some(after_head + offset))
        .unwrap_or(source.len());
    if !source[first..].starts_with(OPEN) {
        return false;
    }
    let mut search = first + OPEN.len();
    let footnote_close = loop {
        let Some(offset) = source[search..].find(FOOTNOTE_CLOSE) else {
            break None;
        };
        let candidate = search + offset;
        if !crate::parsing::wikidot_math_swallows_position(source, candidate) {
            break Some(candidate);
        }
        search = candidate + FOOTNOTE_CLOSE.len();
    };
    let Some(footnote_close) = footnote_close else {
        return false;
    };
    let Some(div_close) = find_ascii_case_insensitive(
        &source[footnote_close + FOOTNOTE_CLOSE.len()..],
        DIV_CLOSE,
    )
    .map(|offset| footnote_close + FOOTNOTE_CLOSE.len() + offset) else {
        return false;
    };
    let footnote_line_start = source[..first].rfind('\n').map_or(0, |index| index + 1);
    let div_close_line_start =
        source[..div_close].rfind('\n').map_or(0, |index| index + 1);
    div_close_line_start > footnote_line_start
}

fn wikidot_div_same_line_swallow_end(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> Option<usize> {
    let source = parser.full_text().inner();
    let bytes = source.as_bytes();
    if !bytes
        .get(opener_start + 5)
        .is_some_and(|byte| byte.is_ascii_whitespace())
    {
        return None;
    }
    let head_close = source[opener_start + 5..].find("]]")? + opener_start + 5 + 2;
    let mut rest = head_close;
    while bytes.get(rest) == Some(&b' ') {
        rest += 1;
    }
    if bytes.get(rest) == Some(&b'\n') || rest == source.len() {
        return None;
    }
    let mut index = parser.current().span.start;
    let (attrs_end, line_end) = loop {
        let close = source[index..].find("]]")? + index;
        let mut end = close + 2;
        while bytes.get(end) == Some(&b' ') {
            end += 1;
        }
        if bytes.get(end) == Some(&b'\n') {
            break (close, end + 1);
        }
        index = close + 2;
    };
    if find_ascii_case_insensitive(&source[head_close..line_end], "[[footnote]]")
        .is_some()
    {
        return None;
    }
    let closer = find_ascii_case_insensitive(&source[line_end..], "[[/div]]")? + line_end;
    if !source[line_end..closer]
        .chars()
        .all(|character| character.is_whitespace())
    {
        return None;
    }
    if source[opener_start + 5..attrs_end].contains("=\"") {
        return None;
    }
    Some(closer + "[[/div]]".len())
}

fn wikidot_div_follows_inline_structural_close(
    parser: &Parser<'_, '_>,
    body_start: BlockBodyStart,
) -> bool {
    let source = parser.full_text().inner();
    let head_end = parser.current().span.start;
    let literal_end = if body_start == BlockBodyStart::NextPhysicalLine {
        source[..head_end].trim_end_matches(['\r', '\n']).len()
    } else {
        head_end
    };
    let line_start = source[..literal_end]
        .rfind('\n')
        .map_or(0, |offset| offset + 1);
    let opener_start = source[line_start..literal_end]
        .rfind("[[")
        .map_or(line_start, |offset| line_start + offset);
    let prefix = source[line_start..opener_start].trim_end();
    if prefix
        .get(prefix.len().saturating_sub(7)..)
        .is_some_and(|close| {
            close.eq_ignore_ascii_case("[[/ul]]") || close.eq_ignore_ascii_case("[[/ol]]")
        })
    {
        return true;
    }
    parser.accepts_partial() == AcceptsPartial::ListItem
        && prefix
            .get(prefix.len().saturating_sub(8)..)
            .is_some_and(|close| close.eq_ignore_ascii_case("[[/div]]"))
}

fn wikidot_div_is_inline_scored_line_literal(
    parser: &Parser<'_, '_>,
    arguments_empty: bool,
    body_start: BlockBodyStart,
    owner_start: usize,
    flag_score: bool,
) -> bool {
    if !flag_score
        || !arguments_empty
        || body_start != BlockBodyStart::Inline
        || parser.current().token == Token::LeftBlockEnd
    {
        return false;
    }
    let source = parser.full_text().inner();
    let line_start = source[..owner_start]
        .rfind('\n')
        .map_or(0, |offset| offset + 1);
    source[line_start..owner_start]
        .trim_matches([' ', '\t'])
        .is_empty()
}

fn wikidot_div_block_follows_break(parser: &Parser<'_, '_>) -> bool {
    let mut probe = parser.clone();
    if probe.step().is_err() {
        return false;
    }
    while probe.current().token == Token::Whitespace {
        if probe.step().is_err() {
            return false;
        }
    }
    matches!(
        probe.current().token,
        Token::LeftBlock | Token::LeftBlockStar
    ) && probe
        .wikidot_block_pair_at_head_byte(probe.current().span.start)
        .is_some()
}

fn wikidot_next_line_opens_div(source: &str, mut position: usize) -> bool {
    let bytes = source.as_bytes();
    let mut crossed_line = false;
    while matches!(bytes.get(position), Some(b'\n' | b'\r')) {
        crossed_line = true;
        position += 1;
    }
    if !crossed_line {
        return false;
    }
    let line_end = source[position..]
        .find('\n')
        .map_or(source.len(), |offset| position + offset);
    let line = source[position..line_end].trim_start_matches([' ', '\t']);
    let Some(head) = line.get(..5) else {
        return false;
    };
    head.eq_ignore_ascii_case("[[div")
        && matches!(
            line.as_bytes().get(5),
            Some(b']' | b' ' | b'\t' | b'_' | b'=')
        )
}

fn wikidot_div_head_recovers_as_plain_fallback(
    parser: &Parser<'_, '_>,
    owner_start: usize,
) -> bool {
    let source = parser.full_text().inner();
    let head_end = parser.current().span.start;
    let Some(head) = source.get(owner_start..head_end) else {
        return false;
    };
    if head.contains(['\r', '\n']) {
        return true;
    }
    let head_end = head.find("]]").unwrap_or(head.len());
    head[..head_end].contains("[[/")
}

fn wikidot_div_line_has_segment(parser: &Parser<'_, '_>, owner_start: usize) -> bool {
    let source = parser.full_text().inner();
    let line_start = source[..owner_start]
        .rfind('\n')
        .map_or(0, |offset| offset + 1);
    let line_end = source[owner_start..]
        .find('\n')
        .map_or(source.len(), |offset| owner_start + offset);
    let line = source[line_start..line_end].to_ascii_lowercase();
    line.matches("[[iftags").count() > usize::from(parser.head_had_segment())
        || line.contains("[[ifcategory")
}

fn wikidot_nested_div_literal<'t>(
    parser: &mut Parser<'_, 't>,
    source: &'t str,
    opener_start: usize,
    literal_end: usize,
    trailing_break: bool,
) -> (Elements<'t>, bool) {
    let line_start = source[..opener_start]
        .rfind('\n')
        .map_or(0, |offset| offset + 1);
    let line_broken = line_start > 0
        && source.as_bytes()[line_start - 1] == b'\n'
        && source[line_start..opener_start].trim().is_empty();
    let after = source[literal_end..]
        .strip_prefix("\r\n")
        .or_else(|| source[literal_end..].strip_prefix('\n'))
        .unwrap_or_default();
    let closes_next = after
        .trim_start_matches([' ', '\t'])
        .to_ascii_lowercase()
        .starts_with("[[/div]]");
    let trailing_break = trailing_break && !closes_next;
    let inline_after_outer_div_line = !trailing_break
        && source[..opener_start]
            .trim_end_matches(['\r', '\n'])
            .rsplit(['\r', '\n'])
            .next()
            .is_some_and(|line| line.trim().eq_ignore_ascii_case("[[div]]"));
    if parser.wikidot_line_follows_block() && !inline_after_outer_div_line {
        parser.mark_wikidot_bare_div_literal();
        let start = if line_broken {
            line_start - 1
        } else {
            opener_start
        };
        let literal = Element::Text(discard_wikidot_controls(
            elide_comments_from_literal(&source[start..literal_end]),
        ));
        if trailing_break {
            (Elements::Multiple(vec![literal, Element::LineBreak]), false)
        } else {
            (Elements::Single(literal), false)
        }
    } else {
        let literal = Element::Text(discard_wikidot_controls(
            elide_comments_from_literal(&source[opener_start..literal_end]),
        ));
        let before_break = &source[..line_start];
        let before_line = before_break
            .strip_suffix("\r\n")
            .or_else(|| before_break.strip_suffix('\n'))
            .unwrap_or(before_break);
        let previous_line_has_text = line_broken
            && source[line_start..opener_start].is_empty()
            && before_line
                .rsplit(['\r', '\n'])
                .next()
                .is_some_and(|line| !line.trim().is_empty());
        let mut elements = Vec::new();
        if previous_line_has_text {
            elements.push(Element::LineBreak);
        }
        elements.push(literal);
        if trailing_break {
            elements.push(Element::LineBreak);
        }
        match elements.as_slice() {
            [element] => (Elements::Single(element.clone()), true),
            _ => (Elements::Multiple(elements), true),
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct DivLiteralRecoveryContext {
    owner_start: usize,
    body_start: BlockBodyStart,
    flag_score: bool,
    follows_inline_structural_close: bool,
    inline_surplus: bool,
}

#[inline(never)]
fn try_parse_wikidot_nested_empty_inline_div<'r, 't>(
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

fn try_recover_wikidot_div_literal<'r, 't>(
    parser: &mut Parser<'r, 't>,
    arguments: &mut Arguments<'t>,
    ctx: DivLiteralRecoveryContext,
) -> Result<Option<ParseSuccess<'r, 't, Elements<'t>>>, ParseError>
where
    'r: 't,
{
    let DivLiteralRecoveryContext {
        owner_start,
        body_start,
        flag_score,
        follows_inline_structural_close,
        inline_surplus,
    } = ctx;
    let arguments_empty = arguments.is_empty();
    if !parser.settings().layout.legacy() {
        return Ok(None);
    }
    let head_started_physical_line =
        wikidot_div_head_started_physical_line(parser, body_start);
    if parser.settings().mode != WikitextMode::List
        && parser.in_wikidot_div_body()
        && !flag_score
        && body_start == BlockBodyStart::Inline
        && head_started_physical_line
        && !parser.in_native_blockquote_line()
        && parser.current().token == Token::LeftBlockEnd
        && let Some(parsed) =
            try_parse_wikidot_nested_empty_inline_div(parser, arguments, owner_start)
    {
        return Ok(Some(ParseSuccess::new(
            Elements::Single(parsed),
            Vec::new(),
            false,
        )));
    }
    if parser.head_had_segment() && body_start == BlockBodyStart::Inline {
        return Ok(None);
    }
    let inline_scored_line_literal = wikidot_div_is_inline_scored_line_literal(
        parser,
        arguments_empty,
        body_start,
        owner_start,
        flag_score,
    );
    let source = parser.full_text().inner();

    let crossed_enclosing_list_close = parser.wikidot_li_pairing_depth() > 0 && {
        let rest_of_line = source[owner_start..]
            .split('\n')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let div_close = rest_of_line.find("[[/div]]");
        let list_close = rest_of_line
            .find("[[/ul]]")
            .into_iter()
            .chain(rest_of_line.find("[[/ol]]"))
            .min();
        matches!((list_close, div_close), (Some(lc), Some(dc)) if lc < dc)
    };
    if parser.settings().mode != WikitextMode::List
        && !parser.in_wikidot_div_body()
        && !parser.in_native_blockquote_line()
        && !crossed_enclosing_list_close
        && body_start == BlockBodyStart::Inline
        && parser.has_body_end_block_on_line(&BLOCK_DIV)
        && (!flag_score || inline_scored_line_literal)
        && !wikidot_div_line_has_segment(parser, owner_start)
        && !wikidot_div_head_recovers_as_plain_fallback(parser, owner_start)
        && !inline_surplus
    {
        let line_start = source[..owner_start]
            .rfind('\n')
            .map_or(0, |offset| offset + 1);
        let in_inline_container =
            parser.wikidot_format_collection_body() || parser.in_wikidot_anchor_body();
        let line_started_after_physical_newline = line_start > 0
            && !in_inline_container
            && source[line_start..owner_start]
                .trim_matches([' ', '\t'])
                .is_empty();
        let starts_with_bounded_span = if flag_score {
            false
        } else if let Some(outcome) = parser.wikidot_div_bounded_span_outcome(owner_start)
        {
            outcome
        } else {
            let mutable_state = parser.get_mutable_state();
            let mut span = parser.clone();
            let outcome = if span.get_optional_space().is_ok()
                && span.current().token == Token::LeftBlock
            {
                let span_head = span.get_block_name(false).ok().map(|head| {
                    (
                        head.name.eq_ignore_ascii_case("span")
                            && span.head_word_is_actionable(
                                &head.name,
                                matches!(head.name, Cow::Borrowed(_)),
                                head.had_segment,
                            ),
                        head.in_head,
                    )
                });
                span_head.is_some_and(|(is_span, in_head)| {
                    is_span
                        && {
                            span.set_block(&BLOCK_SPAN);
                            span.get_head_map_with_body_start_wikidot(
                                &BLOCK_SPAN,
                                in_head,
                            )
                            .and_then(|_| span.get_body_text(&BLOCK_SPAN))
                            .is_ok()
                        }
                        && {
                            let mut outer = parser.clone();
                            let outer_end = outer
                                .get_body_text(&BLOCK_DIV)
                                .ok()
                                .map(|_| outer.current().span.start);
                            outer_end.is_some_and(|outer_end| {
                                span.current().span.start < outer_end
                            })
                        }
                })
            } else {
                false
            };
            parser.reset_mutable_state(mutable_state);
            parser.cache_wikidot_div_bounded_span(owner_start, outcome);
            outcome
        };
        if !flag_score && starts_with_bounded_span {
            let literal_end = parser.current().span.start;
            let literal = Element::Text(discard_wikidot_controls(
                elide_comments_from_literal(&source[owner_start..literal_end]),
            ));
            let elements = if line_started_after_physical_newline {
                Elements::Multiple(vec![Element::LineBreak, literal])
            } else {
                literal.into()
            };
            return Ok(Some(ParseSuccess::new(elements, Vec::new(), true)));
        }
        let body_start = parser.current().span.start;
        let mut probe = parser.clone();
        let body_text = probe.get_body_text(&BLOCK_DIV)?;
        let owner_end = probe.current().span.start;
        let closer_start = body_start + body_text.len();
        // L85 scope-5: in item bodies a newline swallowed before a literal
        // div becomes a break element (single newline, e25) or nothing
        // (blank line joins directly, e17); elsewhere the old literal
        // slice is kept.
        let li_body = parser.wikidot_li_inside_item_body();
        let blank_before = li_body && line_started_after_physical_newline && {
            let bytes = &source.as_bytes()[..owner_start];
            let mut i = bytes.len();
            while i > 0 && (bytes[i - 1] == b' ' || bytes[i - 1] == b'\t') {
                i -= 1;
            }
            let mut newlines = 0;
            while i > 0 && bytes[i - 1] == b'\n' {
                newlines += 1;
                i -= 1;
            }
            newlines >= 2
        };
        let restore_break =
            li_body && line_started_after_physical_newline && !blank_before;
        let literal_start = if line_started_after_physical_newline
            && !(li_body && (blank_before || restore_break))
        {
            line_start - 1
        } else if li_body && (blank_before || restore_break) {
            line_start
        } else {
            owner_start
        };
        let doc_start_bare = line_start == 0
            && source[..owner_start].trim_matches([' ', '\t']).is_empty()
            && wikidot_next_line_opens_div(source, owner_end);
        let literal_end = if doc_start_bare {
            owner_end
        } else if source.as_bytes().get(owner_end) == Some(&b'\n') {
            owner_end + 1
        } else {
            owner_end
        };
        let paragraph_safe = !line_started_after_physical_newline && !doc_start_bare;
        let bytes = source.as_bytes();
        let single_newline_before = line_started_after_physical_newline
            && bytes.get(line_start.wrapping_sub(2)) != Some(&b'\n');
        let column_zero = line_start == owner_start;
        let previous_line_is_code_or_collapsible_close = line_start > 1 && {
            let previous_end = line_start - 1;
            let previous_start = source[..previous_end]
                .rfind('\n')
                .map_or(0, |offset| offset + 1);
            source[previous_start..previous_end]
                .trim_end_matches([' ', '\t', '\r'])
                .to_ascii_lowercase()
                .ends_with("[[/collapsible]]")
                || source[previous_start..previous_end]
                    .trim_end_matches([' ', '\t', '\r'])
                    .to_ascii_lowercase()
                    .ends_with("[[/code]]")
        };
        let bare_after_block = parser.wikidot_line_follows_block()
            && arguments_empty
            && single_newline_before
            && column_zero
            && previous_line_is_code_or_collapsible_close;
        if !paragraph_safe {
            if bare_after_block {
                parser.mark_wikidot_bare_div_literal();
            } else {
                parser.mark_wikidot_div_literal_recovered();
            }
        }
        let mut elements = vec![Element::Text(discard_wikidot_controls(
            elide_comments_from_literal(&source[literal_start..body_start]),
        ))];
        let mut errors = Vec::new();
        let mut degraded_from = None;
        while parser.current().span.start < closer_start {
            let before = parser.current().span.start;
            let checkpoint = parser.clone();
            match consume(parser) {
                Ok(success) => {
                    if parser.current().span.start == before {
                        parser.update(&checkpoint);
                        degraded_from = Some(before);
                        break;
                    }
                    let (item, item_errors, _) = success.into();
                    elements.extend(item.as_ref().iter().cloned());
                    errors.extend(item_errors);
                }
                Err(error) => {
                    parser.update(&checkpoint);
                    errors.push(error);
                    degraded_from = Some(before);
                    break;
                }
            }
        }
        if let Some(from) = degraded_from {
            while parser.current().span.start < owner_end {
                if parser.step().is_err() {
                    break;
                }
            }
            elements.push(Element::Text(discard_wikidot_controls(
                elide_comments_from_literal(&source[from..literal_end]),
            )));
        } else {
            if parser.current().span.start == closer_start
                && !wikidot_div_close_leaves_end_block_link(source, owner_end)
            {
                while parser.current().span.start < owner_end {
                    if parser.step().is_err() {
                        break;
                    }
                }
                elements.push(Element::Text(discard_wikidot_controls(
                    elide_comments_from_literal(&source[closer_start..owner_end]),
                )));
            }
            if parser.in_wikidot_anchor_body()
                && parser.current().span.start == owner_end
                && wikidot_next_line_opens_div(source, owner_end)
            {
                while matches!(
                    parser.current().token,
                    Token::Whitespace | Token::LineBreak | Token::ParagraphBreak
                ) {
                    if parser.step().is_err() {
                        break;
                    }
                }
            }
            // L85 scope-5: in item bodies the newline after a literal div
            // is left for the real break token (e25/e18/e32 trail it bare);
            if literal_end > owner_end
                && parser.current().span.start == owner_end
                && !parser.wikidot_li_inside_item_body()
                && !in_inline_container
                && !(parser.current().token == Token::ParagraphBreak
                    && (paragraph_safe || !wikidot_div_block_follows_break(parser)))
                && !(parser.current().token == Token::LineBreak
                    && !parser.in_footnote()
                    && !bare_after_block
                    && !wikidot_div_block_follows_break(parser))
            {
                elements.push(text!("\n"));
            }
        }
        let mut elements = if paragraph_safe {
            elements
        } else {
            let mut merged: Vec<Element<'t>> = Vec::with_capacity(elements.len());
            for element in elements {
                match element {
                    Element::Text(text) => {
                        if let Some(Element::Text(previous)) = merged.last_mut() {
                            *previous = Cow::Owned(format!("{previous}{text}"));
                        } else {
                            merged.push(Element::Text(text));
                        }
                    }
                    element => merged.push(element),
                }
            }
            merged
        };
        if restore_break {
            elements.insert(0, Element::LineBreak);
        }
        if bare_after_block {
            if let Some(Element::Text(text)) = elements.first_mut()
                && let Some(stripped) = text.strip_prefix('\n')
            {
                *text = Cow::Owned(stripped.to_owned());
            }
            elements.insert(0, Element::LineBreak);
        }
        let elements = match elements.len() {
            1 => Elements::Single(elements.into_iter().next().unwrap()),
            _ => Elements::Multiple(elements),
        };
        return Ok(Some(ParseSuccess::new(elements, errors, paragraph_safe)));
    }

    // Scan-paired multiline heads form (like their top-level siblings);
    // only unpaired mid-line heads (and single-line ones) recover literal.
    // Inside scored (literal-alias) bodies recovery still wins: those are
    // error-recovery contexts where mid-line heads stay literal.
    // A mid-line head whose pair body is whitespace-only also forms: the
    // pair scanner only pairs such a head when it sits inside a div body
    // with nothing but whitespace before the closer (the midline pair
    // surgery in block_pairs.rs), which is exactly the shape live forms
    // as a real (usually vanishing) nested div (probes
    // muse-probe-exhibit-d2-*).
    let paired_multiline_head = !parser.in_wikidot_literal_alias_body()
        && match body_start {
            BlockBodyStart::NextPhysicalLine => parser
                .wikidot_block_pair_at_head_byte(owner_start)
                .is_some(),
            BlockBodyStart::Inline => parser
                .wikidot_block_pair_at_head_byte(owner_start)
                .is_some_and(|pair| {
                    !pair.exhibited
                        && source[parser.current().span.start..pair.closer_byte]
                            .chars()
                            .all(|c| matches!(c, ' ' | '\t' | '\n' | '\r'))
                }),
        };
    if parser.in_wikidot_div_body()
        && (!head_started_physical_line
            || inline_scored_line_literal
                && (parser.in_wikidot_literal_alias_body()
                    || parser.has_body_end_block_on_line(&BLOCK_DIV)))
        && !follows_inline_structural_close
        && !paired_multiline_head
    {
        let head_end = parser.current().span.start;
        let literal_end = if body_start == BlockBodyStart::NextPhysicalLine {
            source[..head_end].trim_end_matches(['\r', '\n']).len()
        } else {
            head_end
        };
        let line_start = source[..literal_end]
            .rfind('\n')
            .map_or(0, |offset| offset + 1);
        let opener_start = if owner_start >= line_start
            && owner_start <= literal_end
            && source[owner_start..].starts_with("[[")
        {
            owner_start
        } else {
            source[line_start..literal_end]
                .rfind("[[")
                .map_or(line_start, |offset| line_start + offset)
        };
        let (elements, paragraph_safe) = wikidot_nested_div_literal(
            parser,
            source,
            opener_start,
            literal_end,
            body_start == BlockBodyStart::NextPhysicalLine,
        );
        return Ok(Some(ParseSuccess::new(
            elements,
            Vec::new(),
            paragraph_safe,
        )));
    }

    Ok(None)
}

fn wikidot_concat_text_literals<'t>(elements: &[Element<'t>]) -> Option<String> {
    let mut out = String::new();
    for element in elements {
        match element {
            Element::Text(text) => out.push_str(text.as_ref()),
            _ => return None,
        }
    }
    Some(out)
}

fn wikidot_literal_list_item_close_name(text: &str) -> Option<String> {
    let trimmed = text.trim();
    let inner = trimmed.strip_prefix("[[/")?.strip_suffix("]]")?.trim();
    if inner.is_empty() {
        return None;
    }
    if !inner
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return None;
    }
    Some(inner.to_ascii_lowercase())
}

fn wikidot_collect_text_for_literal_scan<'t>(elements: &[Element<'t>], out: &mut String) {
    for element in elements {
        match element {
            Element::Text(text) => out.push_str(text.as_ref()),
            Element::Container(container) => {
                wikidot_collect_text_for_literal_scan(container.elements(), out);
            }
            Element::List { items, .. } => {
                for item in items {
                    let ListItem::Elements { elements, .. } = item else {
                        continue;
                    };
                    wikidot_collect_text_for_literal_scan(elements, out);
                }
            }
            _ => {}
        }
    }
}

fn wikidot_prefix_has_literal_block_opener<'t>(
    prefix: &[Element<'t>],
    name: &str,
) -> bool {
    let mut hay = String::new();
    wikidot_collect_text_for_literal_scan(prefix, &mut hay);
    let hay = hay.to_ascii_lowercase();
    let needle = format!("[[{name}]]");
    hay.contains(&needle)
}

fn wikidot_div_has_plain_opener_listed_close(
    source: &str,
    body_start: usize,
    closer: usize,
) -> bool {
    let body = source.get(body_start..closer).unwrap_or("");
    let mut lines = body.lines().enumerate().collect::<Vec<_>>();
    lines.retain(|(_, line)| !line.trim().is_empty());
    for (index, opener_line) in &lines {
        let opener = opener_line.trim();
        let Some(name) = opener
            .strip_prefix("[[")
            .and_then(|inner| inner.strip_suffix("]]"))
        else {
            continue;
        };
        if name.starts_with('/')
            || name.is_empty()
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        {
            continue;
        }
        let close = format!("[[/{}]]", name.to_ascii_lowercase());
        if lines.iter().skip(index + 1).any(|(_, line)| {
            let trimmed = line.trim_start();
            let Some(marked) = trimmed
                .strip_prefix("* ")
                .or_else(|| trimmed.strip_prefix("# "))
            else {
                return false;
            };
            !trimmed.starts_with("** ")
                && !trimmed.starts_with("## ")
                && marked.trim().eq_ignore_ascii_case(&close)
        }) {
            return true;
        }
    }
    false
}

fn wikidot_div_try_hoist_trailing_literal_close_lists<'t>(
    elements: &mut Vec<Element<'t>>,
    attributes: &AttributeMap<'t>,
    flag_score: bool,
) -> Option<Vec<Element<'t>>> {
    if flag_score || !attributes.get().is_empty() {
        return None;
    }
    let mut hoisted = Vec::new();
    while let Some(Element::List {
        items,
        wikidot_explicit_block: false,
        ..
    }) = elements.last()
    {
        if items.len() != 1 {
            break;
        }
        let ListItem::Elements {
            elements: item_elements,
            ..
        } = &items[0]
        else {
            break;
        };
        let Some(concat) = wikidot_concat_text_literals(item_elements) else {
            break;
        };
        let Some(close_name) = wikidot_literal_list_item_close_name(&concat) else {
            break;
        };
        let Some((_, prefix)) = elements.split_last() else {
            break;
        };
        if !wikidot_prefix_has_literal_block_opener(prefix, &close_name) {
            break;
        }
        let list = elements.pop().expect("last is list");
        hoisted.insert(0, list);
    }
    (!hoisted.is_empty()).then_some(hoisted)
}

fn wikidot_div_close_leaves_end_block_link(source: &str, owner_end: usize) -> bool {
    let bytes = source.as_bytes();
    let mut head = owner_end;
    let spaced = !source[head..].starts_with("[[");
    if spaced {
        while matches!(bytes.get(head), Some(b' ' | b'\t')) {
            head += 1;
        }
    }
    if !source[head..].starts_with("[[") {
        return false;
    }
    let Some(relative) = source[head + 2..].find("]]") else {
        return false;
    };
    let name = &source[head + 2..head + 2 + relative];
    if !spaced {
        return name.contains([' ', '\t']);
    }
    bytes.get(head + 2).is_some_and(u8::is_ascii_alphanumeric)
        && !matches!(
            name.trim_end_matches('_').to_ascii_lowercase().as_str(),
            "div" | "span" | "footnote"
        )
}

fn strip_yielded_div_break(elements: &mut [Element<'_>]) {
    let Some(Element::Container(container)) = elements.last_mut() else {
        return;
    };
    if container.ctype() != ContainerType::Paragraph {
        return;
    }
    let inner = container.elements_mut();
    if matches!(inner.last(), Some(Element::LineBreak)) {
        inner.pop();
    }
}

#[inline(never)]
fn only_footnote_block<'t>(elements: &[Element<'t>]) -> Option<Element<'t>> {
    match elements {
        [block @ Element::FootnoteBlock { .. }] => Some(block.clone()),
        [Element::Container(container)]
            if container.ctype() == ContainerType::Paragraph =>
        {
            match container.elements() {
                [block @ Element::FootnoteBlock { .. }] => Some(block.clone()),
                _ => None,
            }
        }
        _ => None,
    }
}

fn unwrap_wikidot_scored_div_paragraph_after_blockquote(elements: &mut Vec<Element<'_>>) {
    let mut index = 0usize;
    while index < elements.len() {
        let blockquote = matches!(
            elements.get(index),
            Some(Element::Container(container))
                if container.ctype() == ContainerType::Blockquote
        );
        if blockquote
            && matches!(
                elements.get(index + 1),
                Some(Element::Container(container))
                    if container.ctype() == ContainerType::Paragraph
            )
        {
            let Element::Container(container) = elements.remove(index + 1) else {
                unreachable!();
            };
            let inner: Vec<Element<'_>> = container.into();
            let added = inner.len();
            for (offset, child) in inner.into_iter().enumerate() {
                elements.insert(index + 1 + offset, child);
            }
            index += 1 + added;
        } else {
            index += 1;
        }
    }
}

fn wrap_wikidot_bare_inner_div_literal_paragraph(elements: &mut Vec<Element<'_>>) {
    if elements.len() < 2
        || !elements
            .iter()
            .all(|element| matches!(element, Element::Text(_)))
    {
        return;
    }
    let mut combined = String::new();
    for element in elements.iter() {
        let Element::Text(text) = element else {
            return;
        };
        combined.push_str(text);
    }
    let lower = combined.to_ascii_lowercase();
    if !lower.starts_with("[[div]]") || lower.len() == "[[div]]".len() {
        return;
    }
    let wrapped = std::mem::take(elements);
    elements.push(Element::Container(Container::new(
        ContainerType::Paragraph,
        wrapped,
        AttributeMap::new(),
    )));
}

fn skip_wikidot_scored_div_leading_comments<'r, 't>(parser: &mut Parser<'r, 't>)
where
    'r: 't,
{
    loop {
        let mut probe = parser.clone();
        while matches!(
            probe.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) {
            if probe.step().is_err() {
                return;
            }
        }
        if probe.current().token == Token::Whitespace && probe.step().is_err() {
            return;
        }
        if probe.current().token != Token::LeftComment {
            return;
        }
        let Ok(comment) =
            crate::parsing::rule::impls::RULE_COMMENT.try_consume(&mut probe)
        else {
            return;
        };
        if !matches!(comment.item, Elements::None) {
            return;
        }
        if probe.current().token == Token::Whitespace && probe.step().is_err() {
            return;
        }
        if !matches!(
            probe.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) || probe.step().is_err()
        {
            return;
        }
        parser.update(&probe);
    }
}

fn wikidot_div_opened_in_deflist_value(source: &str, opener_start: usize) -> bool {
    let line_start = source[..opener_start].rfind('\n').map_or(0, |i| i + 1);
    let prefix = &source[line_start..opener_start];
    prefix.starts_with(": ") && prefix.contains(" : ")
}

fn normalize_wikidot_div_elements(
    elements: &mut Vec<Element<'_>>,
    flag_score: bool,
    trailing_raw: crate::tree::WikidotTrailingRawShape,
    in_deflist_value: bool,
) {
    if flag_score {
        let mut coalesced: Vec<Element<'_>> = Vec::with_capacity(elements.len());
        for element in elements.drain(..) {
            match (coalesced.last_mut(), element) {
                (Some(Element::Text(previous)), Element::Text(text))
                    if previous.chars().any(|c| !c.is_whitespace())
                        || text.chars().any(|c| !c.is_whitespace()) =>
                {
                    previous.to_mut().push_str(&text);
                }
                (_, element) => coalesced.push(element),
            }
        }
        *elements = coalesced;
        let pair_trailing = trailing_raw == crate::tree::WikidotTrailingRawShape::Pair;
        let mut kept_pair_break = false;
        let item_count = elements.len();
        let mut unwrapped = Vec::with_capacity(item_count.saturating_mul(2));
        let mut previous_unwrapped_paragraph = false;
        for (index, element) in elements.drain(..).enumerate() {
            match element {
                Element::Container(container)
                    if container.ctype() == ContainerType::Paragraph
                        && (index == 0 || index + 1 == item_count)
                        && (!matches!(container.elements(), [Element::LineBreak])
                            || (pair_trailing && index + 1 == item_count)) =>
                {
                    // Live joins the paragraphs of a scored div body with no
                    // separator, so a blank line between runs vanishes.
                    if index > 0 {
                        if !previous_unwrapped_paragraph {
                            unwrapped.push(text!("\n"));
                        } else if in_deflist_value {
                            unwrapped.push(Element::LineBreak);
                        }
                    }
                    // A raw pair's lone-break paragraph unwraps to its
                    // break, which live keeps as a bare <br> at the close
                    // (PARA-RAW-PROBE).
                    kept_pair_break |=
                        matches!(container.elements(), [Element::LineBreak]);
                    unwrapped.extend(Vec::<Element>::from(container));
                    previous_unwrapped_paragraph = true;
                }
                element => {
                    if index > 0
                        && !matches!(element, Element::LineBreak | Element::LineBreaks(_))
                        && !matches!(
                            unwrapped.last(),
                            Some(Element::LineBreak | Element::LineBreaks(_))
                        )
                    {
                        unwrapped.push(text!("\n"));
                    }
                    unwrapped.push(element);
                    previous_unwrapped_paragraph = false;
                }
            }
        }
        *elements = unwrapped;
        while !kept_pair_break
            && matches!(
                elements.last(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            )
        {
            elements.pop();
        }
        let is_scored_div = |element: &Element<'_>| {
            matches!(element, Element::Container(container)
                if container.ctype() == ContainerType::Div
                    && !container.elements().iter().any(|child| matches!(child,
                        Element::Container(paragraph)
                            if paragraph.ctype() == ContainerType::Paragraph)))
        };
        let is_break = |element: &Element<'_>| {
            matches!(element, Element::LineBreak | Element::LineBreaks(_))
                || matches!(element, Element::Text(text) if text == "\n")
        };
        let mut kept: Vec<Element<'_>> = Vec::with_capacity(elements.len());
        let mut previous_was_scored_div = false;
        for (index, element) in elements.iter().enumerate() {
            if previous_was_scored_div && is_break(element) {
                let next_content =
                    elements[index + 1..].iter().find(|next| !is_break(next));
                let keep_break =
                    matches!(element, Element::LineBreak | Element::LineBreaks(_))
                        && next_content.is_some_and(|next| !is_scored_div(next));
                if !keep_break {
                    continue;
                }
            }
            previous_was_scored_div = is_scored_div(element);
            kept.push(element.clone());
        }
        *elements = kept;
        let mut cleaned = Vec::with_capacity(elements.len());
        for element in elements.drain(..) {
            let redundant_newline_after_nested_div =
                matches!(&element, Element::Text(text) if text == "\n")
                    && matches!(cleaned.last(), Some(Element::LineBreak | Element::LineBreaks(_)))
                    && cleaned
                        .iter()
                        .rev()
                        .skip(1)
                        .find(|previous| {
                            !matches!(previous, Element::Text(text) if text == "\n")
                        })
                        .is_some_and(|previous| {
                            matches!(previous, Element::Container(container)
                                if container.ctype() == ContainerType::Div)
                        });
            if !redundant_newline_after_nested_div {
                cleaned.push(element);
            }
        }
        *elements = cleaned;
        flatten_div_failed_align_marker_runs(elements);
        unwrap_wikidot_scored_div_paragraph_after_blockquote(elements);
        return;
    }

    wrap_wikidot_bare_inner_div_literal_paragraph(elements);
    if matches!(elements.last(), Some(Element::LineBreak)) {
        elements.pop();
    }
    for index in 1..elements.len() {
        if !matches!(elements[index], Element::LineBreak | Element::LineBreaks(_))
            || !matches!(&elements[index - 1], Element::Container(container)
                if container.ctype() == ContainerType::Div)
        {
            continue;
        }
        let inline_scored_div_follows = matches!(elements.get(index + 1), Some(Element::Text(text))
                if text.to_ascii_lowercase().starts_with("[[div_]]"))
            || matches!(
                elements.get(index + 1..index + 5),
                Some([
                    Element::Text(open),
                    Element::Text(name),
                    Element::Text(score),
                    Element::Text(close),
                ]) if open == "[["
                    && name.eq_ignore_ascii_case("div")
                    && score == "_"
                    && close == "]]"
            );
        if inline_scored_div_follows {
            elements[index] = text!("\n");
        }
    }
    unwrap_wikidot_paragraph_after_explicit_list(elements);
}

fn flatten_div_failed_align_marker_runs(elements: &mut Vec<Element<'_>>) {
    let mut flattened = Vec::with_capacity(elements.len());
    let mut index = 0;
    while index < elements.len() {
        if !matches!(
            elements.get(index),
            Some(Element::Text(text)) if text.starts_with("[[")
        ) {
            flattened.push(elements[index].clone());
            index += 1;
            continue;
        }
        let mut run = String::new();
        let mut end = index;
        while end < elements.len() {
            match &elements[end] {
                Element::Text(text) => run.push_str(text),
                Element::LineBreak | Element::LineBreaks(_) => {}
                _ => break,
            }
            if run.contains("]]") {
                end += 1;
                break;
            }
            end += 1;
        }
        if end > index + 1 {
            let compact = collapse_wikidot_div_literal_marker_whitespace(&run);
            let bare = compact
                .chars()
                .filter(|ch| !ch.is_whitespace())
                .collect::<String>();
            if bare.eq_ignore_ascii_case("[[=]]") || bare.eq_ignore_ascii_case("[[/=]]") {
                flattened.push(Element::Text(Cow::Owned(compact)));
                index = end;
                continue;
            }
        }
        flattened.push(elements[index].clone());
        index += 1;
    }
    *elements = flattened;
}

fn collapse_wikidot_div_literal_marker_whitespace(text: &str) -> String {
    let mut out = text.to_owned();
    let mut index = 0;
    while let Some(start) = out[index..].find("[[") {
        let abs = index + start;
        let Some(close) = out[abs..].find("]]") else {
            break;
        };
        let end = abs + close + 2;
        let marker = &out[abs..end];
        if marker
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect::<String>()
            .eq_ignore_ascii_case("[[=]]")
        {
            out.replace_range(abs..end, "[[=]]");
            index = abs + 5;
        } else if marker
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect::<String>()
            .eq_ignore_ascii_case("[[/=]]")
        {
            out.replace_range(abs..end, "[[/=]]");
            index = abs + 6;
        } else {
            index = end;
        }
    }
    out
}

fn skip_trailing_head_space<'r, 't>(
    parser: &mut Parser<'r, 't>,
    body_start: BlockBodyStart,
) -> Result<BlockBodyStart, ParseError> {
    if parser.current().token != Token::Whitespace {
        return Ok(body_start);
    }
    let mut lookahead = parser.clone();
    lookahead.step()?;
    match lookahead.current().token {
        Token::LineBreak => {
            lookahead.step()?;
            parser.update(&lookahead);
            Ok(BlockBodyStart::NextPhysicalLine)
        }
        Token::ParagraphBreak => {
            parser.update(&lookahead);
            Ok(BlockBodyStart::NextPhysicalLine)
        }
        _ => Ok(body_start),
    }
}

fn is_wikidot_swallowed_anchor_bare_following_block(elem: &Element<'_>) -> bool {
    matches!(
        elem,
        Element::HorizontalRule
            | Element::ClearFloat(_)
            | Element::Code(_)
            | Element::Math { .. }
    ) || matches!(
        elem,
        Element::Container(c) if matches!(c.ctype(), ContainerType::Header(_))
    )
}

fn strip_swallowed_alias_orphan_closer(
    elements: &mut Vec<Element<'_>>,
    closer: &str,
    unwrap_before_hr: bool,
) {
    fn trim_before(items: &mut Vec<Element<'_>>, mut cur: usize) {
        if cur > 0 && matches!(items[cur - 1], Element::LineBreak) {
            items.remove(cur - 1);
            cur -= 1;
        }
        while cur > 0 {
            match &mut items[cur - 1] {
                Element::Raw(raw) if raw.is_empty() => {
                    items.remove(cur - 1);
                    cur -= 1;
                }
                Element::Delayed(_)
                | Element::Partial(PartialElement::WikidotEmptyInlineOwner) => {
                    items.remove(cur - 1);
                    cur -= 1;
                }
                Element::Text(prev) => {
                    let trimmed = prev.trim_end_matches([' ', '\t']);
                    if trimmed.is_empty() {
                        items.remove(cur - 1);
                        cur -= 1;
                    } else {
                        if trimmed.len() != prev.len() {
                            let len = trimmed.len();
                            prev.to_mut().truncate(len);
                        }
                        break;
                    }
                }
                _ => break,
            }
        }
    }

    fn strip_in_slice(
        items: &mut Vec<Element<'_>>,
        closer: &str,
        unwrap_before_hr: bool,
    ) -> bool {
        let mut idx = items.len();
        while idx > 0 {
            idx -= 1;
            let followed_by_hr = unwrap_before_hr
                && idx + 1 < items.len()
                && is_wikidot_swallowed_anchor_bare_following_block(&items[idx + 1]);
            if let Element::Container(container) = &mut items[idx] {
                if strip_in_slice(container.elements_mut(), closer, false) {
                    if container.elements().is_empty() {
                        items.remove(idx);
                    } else if followed_by_hr
                        && container.ctype() == ContainerType::Paragraph
                    {
                        let inner = std::mem::take(container.elements_mut());
                        items.splice(idx..=idx, inner);
                    }
                    return true;
                }
                continue;
            }
            if matches!(
                items[idx],
                Element::Partial(
                    PartialElement::InlineAnchorClose(_)
                        | PartialElement::InlineSpanClose(_)
                )
            ) {
                items.remove(idx);
                trim_before(items, idx);
                return true;
            }
            if matches!(items[idx], Element::Text(_)) {
                let run_end = idx + 1;
                let mut run_start = idx;
                while run_start > 0 && matches!(items[run_start - 1], Element::Text(_)) {
                    run_start -= 1;
                }
                let combined: String = items[run_start..run_end]
                    .iter()
                    .filter_map(|e| match e {
                        Element::Text(t) => Some(t.as_ref()),
                        _ => None,
                    })
                    .collect();
                let lower = combined.to_ascii_lowercase();
                if let Some(pos) = lower.rfind(&closer.to_ascii_lowercase()) {
                    let before = &combined[..pos];
                    let after = &combined[pos + closer.len()..];
                    let mut replacement = Vec::new();
                    if !before.is_empty() {
                        replacement.push(Element::Text(Cow::Owned(before.to_owned())));
                    }
                    if !after.is_empty() {
                        replacement.push(Element::Text(Cow::Owned(after.to_owned())));
                    }
                    items.splice(run_start..run_end, replacement);
                    if before.is_empty() {
                        trim_before(items, run_start);
                    }
                    return true;
                }
                idx = run_start;
            }
        }
        false
    }
    strip_in_slice(elements, closer, unwrap_before_hr);
}

enum ScoredAliasDivHead {
    LiteralHead(String),
    AbsorbSiblingDiv,
    AbsorbFlatDiv,
    AbsorbSwallowedAliasBody(&'static str),
    AbsorbFlatSwallowedAliasBody(&'static str, usize),
}

fn try_consume_wikidot_div_scored_alias_head<'r, 't>(
    parser: &mut Parser<'r, 't>,
    opener_start: usize,
    head_end: usize,
    body_start: BlockBodyStart,
    outer_in_head: bool,
) -> Result<Option<ScoredAliasDivHead>, ParseError>
where
    'r: 't,
{
    let Some((gap_end, mut scan, block)) =
        scan_wikidot_div_paired_scored_alias_head(parser, body_start)
    else {
        return Ok(None);
    };
    // When the outer `[[div ...]]` carries whitespace/attributes after `div`,
    // live Wikidot's `/\[\[div(_?)(\s.*?)?\]\] *\n/msi` rule scans across the
    // scored alias and the `[[/div]][[div ...]]\n` boundary into the sibling
    // div's body, keeping the outer div's attributes and closing at the
    // sibling's `[[/div]]`.
    if outer_in_head && scan.get_body_text(block).is_ok() {
        let alias_body_start = gap_end.current().span.start;
        let alias_end_byte = scan.current().span.start;
        if let Some(pair) = parser.wikidot_block_pair_at_head_byte(opener_start) {
            if pair.body_start_byte > alias_end_byte {
                let mut close_tail = scan.clone();
                while close_tail.current().token != Token::InputEnd
                    && close_tail.current().span.start < pair.body_start_byte
                {
                    if close_tail.step().is_err() {
                        break;
                    }
                }
                if close_tail.current().span.start == pair.body_start_byte {
                    if pair.flat {
                        parser.update(&close_tail);
                        return Ok(Some(ScoredAliasDivHead::AbsorbFlatDiv));
                    }
                    if wikidot_div_body_end_ahead(&close_tail, &BLOCK_DIV) {
                        parser.update(&close_tail);
                        return Ok(Some(ScoredAliasDivHead::AbsorbSiblingDiv));
                    }
                }
            } else if pair.body_start_byte > alias_body_start
                && pair.body_start_byte < alias_end_byte
            {
                let mut close_tail = gap_end.clone();
                while close_tail.current().token != Token::InputEnd
                    && close_tail.current().span.start < pair.body_start_byte
                {
                    if close_tail.step().is_err() {
                        break;
                    }
                }
                if close_tail.current().span.start == pair.body_start_byte {
                    let orphan_closer = if block.name == BLOCK_ANCHOR.name {
                        "[[/a]]"
                    } else {
                        "[[/span]]"
                    };
                    if pair.flat {
                        parser.update(&close_tail);
                        return Ok(Some(
                            ScoredAliasDivHead::AbsorbFlatSwallowedAliasBody(
                                orphan_closer,
                                pair.closer_byte,
                            ),
                        ));
                    }
                    if wikidot_div_body_end_ahead(&close_tail, &BLOCK_DIV) {
                        parser.update(&close_tail);
                        return Ok(Some(ScoredAliasDivHead::AbsorbSwallowedAliasBody(
                            orphan_closer,
                        )));
                    }
                }
            }
        }
        let mut after_alias = scan.clone();
        let mut found_div_close = false;
        loop {
            crate::work::record_work(1);
            match after_alias.current().token {
                Token::InputEnd => break,
                Token::LeftBlockEnd => {
                    let mut probe = after_alias.clone();
                    if probe
                        .get_end_block()
                        .is_ok_and(|end_name| end_name.eq_ignore_ascii_case("div"))
                    {
                        after_alias.update(&probe);
                        found_div_close = true;
                        break;
                    }
                    if after_alias.step().is_err() {
                        break;
                    }
                }
                Token::LeftBlock => {
                    let mut probe = after_alias.clone();
                    if let Ok(crate::parsing::rule::impls::block::BlockHeadName {
                        name: nested_name,
                        ..
                    }) = probe.get_block_name(false)
                        && (nested_name.eq_ignore_ascii_case("div")
                            || nested_name.eq_ignore_ascii_case("div_"))
                    {
                        break;
                    }
                    if after_alias.step().is_err() {
                        break;
                    }
                }
                _ => {
                    if after_alias.step().is_err() {
                        break;
                    }
                }
            }
        }
        if found_div_close {
            let after_first_close = after_alias.clone();
            while matches!(
                after_alias.current().token,
                Token::Whitespace | Token::LineBreak | Token::ParagraphBreak
            ) {
                if after_alias.step().is_err() {
                    break;
                }
            }
            let mut saw_sibling_div = false;
            if after_alias.current().token == Token::LeftBlock
                && let Ok(crate::parsing::rule::impls::block::BlockHeadName {
                    name: sibling_name,
                    in_head: sibling_in_head,
                    ..
                }) = after_alias.get_block_name(false)
                && (sibling_name.eq_ignore_ascii_case("div")
                    || sibling_name.eq_ignore_ascii_case("div_"))
            {
                saw_sibling_div = true;
                if let Ok((_, mut sibling_body_start)) = after_alias
                    .get_head_map_with_body_start_wikidot(&BLOCK_DIV, sibling_in_head)
                {
                    if sibling_body_start == BlockBodyStart::Inline
                        && let Ok(next_start) =
                            skip_trailing_head_space(&mut after_alias, sibling_body_start)
                    {
                        sibling_body_start = next_start;
                    }
                    if sibling_body_start == BlockBodyStart::NextPhysicalLine
                        && scan_wikidot_div_paired_scored_alias_head(
                            &after_alias,
                            sibling_body_start,
                        )
                        .is_none()
                        && wikidot_div_body_end_ahead(&after_alias, &BLOCK_DIV)
                    {
                        parser.update(&after_alias);
                        return Ok(Some(ScoredAliasDivHead::AbsorbSiblingDiv));
                    }
                }
            }
            if !saw_sibling_div {
                let mut close_tail = after_first_close;
                let mut ended_at_newline = false;
                loop {
                    match close_tail.current().token {
                        Token::Whitespace => {
                            if close_tail.step().is_err() {
                                break;
                            }
                        }
                        Token::LineBreak | Token::ParagraphBreak => {
                            if close_tail.step().is_ok() {
                                ended_at_newline = true;
                            }
                            break;
                        }
                        Token::LeftBlockEnd => {
                            let mut probe = close_tail.clone();
                            if probe.get_end_block().is_ok_and(|end_name| {
                                end_name.eq_ignore_ascii_case("div")
                            }) {
                                close_tail.update(&probe);
                                continue;
                            }
                            break;
                        }
                        _ => break,
                    }
                }
                let has_closer_budget = if parser.in_wikidot_div_body() {
                    parser
                        .wikidot_block_pair_at_head_byte(opener_start)
                        .is_some()
                } else {
                    true
                };
                if ended_at_newline
                    && has_closer_budget
                    && wikidot_div_body_end_ahead(&close_tail, &BLOCK_DIV)
                {
                    parser.update(&close_tail);
                    return Ok(Some(ScoredAliasDivHead::AbsorbSiblingDiv));
                }
            }
        }
    }
    let source = parser.full_text().inner();
    let alias_start = gap_end.current().span.start;
    let gap = &source[head_end..alias_start];
    let mut literal = discard_wikidot_controls(elide_comments_from_literal(
        &source[opener_start..head_end],
    ))
    .into_owned();
    // Live keeps same-line spaces after the head but drops a gap that
    // spans a line break.
    if !gap.contains(['\r', '\n']) {
        literal.push_str(gap);
    }
    parser.update(&gap_end);
    Ok(Some(ScoredAliasDivHead::LiteralHead(literal)))
}

fn scan_wikidot_div_paired_scored_alias_head<'r, 't>(
    parser: &Parser<'r, 't>,
    body_start: BlockBodyStart,
) -> Option<(Parser<'r, 't>, Parser<'r, 't>, &'static BlockRule)>
where
    'r: 't,
{
    let mut scan = parser.clone();
    let mut saw_break = body_start != BlockBodyStart::Inline;
    let mut skipped_comment = false;
    loop {
        let skip = match scan.current().token {
            Token::Whitespace => true,
            Token::LineBreak | Token::ParagraphBreak
                if body_start != BlockBodyStart::Inline =>
            {
                saw_break = true;
                true
            }
            Token::LeftComment if saw_break => {
                let mut probe = scan.clone();
                let Ok(comment) =
                    crate::parsing::rule::impls::RULE_COMMENT.try_consume(&mut probe)
                else {
                    break;
                };
                if !matches!(comment.item, Elements::None) {
                    break;
                }
                if probe.current().token == Token::Whitespace && probe.step().is_err() {
                    break;
                }
                if matches!(
                    probe.current().token,
                    Token::LineBreak | Token::ParagraphBreak
                ) && probe.step().is_ok()
                {
                    scan.update(&probe);
                    skipped_comment = true;
                    continue;
                }
                break;
            }
            _ => false,
        };
        if !skip {
            break;
        }
        if scan.step().is_err() {
            return None;
        }
    }
    if scan.current().token != Token::LeftBlock {
        return None;
    }
    let gap_end = scan.clone();
    let Ok(crate::parsing::rule::impls::block::BlockHeadName { name, in_head, .. }) =
        scan.get_block_name(false)
    else {
        return None;
    };
    let base = name.strip_suffix('_')?;
    if skipped_comment && !base.eq_ignore_ascii_case("a") {
        return None;
    }
    let block = if base.eq_ignore_ascii_case("span") {
        &BLOCK_SPAN
    } else if base.eq_ignore_ascii_case("a") {
        &BLOCK_ANCHOR
    } else {
        return None;
    };
    if scan.get_head_map_wikidot(block, in_head).is_err()
        || !scan.has_body_end_block(block)
    {
        return None;
    }
    Some((gap_end, scan, block))
}

fn wikidot_div_body_end_ahead<'r, 't>(
    parser: &Parser<'r, 't>,
    block_rule: &BlockRule,
) -> bool
where
    'r: 't,
{
    if parser.has_body_end_block(block_rule) {
        return true;
    }
    let mut scan = parser.clone();
    let mut first = true;
    loop {
        if block_rule.kind != BlockKind::IfTags
            && scan.skip_discarded_iftags_segment(false)
        {
            first = false;
            continue;
        }
        if scan.skip_line_raw_segment() {
            first = false;
            continue;
        }
        if scan.consume_body_end_block(first, block_rule) {
            return true;
        }
        if scan.current().token == Token::InputEnd {
            return false;
        }
        if scan.at_hard_body_end_boundary() {
            return false;
        }
        if scan.step().is_err() {
            return false;
        }
        first = false;
    }
}

fn wikidot_div_head_follows_joined_div_close<'r, 't>(
    parser: &Parser<'r, 't>,
    opener_start: usize,
) -> bool
where
    'r: 't,
{
    let source = parser.full_text().inner();
    let (line_start, _) = parser.wikidot_lf_line_bounds(opener_start);
    let mut prefix = source[line_start..opener_start].trim_start_matches([' ', '\t']);
    let mut stripped = false;
    while prefix
        .get(..8)
        .is_some_and(|head| head.eq_ignore_ascii_case("[[/div]]"))
    {
        prefix = &prefix[8..];
        stripped = true;
    }
    stripped && prefix.is_empty()
}

enum AbsorbedSiblingDiv {
    Nested,
    Flat(usize, crate::parsing::parser::block_pairs::WikidotBlockPair),
}

fn try_absorb_wikidot_inline_tail_sibling_div<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<AbsorbedSiblingDiv>
where
    'r: 't,
{
    let mut scan = parser.clone();
    while scan.current().token != Token::InputEnd {
        match scan.current().token {
            Token::LeftBlockEnd => {
                let mut after_close = scan.clone();
                if after_close
                    .get_end_block()
                    .is_ok_and(|end_name| end_name.eq_ignore_ascii_case("div"))
                {
                    while matches!(
                        after_close.current().token,
                        Token::Whitespace | Token::LineBreak | Token::ParagraphBreak
                    ) {
                        if after_close.step().is_err() {
                            return None;
                        }
                    }
                    if let Some(absorbed) =
                        try_step_over_wikidot_sibling_div_head(&mut after_close)
                    {
                        parser.update(&after_close);
                        return Some(absorbed);
                    }
                    return None;
                }
                if scan.step().is_err() {
                    return None;
                }
            }
            _ => {
                if scan.step().is_err() {
                    return None;
                }
            }
        }
    }
    None
}

fn try_step_over_wikidot_sibling_div_head<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<AbsorbedSiblingDiv>
where
    'r: 't,
{
    if parser.current().token != Token::LeftBlock {
        return None;
    }
    let sibling_opener_start = parser.current().span.start;
    let Ok(crate::parsing::rule::impls::block::BlockHeadName {
        name: sibling_name,
        in_head: sibling_in_head,
        ..
    }) = parser.get_block_name(false)
    else {
        return None;
    };
    if !(sibling_name.eq_ignore_ascii_case("div")
        || sibling_name.eq_ignore_ascii_case("div_"))
    {
        return None;
    }
    let Ok((_, mut sibling_body_start)) =
        parser.get_head_map_with_body_start_wikidot(&BLOCK_DIV, sibling_in_head)
    else {
        return None;
    };
    if sibling_body_start == BlockBodyStart::Inline
        && let Ok(next_start) = skip_trailing_head_space(parser, sibling_body_start)
    {
        sibling_body_start = next_start;
    }
    if sibling_body_start != BlockBodyStart::NextPhysicalLine {
        return None;
    }
    if let Some(pair) = wikidot_flat_pair_for_head(parser, sibling_opener_start)
        && pair.kind == WikidotBlockKind::Div
    {
        return Some(AbsorbedSiblingDiv::Flat(sibling_opener_start, pair));
    }
    parser
        .has_body_end_block(&BLOCK_DIV)
        .then_some(AbsorbedSiblingDiv::Nested)
}

fn same_line_div_drops_tail_after_wrapped_center(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> bool {
    let source = parser.full_text().inner();
    let line_end = source[opener_start..]
        .find('\n')
        .map_or(source.len(), |offset| opener_start + offset);
    if !source[opener_start..line_end]
        .to_ascii_lowercase()
        .contains("[[/div]]")
    {
        return false;
    }
    let lower = source.to_ascii_lowercase();
    let mut head = None;
    let mut search = 0usize;
    while search < opener_start {
        let Some(rel) = lower[search..opener_start].find("[[collapsible") else {
            break;
        };
        let at = search + rel;
        head = Some(at);
        search = at + "[[collapsible".len();
    }
    let Some(head) = head else {
        return false;
    };
    let Some(close_rel) = lower[opener_start..].find("[[/collapsible]]") else {
        return false;
    };
    let (_, wrapped) = parser.wikidot_outer_div_still_open_at_collapsible_close(
        head,
        opener_start + close_rel,
    );
    wrapped
}

fn wikidot_div_head_line_quote_depth(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> usize {
    let source = parser.full_text().inner();
    let line_start = source[..opener_start]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    crate::preproc::quote_depth_and_body(&source[line_start..opener_start]).0
}

fn wikidot_div_body_has_deeper_quote_line(
    parser: &Parser<'_, '_>,
    opener_start: usize,
    head_depth: usize,
) -> bool {
    let Some(pair) = parser.wikidot_block_pair_at_head_byte(opener_start) else {
        return false;
    };
    let source = parser.full_text().inner();
    let body_start = parser.current().span.start;
    let Some(body) = source.get(body_start..pair.closer_byte) else {
        return false;
    };
    body.lines()
        .any(|line| crate::preproc::quote_depth_and_body(line).0 > head_depth)
}

fn quoted_list_item_holds_only_this_div(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> bool {
    if !parser.settings().layout.legacy() || parser.native_blockquote_depth().is_none() {
        return false;
    }
    let source = parser.full_text().inner();
    let line_start = source[..opener_start]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let (_, rest) =
        crate::preproc::quote_depth_and_body(&source[line_start..opener_start]);
    if rest.trim() != "*" && rest.trim() != "#" {
        return false;
    }
    source[opener_start..].lines().skip(1).any(|line| {
        let (_, body) = crate::preproc::quote_depth_and_body(line);
        let body = body.trim();
        let body = if body.starts_with('*') || body.starts_with('#') {
            body[1..].trim_start_matches([' ', '\t'])
        } else {
            body
        };
        body.to_ascii_lowercase().starts_with("[[/div]]")
    })
}

fn wikidot_div_head_has_unquoted_raw(source: &str, start: usize, end: usize) -> bool {
    let Some(head) = source.get(start..end) else {
        return false;
    };
    let bytes = head.as_bytes();
    let mut index = 0;
    let mut in_quote = false;
    while index < bytes.len() {
        if bytes[index] == b'"' {
            in_quote = !in_quote;
            index += 1;
            continue;
        }
        if !in_quote && bytes[index..].starts_with(b"[!--") {
            if let Some(close) = head[index + 4..].find("--]") {
                index += close + 7;
                continue;
            }
            return false;
        }
        if !in_quote && bytes[index..].starts_with(b"@@") {
            return true;
        }
        index += 1;
    }
    false
}

#[inline(never)]
fn consume_wikidot_list_line_div_head<'r, 't>(
    parser: &mut Parser<'r, 't>,
    flag_score: bool,
) -> Result<Option<&'t str>, ParseError>
where
    'r: 't,
{
    if parser.current().token == Token::Whitespace {
        let mut lookahead = parser.clone();
        lookahead.step()?;
        let break_follows = if flag_score {
            matches!(
                lookahead.current().token,
                Token::LineBreak | Token::ParagraphBreak
            )
        } else {
            lookahead.current().token == Token::LineBreak
        };
        if break_follows {
            parser.step()?;
        }
    }
    if !flag_score {
        return Ok(None);
    }
    while matches!(
        parser.current().token,
        Token::LineBreak | Token::ParagraphBreak
    ) {
        parser.step()?;
    }
    if matches!(
        parser.current().token,
        Token::BulletItem | Token::NumberedItem
    ) {
        let marker = parser.current().slice;
        parser.step()?;
        return Ok(Some(marker));
    }
    Ok(None)
}

fn parse_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Parsing div block (name '{name}', in-head {in_head}, score {flag_score})");
    assert!(!flag_star, "Div doesn't allow star flag");
    assert_block_name(&BLOCK_DIV, name);
    if parser.settings().layout.legacy() && parser.in_wikidot_heading_line_tail() {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy() && parser.in_exhibited_body() {
        // A div head inside an exhibited pair's body never forms on live:
        // the tag is dropped and its body flows as the exhibited body's
        // own text (probes muse-probe-exhibit-closer-b7 / -b3).
        parser.get_head_map_with_body_start_wikidot(&BLOCK_DIV, in_head)?;
        if parser.current().token == Token::LineBreak {
            parser.step()?;
        }
        return ok!(false; Elements::None);
    }
    if parser.settings().layout.legacy() && parser.in_wikidot_heading_line() {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let source = parser.full_text().inner();

    let before_head_break = parser.clone();
    let head = parser.get_head_map_with_body_start_wikidot(&BLOCK_DIV, in_head)?;
    let (mut arguments, mut body_start) = head;
    let attributed_inline_surplus = body_start == BlockBodyStart::Inline
        && (!arguments.is_empty() || arguments.has_empty_key())
        && parser.has_body_end_block_on_line(&BLOCK_DIV)
        && (parser.wikidot_div_opener_has_inline_surplus(opener_start)
            || parser
                .wikidot_block_pair_at_head_byte(opener_start)
                .is_some_and(|pair| {
                    pair.kind == WikidotBlockKind::Div
                        && pair.body_start_byte > opener_start
                }));
    let source_bytes = parser.full_text().inner().as_bytes();
    let mut head_end = parser.current().span.start;
    while head_end > opener_start
        && matches!(source_bytes[head_end - 1], b' ' | b'\t' | b'\r' | b'\n')
    {
        head_end -= 1;
    }
    if parser.settings().layout.legacy()
        && !flag_score
        && wikidot_div_head_has_unquoted_raw(source, opener_start, head_end)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy() && body_start == BlockBodyStart::Inline {
        body_start = skip_trailing_head_space(parser, body_start)?;
    }
    if parser.settings().layout.legacy()
        && !flag_score
        && parser.in_footnote()
        && body_start == BlockBodyStart::NextPhysicalLine
        && crate::parsing::wikidot_block_shapes::wikidot_footnote_div_body_literalizes(
            source, head_end,
        )
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && parser.in_wikidot_collapsible()
        && !flag_score
        && body_start == BlockBodyStart::Inline
        && arguments.is_empty()
        && !arguments.has_empty_key()
        && wikidot_inline_bare_div_close_crosses_collapsible(source, head_end)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && !flag_score
        && wikidot_div_head_then_closed_footnote(source, opener_start)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && !flag_score
        && body_start == BlockBodyStart::NextPhysicalLine
        && wikidot_div_head_fuses_later_closed_footnote(
            source,
            opener_start,
            parser.current().span.start,
        )
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    // Scored aliases need a compatible (unscored) closer on both the flat
    // and legacy paths; check before diverting.
    if parser.settings().layout.legacy()
        && flag_score
        && !parser.wikidot_alias_has_compatible_close(&BLOCK_DIV, opener_start)
        && (parser.in_wikidot_div_body()
            || !wikidot_scored_div_has_close(parser, opener_start))
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    // A body that opens with a paired scored span or anchor alias keeps the
    // div from forming: live drops the head onto a literal line and parses
    // the alias inline.
    if parser.settings().layout.legacy()
        && !parser.discarding_hidden_body()
        && let Some(outcome) = try_consume_wikidot_div_scored_alias_head(
            parser,
            opener_start,
            head_end,
            body_start,
            in_head,
        )?
    {
        match outcome {
            ScoredAliasDivHead::LiteralHead(head_literal) => {
                return ok!(Element::Text(head_literal.into()));
            }
            ScoredAliasDivHead::AbsorbFlatDiv => {
                let mut attributes = wikidot_div_head_attributes(parser, &mut arguments);
                arguments.insert_explicit_empty_marker(&mut attributes);
                let shell = WikidotBlockShell::Div {
                    head: opener_start,
                    attributes,
                    scored: flag_score,
                    outer_close_eof: false,
                };
                return ok!(Element::Partial(PartialElement::WikidotBlockOpen(shell)));
            }
            ScoredAliasDivHead::AbsorbSiblingDiv
            | ScoredAliasDivHead::AbsorbSwallowedAliasBody(_)
            | ScoredAliasDivHead::AbsorbFlatSwallowedAliasBody(_, _) => {
                let (orphan_closer, flat_closer_byte) = match outcome {
                    ScoredAliasDivHead::AbsorbSwallowedAliasBody(closer) => {
                        (Some(closer), None)
                    }
                    ScoredAliasDivHead::AbsorbFlatSwallowedAliasBody(closer, byte) => {
                        (Some(closer), Some(byte))
                    }
                    _ => (None, None),
                };
                parser.enter_wikidot_div_body();
                if flag_score {
                    skip_wikidot_scored_div_leading_comments(parser);
                }
                let (mut elements, errors) = if let Some(target_close) = flat_closer_byte
                {
                    let mut elems = Vec::new();
                    let mut errs = Vec::new();
                    while parser.current().token != Token::InputEnd
                        && parser.current().span.start < target_close
                    {
                        let (part, part_errs, _) =
                            crate::parsing::consume::consume(parser)?.into();
                        errs.extend(part_errs);
                        elems.extend(part);
                    }
                    parser.leave_wikidot_div_body();
                    let _ = parser.get_end_block();
                    (elems, errs)
                } else {
                    let body = parser.get_body_elements_with_context(
                        &BLOCK_DIV,
                        true,
                        BlockBodyStart::NextPhysicalLine,
                        None,
                    );
                    parser.leave_wikidot_div_body();
                    let (elems, errs, _) = body?.into();
                    (elems, errs)
                };
                if let Some(closer) = orphan_closer {
                    strip_swallowed_alias_orphan_closer(
                        &mut elements,
                        closer,
                        !flag_score && closer == "[[/a]]",
                    );
                }
                let closer_byte = parser.current().span.start;
                let trailing_raw = crate::parsing::consume::wikidot_trailing_raw_shape(
                    parser.full_text().inner(),
                    closer_byte,
                );
                let in_deflist_value = wikidot_div_opened_in_deflist_value(
                    parser.full_text().inner(),
                    opener_start,
                );
                normalize_wikidot_div_elements(
                    &mut elements,
                    flag_score,
                    trailing_raw,
                    in_deflist_value,
                );
                let mut attributes = wikidot_div_head_attributes(parser, &mut arguments);
                arguments.insert_explicit_empty_marker(&mut attributes);
                if flag_score {
                    attributes.insert(crate::tree::WIKIDOT_SCORED_DIV_MARKER, cow!(""));
                }
                let element = Element::Container(Container::new(
                    ContainerType::Div,
                    elements,
                    attributes,
                ));
                return ok!(element, errors);
            }
        }
    }
    if parser.settings().layout.legacy()
        && !flag_score
        && body_start == BlockBodyStart::NextPhysicalLine
        && quoted_list_item_holds_only_this_div(parser, opener_start)
    {
        let mut probe = before_head_break;
        while !matches!(
            probe.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        ) {
            if probe.step().is_err() {
                break;
            }
        }
        parser.update(&probe);
        let mut attributes = wikidot_div_head_attributes(parser, &mut arguments);
        arguments.insert_explicit_empty_marker(&mut attributes);
        parser.set_pending_wikidot_div_closer(true);
        let element = Element::Container(Container::new(
            ContainerType::Div,
            Vec::new(),
            attributes,
        ));
        return ok!(false; element, Vec::new());
    }
    if parser.settings().layout.legacy()
        && let Some(pair) = parser.wikidot_block_pair_at_head_byte(opener_start)
        && pair.exhibited
    {
        // Exhibited opener promoted by the pair scanner (see
        // `exhibit_surgery` in block_pairs.rs): live consumes the rest of
        // the opener's paragraph as part of the head, then renders the
        // remaining body flattened inside the promoted div.
        let closer_byte = pair.closer_byte;
        if pair.body_start_byte > 0 {
            while parser.current().token != Token::InputEnd
                && parser.current().span.start < pair.body_start_byte
                && parser.current().span.start != closer_byte
            {
                if parser.step().is_err() {
                    break;
                }
            }
        } else {
            while parser.current().token != Token::InputEnd
                && parser.current().span.start != closer_byte
            {
                let paragraph_break = parser.current().token == Token::ParagraphBreak;
                if parser.step().is_err() {
                    break;
                }
                if paragraph_break {
                    break;
                }
            }
        }
        let mut attributes = wikidot_div_head_attributes(parser, &mut arguments);
        arguments.insert_explicit_empty_marker(&mut attributes);
        parser.enter_wikidot_div_body();
        parser.enter_exhibited_body();
        let body = parser.get_body_elements_with_context(
            &BLOCK_DIV,
            true,
            BlockBodyStart::NextPhysicalLine,
            None,
        );
        parser.leave_exhibited_body();
        parser.leave_wikidot_div_body();
        let (mut elements, errors, _) = body?.into();
        // Live flattens the exhibited body: a standalone horizontal rule
        // (the onko themes carry one) does not survive it.
        elements.retain(|element| !matches!(element, Element::HorizontalRule));
        if flag_score {
            attributes.insert(crate::tree::WIKIDOT_SCORED_DIV_MARKER, cow!(""));
        }
        let element =
            Element::Container(Container::new(ContainerType::Div, elements, attributes));
        return ok!(element, errors);
    }
    if let Some(pair) = wikidot_flat_pair_for_head(parser, opener_start)
        && pair.kind == WikidotBlockKind::Div
    {
        if flag_score
            && let Some(parsed) = try_parse_self_contained_wikidot_scored_flat_div(
                parser,
                opener_start,
                body_start,
                pair,
                &mut arguments,
            )?
        {
            return Ok(parsed);
        }
        if !flag_score
            && let Some(parsed) = try_parse_self_contained_wikidot_unscored_flat_div(
                parser,
                opener_start,
                body_start,
                pair,
                &mut arguments,
            )?
        {
            return Ok(parsed);
        }
        let mut list_line_marker: Option<&'t str> = None;
        if parser.wikidot_byte_on_list_item_line(opener_start) {
            list_line_marker = consume_wikidot_list_line_div_head(parser, flag_score)?;
        } else {
            consume_wikidot_flat_head_break(parser, false)?;
        }
        let mut attributes = wikidot_div_head_attributes(parser, &mut arguments);
        arguments.insert_explicit_empty_marker(&mut attributes);
        if (parser.in_note() || parser.wikidot_note_pair_encloses(opener_start))
            && attributes.get().is_empty()
            && find_ascii_case_insensitive(
                &source[opener_start..pair.closer_byte],
                "[[/note]]",
            )
            .is_some()
        {
            attributes.insert_raw(
                Cow::Borrowed(crate::tree::WIKIDOT_DIV_CROSSED_NOTE_EMPTY_MARKER),
                Cow::Borrowed(""),
            );
        }
        let shell = WikidotBlockShell::Div {
            head: opener_start,
            attributes,
            scored: flag_score,
            outer_close_eof: parser.wikidot_pair_closer_on_heading_line(&pair)
                && !wikidot_div_heading_closer_in_nested_anchor_list(
                    source,
                    opener_start,
                    pair.closer_byte,
                ),
        };
        let open = Element::Partial(PartialElement::WikidotBlockOpen(shell));
        if let Some(marker) = list_line_marker {
            return ok!(Elements::Multiple(vec![
                open,
                Element::Text(Cow::Borrowed(marker)),
            ]));
        }
        return ok!(open);
    }
    let cacheable_wikijump_failure = !parser.settings().layout.legacy();
    if cacheable_wikijump_failure
        && parser.block_end_scan_outcome((
            WIKIJUMP_DIV_FAILURE_CACHE,
            opener_start,
            false,
        )) == Some(false)
    {
        return Err(parser.make_end_of_input_err());
    }
    if parser.settings().layout.legacy()
        && parser.in_wikidot_simple_table_cell()
        && body_start == BlockBodyStart::Inline
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let head_started_physical_line =
        wikidot_div_head_started_physical_line(parser, body_start);
    let follows_inline_structural_close =
        wikidot_div_follows_inline_structural_close(parser, body_start);
    if parser.settings().layout.legacy()
        && !parser.in_wikidot_div_body()
        && body_start == BlockBodyStart::NextPhysicalLine
        && wikidot_attributed_inner_div_spends_outer_close(source, head_end)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && parser.settings().mode != WikitextMode::List
        && !parser.in_wikidot_div_body()
        && !flag_score
        && body_start == BlockBodyStart::Inline
        && (!arguments.is_empty() || arguments.has_empty_key())
        && parser.has_body_end_block_on_line(&BLOCK_DIV)
    {
        if same_line_div_drops_tail_after_wrapped_center(parser, opener_start) {
            while !matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
            ) {
                parser.step()?;
            }
            if parser.current().token == Token::LineBreak {
                parser.step()?;
            }
            body_start = BlockBodyStart::NextPhysicalLine;
        } else if !parser.in_native_blockquote_line() && !attributed_inline_surplus {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
    }
    if parser.settings().layout.legacy()
        && parser.settings().mode != WikitextMode::List
        && !parser.in_wikidot_div_body()
        && !parser.in_native_blockquote_line()
        && !flag_score
        && body_start == BlockBodyStart::Inline
        && parser.head_had_segment()
        && parser.has_body_end_block_on_line(&BLOCK_DIV)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && parser.settings().mode != WikitextMode::List
        && !parser.in_wikidot_div_body()
        && !parser.in_native_blockquote_line()
        && !flag_score
        && body_start == BlockBodyStart::Inline
        && parser.has_body_end_block_on_line(&BLOCK_DIV)
        && !wikidot_div_line_has_segment(parser, opener_start)
        && parser.accepts_partial() == AcceptsPartial::Tab
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && parser.settings().mode != WikitextMode::List
        && body_start == BlockBodyStart::Inline
        && in_head
        && (head_started_physical_line
            || wikidot_div_head_follows_joined_div_close(parser, opener_start))
        && !parser.in_native_blockquote_line()
        && !parser.has_body_end_block_on_line(&BLOCK_DIV)
        && !attributed_inline_surplus
        && (flag_score
            || wikidot_div_same_line_swallow_end(parser, opener_start).is_none())
        && let Some(absorbed) = try_absorb_wikidot_inline_tail_sibling_div(parser)
    {
        if let AbsorbedSiblingDiv::Flat(sibling_opener_start, pair) = absorbed {
            let mut attributes = wikidot_div_head_attributes(parser, &mut arguments);
            arguments.insert_explicit_empty_marker(&mut attributes);
            let shell = WikidotBlockShell::Div {
                head: sibling_opener_start,
                attributes,
                scored: flag_score,
                outer_close_eof: parser.wikidot_pair_closer_on_heading_line(&pair),
            };
            return ok!(Element::Partial(PartialElement::WikidotBlockOpen(shell)));
        }
        parser.enter_wikidot_div_body();
        if flag_score {
            skip_wikidot_scored_div_leading_comments(parser);
        }
        let body = parser.get_body_elements_with_context(
            &BLOCK_DIV,
            true,
            BlockBodyStart::NextPhysicalLine,
            None,
        );
        parser.leave_wikidot_div_body();
        let (mut elements, errors, _) = body?.into();
        let closer_byte = parser.current().span.start;
        let trailing_raw = crate::parsing::consume::wikidot_trailing_raw_shape(
            parser.full_text().inner(),
            closer_byte,
        );
        let in_deflist_value =
            wikidot_div_opened_in_deflist_value(parser.full_text().inner(), opener_start);
        normalize_wikidot_div_elements(
            &mut elements,
            flag_score,
            trailing_raw,
            in_deflist_value,
        );
        let mut attributes = wikidot_div_head_attributes(parser, &mut arguments);
        arguments.insert_explicit_empty_marker(&mut attributes);
        if flag_score {
            attributes.insert(crate::tree::WIKIDOT_SCORED_DIV_MARKER, cow!(""));
        }
        let element =
            Element::Container(Container::new(ContainerType::Div, elements, attributes));
        return ok!(element, errors);
    }
    if let Some(recovered) = try_recover_wikidot_div_literal(
        parser,
        &mut arguments,
        DivLiteralRecoveryContext {
            owner_start: opener_start,
            body_start,
            flag_score,
            follows_inline_structural_close,
            inline_surplus: attributed_inline_surplus,
        },
    )? {
        return Ok(recovered);
    }
    // Live's Div rule only forms when the opener ends its line. A head
    // with content behind it on its line never opens a div: with no
    // closer on the line (class ii) it stays literal unconditionally,
    // and with a closer on the line (class i) it stays literal unless a
    // surplus of later closers activates it (the own-line closer belongs
    // to the ancestors, so the head is excess once those are returned).
    if parser.settings().layout.legacy()
        && parser.settings().mode != WikitextMode::List
        && body_start == BlockBodyStart::Inline
        && head_started_physical_line
        && !parser.in_native_blockquote_line()
        && (!parser.has_body_end_block_on_line(&BLOCK_DIV)
            || parser.wikidot_div_opener_is_excess_for_inline(opener_start))
        && !attributed_inline_surplus
    {
        if !flag_score
            && !parser.has_body_end_block_on_line(&BLOCK_DIV)
            && let Some(end_byte) =
                wikidot_div_same_line_swallow_end(parser, opener_start)
        {
            while parser.current().token != Token::InputEnd
                && parser.current().span.start < end_byte
            {
                if parser.step().is_err() {
                    break;
                }
            }
            return ok!(false; Elements::None);
        }
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && parser.in_wikidot_div_body()
        && flag_score
        && body_start == BlockBodyStart::Inline
        && parser.current().token == Token::LeftBlockEnd
    {
        let mut close = parser.clone();
        if close
            .get_end_block()
            .is_ok_and(|name| name.eq_ignore_ascii_case("div"))
        {
            parser.update(&close);
            return ok!(false; Elements::None);
        }
    }
    if parser.settings().layout.legacy()
        && body_start == BlockBodyStart::Inline
        && (parser.in_wikidot_div_body() || attributed_inline_surplus)
        && head_started_physical_line
        && !parser.in_native_blockquote_line()
        && (!flag_score || attributed_inline_surplus)
    {
        while !matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        ) {
            parser.step()?;
        }
        if parser.current().token == Token::LineBreak {
            parser.step()?;
        }
        body_start = BlockBodyStart::NextPhysicalLine;
    }
    if parser.settings().layout.legacy()
        && !parser.in_wikidot_div_body()
        && !wikidot_div_body_end_ahead(parser, &BLOCK_DIV)
    {
        return Err(parser.make_err(ParseErrorKind::BlockExpectedEnd));
    }
    if parser.settings().layout.legacy()
        && !head_started_physical_line
        && !follows_inline_structural_close
        && (parser
            .has_runtime_literal_in_range(opener_start..parser.current().span.start)
            || parser.body_has_delayed_input(&BLOCK_DIV))
    {
        let _ = parser.get_body_text(&BLOCK_DIV)?;
        let owner_end = parser.current().span.start;
        let generated = parser.generated_in_range(opener_start..owner_end);
        return success_elements(Element::Delayed(DelayedElement::shell(
            source,
            opener_start..owner_end,
            &generated,
        )));
    }

    if parser.settings().layout.legacy()
        && body_start == BlockBodyStart::NextPhysicalLine
        && head_started_physical_line
        && parser.in_wikidot_div_body()
        && !parser.discarding_hidden_body()
        && parser.native_blockquote_depth().is_none()
        && parser.accepts_partial() != AcceptsPartial::ListItem
        && parser.wikidot_div_opener_is_excess(opener_start)
    {
        let head_end = parser.current().span.start;
        let literal_end = source[..head_end].trim_end_matches(['\r', '\n']).len();
        let (elements, paragraph_safe) =
            wikidot_nested_div_literal(parser, source, opener_start, literal_end, true);
        return Ok(ParseSuccess::new(elements, Vec::new(), paragraph_safe));
    }

    if parser.settings().layout.legacy()
        && !wikidot_scan_pairs_head(parser, opener_start)
        && parser.wikidot_div_opener_is_excess(opener_start)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let body_start_byte = parser.current().span.start;
    if parser.settings().layout.legacy()
        && flag_score
        && body_start == BlockBodyStart::NextPhysicalLine
    {
        skip_wikidot_scored_div_leading_comments(parser);
    }
    let wrap_paragraphs = !flag_score;
    let saved_scored_div_direct = if parser.settings().layout.legacy() {
        parser.enter_wikidot_div_body();
        if flag_score {
            parser.enter_wikidot_scored_div_body();
            Some(parser.enter_wikidot_scored_div_direct_body(
                parser.current().span.start,
                parser.body_end_boundary_depth(),
            ))
        } else {
            None
        }
    } else {
        None
    };
    let in_quote_rows = parser.in_native_blockquote_line();
    let parse_as_paragraphs =
        wrap_paragraphs || parser.settings().layout.legacy() && flag_score;
    let absorb_before_body = parser.wikidot_row_absorb_div_close();
    let head_line_quote_depth = wikidot_div_head_line_quote_depth(parser, opener_start);
    let residual_depth_head = parser.settings().layout.legacy()
        && parser.in_native_blockquote_line()
        && (head_line_quote_depth > parser.native_blockquote_depth().unwrap_or(0)
            || wikidot_div_body_has_deeper_quote_line(
                parser,
                opener_start,
                head_line_quote_depth,
            ));
    let body = if residual_depth_head {
        parser.get_body_elements_with_literal_quote_context(
            &BLOCK_DIV,
            parse_as_paragraphs,
            body_start,
            None,
        )
    } else {
        parser.get_body_elements_with_context(
            &BLOCK_DIV,
            parse_as_paragraphs,
            body_start,
            None,
        )
    };
    if parser.settings().layout.legacy() {
        if flag_score {
            parser.leave_wikidot_scored_div_direct_body(
                saved_scored_div_direct.expect("scored div records its direct body"),
            );
            parser.leave_wikidot_scored_div_body();
        }
        parser.leave_wikidot_div_body();
    }
    let body_end_byte = parser.current().span.start;
    let greedy = parser.settings().layout.legacy()
        && parser.wikidot_greedy_tail_within(
            body_start_byte,
            body_end_byte.max(body_start_byte + 1),
        );
    let owns_pair = parser
        .wikidot_block_pair_at_head_byte(opener_start)
        .is_some_and(|pair| pair.kind == WikidotBlockKind::Div);
    let greedy_ate_the_close = greedy && !owns_pair;
    let (mut elements, mut errors, _) = match body {
        Ok(_) if greedy_ate_the_close => {
            parser.set_wikidot_row_absorb_div_close(absorb_before_body);
            return Err(parser.make_err(ParseErrorKind::BlockExpectedEnd));
        }
        Ok(body) => body.into(),
        Err(error) => {
            parser.set_wikidot_row_absorb_div_close(absorb_before_body);
            if cacheable_wikijump_failure && error.kind() == ParseErrorKind::EndOfInput {
                parser.cache_block_end_scan_outcomes(
                    WIKIJUMP_DIV_FAILURE_CACHE,
                    &[(opener_start, false)],
                    false,
                );
            }
            return Err(error);
        }
    };
    if parser.settings().layout.legacy() {
        if !flag_score
            && super::wikidot_block_close_was_on_centered_line(parser, "[[/div]]")
        {
            elements.push(super::wikidot_empty_centered_paragraph());
        }
        restore_crossed_li_terminated_body_break(parser, body_start_byte, &mut elements);
        // A frame body ending in a post-list break plus invisible content
        // (a hidden iftags body) keeps no break on live (BRIEF-RMRES fda12,
        // saved-page probes muse-probe-rmres-fda-f7).
        trim_wikidot_trailing_explicit_list_break(&mut elements);
        let closer_byte = parser
            .wikidot_block_pair_at_head_byte(opener_start)
            .map(|pair| pair.closer_byte)
            .unwrap_or(body_end_byte);
        let trailing_raw = crate::parsing::consume::wikidot_trailing_raw_shape(
            parser.full_text().inner(),
            closer_byte,
        );
        let in_deflist_value =
            wikidot_div_opened_in_deflist_value(parser.full_text().inner(), opener_start);
        normalize_wikidot_div_elements(
            &mut elements,
            flag_score,
            trailing_raw,
            in_deflist_value,
        );
        if parser.wikidot_div_yielded_to_tab() {
            strip_yielded_div_break(&mut elements);
        }
        if flag_score && let Some(block) = only_footnote_block(&elements) {
            return ok!(false; block);
        }
    }

    let closer_byte = parser
        .wikidot_block_pair_at_head_byte(opener_start)
        .map(|pair| pair.closer_byte)
        .unwrap_or(body_end_byte);
    let mut attributes = wikidot_div_head_attributes(parser, &mut arguments);
    arguments.insert_explicit_empty_marker(&mut attributes);
    let keep_plain_opener_listed_close_inside = parser.settings().layout.legacy()
        && attributes.get().is_empty()
        && wikidot_div_has_plain_opener_listed_close(
            parser.full_text().inner(),
            body_start_byte,
            closer_byte,
        );
    let mut hoisted =
        if parser.settings().layout.legacy() && !keep_plain_opener_listed_close_inside {
            wikidot_div_try_hoist_trailing_literal_close_lists(
                &mut elements,
                &attributes,
                flag_score,
            )
        } else {
            None
        };
    if parser.settings().layout.legacy()
        && !flag_score
        && attributes.get().is_empty()
        && let Some(ejected) = wikidot_eject_after_lost_owner_collapsible(
            parser,
            &mut elements,
            body_start_byte,
            body_end_byte,
        )
    {
        match hoisted {
            Some(mut trailing) => {
                trailing.extend(ejected);
                hoisted = Some(trailing);
            }
            None => hoisted = Some(ejected),
        }
    }
    if parser.settings().layout.legacy() && in_quote_rows {
        merge_adjacent_native_lists(&mut elements);
    }
    let mut row_suffix =
        crate::parsing::rule::impls::eject_wikidot_row_suffix(parser, &mut elements);
    if parser.settings().layout.legacy()
        && parser.native_blockquote_depth().is_some()
        && !parser.start_of_line()
        && !matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        )
    {
        let mut suffix_safe = true;
        while !matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        ) {
            let suffix = consume(parser)?.chain(&mut errors, &mut suffix_safe);
            row_suffix.extend(suffix);
        }
        if parser.current().token == Token::LineBreak {
            parser.step()?;
        }
    }
    finalize_wikidot_div_output(
        parser,
        opener_start,
        body_start_byte,
        closer_byte,
        flag_score,
        attributes,
        elements,
        hoisted,
        row_suffix,
        errors,
    )
}

fn wikidot_scored_div_ends_with_pipe_row(
    source: &str,
    body_start_byte: usize,
    closer_byte: usize,
    elements: &[Element<'_>],
) -> bool {
    if !matches!(elements.last(), Some(Element::Table(_))) {
        return false;
    }
    let Some(raw_body) = source.get(body_start_byte..closer_byte) else {
        return false;
    };
    let Some(without_lf) = raw_body.strip_suffix('\n') else {
        return false;
    };
    let without_eol = without_lf.strip_suffix('\r').unwrap_or(without_lf);
    let last_line = without_eol
        .rsplit_once('\n')
        .map_or(without_eol, |(_, line)| line);
    last_line.starts_with("||")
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
fn wikidot_div_preserves_spaced_empty_inline_paragraph(raw_body: &str) -> bool {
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
fn wikidot_is_control_only_empty_paragraph(element: &Element<'_>) -> bool {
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
fn wikidot_element_has_no_visible_output(element: &Element<'_>) -> bool {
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
fn wikidot_div_swallowed_inline_closer_prefix(raw_body: &str) -> Option<&str> {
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

#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn finalize_wikidot_div_output<'r, 't>(
    parser: &mut Parser<'r, 't>,
    opener_start: usize,
    body_start_byte: usize,
    closer_byte: usize,
    flag_score: bool,
    mut attributes: AttributeMap<'t>,
    elements: Vec<Element<'t>>,
    hoisted: Option<Vec<Element<'t>>>,
    row_suffix: Vec<Element<'t>>,
    mut errors: Vec<ParseError>,
) -> ParseResult<'r, 't, Elements<'t>>
where
    'r: 't,
{
    let fused_close = parser.wikidot_body_closed_with_fused_close(&BLOCK_DIV);
    if parser.settings().layout.legacy()
        && flag_score
        && !parser.in_wikidot_simple_table_cell()
        && wikidot_scored_div_ends_with_pipe_row(
            parser.full_text().inner(),
            body_start_byte,
            closer_byte,
            &elements,
        )
    {
        let shell = WikidotBlockShell::Div {
            head: opener_start,
            attributes,
            scored: false,
            outer_close_eof: false,
        };
        let mut output = Vec::with_capacity(elements.len() + 4);
        output.push(Element::Partial(PartialElement::WikidotBlockOpen(shell)));
        output.extend(elements);
        if let Some(rest) = hoisted {
            output.extend(rest);
        }
        if fused_close {
            output.push(text!("]"));
        }
        output.extend(row_suffix);
        return ok!(false; output, errors);
    }
    let mut elements = elements;
    if parser.settings().layout.legacy()
        && !flag_score
        && let Some(Element::Container(paragraph)) = elements.last_mut()
        && paragraph.ctype() == ContainerType::Paragraph
        && matches!(
            paragraph.elements().last(),
            Some(Element::Partial(PartialElement::InlineAnchorClose(_)))
        )
    {
        paragraph
            .elements_mut()
            .push(Element::Text(Cow::Borrowed("")));
    }
    if parser.settings().layout.legacy()
        && flag_score
        && matches!(
            elements.last(),
            Some(Element::Partial(
                PartialElement::InlineSpanClose(_) | PartialElement::InlineAnchorClose(_)
            ))
        )
    {
        elements.push(Element::Text(Cow::Borrowed("")));
    }
    if parser.settings().layout.legacy()
        && flag_score
        && let Some(outer_attrs) = wikidot_enclosing_unscored_anchor_before_scored_div(
            parser.full_text().inner(),
            opener_start,
        )
    {
        wikidot_hoist_scored_div_outer_anchor_space(&mut elements, outer_attrs);
    }
    if parser.settings().layout.legacy() && flag_score {
        if parser.native_blockquote_depth().is_some()
            && !fused_close
            && hoisted.is_none()
            && row_suffix.is_empty()
            && attributes.get().is_empty()
            && matches!(
                elements.first(),
                Some(Element::Partial(PartialElement::InlineAnchorOpen(attrs, _)))
                    if attrs.get().contains_key(
                        crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE
                    )
            )
        {
            let mut output = Vec::with_capacity(elements.len() + 2);
            output.push(text!("[[div_]]"));
            for mut item in elements {
                if let Element::Text(ref mut t) = item {
                    let trimmed = t.trim_matches('\n');
                    if trimmed.is_empty() {
                        continue;
                    }
                    if trimmed.len() != t.len() {
                        *t = Cow::Owned(trimmed.to_string());
                    }
                }
                output.push(item);
            }
            output.push(text!("[[/div]]"));
            return ok!(true; output, errors);
        }
        attributes.insert(crate::tree::WIKIDOT_SCORED_DIV_MARKER, cow!(""));
    }
    if parser.settings().layout.legacy()
        && !flag_score
        && !fused_close
        && hoisted.is_none()
        && row_suffix.is_empty()
        && let Some(raw_body) =
            parser.full_text().inner().get(body_start_byte..closer_byte)
    {
        if let Some(prefix) = wikidot_div_swallowed_inline_closer_prefix(raw_body) {
            let shell = WikidotBlockShell::Div {
                head: opener_start,
                attributes,
                scored: true,
                outer_close_eof: false,
            };
            let mut output = Vec::with_capacity(2);
            output.push(Element::Partial(PartialElement::WikidotBlockOpen(shell)));
            if !prefix.is_empty() {
                output.push(Element::Text(Cow::Owned(prefix.to_string())));
            }
            return ok!(false; output, errors);
        }
        if attributes.get().is_empty()
            && elements.iter().all(wikidot_element_has_no_visible_output)
            && wikidot_div_preserves_spaced_empty_inline_paragraph(raw_body)
        {
            let mut p_attrs = AttributeMap::new();
            p_attrs.insert(
                crate::tree::WIKIDOT_CONTROL_ONLY_PARAGRAPH_MARKER,
                Cow::Borrowed(""),
            );
            elements = vec![Element::Container(Container::new(
                ContainerType::Paragraph,
                Vec::new(),
                p_attrs,
            ))];
        }
    }
    if parser.settings().layout.legacy()
        && !fused_close
        && hoisted.is_none()
        && row_suffix.is_empty()
        && attributes.get().is_empty()
        && !elements.is_empty()
        && elements.iter().all(wikidot_is_control_only_empty_paragraph)
        && parser
            .full_text()
            .inner()
            .get(body_start_byte..closer_byte)
            .is_some_and(|raw_body| {
                !wikidot_div_preserves_spaced_empty_inline_paragraph(raw_body)
            })
    {
        elements.clear();
    }
    let scored_div_trailing_native_ltype = if parser.settings().layout.legacy()
        && flag_score
        && !fused_close
        && hoisted.is_none()
        && row_suffix.is_empty()
    {
        match elements.last() {
            Some(Element::List {
                wikidot_explicit_block: false,
                ltype,
                ..
            }) => Some(*ltype),
            _ => None,
        }
    } else {
        None
    };
    let unwrap_deflist_div = parser.settings().layout.legacy()
        && !flag_score
        && !fused_close
        && hoisted.is_none()
        && attributes.get().is_empty()
        && wikidot_preceded_by_backslash_continued_deflist(
            parser.full_text().inner(),
            opener_start,
        );
    let element =
        Element::Container(Container::new(ContainerType::Div, elements, attributes));
    if parser.take_wikidot_crossed_ol_tail_sentinel()? {
        let mut output = vec![element];
        if let Some(rest) = hoisted {
            output.extend(rest);
        }
        if fused_close {
            output.push(text!("]"));
        }
        let tail = if parser.current().token == Token::InputEnd {
            super::wikidot_crossed_ol_open_element(true)
        } else {
            super::wikidot_crossed_ol_tail_element()
        };
        output.push(tail);
        output.extend(row_suffix);
        return ok!(false; output, errors);
    }
    let mut result = if parser.take_wikidot_crossed_list_break_sentinel()? {
        if parser.settings().layout.legacy()
            && !flag_score
            && !fused_close
            && hoisted.is_none()
            && row_suffix.is_empty()
            && let Some(crossed_tail) =
                consume_wikidot_crossed_scored_list_nested_div_tail(
                    parser,
                    body_start_byte,
                    closer_byte,
                )?
        {
            let mut element = element;
            wrap_wikidot_crossed_list_table_div_tail(&mut element);
            let mut output = Vec::with_capacity(crossed_tail.len() + 1);
            output.push(element);
            output.extend(crossed_tail);
            return ok!(false; output, errors);
        }
        let mut output = vec![element];
        if let Some(rest) = hoisted {
            output.extend(rest);
        }
        if fused_close {
            output.push(text!("]"));
        }
        output.push(Element::LineBreak);
        if !flag_score
            && let Some(crossed_tail) = consume_wikidot_crossed_scored_list_tail(
                parser,
                body_start_byte,
                closer_byte,
            )?
        {
            output.extend(crossed_tail);
        }
        output.extend(row_suffix);
        ok!(false; output, errors)
    } else if parser.settings().layout.legacy()
        && !flag_score
        && !fused_close
        && hoisted.is_none()
        && row_suffix.is_empty()
        && let Some(crossed_tail) = consume_wikidot_crossed_scored_list_tail(
            parser,
            body_start_byte,
            closer_byte,
        )?
    {
        let mut output = Vec::with_capacity(crossed_tail.len() + 2);
        output.push(element);
        output.push(Element::LineBreak);
        output.extend(crossed_tail);
        ok!(false; output, errors)
    } else if parser.settings().layout.legacy()
        && !flag_score
        && !fused_close
        && hoisted.is_none()
        && row_suffix.is_empty()
        && let Some(crossed_tail) = consume_wikidot_crossed_scored_list_nested_div_tail(
            parser,
            body_start_byte,
            closer_byte,
        )?
    {
        let mut element = element;
        wrap_wikidot_crossed_list_table_div_tail(&mut element);
        let mut output = Vec::with_capacity(crossed_tail.len() + 1);
        output.push(element);
        output.extend(crossed_tail);
        ok!(false; output, errors)
    } else if parser.settings().layout.legacy()
        && !fused_close
        && hoisted.is_none()
        && row_suffix.is_empty()
        && let Element::Container(ref container) = element
        && let Some((crossed_tail, extra_errors)) =
            super::note::try_consume_wikidot_crossed_li_body_tail(
                parser,
                "div",
                "[[/div]]",
                container.elements(),
            )?
    {
        errors.extend(extra_errors);
        let mut output = Vec::with_capacity(crossed_tail.len() + 1);
        output.push(element);
        output.extend(crossed_tail);
        ok!(false; output, errors)
    } else if parser.settings().layout.legacy()
        && !fused_close
        && hoisted.is_none()
        && row_suffix.is_empty()
        && let Some(crossed_tail) = consume_wikidot_crossed_scored_div_unscored_list_tail(
            parser,
            body_start_byte,
            closer_byte,
            flag_score,
        )?
    {
        let mut output = Vec::with_capacity(crossed_tail.len() + 1);
        output.push(element);
        output.extend(crossed_tail);
        ok!(false; output, errors)
    } else if fused_close {
        let mut output = vec![element];
        if let Some(rest) = hoisted {
            output.extend(rest);
        }
        output.push(text!("]"));
        output.extend(row_suffix);
        ok!(false; output, errors)
    } else if let Some(rest) = hoisted {
        let mut output = vec![element];
        output.extend(rest);
        output.extend(row_suffix);
        ok!(false; output, errors)
    } else if !row_suffix.is_empty() {
        let mut output = vec![element];
        output.extend(row_suffix);
        ok!(false; output, errors)
    } else if let Some(inner_ltype) = scored_div_trailing_native_ltype
        && parser.current().token == Token::LineBreak
        && parser.look_ahead(0).is_some_and(|tok| match inner_ltype {
            crate::tree::ListType::Bullet => tok.token == Token::BulletItem,
            crate::tree::ListType::Numbered => tok.token == Token::NumberedItem,
            crate::tree::ListType::Generic => false,
        })
    {
        parser.step()?;
        let list_start_parser = parser.clone();
        let saved_remaining = parser.remaining();
        let consumed = consume(parser)?;
        let consumed_len = saved_remaining
            .len()
            .saturating_sub(parser.remaining().len());
        if consumed_len >= 2
            && !matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
            )
            && matches!(
                saved_remaining[consumed_len - 2].token,
                Token::LineBreak | Token::ParagraphBreak
            )
        {
            let mut rewound = list_start_parser;
            rewound.step_to_remaining(consumed_len - 2);
            parser.update(&rewound);
        }
        errors.extend(consumed.errors);
        let mut output = vec![element];
        match consumed.item {
            Elements::Single(el) => {
                flatten_wikidot_scored_div_breached_list(el, &mut output);
            }
            Elements::Multiple(els) => {
                for el in els {
                    flatten_wikidot_scored_div_breached_list(el, &mut output);
                }
            }
            Elements::None => {}
        }
        ok!(false; output, errors)
    } else {
        ok!(element, errors)
    };
    if unwrap_deflist_div && let Ok(ref mut out) = result {
        match std::mem::replace(&mut out.item, Elements::None) {
            Elements::Single(Element::Container(mut c))
                if c.ctype() == ContainerType::Div =>
            {
                let inner = std::mem::take(c.elements_mut());
                out.item = Elements::Multiple(inner);
                out.paragraph_safe = false;
            }
            Elements::Multiple(mut items)
                if matches!(
                    items.first(),
                    Some(Element::Container(c)) if c.ctype() == ContainerType::Div
                ) =>
            {
                if let Element::Container(mut c) = items.remove(0) {
                    let mut inner = std::mem::take(c.elements_mut());
                    inner.append(&mut items);
                    out.item = Elements::Multiple(inner);
                } else {
                    out.item = Elements::Multiple(items);
                }
                out.paragraph_safe = false;
            }
            other => {
                out.item = other;
            }
        }
    }
    result
}

#[inline(never)]
fn flatten_wikidot_scored_div_breached_list<'t>(
    list: Element<'t>,
    out: &mut Vec<Element<'t>>,
) {
    let Element::List {
        ltype,
        items,
        attributes,
        wikidot_explicit_block,
        wikidot_marker_head_spawn,
        wikidot_unclosed,
    } = list
    else {
        out.push(list);
        return;
    };
    let mut pending_items: Vec<ListItem<'t>> = Vec::new();
    let flush = |pending: &mut Vec<ListItem<'t>>, out: &mut Vec<Element<'t>>| {
        if !pending.is_empty() {
            out.push(Element::List {
                ltype,
                items: std::mem::take(pending),
                attributes: attributes.clone(),
                wikidot_explicit_block,
                wikidot_marker_head_spawn,
                wikidot_unclosed,
            });
        }
    };
    for item in items {
        match item {
            ListItem::SubList { element } => {
                flush(&mut pending_items, out);
                flatten_wikidot_scored_div_breached_list(*element, out);
            }
            ListItem::Elements {
                attributes: item_attrs,
                elements,
            } => {
                let mut cur_elems = Vec::new();
                for el in elements {
                    if matches!(el, Element::List { .. }) {
                        if !cur_elems.is_empty() {
                            pending_items.push(ListItem::Elements {
                                attributes: item_attrs.clone(),
                                elements: std::mem::take(&mut cur_elems),
                            });
                        }
                        flush(&mut pending_items, out);
                        flatten_wikidot_scored_div_breached_list(el, out);
                    } else {
                        cur_elems.push(el);
                    }
                }
                if !cur_elems.is_empty() {
                    pending_items.push(ListItem::Elements {
                        attributes: item_attrs,
                        elements: cur_elems,
                    });
                }
            }
        }
    }
    flush(&mut pending_items, out);
}

fn consume_wikidot_crossed_scored_list_tail<'r, 't>(
    parser: &mut Parser<'r, 't>,
    body_start_byte: usize,
    closer_byte: usize,
) -> Result<Option<Vec<Element<'t>>>, ParseError>
where
    'r: 't,
{
    let source = parser.full_text().inner();
    let Some(raw_body) = source.get(body_start_byte..closer_byte) else {
        return Ok(None);
    };
    let lower_body = raw_body.to_ascii_lowercase();
    let list_name = if lower_body.contains("[[ul_") {
        "ul"
    } else if lower_body.contains("[[ol_") {
        "ol"
    } else {
        return Ok(None);
    };
    if !lower_body.contains("[[li") {
        return Ok(None);
    }
    let list_close_tag = if list_name == "ul" {
        "[[/ul]]"
    } else {
        "[[/ol]]"
    };
    if lower_body.contains(list_close_tag) {
        return Ok(None);
    }
    let rest = source.get(parser.current().span.start..).unwrap_or("");
    let lower_rest = rest.to_ascii_lowercase();
    let Some(li_close_pos) = lower_rest.find("[[/li]]") else {
        return Ok(None);
    };
    if rest[..li_close_pos].trim().is_empty() {
        return Ok(None);
    }
    let Some(list_close_pos) = lower_rest[li_close_pos + 7..].find(list_close_tag) else {
        return Ok(None);
    };
    let target_close = parser.current().span.start + li_close_pos + 7 + list_close_pos;
    let mut scan = parser.clone();
    if scan.current().token == Token::LineBreak {
        scan.step()?;
    }
    let mut collected = Vec::new();
    let mut saw_li_close = false;
    while scan.current().token != Token::InputEnd
        && scan.current().span.start <= target_close
    {
        if scan.current().token == Token::LeftBlockEnd {
            let mut close = scan.clone();
            if let Ok(end_name) = close.get_end_block() {
                if end_name.eq_ignore_ascii_case("li") {
                    saw_li_close = true;
                    scan.update(&close);
                    if scan.current().token == Token::LineBreak {
                        scan.step()?;
                    }
                    continue;
                }
                if saw_li_close && end_name.eq_ignore_ascii_case(list_name) {
                    scan.update(&close);
                    if scan.current().token == Token::LineBreak {
                        let mut after_nl = scan.clone();
                        after_nl.step()?;
                        if after_nl.current().token == Token::LeftBlockEnd {
                            scan.update(&after_nl);
                        }
                    }
                    while matches!(collected.last(), Some(Element::LineBreak)) {
                        collected.pop();
                    }
                    if scan.current().token == Token::LeftBlockEnd {
                        let closer_start = scan.current().span.start;
                        let mut trailing_close = scan.clone();
                        if trailing_close
                            .get_end_block()
                            .is_ok_and(|name| name.eq_ignore_ascii_case("div"))
                        {
                            let closer_end = trailing_close.current().span.start;
                            if let Some(raw_closer) = source.get(closer_start..closer_end)
                            {
                                collected.push(Element::Text(Cow::Borrowed(raw_closer)));
                                scan.update(&trailing_close);
                            }
                        }
                    }
                    parser.update(&scan);
                    return Ok(Some(collected));
                }
            }
        }
        let before = scan.current().span.start;
        match scan.current().token {
            Token::LineBreak => {
                collected.push(Element::LineBreak);
                scan.step()?;
            }
            _ => {
                let (part, _, _) = consume(&mut scan)?.into();
                collected.extend(part);
            }
        }
        if scan.current().span.start <= before {
            return Ok(None);
        }
    }
    Ok(None)
}

fn wrap_wikidot_crossed_list_table_div_tail(element: &mut Element<'_>) {
    let Element::Container(div) = element else {
        return;
    };
    for child in div.elements_mut() {
        if let Element::List { items, .. } = child {
            for item in items.iter_mut() {
                if let crate::tree::ListItem::Elements { elements, .. } = item
                    && let Some(table_idx) = elements
                        .iter()
                        .rposition(|e| matches!(e, Element::Table(_)))
                    && table_idx + 1 < elements.len()
                    && matches!(
                        &elements[table_idx + 1],
                        Element::Text(text)
                            if text.to_ascii_lowercase().starts_with("[[div")
                    )
                {
                    let tail: Vec<_> = elements.drain(table_idx + 1..).collect();
                    elements.push(Element::Container(Container::new(
                        ContainerType::Paragraph,
                        tail,
                        AttributeMap::new(),
                    )));
                }
            }
        }
    }
}

fn consume_wikidot_crossed_scored_list_nested_div_tail<'r, 't>(
    parser: &mut Parser<'r, 't>,
    body_start_byte: usize,
    closer_byte: usize,
) -> Result<Option<Vec<Element<'t>>>, ParseError>
where
    'r: 't,
{
    let source = parser.full_text().inner();
    let effective_end = parser.current().span.start.min(closer_byte);
    let Some(raw_body) = source.get(body_start_byte..effective_end) else {
        return Ok(None);
    };
    let lower_body = raw_body.to_ascii_lowercase();
    let (list_name, scored_list) = if lower_body.contains("[[ul_") {
        ("ul", true)
    } else if lower_body.contains("[[ol_") {
        ("ol", true)
    } else if lower_body.contains("[[ul]]") || lower_body.contains("[[ul ") {
        ("ul", false)
    } else if lower_body.contains("[[ol]]") || lower_body.contains("[[ol ") {
        ("ol", false)
    } else {
        return Ok(None);
    };
    let has_expected_li = if scored_list {
        lower_body.contains("[[li")
    } else {
        lower_body.contains("[[li]]") || lower_body.contains("[[li ")
    };
    if !has_expected_li || !lower_body.contains("[[div") {
        return Ok(None);
    }
    let list_close_tag = if list_name == "ul" {
        "[[/ul]]"
    } else {
        "[[/ol]]"
    };
    if lower_body.contains(list_close_tag) {
        return Ok(None);
    }
    let start_pos = parser.current().span.start;
    let rest = source.get(start_pos..).unwrap_or("");
    let lower_rest = rest.to_ascii_lowercase();
    let trimmed_offset =
        rest.len() - rest.trim_start_matches([' ', '\t', '\r', '\n']).len();
    if !lower_rest[trimmed_offset..].starts_with("[[/li]]") {
        return Ok(None);
    }
    let after_li = trimmed_offset + 7;
    let Some(list_close_rel) = lower_rest[after_li..].find(list_close_tag) else {
        return Ok(None);
    };
    let target_close = start_pos + after_li + list_close_rel;
    let mut scan = parser.clone();
    while matches!(
        scan.current().token,
        Token::Whitespace | Token::LineBreak | Token::ParagraphBreak
    ) {
        scan.step()?;
    }
    if scan.current().token != Token::LeftBlockEnd {
        return Ok(None);
    }
    let mut li_close = scan.clone();
    if !li_close
        .get_end_block()
        .is_ok_and(|name| name.eq_ignore_ascii_case("li"))
    {
        return Ok(None);
    }
    scan.update(&li_close);
    while matches!(
        scan.current().token,
        Token::Whitespace | Token::LineBreak | Token::ParagraphBreak
    ) {
        scan.step()?;
    }
    let mut collected = Vec::new();
    let mut sibling_li_items: Vec<Vec<Element<'t>>> = Vec::new();
    let mut tail_after_sibling_li: Vec<Element<'t>> = Vec::new();
    while scan.current().token != Token::InputEnd
        && scan.current().span.start <= target_close
    {
        if list_name == "ol"
            && collected.is_empty()
            && scan.current().token == Token::LeftBlock
            && source
                .get(scan.current().span.start..)
                .is_some_and(|s| s.len() >= 6 && s[..6].eq_ignore_ascii_case("[[li]]"))
        {
            let mut li_open = scan.clone();
            let li_open_end = scan.current().span.start + 6;
            while li_open.current().token != Token::InputEnd
                && li_open.current().span.start < li_open_end
            {
                li_open.step()?;
            }
            if li_open.current().span.start == li_open_end {
                let mut item_elems = Vec::new();
                let mut closed_li = false;
                while li_open.current().token != Token::InputEnd
                    && li_open.current().span.start < target_close
                {
                    if li_open.current().token == Token::LeftBlockEnd {
                        let mut li_end = li_open.clone();
                        if li_end
                            .get_end_block()
                            .is_ok_and(|name| name.eq_ignore_ascii_case("li"))
                        {
                            li_open.update(&li_end);
                            closed_li = true;
                            break;
                        }
                    }
                    let before_li = li_open.current().span.start;
                    let (part, _, _) = consume(&mut li_open)?.into();
                    item_elems.extend(part);
                    if li_open.current().span.start <= before_li {
                        break;
                    }
                }
                if closed_li {
                    sibling_li_items.push(item_elems);
                    scan.update(&li_open);
                    while matches!(
                        scan.current().token,
                        Token::Whitespace | Token::LineBreak | Token::ParagraphBreak
                    ) {
                        scan.step()?;
                    }
                    continue;
                }
            }
        }
        if scan.current().token == Token::LeftBlockEnd {
            let mut close = scan.clone();
            if close
                .get_end_block()
                .is_ok_and(|name| name.eq_ignore_ascii_case(list_name))
            {
                scan.update(&close);
                if matches!(
                    scan.current().token,
                    Token::LineBreak | Token::ParagraphBreak
                ) {
                    let mut after_nl = scan.clone();
                    after_nl.step()?;
                    if after_nl.current().token == Token::LeftBlockEnd {
                        scan.update(&after_nl);
                    }
                }
                while matches!(collected.last(), Some(Element::LineBreak)) {
                    collected.pop();
                }
                if scan.current().token == Token::LeftBlockEnd {
                    let closer_start = scan.current().span.start;
                    let mut trailing_close = scan.clone();
                    if trailing_close
                        .get_end_block()
                        .is_ok_and(|name| name.eq_ignore_ascii_case("div"))
                    {
                        let closer_end = trailing_close.current().span.start;
                        if let Some(raw_closer) = source.get(closer_start..closer_end) {
                            if list_name == "ol" {
                                let in_cell_close = trailing_close.current().token
                                    == Token::LeftBlockEnd
                                    && trailing_close.clone().get_end_block().is_ok_and(
                                        |name| {
                                            name.eq_ignore_ascii_case("cell")
                                                || name.eq_ignore_ascii_case("hcell")
                                        },
                                    );
                                if in_cell_close && sibling_li_items.is_empty() {
                                    collected.push(text!(" "));
                                    collected
                                        .push(Element::Text(Cow::Borrowed(raw_closer)));
                                } else {
                                    let mut list_items = Vec::new();
                                    if !sibling_li_items.is_empty() {
                                        if let Some(last_li) = sibling_li_items.last_mut()
                                        {
                                            last_li.extend(tail_after_sibling_li);
                                        }
                                        for li_elems in sibling_li_items {
                                            list_items.push(
                                                crate::tree::ListItem::Elements {
                                                    elements: li_elems,
                                                    attributes: AttributeMap::new(),
                                                },
                                            );
                                        }
                                    }
                                    let mut item_attrs = AttributeMap::new();
                                    item_attrs.insert("style", cow!("list-style: none"));
                                    list_items.push(crate::tree::ListItem::Elements {
                                        elements: vec![Element::Text(Cow::Borrowed(
                                            raw_closer,
                                        ))],
                                        attributes: item_attrs,
                                    });
                                    collected.push(Element::List {
                                        ltype: crate::tree::ListType::Bullet,
                                        items: list_items,
                                        attributes: AttributeMap::new(),
                                        wikidot_explicit_block: false,
                                        wikidot_marker_head_spawn: false,
                                        wikidot_unclosed: false,
                                    });
                                }
                            } else {
                                collected.push(Element::Text(Cow::Borrowed(raw_closer)));
                            }
                            scan.update(&trailing_close);
                        }
                    }
                }
                parser.update(&scan);
                parser.wikidot_li_cross_clear();
                return Ok(Some(collected));
            }
        }
        let before = scan.current().span.start;
        match scan.current().token {
            Token::LineBreak | Token::ParagraphBreak => {
                if sibling_li_items.is_empty() {
                    collected.push(Element::LineBreak);
                }
                scan.step()?;
            }
            _ => {
                let (part, _, _) = consume(&mut scan)?.into();
                if sibling_li_items.is_empty() {
                    collected.extend(part);
                } else {
                    tail_after_sibling_li.extend(part);
                }
            }
        }
        if scan.current().span.start <= before {
            return Ok(None);
        }
    }
    Ok(None)
}

fn consume_wikidot_crossed_scored_div_unscored_list_tail<'r, 't>(
    parser: &mut Parser<'r, 't>,
    body_start_byte: usize,
    closer_byte: usize,
    flag_score: bool,
) -> Result<Option<Vec<Element<'t>>>, ParseError>
where
    'r: 't,
{
    let source = parser.full_text().inner();
    let Some(raw_body) = source.get(body_start_byte..closer_byte) else {
        return Ok(None);
    };
    let lower_body = raw_body.to_ascii_lowercase();
    let (is_ol, list_close_tag) =
        if lower_body.contains("[[ul]]") || lower_body.contains("[[ul ") {
            (false, "[[/ul]]")
        } else if lower_body.contains("[[ol]]") || lower_body.contains("[[ol ") {
            (true, "[[/ol]]")
        } else {
            return Ok(None);
        };
    if !flag_score && (!is_ol || !lower_body.contains("[[li_")) {
        return Ok(None);
    }
    if lower_body.contains(list_close_tag) || !lower_body.contains("[[div") {
        return Ok(None);
    }
    let start_pos = parser.current().span.start;
    let rest = source.get(start_pos..).unwrap_or("");
    let lower_rest = rest.to_ascii_lowercase();
    if !lower_rest
        .trim_start_matches([' ', '\t', '\r', '\n'])
        .starts_with("[[/li]]")
    {
        return Ok(None);
    }
    let Some(list_close_rel) = lower_rest.find(list_close_tag) else {
        return Ok(None);
    };
    let Some(div_close_rel) = lower_rest[list_close_rel + 7..].find("[[/div]]") else {
        return Ok(None);
    };
    let list_close_abs = start_pos + list_close_rel;
    let div_close_end = start_pos + list_close_rel + 7 + div_close_rel + 8;
    let mut scan = parser.clone();
    let mut drop_leading_li_blank = false;
    let mut probe = parser.clone();
    while matches!(
        probe.current().token,
        Token::Whitespace | Token::LineBreak | Token::ParagraphBreak
    ) {
        probe.step()?;
    }
    if probe.current().token == Token::LeftBlockEnd
        && probe
            .get_end_block()
            .is_ok_and(|name| name.eq_ignore_ascii_case("li"))
        && (probe.current().token == Token::ParagraphBreak
            || (!is_ol
                && !lower_body.contains("[[li_")
                && probe.current().token == Token::LineBreak))
    {
        probe.step()?;
        if probe.current().span.start < list_close_abs
            && (is_ol || probe.current().token != Token::LeftBlock)
        {
            scan.update(&probe);
            drop_leading_li_blank = true;
        }
    }
    let mut prefix: Vec<Element<'t>> = Vec::new();
    let mut suffix: Vec<Element<'t>> = Vec::new();
    let mut after_list_close = false;
    while scan.current().token != Token::InputEnd
        && scan.current().span.start < div_close_end
    {
        let cur_start = scan.current().span.start;
        if !after_list_close && cur_start == list_close_abs {
            while matches!(prefix.last(), Some(Element::LineBreak)) {
                prefix.pop();
            }
            while scan.current().token != Token::InputEnd
                && scan.current().span.start < list_close_abs + 7
            {
                scan.step()?;
            }
            if scan.current().token == Token::LineBreak {
                scan.step()?;
            }
            after_list_close = true;
            continue;
        }
        let target = if after_list_close {
            &mut suffix
        } else {
            &mut prefix
        };
        if scan.current().token == Token::LineBreak {
            target.push(Element::LineBreak);
            scan.step()?;
        } else if matches!(scan.current().token, Token::LeftBlock | Token::LeftBlockEnd) {
            let tok_start = cur_start;
            scan.step()?;
            while scan.current().token != Token::InputEnd
                && scan.current().token != Token::RightBlock
                && scan.current().token != Token::LineBreak
            {
                scan.step()?;
            }
            if scan.current().token == Token::RightBlock {
                let tok_end = scan.current().span.end;
                scan.step()?;
                if let Some(raw) = source.get(tok_start..tok_end) {
                    target.push(Element::Text(Cow::Borrowed(raw)));
                }
            } else if let Some(raw) = source.get(tok_start..scan.current().span.start) {
                target.push(Element::Text(Cow::Borrowed(raw)));
            }
        } else {
            let tok_end = scan.current().span.end;
            scan.step()?;
            if let Some(raw) = source.get(cur_start..tok_end) {
                target.push(Element::Text(Cow::Borrowed(raw)));
            }
        }
    }
    let wrap_literal_li_blank_para = flag_score
        && is_ol
        && lower_body.contains("[[li_")
        && !drop_leading_li_blank
        && parser.current().token == Token::ParagraphBreak;
    parser.update(&scan);
    parser.wikidot_li_cross_clear();
    if wrap_literal_li_blank_para {
        while matches!(
            prefix.first(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        ) || matches!(prefix.first(), Some(Element::Text(t)) if t.trim().is_empty())
        {
            prefix.remove(0);
        }
        if !prefix.is_empty() && !suffix.is_empty() {
            prefix.push(text!(" "));
        }
        prefix.extend(suffix);
        return Ok(Some(vec![Element::Container(Container::new(
            ContainerType::Paragraph,
            prefix,
            AttributeMap::new(),
        ))]));
    }
    if is_ol {
        let mut item_attrs = AttributeMap::new();
        item_attrs.insert("style", cow!("list-style: none"));
        prefix.push(Element::List {
            ltype: crate::tree::ListType::Bullet,
            items: vec![ListItem::Elements {
                elements: suffix,
                attributes: item_attrs,
            }],
            attributes: AttributeMap::new(),
            wikidot_explicit_block: !drop_leading_li_blank,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: !drop_leading_li_blank,
        });
    } else {
        prefix.extend(suffix);
    }
    Ok(Some(prefix))
}

fn wikidot_scored_div_has_close<'r, 't>(
    parser: &Parser<'r, 't>,
    opener_start: usize,
) -> bool
where
    'r: 't,
{
    const CACHE_NAME: &str = "wikidot-scored-div-close";
    if let Some(outcome) =
        parser.block_end_scan_outcome((CACHE_NAME, opener_start, false))
    {
        return outcome;
    }
    let mut scan = parser.clone();
    let mut seen_openers = vec![(opener_start, false)];
    loop {
        crate::work::record_work(1);
        if scan.skip_line_raw_segment() {
            continue;
        }
        if scan.current().token == Token::LeftComment {
            let mut comment = scan.clone();
            if crate::parsing::collect::consume_valid_comment(&mut comment).is_ok() {
                scan.update(&comment);
                continue;
            }
        }
        match scan.current().token {
            Token::InputEnd => {
                parser.cache_block_end_scan_outcomes(CACHE_NAME, &seen_openers, false);
                return false;
            }
            Token::LeftBlock => {
                let start = scan.current().span.start;
                let tail = &scan.full_text().inner()[start..];
                if tail
                    .get(..6)
                    .is_some_and(|head| head.eq_ignore_ascii_case("[[div_"))
                    && tail.as_bytes().get(6).is_some_and(|byte| {
                        matches!(byte, b']' | b' ' | b'\t' | b'\r' | b'\n')
                    })
                {
                    if let Some(cached) =
                        parser.block_end_scan_outcome((CACHE_NAME, start, false))
                    {
                        parser.cache_block_end_scan_outcomes(
                            CACHE_NAME,
                            &seen_openers,
                            cached,
                        );
                        return cached;
                    }
                    seen_openers.push((start, false));
                }
            }
            Token::LeftBlockEnd => {
                let close_start = scan.current().span.start;
                let mut close = scan.clone();
                if let Ok(name) = close.get_end_block() {
                    let close_end = close.current().span.start;
                    let raw_close = &scan.full_text().inner()[close_start..close_end];
                    if name.eq_ignore_ascii_case("div")
                        && (matches!(name, Cow::Owned(_))
                            || raw_close.eq_ignore_ascii_case("[[/div]]"))
                    {
                        parser.cache_block_end_scan_outcomes(
                            CACHE_NAME,
                            &seen_openers,
                            true,
                        );
                        return true;
                    }
                    scan.update(&close);
                    continue;
                }
            }
            _ => {}
        }
        if scan.step().is_err() {
            parser.cache_block_end_scan_outcomes(CACHE_NAME, &seen_openers, false);
            return false;
        }
    }
}

fn try_parse_self_contained_wikidot_scored_flat_div<'r, 't>(
    parser: &mut Parser<'r, 't>,
    opener_start: usize,
    body_start: BlockBodyStart,
    pair: crate::parsing::parser::block_pairs::WikidotBlockPair,
    arguments: &mut Arguments<'t>,
) -> Result<Option<ParseSuccess<'r, 't, Elements<'t>>>, ParseError>
where
    'r: 't,
{
    let source = parser.full_text().inner();
    let in_simple_table_cell = parser.in_wikidot_simple_table_cell();
    if in_simple_table_cell
        && source
            .get(parser.current().span.start..pair.closer_byte)
            .is_none_or(|raw| raw.trim_matches(['\r', '\n']).contains('\n'))
    {
        return Ok(None);
    }
    if body_start != BlockBodyStart::NextPhysicalLine
        || parser.discarding_hidden_body()
        || parser.wikidot_byte_on_list_item_line(opener_start)
        || parser.wikidot_pair_closer_on_heading_line(&pair)
        || parser.native_blockquote_depth().is_some()
        || parser.in_native_blockquote_line()
        || parser.in_note()
        || parser.wikidot_note_pair_encloses(opener_start)
        || parser.wikidot_flat_pair_open_at(opener_start)
    {
        return Ok(None);
    }
    let closer_line_start = source[..pair.closer_byte]
        .rfind('\n')
        .map_or(0, |offset| offset + 1);
    if !source[closer_line_start..pair.closer_byte]
        .chars()
        .all(|ch| matches!(ch, ' ' | '\t'))
        || !source[pair.closer_byte..]
            .get(..8)
            .is_some_and(|head| head.eq_ignore_ascii_case("[[/div]]"))
    {
        return Ok(None);
    }
    if parser
        .wikidot_block_pairs_closed_between(opener_start + 1, pair.closer_byte)
        .iter()
        .any(|(_, inner)| inner.head_byte <= opener_start)
        || parser
            .wikidot_block_pairs_closed_between(pair.closer_byte + 1, source.len())
            .iter()
            .any(|(_, outer)| {
                outer.head_byte > opener_start && outer.head_byte < pair.closer_byte
            })
    {
        return Ok(None);
    }
    let mut sub = parser.clone();
    if in_simple_table_cell {
        sub.set_in_wikidot_simple_table_cell(false);
    }
    sub.enter_wikidot_div_body();
    sub.enter_wikidot_scored_div_body();
    let saved_direct = sub.enter_wikidot_scored_div_direct_body(
        sub.current().span.start,
        sub.body_end_boundary_depth(),
    );
    let rule = sub.rule();
    let closer_byte = pair.closer_byte;
    let collected = crate::parsing::paragraph::gather_paragraphs(
        &mut sub,
        rule,
        Some(move |p: &mut Parser<'r, 't>| {
            Ok(p.current().span.start >= closer_byte
                || p.current().token == Token::InputEnd)
        }),
    );
    sub.leave_wikidot_scored_div_direct_body(saved_direct);
    sub.leave_wikidot_scored_div_body();
    sub.leave_wikidot_div_body();
    if in_simple_table_cell {
        sub.set_in_wikidot_simple_table_cell(true);
    }
    let Ok(body) = collected else {
        return Ok(None);
    };
    while sub.current().span.start < closer_byte
        && matches!(
            sub.current().token,
            Token::Whitespace | Token::LineBreak | Token::ParagraphBreak
        )
    {
        if sub.step().is_err() {
            return Ok(None);
        }
    }
    if sub.current().span.start != closer_byte {
        return Ok(None);
    }
    let Ok(name) = sub.get_end_block() else {
        return Ok(None);
    };
    if !name.eq_ignore_ascii_case("div") {
        return Ok(None);
    }
    if !in_simple_table_cell && sub.current().token == Token::LineBreak {
        sub.step()?;
    }
    let (mut elements, errors, _) = body.into();
    let starts_with_paragraph_before_heading =
        matches!(
            elements.first(),
            Some(Element::Container(container))
                if container.ctype() == ContainerType::Paragraph
        ) && elements.iter().skip(1).any(|element| {
            matches!(
                element,
                Element::Container(container)
                    if matches!(container.ctype(), ContainerType::Header(_))
            )
        });
    if !in_simple_table_cell && !starts_with_paragraph_before_heading {
        return Ok(None);
    }
    let trailing_raw =
        crate::parsing::consume::wikidot_trailing_raw_shape(source, closer_byte);
    normalize_wikidot_div_elements(&mut elements, true, trailing_raw, false);
    if let Some(block) = only_footnote_block(&elements) {
        parser.update(&sub);
        return Ok(Some(ParseSuccess::new(block.into(), errors, false)));
    }
    let mut attributes = wikidot_div_head_attributes(&sub, arguments);
    arguments.insert_explicit_empty_marker(&mut attributes);
    if in_simple_table_cell {
        attributes.insert(crate::tree::WIKIDOT_SCORED_DIV_MARKER, cow!(""));
    }
    let element =
        Element::Container(Container::new(ContainerType::Div, elements, attributes));
    parser.update(&sub);
    Ok(Some(ParseSuccess::new(element.into(), errors, false)))
}

fn try_parse_self_contained_wikidot_unscored_flat_div<'r, 't>(
    parser: &mut Parser<'r, 't>,
    opener_start: usize,
    body_start: BlockBodyStart,
    pair: crate::parsing::parser::block_pairs::WikidotBlockPair,
    arguments: &mut Arguments<'t>,
) -> Result<Option<ParseSuccess<'r, 't, Elements<'t>>>, ParseError>
where
    'r: 't,
{
    let source = parser.full_text().inner();
    if body_start != BlockBodyStart::NextPhysicalLine
        || parser.in_wikidot_simple_table_cell()
        || parser.discarding_hidden_body()
        || parser.wikidot_byte_on_list_item_line(opener_start)
        || parser.wikidot_pair_closer_on_heading_line(&pair)
        || parser.native_blockquote_depth().is_some()
        || parser.in_native_blockquote_line()
        || parser.in_note()
        || parser.wikidot_note_pair_encloses(opener_start)
        || parser.wikidot_flat_pair_open_at(opener_start)
    {
        return Ok(None);
    }
    let Some(body_slice) = source.get(parser.current().span.start..pair.closer_byte)
    else {
        return Ok(None);
    };
    if find_ascii_case_insensitive(body_slice, "[[a_").is_none() {
        return Ok(None);
    }
    let closer_line_start = source[..pair.closer_byte]
        .rfind('\n')
        .map_or(0, |offset| offset + 1);
    if !source[closer_line_start..pair.closer_byte]
        .chars()
        .all(|ch| matches!(ch, ' ' | '\t'))
        || !source[pair.closer_byte..]
            .get(..8)
            .is_some_and(|head| head.eq_ignore_ascii_case("[[/div]]"))
    {
        return Ok(None);
    }
    if parser
        .wikidot_block_pairs_closed_between(opener_start + 1, pair.closer_byte)
        .iter()
        .any(|(_, inner)| inner.head_byte <= opener_start)
        || parser
            .wikidot_block_pairs_closed_between(pair.closer_byte + 1, source.len())
            .iter()
            .any(|(_, outer)| {
                outer.head_byte > opener_start && outer.head_byte < pair.closer_byte
            })
    {
        return Ok(None);
    }
    let mut sub = parser.clone();
    sub.enter_wikidot_div_body();
    let rule = sub.rule();
    let closer_byte = pair.closer_byte;
    let collected = crate::parsing::paragraph::gather_paragraphs(
        &mut sub,
        rule,
        Some(move |p: &mut Parser<'r, 't>| {
            Ok(p.current().span.start >= closer_byte
                || p.current().token == Token::InputEnd)
        }),
    );
    sub.leave_wikidot_div_body();
    let Ok(body) = collected else {
        return Ok(None);
    };
    while sub.current().span.start < closer_byte
        && matches!(
            sub.current().token,
            Token::Whitespace | Token::LineBreak | Token::ParagraphBreak
        )
    {
        if sub.step().is_err() {
            return Ok(None);
        }
    }
    if sub.current().span.start != closer_byte {
        return Ok(None);
    }
    let Ok(name) = sub.get_end_block() else {
        return Ok(None);
    };
    if !name.eq_ignore_ascii_case("div") {
        return Ok(None);
    }
    if sub.current().token == Token::LineBreak {
        sub.step()?;
    }
    let (mut elements, errors, _) = body.into();
    let has_unwrapped_before_heading = !matches!(
        elements.first(),
        Some(Element::Container(container))
            if container.ctype() == ContainerType::Paragraph
    ) && elements.iter().any(|element| {
        matches!(
            element,
            Element::Container(container)
                if matches!(container.ctype(), ContainerType::Header(_))
        )
    });
    if !has_unwrapped_before_heading {
        return Ok(None);
    }
    let trailing_raw =
        crate::parsing::consume::wikidot_trailing_raw_shape(source, closer_byte);
    normalize_wikidot_div_elements(&mut elements, false, trailing_raw, false);
    let mut attributes = wikidot_div_head_attributes(&sub, arguments);
    arguments.insert_explicit_empty_marker(&mut attributes);
    let element =
        Element::Container(Container::new(ContainerType::Div, elements, attributes));
    parser.update(&sub);
    Ok(Some(ParseSuccess::new(element.into(), errors, false)))
}

pub(crate) fn wikidot_div_head_attributes<'r, 't>(
    parser: &Parser<'r, 't>,
    arguments: &mut Arguments<'t>,
) -> AttributeMap<'t> {
    let mut attributes = arguments.take_wikidot_block_attribute_map(parser.settings());
    if parser.settings().layout.legacy() {
        super::super::arguments::retain_wikidot_html_attributes(&mut attributes);
        if !attributes.get().contains_key("class")
            && let Some(class) = arguments.take_normalized_wikidot_class()
        {
            attributes.insert("class", class);
        }
        if let Some(class) = attributes.remove("class") {
            let class = class.trim_end_matches([' ', '\t']).to_owned();
            attributes.insert("class", Cow::Owned(class));
        }
    }
    attributes
}

#[cfg(test)]
mod tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::ParseErrorKind;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn render(input: &str, layout: Layout) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
        let tokenization = crate::tokenize(input);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{errors:#?}");
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn wikidot_div_keeps_trailing_raw_pair_paragraph_after_heading() {
        assert_eq!(
            render(
                "[[div]]\n+* Heading\n\n@@@@\n@@@@\n\n[[/div]]",
                Layout::Wikidot,
            ),
            "<div><h1><span>Heading</span></h1><p><br /></p></div>",
        );
    }

    #[test]
    fn wikidot_scored_div_keeps_trailing_raw_pair_break_after_heading() {
        assert_eq!(
            render(
                "[[div_]]\n+* Heading\n\n@@@@\n@@@@\n\n[[/div]]",
                Layout::Wikidot,
            ),
            "<div><h1><span>Heading</span></h1><br />\n</div>",
        );
    }

    #[test]
    fn wikidot_div_drops_trailing_single_raw_line_after_heading() {
        assert_eq!(
            render("[[div]]\n+* Heading\n\n@@@@\n[[/div]]", Layout::Wikidot,),
            "<div><h1><span>Heading</span></h1></div>",
        );
    }

    #[test]
    fn wikidot_scored_div_drops_trailing_single_raw_line_after_heading() {
        assert_eq!(
            render("[[div_]]\n+* Heading\n\n@@@@\n[[/div]]", Layout::Wikidot,),
            "<div><h1><span>Heading</span></h1></div>",
        );
    }

    #[test]
    fn wikidot_div_drops_trailing_single_raw_line_after_text() {
        assert_eq!(
            render(
                "[[div]]\n+* Heading\n\nlead text\n\n@@@@\n[[/div]]",
                Layout::Wikidot,
            ),
            "<div><h1><span>Heading</span></h1><p>lead text</p></div>",
        );
    }

    #[test]
    fn wikidot_div_keeps_trailing_raw_pair_with_adjacent_close() {
        assert_eq!(
            render(
                "[[div]]\n+* Heading\n\n@@@@\n@@@@\n[[/div]]",
                Layout::Wikidot,
            ),
            "<div><h1><span>Heading</span></h1><p><br /></p></div>",
        );
    }

    #[test]
    fn wikidot_scored_div_keeps_trailing_raw_pair_break_with_adjacent_close() {
        assert_eq!(
            render(
                "[[div_]]\n+* Heading\n\n@@@@\n@@@@\n[[/div]]",
                Layout::Wikidot,
            ),
            "<div><h1><span>Heading</span></h1><br />\n</div>",
        );
    }

    #[test]
    fn wikidot_scored_div_keeps_trailing_raw_pair_break() {
        assert_eq!(
            render(
                "[[div_]]\nsome text\n\n@@@@\n@@@@\n\n[[/div]]",
                Layout::Wikidot,
            ),
            "<div>some text<br />\n</div>",
        );
    }

    #[test]
    fn wikidot_scored_div_drops_trailing_single_raw_line() {
        assert_eq!(
            render("[[div_]]\nsome text\n\n@@@@\n[[/div]]", Layout::Wikidot,),
            "<div>some text</div>",
        );
    }

    #[test]
    fn wikidot_div_strips_closer_break_from_trailing_text_paragraph() {
        assert_eq!(
            render(
                "[[div]]\n+* Heading\n\nsome text\n[[/div]]",
                Layout::Wikidot,
            ),
            "<div><h1><span>Heading</span></h1><p>some text</p></div>",
        );
    }

    #[test]
    fn wikidot_div_drops_the_preceding_line_break_unlike_embed() {
        assert_eq!(
            render("text\n[[div]]\nx\n[[/div]]", Layout::Wikidot),
            "<p>text</p><div><p>x</p></div>",
        );
    }

    #[test]
    fn wikidot_div_trims_trailing_class_whitespace_only_in_legacy_layout() {
        let input = "[[div class=\"box \"]]\nbody\n[[/div]]";

        assert_eq!(
            render(input, Layout::Wikidot),
            "<div class=\"box\"><p>body</p></div>",
        );
        assert_eq!(
            render(input, Layout::Wikijump),
            "<div class=\"box \"><p>body</p></div>",
        );
    }

    #[test]
    fn wikidot_div_closes_at_closer_on_quote_line() {
        let source = "[[div]]\nbody text\n> quoted line [[/div]]\nafter text";
        assert_eq!(
            render_preprocessed_wikidot(source),
            "<div><p>body text</p><blockquote><p>quoted line</p></blockquote></div><br />\nafter text",
        );

        let source = "[[div]]\nbody text\n> [[/div]]\nafter text";
        assert_eq!(
            render_preprocessed_wikidot(source),
            "<div><p>body text</p></div><p>after text</p>",
        );
    }

    fn render_preprocessed_wikidot_allowing_errors(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn wikidot_div_head_check_does_not_panic_on_multibyte_line() {
        assert_eq!(
            render_preprocessed_wikidot_allowing_errors(
                "このテーマの説明文です。[[div]]\nbody\n[[/div]]",
            ),
            "このテーマの説明文です。\n<div><p>body</p></div>",
        );
        assert_eq!(
            render_preprocessed_wikidot_allowing_errors(
                "このテーマの説明文です。[[div_]]\nbody\n[[/div]]",
            ),
            "このテーマの説明文です。\n<div>body</div>",
        );
        assert_eq!(
            render_preprocessed_wikidot_allowing_errors(
                "このテーマの説明文です。{{[[div]]}}\nbody",
            ),
            "<p>このテーマの説明文です。<tt>[[div]]</tt><br />\nbody</p>",
        );
    }

    #[test]
    fn wikidot_div_unbalanced_fallback_keeps_raw_join_and_literal_opener() {
        let source = concat!(
            "[[div]]inline[[/div]]\n",
            "\n",
            "\n",
            "[[div]]inline, closing tag is on a new line\n",
            "[[/div]]\n",
            "\n",
            "\n",
            "\n",
            "[[div]]\n",
            "[[div]]\n",
            "div opening tag is missing\n",
            "[[/div]]\n",
            "[[/div]]\n",
            "[[/div]]\n",
            "\n",
            "\n",
            "\n",
            "[[div]]\n",
            "[[div]]\n",
            "[[div]]\n",
            "div closing tag is missing\n",
            "[[/div]]\n",
            "[[/div]]\n",
        );
        assert_eq!(
            render_preprocessed_wikidot_allowing_errors(source),
            concat!(
                "[[div]]inline[[/div]]",
                "[[div]]inline, closing tag is on a new line<br />\n",
                "[[/div]]\n",
                "<div><div><p>div opening tag is missing</p></div></div><br />\n",
                "[[/div]]\n",
                "<div><div><p>[[div]]<br />\n",
                "div closing tag is missing</p></div></div>",
            ),
        );
    }

    #[test]
    fn wikidot_failed_div_lines_share_one_paragraph() {
        let source = "[[div]]inline[[/div]]\n\n\n[[div]]inline[[/div]]\n";
        assert_eq!(
            render_preprocessed_wikidot_allowing_errors(source),
            "<p>[[div]]inline[[/div]][[div]]inline[[/div]]</p>",
        );
    }

    #[test]
    fn wikidot_failed_div_lines_wrap_when_no_real_div_is_adjacent() {
        let source = concat!(
            "[[div]]inline[[/div]]\n",
            "\n",
            "\n",
            "[[div]]inline, closing tag is on a new line\n",
            "[[/div]]\n",
        );
        assert_eq!(
            render_preprocessed_wikidot_allowing_errors(source),
            concat!(
                "<p>[[div]]inline[[/div]]",
                "[[div]]inline, closing tag is on a new line<br />\n",
                "[[/div]]</p>",
            ),
        );

        let source = "[[div]]inline, closing tag is on a new line\n[[/div]]\n";
        assert_eq!(
            render_preprocessed_wikidot_allowing_errors(source),
            concat!(
                "<p>[[div]]inline, closing tag is on a new line<br />\n",
                "[[/div]]</p>",
            ),
        );

        let source = concat!(
            "[[div]]inline, closing tag is on a new line\n",
            "[[/div]]\n",
            "\n",
            "\n",
            "[[div]]inline[[/div]]\n",
        );
        assert_eq!(
            render_preprocessed_wikidot_allowing_errors(source),
            concat!(
                "<p>[[div]]inline, closing tag is on a new line<br />\n",
                "[[/div]][[div]]inline[[/div]]</p>",
            ),
        );
    }

    #[test]
    fn wikidot_failed_div_line_wraps_away_from_real_div_blocks() {
        let source = concat!(
            "[[div]]\n",
            "x\n",
            "[[/div]]\n",
            "\n",
            "\n",
            "plain text\n",
            "\n",
            "\n",
            "[[div]]inline[[/div]]\n",
        );
        assert_eq!(
            render_preprocessed_wikidot_allowing_errors(source),
            concat!(
                "<div><p>x</p></div>",
                "<p>plain text</p>",
                "<p>[[div]]inline[[/div]]</p>",
            ),
        );

        let source = "BEFORE\n\n[[div]]inline[[/div]]\n\n\nafter text\n";
        assert_eq!(
            render_preprocessed_wikidot_allowing_errors(source),
            "<p>BEFORE</p><p>[[div]]inline[[/div]]</p><p>after text</p>",
        );
    }

    #[test]
    fn wikidot_failed_div_lines_stay_bare_next_to_a_real_div() {
        let source = concat!(
            "[[div]]inline[[/div]]\n",
            "\n",
            "\n",
            "[[div]]inline[[/div]]\n",
            "\n",
            "\n",
            "[[div]]\n",
            "x\n",
            "[[/div]]\n",
        );
        assert_eq!(
            render_preprocessed_wikidot_allowing_errors(source),
            "[[div]]inline[[/div]][[div]]inline[[/div]]\n<div><p>x</p></div>",
        );
    }

    #[test]
    fn wikidot_div_excess_nested_opener_stays_literal() {
        let source = "[[div]]\n[[div]]\nx\n[[/div]]\n";
        assert_eq!(
            render_preprocessed_wikidot(source),
            "<div><p>[[div]]<br />\nx</p></div>",
        );
    }

    #[test]
    fn wikidot_div_excess_opener_after_blank_line_stays_literal() {
        let source = "[[div]]\na\n\n[[div]]\nb\n[[/div]]\n";
        assert_eq!(
            render_preprocessed_wikidot(source),
            "<div><p>a</p><p>[[div]]<br />\nb</p></div>",
        );
    }

    #[test]
    fn wikidot_div_surplus_close_stays_in_its_own_stream_region() {
        let source = "[[div]]\nx\n[[/div]]\n[[/div]]\n[[div]]\n[[div]]\ny\n[[/div]]\n";
        assert_eq!(
            render_preprocessed_wikidot_allowing_errors(source),
            "<div><p>x</p></div><br />\n[[/div]]<div><p>[[div]]<br />\ny</p></div>",
        );
    }

    #[test]
    fn wikidot_div_deficit_opener_inside_open_region_stays_literal() {
        let source = "[[div]]\n[[div]]\nx\n[[/div]]\n[[div]]\ny\n[[/div]]\n";
        assert_eq!(
            render_preprocessed_wikidot(source),
            "<div><div><p>x</p></div>\n[[div]]<br />\ny</div>",
        );
    }

    #[test]
    fn wikidot_div_crossed_center_close_keeps_following_div() {
        let source = concat!(
            "[[=]]\n",
            "[[collapsible]]\n",
            "[[/=]]\n",
            "[[div]]\n",
            "INNER\n",
            "[[/div]]\n",
            "[[/collapsible]]\n",
        );
        let html = render_preprocessed_wikidot(source);
        assert!(html.contains("<div><p>INNER</p></div>"), "{html}");
        assert!(!html.contains("[[div]]"), "{html}");
    }

    #[test]
    fn wikidot_continuation_before_a_div_preserves_its_block_boundary() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = concat!(
            "[[div id=\"outer\"]]\n",
            "[[a href=\"x\"]]x[[/a]]\\\n",
            "[[div_ class=\"image\"]]\n",
            "x\n",
            "[[/div]]\n",
            "[[/div]]",
        )
        .to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            "<div id=\"u-outer\"><a href=\"x\">x</a>\n<div class=\"image\">x</div></div>",
        );
    }

    #[test]
    fn wikidot_continuation_before_a_div_like_name_remains_inline() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = concat!(
            "[[a href=\"x\"]]x[[/a]]\\\n",
            "[[division]]\n",
            "x\n",
            "[[/div]]",
        )
        .to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(!errors.is_empty());
        assert_eq!(
            html,
            "<p><a href=\"x\">x</a>[[division]]<br />\nx<br />\n[[/div]]</p>",
        );
    }

    #[test]
    fn wikidot_exact_div_names_discard_malformed_arguments() {
        for (name, normal, continued) in [
            (
                "div",
                "<p>before</p><div><p>x</p></div><br />\nafter",
                "<a href=\"x\">x</a>\n<div><p>x</p></div>",
            ),
            (
                "div_",
                "<p>before</p><div>x</div><br />\nafter",
                "<a href=\"x\">x</a>\n<div>x</div>",
            ),
        ] {
            let normal_source =
                format!("before\n[[{name} @=\"value\"]]\nx\n[[/div]]\nafter",);
            assert_eq!(render_preprocessed_wikidot(&normal_source), normal);

            let continued_source = format!(
                "[[a href=\"x\"]]x[[/a]]\\\n[[{name} @=\"value\"]]\nx\n[[/div]]",
            );
            assert_eq!(render_preprocessed_wikidot(&continued_source), continued,);
        }

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let mut source = "before\n[[div @=\"value\"]]\nx\n[[/div]]\nafter".to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(
            errors
                .iter()
                .any(|error| { error.kind() == ParseErrorKind::BlockMalformedArguments })
        );
        assert!(html.contains("[[div @=&quot;value&quot;]]"), "{html}");
        assert!(!html.contains("<div>"), "{html}");
    }

    fn render_preprocessed_wikidot(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{errors:#?}");
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn wikidot_div_drops_the_terminal_break_after_a_nested_list() {
        let input = concat!(
            "[[div id=\"fruit\" class=\"box\"]]\n",
            "  [[ul]]\n",
            "    [[li]] 1  [[/li]]\n",
            "    [[li]] 2  [[/li]]\n",
            "  [[/ul]]\n",
            "[[/div]]",
        );

        assert_eq!(
            render(input, Layout::Wikidot),
            "<div id=\"u-fruit\" class=\"box\"><ul>\n<li>1</li>\n<li>2</li>\n</ul></div>",
        );
        assert_eq!(
            render(input, Layout::Wikijump),
            "<div class=\"box\" id=\"fruit\"><ul><li>1 </li><li>2 </li></ul></div>",
        );
    }

    #[test]
    fn quoted_multiline_div_with_quoted_close_remains_native_and_bounded() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let input = concat!(
            "> [[div style=\"font-weight: bold;\"]]\n",
            "> First quoted line.\n",
            "> \n",
            "> Second quoted line.\n",
            "> [[/div]]\n",
        );
        let tokenization = crate::tokenize(input);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            "<blockquote><div style=\"font-weight: bold;\"><p>First quoted line.</p><p>Second quoted line.</p></div></blockquote>",
        );
    }

    #[test]
    fn quoted_inline_div_remains_literal_like_wikidot() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let input = "> [[div class=\"notice\"]]Quoted body.[[/div]]\n";
        let tokenization = crate::tokenize(input);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(!errors.is_empty());
        assert_eq!(
            html,
            "<blockquote><p>[[div class=&quot;notice&quot;]]Quoted body.[[/div]]</p></blockquote>",
        );
    }

    #[test]
    fn inline_div_remains_literal_in_wikidot_layout() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let input = "[[div id=\"credit-view\"]]X[[/div]]";
        let tokenization = crate::tokenize(input);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(
            !errors.is_empty(),
            "literal fallback should retain diagnostics"
        );
        assert_eq!(html, "<p>[[div id=&quot;credit-view&quot;]]X[[/div]]</p>",);
    }

    #[test]
    fn prose_adjacent_inline_div_remains_one_literal_paragraph() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let input = "BEFORE|[[div]]X[[/div]]|AFTER";
        let tokenization = crate::tokenize(input);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html, "<p>BEFORE|[[div]]X[[/div]]|AFTER</p>");
    }

    #[test]
    fn wikidot_divs_follow_inline_list_and_div_closers() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for row_count in [1, 2] {
            let mut input = String::new();
            for _ in 0..row_count {
                input.push_str(
                    "[[div_ class=\"colmod-block\"]]\n\
                     [[ul]][[li class=\"folded\"]][[ul]]_[[/ul]][[div class=\"colmod-link-top\"]]\n\
                     [[div_ class=\"foldable-list-container\"]]\n\
                     link[[/div]][[/div]][[div class=\"colmod-content\"]]\n",
                );
            }
            for _ in 0..row_count {
                input.push_str(
                    "[[/div]][[div]]\n\
                     [[div_ class=\"foldable-list-container\"]]\n\
                     link[[/div]][[/div]][[/li]][[/ul]][[/div]]\n",
                );
            }

            let tokenization = crate::tokenize(&input);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;

            assert!(errors.is_empty(), "{errors:#?}");
            assert_eq!(html.matches("colmod-link-top").count(), row_count);
            assert_eq!(html.matches("colmod-content").count(), row_count);
            assert_eq!(
                html.matches("foldable-list-container").count(),
                row_count * 2,
            );
            assert!(!html.contains("[[div"), "{html}");
            assert!(!html.contains("[[/div]]"), "{html}");
        }
    }

    #[test]
    fn wikijump_unclosed_div_runs_fail_before_recursive_body_parsing() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        for closer_count in [0, 1, 2, 4] {
            let mut input = "[[div]]\n".repeat(256);
            input.push_str(&"[[/div]]\n".repeat(closer_count));
            let tokenization = crate::tokenize(&input);
            crate::reset_work();
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();

            assert!(
                crate::work_within_linear_bound(256, 4096),
                "work {} exceeded linear bound for {} input bytes",
                crate::work_units(),
                crate::input_bytes(),
            );
            assert!(!errors.is_empty());
            assert!(!tree.elements.is_empty());
        }
    }

    #[test]
    fn wikijump_malformed_div_fuzz_shape_reuses_nested_failure_cache() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let mut input = "[[div]]\n".repeat(6);
        input.push_str("\u{1}\0\0\0\0\0\0\u{2}");
        input.push_str(&"[[div]]\n".repeat(25));
        input.push_str("[[div][[tabview]][div]]\n");
        input.push_str(&"[[div]]\n".repeat(3));
        input.push_str("[d[iv]]\n");
        input.push_str(&"[[div]]\n".repeat(15));
        input.push('\u{13}');
        input.push_str(&"[[div]]\n".repeat(3));
        input.push_str("/div]]\n");
        input.push_str(&"[[/div]]\n".repeat(13));

        let tokenization = crate::tokenize(&input);
        crate::reset_work();
        let (_tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(
            crate::work_within_linear_bound(256, 4096),
            "work {} exceeded linear bound for {} input bytes",
            crate::work_units(),
            crate::input_bytes(),
        );
        assert!(!errors.is_empty());
    }

    #[test]
    fn unclosed_normal_div_lines_remain_in_a_paragraph() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let input = "[[div]]\n[[div]]\n[[div]]";
        let tokenization = crate::tokenize(input);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(
            errors.iter().any(|error| {
                error.rule() == "block-div"
                    && error.kind() == ParseErrorKind::BlockExpectedEnd
            }),
            "{errors:#?}",
        );
        assert_eq!(html, "<p>[[div]]<br />\n[[div]]<br />\n[[div]]</p>");
    }

    #[test]
    fn quoted_scored_div_closes_without_absorbing_following_page() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let input = concat!(
            "> [[div_ class=\"notice\"]]\n",
            "> body\n",
            "> [[/div]]\n",
            "following page\n",
        );
        let tokenization = crate::tokenize(input);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(html.contains("<div class=\"notice\">body</div>"), "{html}");
        assert!(html.contains("following page"), "{html}");
        assert!(!html.contains("[[/div]]"), "{html}");
        let div_end = html.find("</div>").expect("div close missing");
        let following = html.find("following page").expect("following text missing");
        assert!(div_end < following, "{html}");
    }

    #[test]
    fn wikidot_div_underscore_failed_align_head_stays_byte_contiguous() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = concat!(
            "[[div_]]\n",
            "[[note]]\n",
            "n\n",
            "[[/note]]\n",
            "[[=]]\n",
            "m\n",
            "[[/=]]\n",
            "[[/div]]",
        );
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(!html.contains("[[\n"), "{html}");
        assert!(html.contains("[[=]]"), "{html}");
        assert!(html.contains("[[/=]]"), "{html}");
        let _ = tree;
    }

    #[test]
    fn scored_div_does_not_accept_scored_close_in_wikidot_layout() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[div_]]\nbody\n[[/div_]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(!errors.is_empty());
        assert_eq!(html, "<p>[[div_]]<br />\nbody<br />\n[[/div_]]</p>");
    }

    #[test]
    fn wikidot_scored_div_discards_formatting_breaks_around_nested_divs() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = concat!(
            "[[div_ class=\"outer\"]]\n",
            "    \t[[div_ class=\"left\"]]\n",
            "    \t\t[[span]]alpha[[/span]] [[span]]beta[[/span]]\n",
            "    \t[[/div]]\n",
            "    \t[[div_ class=\"empty\"]]\n",
            "    \t[[/div]]\n",
            "[[/div]]",
        );
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            "<div class=\"outer\"><div class=\"left\"><span>alpha</span> <span>beta</span></div><div class=\"empty\"></div></div>",
        );
    }

    #[test]
    fn wikidot_nested_div_line_and_scored_paragraph_boundaries_match_live_dom() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = concat!(
            "[[div]]\n",
            "cherry\n",
            "[[div id=\"tasty\"]]mango[[/div]]\n",
            "melon\n",
            "[[/div]]\n",
            "[[div_]][[/div]]\n",
            "[[div_ class=\"blockquote\"]]\n",
            "Apple\n",
            "[[/div]]\n",
            "[[div_]]Banana[[/div]]\n",
            "[[div_]]\n",
            "alpha\n\nbeta\n\ngamma\n",
            "[[/div]]",
        );
        let tokenization = crate::tokenize(source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert_eq!(
            html,
            "<div><p>cherry</p><div id=\"u-tasty\"><p>melon</p></div><div class=\"blockquote\">Apple</div>\n[[div_]]Banana</div><div>alpha\n<p>beta</p>\ngamma</div>",
        );
    }

    #[test]
    fn wikidot_inline_div_in_simple_table_cell_keeps_footnotes_and_formatting() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let tokenization =
            crate::tokenize("|| [[div]]a[[footnote]]f[[/footnote]][[/div]] ||");
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(html.contains("class=\"footnoteref\""), "{html}");
        assert!(html.contains("class=\"footnotes-footer\""), "{html}");

        let tokenization = crate::tokenize("|| [[div]]**a**[[/div]] ||");
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(
            html,
            "<table class=\"wiki-content-table\">\n<tr>\n<td>[[div]]<strong>a</strong>[[/div]]</td>\n</tr>\n</table>",
        );
    }

    // Live pin: https://sandbox-for-codex.wikidot.com/p4-link-typo-audit-20261208-135258-e80dd7fb
    // (page_id 1470238813, rev 0, revision_id 1548881473, cases a04 + a05).
    #[test]
    fn wikidot_scored_anchor_in_div_absorbs_sibling_div_opener() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = concat!(
            "[[div class=\"case-a04\"]]\n",
            "[[a_ href=\"#sec-1\" title=\"Tip\"]]scored body[[/a]]\n",
            "[[/div]]\n",
            "\n",
            "[[div class=\"case-a05\"]]\n",
            "[[a href=\"javascript:alert(1)\" onclick=\"alert(1)\" data-x=\"1\"]]js-bad[[/a]] [[a]]no-href[[/a]] [[a href=\"mailto:a@b.com\"]]mail[[/a]]\n",
            "[[/div]]",
        );
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            concat!(
                "<div class=\"case-a04\"><p><a data-x=\"1\" href=\"javascript:alert-1\">js-bad</a> ",
                "<a href=\"\">no-href</a> <a href=\"mailto:a@b.com\">mail</a></p></div>",
            ),
        );
    }

    #[test]
    fn wikidot_div_unclosed_line_raw_does_not_hide_close_from_later_raw() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for (source, expected) in [
            (
                "[[div]]\n@@x\n[[/div]]\n@@ @@",
                "<div><p>@@x</p></div><br />\n<span style=\"white-space: pre-wrap;\">&#32;</span>",
            ),
            (
                "[[div]]\n[!-- a@@ --]@@@@x\n[[/div]]\n@@ @@",
                "<div><p>[!&#8212; a<span style=\"white-space: pre-wrap;\">&#32;--]</span>@@x</p></div><br />\n<span style=\"white-space: pre-wrap;\">&#32;</span>",
            ),
            (
                "[[div class=\"foo\"]]\n@@x\n[[/div]]\n@@ @@",
                "<div class=\"foo\"><p>@@x</p></div><br />\n<span style=\"white-space: pre-wrap;\">&#32;</span>",
            ),
            (
                "[[div]]\n[[div]]\n@@x\n[[/div]]\n[[/div]]\n@@ @@",
                "<div><div><p>@@x</p></div></div><br />\n<span style=\"white-space: pre-wrap;\">&#32;</span>",
            ),
            ("[[div]]\n@@x\n[[/div]] @@", "<div><p>@@x</p></div>\n@@"),
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;

            assert_eq!(html, expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_scored_div_unclosed_line_raw_does_not_hide_close_from_later_raw() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[div_]]\n@@x\n[[/div]]\n@@ @@";
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert_eq!(
            html,
            "<div>@@x</div><br />\n<span style=\"white-space: pre-wrap;\">&#32;</span>",
        );
    }

    #[test]
    fn wikidot_div_same_line_closed_raw_still_hides_close() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let only_raw_close = "[[div]]\n@@[[/div]]@@";
        let tokenization = crate::tokenize(only_raw_close);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(
            html,
            "<p>[[div]]<br />\n<span style=\"white-space: pre-wrap;\">[[/div]]</span></p>",
        );

        let raw_then_real_close = "[[div]]\n@@[[/div]]@@\n[[/div]]";
        let tokenization = crate::tokenize(raw_then_real_close);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            "<div><p><span style=\"white-space: pre-wrap;\">[[/div]]</span></p></div>",
        );
    }

    #[test]
    fn wikidot_quoted_div_blank_line_before_close_consumes_closer() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        assert_eq!(
            render("> [[div]]\n> hello\n\n> [[/div]]"),
            "<blockquote><div><p>hello</p></div></blockquote>",
        );
        assert_eq!(
            render("> [[div]]\n> hello\n\n> world\n> [[/div]]"),
            "<blockquote><div><p>hello</p></div></blockquote><blockquote><p>world</p></blockquote>",
        );
        assert_eq!(
            render(">> [[div]]\n>> hello\n\n>> [[/div]]"),
            "<blockquote><blockquote><div><p>hello</p></div></blockquote></blockquote>",
        );
        assert_eq!(
            render("> [[div]]\n> hello\n\n> world"),
            "<blockquote><p>[[div]]<br />\nhello</p></blockquote><blockquote><p>world</p></blockquote>",
        );
    }

    #[test]
    fn wikidot_div_preserves_explicitly_empty_data_attributes() {
        assert_eq!(
            render("[[div data-x=\"\"]]\nhi\n[[/div]]", Layout::Wikidot),
            "<div data-x=\"\"><p>hi</p></div>",
        );
        assert_eq!(
            render("[[div_ data-x=\"\"]]\nhi\n[[/div]]", Layout::Wikidot),
            "<div data-x=\"\">hi</div>",
        );
        assert_eq!(
            render(
                "[[div data-X=\"\" data-x=\"\"]]\nhi\n[[/div]]",
                Layout::Wikidot,
            ),
            "<div data-x=\"\"><p>hi</p></div>",
        );
        assert_eq!(
            render(
                "[[div data-x=\"\" data-y=\"1\"]]\nhi\n[[/div]]",
                Layout::Wikidot,
            ),
            "<div data-x=\"\" data-y=\"1\"><p>hi</p></div>",
        );
        assert_eq!(
            render("[[div data-x=\"   \"]]\nhi\n[[/div]]", Layout::Wikidot),
            "<div data-x=\"\"><p>hi</p></div>",
        );
        assert_eq!(
            render(
                "[[div data-X=\"1\" data-x=\"\"]]\nhi\n[[/div]]",
                Layout::Wikidot,
            ),
            "<div data-x=\"\"><p>hi</p></div>",
        );
        assert_eq!(
            render("[[div data-x=\"@@@@\"]]\nhi\n[[/div]]", Layout::Wikidot),
            "<div data-x=\"\"><p>hi</p></div>",
        );
        assert_eq!(
            render("[[span data-x=\"\"]]hi[[/span]]", Layout::Wikidot),
            "<p><span data-x=\"\">hi</span></p>",
        );
    }

    #[test]
    fn wikidot_even_backslash_continuations_before_standalone_div_stay_bare() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        assert_eq!(
            render("lead\\\n[[div]]\ninside\n[[/div]]"),
            "lead\n<div><p>inside</p></div>",
        );
        assert_eq!(
            render("lead\\\\\n[[div]]\ninside\n[[/div]]"),
            "lead\\\n<div><p>inside</p></div>",
        );
        assert_eq!(
            render("lead\\\\\\\n[[div]]\ninside\n[[/div]]"),
            "lead\\\\\n<div><p>inside</p></div>",
        );
        assert_eq!(
            render("lead\\\\\\\\\n[[div]]\ninside\n[[/div]]"),
            "lead\\\\\\\n<div><p>inside</p></div>",
        );
    }

    #[test]
    fn wikidot_literal_scored_div_closer_does_not_inflate_closer_budget() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source =
            "[[div class=\"a\"]]\nhello\n[[/div_]]\n[[div_ class=\"b\"]]\nworld\n[[/div]]"
                .to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert_eq!(
            html,
            "<div class=\"a\"><p>hello<br />\n[[/div_]]<br />\n[[div_ class=&quot;b&quot;]]<br />\nworld</p></div>",
        );
    }

    #[test]
    fn wikidot_refcorr137_div_anchor_and_dotall_pairs() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let cases = [
            (
                "i243-w42-s7-25-anchor-before-close-div",
                "[[div class=\"d1\"]]\n[[a_ href=\"/foo\"]]link1[[/a]]\n[[/div]]\n\n[[div_ class=\"d2\"]]\n[[a_ href=\"/bar\"]]link2[[/a]]\n[[/div]]",
                "<p>[[div class=&quot;d1&quot;]]<a href=\"/foo\">link1</a>[<a href=\"/div]][[div_\">class=&quot;d2&quot;</a>]<a href=\"/bar\">link2</a>[[/div]]</p>",
            ),
            (
                "i243-single-div-anchor-close",
                "[[div class=\"d1\"]]\n[[a_ href=\"/foo\"]]link1[[/a]]\n[[/div]]",
                "<p>[[div class=&quot;d1&quot;]]<a href=\"/foo\">link1</a>[[/div]]</p>",
            ),
            (
                "i244-div-dotall-same-line-text",
                "[[div_ class=\"a\"]]\n[[div class=\"b\"]]inline text\n[[/div]]\n[[/div]]",
                "<div class=\"a\">[[div class=&quot;b&quot;]]inline text</div><br />\n[[/div]]",
            ),
            (
                "ctrl-i243-anchor-before-open-div",
                "[[a_ href=\"/foo\"]]link1[[/a]]\n[[div_ class=\"d2\"]]\nbody\n[[/div]]",
                "<a href=\"/foo\">link1</a><div class=\"d2\">body</div>",
            ),
            (
                "ctrl-i243-anchor-before-heading",
                "[[a_ href=\"/foo\"]]link1[[/a]]\n+ Heading",
                "<a href=\"/foo\">link1</a><h1 id=\"toc0\"><span>Heading</span></h1>",
            ),
            (
                "ctrl-i243-refcorr99-scored-nested-in-div",
                "[[div class=\"case-p06\"]]\n[[a_ href=\"/1\"]]a [[a href=\"/2\"]]b[[/a]] c[[/a]]\n[[/div]]",
                "<p>[[div class=&quot;case-p06&quot;]]<a href=\"/1\">a</a> <a href=\"/2\">b</a> c<br />\n[[/div]]</p>",
            ),
            (
                "ctrl-i244-refcorr123-adjacent-close-div",
                "[[div class=\"a\"]]\n[[div class=\"b\"]][[/div]]\n[[/div]]",
                "<div class=\"a\"><div class=\"b\"></div></div>",
            ),
            (
                "ctrl-i244-normal-nested-divs",
                "[[div_ class=\"a\"]]\n[[div class=\"b\"]]\nhi\n[[/div]]\n[[/div]]",
                "<div class=\"a\"><div class=\"b\"><p>hi</p></div></div>",
            ),
        ];
        for (id, raw_source, expected) in cases {
            let mut source = raw_source.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert_eq!(html, expected, "{id}");
        }

        // Verify block_pairs rejects inner [[div]] heads followed by a paired
        // scored [[span_]]/[[a_]] so the enclosing [[div_]] pairs with the
        // first [[/div]] rather than letting the inner div consume it (#244).
        for (id, raw_source, first_closer_byte) in [
            (
                "i244-w42-s7-30-div-dotall-span-anchor",
                "[[div_ class=\"a\"]]\n[[div class=\"b\"]]\n[[span_ class=\"s\"]]x[[/span]]\n[[a_ href=\"/y\"]]y[[/a]]\n[[/div]]\n[[/div]]",
                91,
            ),
            (
                "i244-div-dotall-span-only",
                "[[div_ class=\"a\"]]\n[[div class=\"b\"]]\n[[span_ class=\"s\"]]x[[/span]]\n[[/div]]\n[[/div]]",
                67,
            ),
        ] {
            let mut source = raw_source.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let pairs = crate::parsing::parser::block_pairs::compute_wikidot_block_pairs(
                tokenization.tokens(),
                &source,
                &page_info,
            );
            assert_eq!(pairs.pairs().len(), 1, "{id}");
            assert_eq!(pairs.pairs()[0].head_byte, 0, "{id}");
            assert_eq!(pairs.pairs()[0].closer_byte, first_closer_byte, "{id}");
        }
    }

    #[test]
    fn wikidot_refcorr127_div_empty_data_attributes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let cases = [
            (
                "i212-div-empty-data-attrs",
                "[[div data-ok=\"\"]]\ntext1\n[[/div]]\n\n[[div data-ok=\"\"]]\n[[/div]]\n\n[[div class=\"\" id=\"\" style=\"\" role=\"\" type=\"\"]]\ntext2\n[[/div]]\n\n[[div class=\"\"]]\n[[/div]]\n\n[[div data-a=\"\" data-b=\"1\"]]\ntext3\n[[/div]]",
                "<div data-ok=\"\"><p>text1</p></div>\n\n<div data-ok=\"\"></div>\n\n<div><p>text2</p></div>\n<div data-a=\"\" data-b=\"1\"><p>text3</p></div>",
            ),
            (
                "i212-div-scored-empty-data",
                "[[div_ data-ok=\"\"]]\n[[/div]]",
                "<div data-ok=\"\"></div>",
            ),
            (
                "i212-div-mixed-attrs-empty-data",
                "[[div id=\"my id\" class=\"c1\" style=\"margin:0\" role=\"note\" type=\"t\" title=\"hi\" lang=\"en\" dir=\"rtl\" tabindex=\"0\" aria-label=\"lbl\" data-=\"empty\" data-ok=\"\"]]\ntext\n[[/div]]",
                "<div id=\"u-my id\" class=\"c1\" style=\"margin:0\" role=\"note\" type=\"t\" data-=\"empty\" data-ok=\"\"><p>text</p></div>",
            ),
            (
                "i212-ctrl-empty-standard-div-vanishes",
                "[[div class=\"\" id=\"\" style=\"\" role=\"\" type=\"\"]]\n[[/div]]",
                "",
            ),
        ];
        for (id, raw_source, expected) in cases {
            let mut source = raw_source.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert_eq!(html, expected, "{id}");
        }
    }

    #[test]
    fn wikidot_refcorr150_div_closer_budget_and_double_close() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let cases = [
            (
                "i280-live-witness-scored-div-anchor-double-close",
                "[[div_ id=\"u-x1\"]]\n\n[[a_ href=\"http://example.com\"]]c\n[[/a]]\n[[/div]][[/div]]\nd\n[[/div]]",
                "<div id=\"u-x1\">d</div>",
            ),
            (
                "i280-scored-div-anchor-single-close-before-body",
                "[[div_ class=\"box\"]]\n[[a_ href=\"http://example.com\"]]c[[/a]]\n[[/div]]\nbody\n[[/div]]",
                "<div class=\"box\">body</div>",
            ),
            (
                "ctrl-i280-refcorr123-nested-empty-div",
                "[[div class=\"a\"]]\n[[div class=\"b\"]][[/div]]\n[[/div]]",
                "<div class=\"a\"><div class=\"b\"></div></div>",
            ),
            (
                "ctrl-i280-no-trailing-close-div",
                "[[div_ id=\"u-x1\"]]\n\n[[a_ href=\"http://example.com\"]]c\n[[/a]]\n[[/div]][[/div]]\nd",
                "<p>[[div_ id=&quot;u-x1&quot;]]<a href=\"http://example.com\">c</a>[[/div]][[/div]]<br />\nd</p>",
            ),
            (
                "ctrl-i280-nested-scored-div-sufficient-closer-budget",
                "[[div class=\"outer\"]]\n[[div_ id=\"u-x1\"]]\n[[a_ href=\"http://example.com\"]]c[[/a]]\n[[/div]]\nd\n[[/div]]\n[[/div]]",
                "<div class=\"outer\"><div id=\"u-x1\">d</div></div>",
            ),
        ];
        for (id, raw_source, expected) in cases {
            let mut source = raw_source.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert_eq!(html, expected, "{id}");
        }

        // Verify block_pairs accepts top-level #280 cases and pairs them with
        // the downstream [[/div]], while rejecting the control with no trailing
        // closer and preserving #244 nested-div protection.
        for (id, raw_source, expected_pairs) in [
            (
                "i280-live-witness-scored-div-anchor-double-close",
                "[[div_ id=\"u-x1\"]]\n\n[[a_ href=\"http://example.com\"]]c\n[[/a]]\n[[/div]][[/div]]\nd\n[[/div]]",
                vec![(0usize, 80usize)],
            ),
            (
                "i280-scored-div-anchor-single-close-before-body",
                "[[div_ class=\"box\"]]\n[[a_ href=\"http://example.com\"]]c[[/a]]\n[[/div]]\nbody\n[[/div]]",
                vec![(0usize, 75usize)],
            ),
            (
                "ctrl-i280-no-trailing-close-div",
                "[[div_ id=\"u-x1\"]]\n\n[[a_ href=\"http://example.com\"]]c\n[[/a]]\n[[/div]][[/div]]\nd",
                vec![],
            ),
            (
                "ctrl-i280-refcorr137-nested-div-dotall-span-anchor",
                "[[div_ class=\"a\"]]\n[[div class=\"b\"]]\n[[span_ class=\"s\"]]x[[/span]]\n[[a_ href=\"/y\"]]y[[/a]]\n[[/div]]\n[[/div]]",
                vec![(0usize, 91usize)],
            ),
        ] {
            let mut source = raw_source.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let pairs = crate::parsing::parser::block_pairs::compute_wikidot_block_pairs(
                tokenization.tokens(),
                &source,
                &page_info,
            );
            let actual: Vec<(usize, usize)> = pairs
                .pairs()
                .iter()
                .map(|pair| (pair.head_byte, pair.closer_byte))
                .collect();
            assert_eq!(actual, expected_pairs, "{id}");
        }
    }

    #[test]
    fn wikidot_refcorr156_scored_div_pipe_table_end_parity() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let cases = [
            (
                "i308-live-witness-scored-div-pipe-table-tab-spaces",
                "[[div_]]\nx\n||a||b||\n[[/div]]\t  \n\ntail",
                concat!(
                    "<div>x<br />\n",
                    "<table class=\"wiki-content-table\">\n",
                    "<tr>\n",
                    "<td>a</td>\n",
                    "<td>b</td>\n",
                    "</tr>\n",
                    "</table>",
                    "<p>tail</p>",
                ),
            ),
            (
                "i308-scored-div-pipe-table-plain-closer",
                "[[div_]]\nx\n||a||b||\n[[/div]]\n\ntail",
                concat!(
                    "<div>x<br />\n",
                    "<table class=\"wiki-content-table\">\n",
                    "<tr>\n",
                    "<td>a</td>\n",
                    "<td>b</td>\n",
                    "</tr>\n",
                    "</table>",
                    "<p>tail</p>",
                ),
            ),
            (
                "i308-scored-div-pipe-table-spaces-closer",
                "[[div_]]\nx\n||a||b||\n[[/div]]  \n\ntail",
                concat!(
                    "<div>x<br />\n",
                    "<table class=\"wiki-content-table\">\n",
                    "<tr>\n",
                    "<td>a</td>\n",
                    "<td>b</td>\n",
                    "</tr>\n",
                    "</table>",
                    "<p>tail</p>",
                ),
            ),
            (
                "i308-scored-div-pipe-table-eof-attributed",
                "[[div_ class=\"d1\"]]\n||A||\n||B||\n[[/div]]",
                concat!(
                    "<div class=\"d1\">||A||<br />\n",
                    "<table class=\"wiki-content-table\">\n",
                    "<tr>\n",
                    "<td>B</td>\n",
                    "</tr>\n",
                    "</table>",
                ),
            ),
            (
                "i308-scored-div-pipe-table-eof-bare",
                "[[div_]]\nx\n||a||b||\n[[/div]]",
                concat!(
                    "<div>x<br />\n",
                    "<table class=\"wiki-content-table\">\n",
                    "<tr>\n",
                    "<td>a</td>\n",
                    "<td>b</td>\n",
                    "</tr>\n",
                    "</table>",
                ),
            ),
            (
                "ctrl-i308-unscored-div-pipe-table-tab-spaces-closes",
                "[[div]]\nx\n||a||b||\n[[/div]]\t  \n\ntail",
                concat!(
                    "<div>x<br />\n",
                    "<table class=\"wiki-content-table\">\n",
                    "<tr>\n",
                    "<td>a</td>\n",
                    "<td>b</td>\n",
                    "</tr>\n",
                    "</table>",
                    "</div>",
                    "<p>tail</p>",
                ),
            ),
            (
                "ctrl-i308-scored-div-plain-text-tab-spaces-closes",
                "[[div_]]\nx\n[[/div]]\t  \n\ntail",
                "<div>x</div><p>tail</p>",
            ),
        ];
        for (id, raw_source, expected) in cases {
            let mut source = raw_source.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert_eq!(html, expected, "{id}");
        }
    }
}

#[inline(never)]
fn wikidot_enclosing_unscored_anchor_before_scored_div<'t>(
    source: &'t str,
    opener_start: usize,
) -> Option<AttributeMap<'t>> {
    let bytes = source.as_bytes();
    let mut pos = 0usize;
    let mut stack: Vec<(usize, usize, bool)> = Vec::new();
    while pos < opener_start {
        if bytes[pos] == b'[' && bytes.get(pos + 1) == Some(&b'[') {
            let rest = &source[pos + 2..];
            if let Some(after_slash) = rest.strip_prefix('/') {
                if let Some(close_rel) = after_slash.find("]]") {
                    let name = after_slash[..close_rel].trim();
                    if name.eq_ignore_ascii_case("a")
                        || name.eq_ignore_ascii_case("anchor")
                    {
                        stack.pop();
                    }
                    pos += 3 + close_rel + 2;
                    continue;
                }
            } else if rest
                .as_bytes()
                .first()
                .is_some_and(|b| b.eq_ignore_ascii_case(&b'a'))
            {
                let scored = rest.as_bytes().get(1) == Some(&b'_');
                let after_flag = if scored { 2 } else { 1 };
                let valid = rest.as_bytes().get(after_flag..after_flag + 2)
                    == Some(b"]]".as_slice())
                    || rest
                        .as_bytes()
                        .get(after_flag)
                        .is_some_and(|b| b.is_ascii_whitespace());
                if valid && let Some(end_rel) = rest[after_flag..].find("]]") {
                    let end = pos + 2 + after_flag + end_rel + 2;
                    if end <= opener_start {
                        stack.push((pos, end, scored));
                        pos = end;
                        continue;
                    }
                }
            }
        }
        pos += 1;
    }
    if stack.len() != 1 {
        return None;
    }
    let (outer_start, outer_end, outer_scored) = stack[0];
    if outer_scored {
        return None;
    }
    let before_outer = source[..outer_start].trim_matches([' ', '\t', '\r', '\n']);
    if !before_outer.is_empty() {
        return None;
    }
    let between = &source[outer_end..opener_start];
    if !between.starts_with('\n') || between.contains("\n\n") || between.contains("[[") {
        return None;
    }
    let head = source[outer_start + 2..outer_end - 2].trim();
    let rest = head
        .strip_prefix('a')
        .or_else(|| head.strip_prefix('A'))?
        .trim_start();
    let mut attrs = AttributeMap::new();
    let mut cur = rest;
    while !cur.is_empty() {
        cur = cur.trim_start();
        let Some(eq) = cur.find('=') else {
            break;
        };
        let key = cur[..eq].trim();
        cur = cur[eq + 1..].trim_start();
        let (val, next) = if let Some(after_q) = cur.strip_prefix('"') {
            let Some(end_q) = after_q.find('"') else {
                break;
            };
            (&after_q[..end_q], &after_q[end_q + 1..])
        } else if let Some(after_q) = cur.strip_prefix('\'') {
            let Some(end_q) = after_q.find('\'') else {
                break;
            };
            (&after_q[..end_q], &after_q[end_q + 1..])
        } else {
            let end_v = cur.find(char::is_whitespace).unwrap_or(cur.len());
            (&cur[..end_v], &cur[end_v..])
        };
        if !key.is_empty() {
            attrs.insert(key, Cow::Borrowed(val));
        }
        cur = next;
    }
    if attrs.get().is_empty() {
        return None;
    }
    Some(attrs)
}

#[inline(never)]
fn wikidot_pop_trailing_hws_past_nl<'t>(
    elements: &mut Vec<Element<'t>>,
) -> Option<String> {
    let mut saved_nl = Vec::new();
    while matches!(elements.last(), Some(Element::Text(t)) if t.as_ref() == "\n") {
        saved_nl.push(elements.pop().unwrap());
    }
    let mut ws = String::new();
    while let Some(last) = elements.last_mut() {
        let Element::Text(text) = last else {
            break;
        };
        let trimmed_len = text.trim_end_matches([' ', '\t']).len();
        if trimmed_len == text.len() {
            break;
        }
        let suffix = &text[trimmed_len..];
        ws.insert_str(0, suffix);
        if trimmed_len == 0 {
            elements.pop();
        } else {
            *text = Cow::Owned(text[..trimmed_len].to_string());
            break;
        }
    }
    if ws.is_empty() || elements.is_empty() {
        if !ws.is_empty() {
            elements.push(Element::Text(Cow::Owned(ws)));
        }
        elements.extend(saved_nl.into_iter().rev());
        None
    } else {
        Some(ws)
    }
}

#[inline(never)]
fn wikidot_hoist_scored_div_outer_anchor_space<'t>(
    elements: &mut Vec<Element<'t>>,
    outer_attrs: AttributeMap<'t>,
) {
    let Some(first_anchor_idx) = elements.iter().position(|el| {
        matches!(
            el,
            Element::Anchor { .. }
                | Element::Partial(PartialElement::InlineAnchorOpen(..))
        )
    }) else {
        return;
    };
    if first_anchor_idx == 0 {
        return;
    }
    let mut prefix: Vec<Element<'t>> = elements.drain(..first_anchor_idx).collect();
    let mut inserted_dup = false;
    if let Some(ws) = wikidot_pop_trailing_hws_past_nl(&mut prefix) {
        let close_outer = Element::Partial(PartialElement::InlineAnchorClose(cow!("")));
        let reopen_outer =
            Element::Partial(PartialElement::InlineAnchorOpen(outer_attrs, None));
        let close_dup = Element::Partial(PartialElement::InlineAnchorClose(cow!("")));
        prefix.push(close_outer);
        prefix.push(reopen_outer);
        prefix.push(close_dup);
        prefix.push(Element::Text(Cow::Owned(ws)));
        inserted_dup = true;
    }
    let anchor_region_start = prefix.len();
    prefix.append(elements);
    *elements = prefix;
    if !inserted_dup {
        return;
    }

    // Hoist trailing horizontal space before nested InlineAnchorOpen and drop
    // synthetic `Text("\n")` tokens injected around partial anchor markers.
    let mut out: Vec<Element<'t>> = elements.drain(..anchor_region_start).collect();
    let mut open_depth = 0usize;
    let mut promoted_closes = 0usize;
    for el in elements.drain(..) {
        match &el {
            Element::Text(t) if t.as_ref() == "\n" => continue,
            Element::Partial(PartialElement::InlineAnchorOpen(..)) => {
                if open_depth > 0
                    && let Some(ws) = wikidot_pop_trailing_hws_past_nl(&mut out)
                {
                    out.push(Element::Partial(PartialElement::InlineAnchorClose(cow!(
                        ""
                    ))));
                    out.push(Element::Text(Cow::Owned(ws)));
                    promoted_closes += 1;
                }
                open_depth += 1;
                out.push(el);
            }
            Element::Partial(PartialElement::InlineAnchorClose(_)) => {
                if open_depth > 0 {
                    open_depth -= 1;
                    if promoted_closes > 0 {
                        promoted_closes -= 1;
                        continue;
                    }
                }
                out.push(el);
            }
            _ => out.push(el),
        }
    }
    *elements = out;
}

#[inline(never)]
fn wikidot_preceded_by_backslash_continued_deflist(
    source: &str,
    opener_start: usize,
) -> bool {
    let Some(prefix) = source.get(..opener_start) else {
        return false;
    };
    let Some(without_nl) = prefix.strip_suffix('\n') else {
        return false;
    };
    let without_cr = without_nl.strip_suffix('\r').unwrap_or(without_nl);
    let Some(before_bs) = without_cr.strip_suffix('\\') else {
        return false;
    };
    let line = before_bs.rsplit('\n').next().unwrap_or(before_bs);
    let trimmed = line.trim_start_matches([' ', '\t']);
    trimmed
        .strip_prefix(": ")
        .is_some_and(|rest| rest.contains(" : "))
}

#[cfg(test)]
mod refcorr137_i244_html_tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn render_wikidot(raw_source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = raw_source.to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn i244_and_i280_div_dotall_span_anchor_keeps_trailing_break() {
        let source = "[[div_ class=\"a\"]]\n[[div class=\"b\"]]\n[[span_ class=\"s\"]]x[[/span]]\n[[a_ href=\"/y\"]]y[[/a]]\n[[/div]]\n[[/div]]";
        let html = render_wikidot(source);
        assert_eq!(
            html,
            "<div class=\"a\">[[div class=&quot;b&quot;]]<span class=\"s\">x</span><a href=\"/y\">y</a></div><br />\n[[/div]]"
        );
    }

    #[test]
    fn i244_div_dotall_span_only_keeps_trailing_break() {
        let source = "[[div_ class=\"a\"]]\n[[div class=\"b\"]]\n[[span_ class=\"s\"]]x[[/span]]\n[[/div]]\n[[/div]]";
        let html = render_wikidot(source);
        assert_eq!(
            html,
            "<div class=\"a\">[[div class=&quot;b&quot;]]<span class=\"s\">x</span></div><br />\n[[/div]]"
        );
    }

    #[test]
    fn wikidot_literal_div_between_text_lines_omits_extra_newline_before_break() {
        assert_eq!(
            render_wikidot("x\n[[div]][[/div]]\ny"),
            "<p>x<br />\n[[div]][[/div]]<br />\ny</p>"
        );
        assert_eq!(
            render_wikidot("[[div]][[/div]]\ny"),
            "<p>[[div]][[/div]]<br />\ny</p>"
        );
        assert_eq!(
            render_wikidot("x\n[[div]]a[[/div]]\ny"),
            "<p>x<br />\n[[div]]a[[/div]]<br />\ny</p>"
        );
    }

    #[test]
    fn wikidot_refcorr178_adjacent_div_and_scored_explicit_list() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "i389-w61-s3-min-05-bq-div-scored-ul-scored",
                "> [[div_]]\n> in div\n> [[/div]]\n> [[ul_]]\n> [[li]]l1[[/li]]\n> [[/ul]]",
                "<blockquote><div>in div</div><ul>\n<li>l1</li>\n</ul></blockquote>",
            ),
            (
                "i389-w62-s4-02-toplevel-div-scored-ul-scored",
                "[[div_]]\nin div\n[[/div]]\n[[ul_]]\n[[li]]l1[[/li]]\n[[/ul]]",
                "<div>in div</div><ul>\n<li>l1</li>\n</ul>",
            ),
            (
                "i389-w62-s4-03-bq-div-unscored-ul-scored",
                "> [[div]]\n> in div\n> [[/div]]\n> [[ul_]]\n> [[li]]l1[[/li]]\n> [[/ul]]",
                "<blockquote><div><p>in div</p></div><ul>\n<li>l1</li>\n</ul></blockquote>",
            ),
            (
                "i389-w62-s4-04-toplevel-div-unscored-ul-scored",
                "[[div]]\nin div\n[[/div]]\n[[ul_]]\n[[li]]l1[[/li]]\n[[/ul]]",
                "<div><p>in div</p></div><ul>\n<li>l1</li>\n</ul>",
            ),
            (
                "i389-w62-s4-07-bq-div-scored-ol-scored",
                "> [[div_]]\n> in div\n> [[/div]]\n> [[ol_]]\n> [[li]]l1[[/li]]\n> [[/ol]]",
                "<blockquote><div>in div</div><ol>\n<li>l1</li>\n</ol></blockquote>",
            ),
            (
                "ctrl-i389-w62-s4-05-bq-div-scored-ul-unscored",
                "> [[div_]]\n> in div\n> [[/div]]\n> [[ul]]\n> [[li]]l1[[/li]]\n> [[/ul]]",
                "<blockquote><div>in div</div><br />\n<ul>\n<li>l1</li>\n</ul><br /></blockquote>",
            ),
            (
                "ctrl-i389-w62-s4-06-toplevel-div-scored-ul-unscored",
                "[[div_]]\nin div\n[[/div]]\n[[ul]]\n[[li]]l1[[/li]]\n[[/ul]]",
                "<div>in div</div><br />\n<ul>\n<li>l1</li>\n</ul><br />\n",
            ),
            (
                "ctrl-i389-w62-s4-08-bq-div-scored-blank-ul-scored",
                "> [[div_]]\n> in div\n> [[/div]]\n> \n> [[ul_]]\n> [[li]]l1[[/li]]\n> [[/ul]]",
                "<blockquote><div>in div</div><ul>\n<li>l1</li>\n</ul></blockquote>",
            ),
            (
                "ctrl-i389-w62-s4-09-bq-div-scored-after-text",
                "> [[div_]]\n> in div\n> [[/div]]\n> after",
                "<blockquote><div>in div</div><br />\nafter</blockquote>",
            ),
            (
                "ctrl-i389-w62-s4-10-bq-div-scored-native-list",
                "> [[div_]]\n> in div\n> [[/div]]\n> * item",
                "<blockquote><div>in div</div><ul>\n<li>item</li>\n</ul></blockquote>",
            ),
        ];
        for (id, input, expected) in cases {
            assert_eq!(render_wikidot(input), *expected, "refcorr178 case {id}");
        }
    }

    #[test]
    fn wikidot_refcorr43_scored_div_nested_alignment_combo() {
        let input = "\
[[div_ class=\"x-w9-combo\"]]
W9-COMBO one

[[collapsible show=\"+W9-COMBO\" hide=\"close\"]]

[[div class=\"cover\"]]
@@ @@
[[/div]]

[[div_ class=\"fadein-txt\"]]

[[size 0px]]\u{3000}[[/size]]

= W9-COMBO center
[[=]]
W9-COMBO centered one

W9-COMBO centered two
[[/=]]
= W9-COMBO center again

W9-COMBO hidden text

[[size 0px]]\u{3000}[[/size]]

[[/div]]

[[/collapsible]]
[[/div]]";
        let html = render_wikidot(input);
        assert!(
            html.contains(
                "<div style=\"text-align: center;\"><p>W9-COMBO centered one</p><p>W9-COMBO centered two</p></div>"
            ),
            "expected nested align block inside scored div: {html}"
        );
        assert!(!html.contains("[[=]]"), "align opener leaked: {html}");
        assert!(!html.contains("[[/=]]"), "align closer leaked: {html}");

        // refcorr43/scoredcss shape: CSS module preceding scored-div nested alignment
        let css_input = format!(
            "[[module css]]\n.x-probe {{ color: black; }}\n[[/module]]\n\n{input}"
        );
        let css_html = render_wikidot(&css_input);
        assert!(
            css_html.contains(
                "<div style=\"text-align: center;\"><p>W9-COMBO centered one</p><p>W9-COMBO centered two</p></div>"
            ),
            "expected nested align block after css module: {css_html}"
        );
    }

    #[test]
    fn wikidot_refcorr59_scored_div_align_close_bare_matrix() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "B1-outer-center-blank-bare",
                "[[div_ class=\"b1outer\"]]\nlead B1\n\n[[=]]\n-\n[[/=]]\n\nbare-B1-continuation\n[[/div]]",
                "<div class=\"b1outer\">lead B1\n<div style=\"text-align: center;\"><p>-</p></div>\nbare-B1-continuation</div>",
            ),
            (
                "B2-outer-center-noblank-bare",
                "[[div_ class=\"b2outer\"]]\nlead B2\n\n[[=]]\n-\n[[/=]]\nbare-B2-continuation\n[[/div]]",
                "<div class=\"b2outer\">lead B2\n<div style=\"text-align: center;\"><p>-</p></div><br />\nbare-B2-continuation</div>",
            ),
            (
                "B4-outer-right-blank-bare",
                "[[div_ class=\"b4outer\"]]\nlead B4\n\n[[>]]\n-\n[[/>]]\n\nbare-B4-continuation\n[[/div]]",
                "<div class=\"b4outer\">lead B4\n<div style=\"text-align: right;\"><p>-</p></div>\nbare-B4-continuation</div>",
            ),
            (
                "B6-outer-center-blank-emphasis",
                "[[div_ class=\"b6outer\"]]\nlead B6\n\n[[=]]\n-\n[[/=]]\n\n//bare-B6-emphasis//\n[[/div]]",
                "<div class=\"b6outer\">lead B6\n<div style=\"text-align: center;\"><p>-</p></div>\n<em>bare-B6-emphasis</em></div>",
            ),
            (
                "B7-outer-center-blank-plain-lines",
                "[[div_ class=\"b7outer\"]]\nlead B7\n\n[[=]]\n-\n[[/=]]\n\nbare-B7-one\nbare-B7-two\n[[/div]]",
                "<div class=\"b7outer\">lead B7\n<div style=\"text-align: center;\"><p>-</p></div>\nbare-B7-one<br />\nbare-B7-two</div>",
            ),
            (
                "B8-outer-center-blank-after-para",
                "[[div_ class=\"b8outer\"]]\nlead B8\n\n[[=]]\n-\n[[/=]]\n\nbare-B8-continuation\n\nfollowing-B8-paragraph\n[[/div]]",
                "<div class=\"b8outer\">lead B8\n<div style=\"text-align: center;\"><p>-</p></div>\n<p>bare-B8-continuation</p>\nfollowing-B8-paragraph</div>",
            ),
            (
                "round2-cjk-inline-tail",
                "[[div_ class=\"fancyborder\"]]\n\u{4eb2}\u{7231}\u{7684}\u{6bcd}\u{4eb2}\u{ff0c}\n\u{8bf4}\u{5230}\u{5e95}\u{ff0c}\u{4f60}\u{600e}\u{80fd}\u{4e0d}\u{8d70}\u{ff1f}\n\n[[=]]\n-\n[[/=]]\n\n\u{6211}\u{5fc5}\u{987b}\u{95ee}\u{4f60}\u{ff0c}//\u{65cf}\u{4eba}//\u{4e0d}\u{5b89}\u{7684}//\u{5c16}\u{5578}//\u{ff1f}\n\u{6211}\u{8981}\u{5f97}\u{5230}\u{7b54}\u{6848}\u{3002}\n[[/div]]",
                "<div class=\"fancyborder\">\u{4eb2}\u{7231}\u{7684}\u{6bcd}\u{4eb2}\u{ff0c}<br />\n\u{8bf4}\u{5230}\u{5e95}\u{ff0c}\u{4f60}\u{600e}\u{80fd}\u{4e0d}\u{8d70}\u{ff1f}\n<div style=\"text-align: center;\"><p>-</p></div>\n\u{6211}\u{5fc5}\u{987b}\u{95ee}\u{4f60}\u{ff0c}<em>\u{65cf}\u{4eba}</em>\u{4e0d}\u{5b89}\u{7684}<em>\u{5c16}\u{5578}</em>\u{ff1f}<br />\n\u{6211}\u{8981}\u{5f97}\u{5230}\u{7b54}\u{6848}\u{3002}</div>",
            ),
        ];
        for (id, input, expected) in cases {
            assert_eq!(render_wikidot(input), *expected, "refcorr59 case {id}");
        }
    }

    #[test]
    fn wikidot_scored_div_align_boundary_controls() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "first-line-suppressed",
                "[[div_ class=\"a\"]]\n[[=]]\nhi\n[[/=]]\ntail\n[[/div]]",
                "<div class=\"a\">[[=]]<br />\nhi<br />\n[[/=]]<br />\ntail</div>",
            ),
            (
                "first-line-after-blank-suppressed",
                "[[div_ class=\"a\"]]\n\n[[=]]\nhi\n[[/=]]\ntail\n[[/div]]",
                "<div class=\"a\">[[=]]<br />\nhi<br />\n[[/=]]<br />\ntail</div>",
            ),
            (
                "last-line-closer-suppressed",
                "[[div_ class=\"a\"]]\nlead\n[[=]]\nhi\n[[/=]]\n[[/div]]",
                "<div class=\"a\">lead<br />\n[[=]]<br />\nhi<br />\n[[/=]]</div>",
            ),
            (
                "last-line-closer-trailing-blank-suppressed",
                "[[div_ class=\"a\"]]\nlead\n[[=]]\nhi\n[[/=]]\n\n[[/div]]",
                "<div class=\"a\">lead<br />\n[[=]]<br />\nhi<br />\n[[/=]]</div>",
            ),
            (
                "last-line-closer-trailing-space-suppressed",
                "[[div_ class=\"a\"]]\nlead\n[[=]]\nhi\n[[/=]]\n \n[[/div]]",
                "<div class=\"a\">lead<br />\n[[=]]<br />\nhi<br />\n[[/=]]</div>",
            ),
            (
                "all-four-alignments-middle",
                "[[div_ class=\"a\"]]\nlead\n[[<]]\nl\n[[/<]]\n[[>]]\nr\n[[/>]]\n[[=]]\nc\n[[/=]]\n[[==]]\nj\n[[/==]]\ntail\n[[/div]]",
                "<div class=\"a\">lead<br />\n<div style=\"text-align: left;\"><p>l</p></div><br />\n<div style=\"text-align: right;\"><p>r</p></div><br />\n<div style=\"text-align: center;\"><p>c</p></div><br />\n<div style=\"text-align: justify;\"><p>j</p></div><br />\ntail</div>",
            ),
            (
                "nested-align-outer-at-end-suppresses-only-outer",
                "[[div_ class=\"a\"]]\nlead\n[[=]]\nouter\n[[>]]\ninner\n[[/>]]\n[[/=]]\n[[/div]]",
                "<div class=\"a\">lead<br />\n[[=]]<br />\nouter<br />\n<div style=\"text-align: right;\"><p>inner</p></div><br />\n[[/=]]</div>",
            ),
            (
                "quote-row-align-literal-pool-5585",
                "[[div_ class=\"a\"]]\n> [[=]]\nbare\n[[/=]]\n[[/div]]",
                "<div class=\"a\"><blockquote><p>[[=]]</p></blockquote>\nbare<br />\n[[/=]]</div>",
            ),
        ];
        for (id, input, expected) in cases {
            assert_eq!(render_wikidot(input), *expected, "control case {id}");
        }
    }

    #[test]
    fn wikidot_refcorr108_110_explist_cross_parity() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "refcorr108-ak-101",
                "[[div]]\n[[ol]]\n[[/div]]\n[[/ol]]",
                "<ul>\n<li style=\"list-style: none\"><br />\n\n",
            ),
            (
                "refcorr108-ak-105-standalone",
                "[[ol]]\n# [[ul]]\n[[li]]u[[/li]]\n[[/ol]]\n* b\n[[/ol]]",
                "<ol>\n<li>u\n<ul>\n<li>b</li>\n</ul>\n</li>\n</ol><br />\n",
            ),
            (
                "refcorr110-ak-105-div-wrapped",
                "[[div class=\"case-ak-105\"]]\n[[ol]]\n# [[ul]]\n[[li]]u[[/li]]\n[[/ol]]\n* b\n[[/ol]]\n[[/div]]",
                "<div class=\"case-ak-105\"><ol>\n<li>u\n<ul>\n<li>b</li>\n</ul>\n</li>\n</ol></div>",
            ),
        ];
        for (id, input, expected) in cases {
            assert_eq!(render_wikidot(input), *expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_refcorr194_i437_vanished_scored_div() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "i437-vanished-scored-div-inline",
                "foo[[div_]]\n[[/div]]bar",
                "foobar",
            ),
            (
                "i437-ctrl-vanished-scored-div-lines",
                "foo\n[[div_]]\n[[/div]]\nbar",
                "<p>foo</p><br />\nbar",
            ),
            (
                "i437-ctrl-nonempty-scored-div-inline",
                "foo[[div_]]\nok\n[[/div]]bar",
                "foo\n<div>ok</div>\nbar",
            ),
            (
                "i437-vanished-scored-div-witness",
                "[[div_]][[/div]]\n[[div_]]   [[/div]]\n[[div_]]\n[[/div]]\n[[div]]ok[[/div]]",
                "[[div_]][ <a href=\"/div]][[div_]]\">[[/div</a>][[div]]ok[[/div]]",
            ),
        ];
        for (id, input, expected) in cases {
            assert_eq!(render_wikidot(input), *expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_refcorr213_div_leading_comment_and_mid_tail_swallow() {
        let parity_cases: &[(&str, &str, &str)] = &[
            (
                "505-witness",
                "[[div_ class=\"c\"]]\n   [!-- c --]\nline\n[[/div]]",
                "<div class=\"c\">line</div>",
            ),
            (
                "505-var-multi-comment",
                "[[div_ class=\"c\"]]\n   [!-- c1 --]\n  [!-- c2 --]\nline\n[[/div]]",
                "<div class=\"c\">line</div>",
            ),
            (
                "505-ctrl-blank-around",
                "[[div_ class=\"c\"]]\n\n   [!-- c --]\n\nline\n[[/div]]",
                "<div class=\"c\">line</div>",
            ),
            (
                "505-var-no-attrs",
                "[[div_]]\n  [!-- c --]\nline\n[[/div]]",
                "<div>line</div>",
            ),
            (
                "505-ctrl-unscored",
                "[[div class=\"c\"]]\n   [!-- c --]\nline\n[[/div]]",
                "<div class=\"c\"><p><br />\nline</p></div>",
            ),
            (
                "505-ctrl-mid-body",
                "[[div_ class=\"c\"]]\nline1\n   [!-- c --]\nline2\n[[/div]]",
                "<div class=\"c\">line1<br />\n<br />\nline2</div>",
            ),
            (
                "505-ctrl-unindented",
                "[[div_ class=\"c\"]]\n[!-- c --]\nline\n[[/div]]",
                "<div class=\"c\">line</div>",
            ),
            (
                "505-extra-repeated-scored-divs",
                "[[div_ class=\"a\"]]\n  [!-- c1 --]\nx\n[[/div]]\n[[div_ class=\"b\"]]\n   [!-- c2 --]\ny\n[[/div]]",
                "<div class=\"a\">x</div>\n\n<div class=\"b\">y</div>",
            ),
            (
                "505-extra-comment-only-body",
                "[[div_ class=\"c\"]]\n  [!-- only --]\n[[/div]]",
                "<div class=\"c\"></div>",
            ),
            (
                "505-extra-inline-text-after-comment",
                "[[div_ class=\"c\"]]\n  [!-- c --] text\n[[/div]]",
                "<div class=\"c\">text</div>",
            ),
            (
                "507-ctrl-end-tail",
                "[[div_ class=\"shell\"]]\n[[div class=\"in\"]]\n[[span_ class=\"in2\"]]\nmix\n[[/div]]\n[[/span]]\ntail\n[[/div]]",
                "<div class=\"shell\">[[div class=&quot;in&quot;]]<span class=\"in2\">mix</span></div>\ntail<br />\n[[/div]]",
            ),
            (
                "507-witness",
                "[[div_ class=\"shell\"]]\n[[tabview]]\n[[tab Crossed]]\n[[div class=\"in\"]]\n[[span_ class=\"in2\"]]\nmix\n[[/div]]\n[[/span]]\n[[/tab]]\n[[/tabview]]\n[[/div]]",
                "<div class=\"shell\">[[tabview]]<br />\n[[tab Crossed]]<div class=\"in\"><p>[[/tabview]]</p></div>",
            ),
            (
                "507-var-unscored-outer",
                "[[div class=\"shell\"]]\n[[div class=\"in\"]]\n[[span_ class=\"in2\"]]\nmix\n[[/div]]\n[[/span]]\n[[/tab]]\ntail\n[[/div]]",
                "<div class=\"shell\"><div class=\"in\"><p>tail</p></div>",
            ),
            (
                "507-var-anchor-collapse",
                "[[div_ class=\"shell\"]]\n[[div class=\"in\"]]\n[[a_ href=\"#x\"]]\nmix\n[[/div]]\n[[/a]]\n[[/note]]\ntail\n[[/div]]",
                "<div class=\"shell\"><div class=\"in\"><p>tail</p></div>",
            ),
            (
                "507-ctrl-enough-closers",
                "[[div_ class=\"shell\"]]\n[[div class=\"in\"]]\n[[span_ class=\"in2\"]]\nmix\n[[/div]]\n[[/span]]\n[[/tab]]\nbody\n[[/div]]\n[[/div]]",
                "<div class=\"shell\"><div class=\"in\"><p>body</p></div></div>",
            ),
        ];
        for (id, input, expected) in parity_cases {
            assert_eq!(render_wikidot(input), *expected, "refcorr213 case {id}");
        }
    }

    #[test]
    fn utf8_multibyte_scored_div_scan_does_not_panic() {
        // "[[aaあ]]" has byte 6 inside 'あ' (bytes 4..7).
        let inputs = [
            "[[div_]]\n[[aaあ]]\n[[/div]]",
            "[[div_]]\n[[a😀]]\n[[/div]]",
        ];
        for input in inputs {
            let html = render_wikidot(input);
            assert!(html.contains("<div>"), "expected div render for: {input}");
        }
    }

    #[test]
    fn refcorr295_deflist_div_parity() {
        let cases = [
            (
                "rc295-03",
                ": t1 : [[div_]]\nline1\nline2\n[[/div]]\nafter",
                "<dl>\n<dt>t1</dt>\n<dd><div>line1</div></dd>\n</dl>\nline2<br />\nafter",
            ),
            (
                "rc295-07",
                ": t1 : [[div_]]\np1\n\np2\n[[/div]]\nafter",
                "<dl>\n<dt>t1</dt>\n<dd><div>p1</div></dd>\n</dl>\np2<br />\nafter",
            ),
            (
                "rc295-09",
                ": t1 : [[div]]\nbody\n[[/div]]\n: t2 : v2",
                "<dl>\n<dt>t1</dt>\n<dd></dd>\n</dl>\n<p>body</p><br />\n<dl>\n<dt>t2</dt>\n<dd>v2</dd>\n</dl>\n",
            ),
            (
                "rc295-10",
                ": t1 : [[div]]\nbody\n[[/div]]\nafter",
                "<dl>\n<dt>t1</dt>\n<dd></dd>\n</dl>\n<p>body</p><br />\nafter",
            ),
        ];
        for (id, input, expected) in cases {
            assert_eq!(render_wikidot(input), expected, "refcorr295 case {id}");
        }
    }

    #[test]
    fn refcorr286_rc286_12_scored_anchor_step_up_blockquote_continuation() {
        let html = render_wikidot("[[a_ href=\"/e7\"]]pre\n> q1[[/a]]\n> q2\nafter");
        assert_eq!(
            html,
            "<p><a href=\"/e7\">pre</a></p><blockquote><a href=\"/e7\"></a><p>q1q2</p></blockquote><p>after</p>"
        );
    }

    #[test]
    fn refcorr289_828_and_refcorr282_08_crossed_div_list_tails() {
        let cases = [
            (
                "rc289-11",
                "[[div]]\n[[ol_]][[li]][[table]][[row]][[cell]]t1[[/cell]][[/row]][[/table]][[div]]d1[[/div]][[/li]]\n\ntail1[[/ol]]\n[[/div]]\n\npara",
                "<div><ol>\n<li><table>\n<tr>\n<td>t1</td>\n</tr>\n</table>\n<p>[[div]]d1</p>\n</li>\n</ol></div>\ntail1<ul>\n<li style=\"list-style: none\">[[/div]]</li>\n</ul><p>para</p>",
            ),
            (
                "rc289-12",
                "[[div]]\n[[ul_]][[li]][[table]][[row]][[cell]]t1[[/cell]][[/row]][[/table]][[div]]d1[[/div]][[/li]]\n\ntail1[[/ul]]\n[[/div]]\n\npara",
                "<div><ul>\n<li><table>\n<tr>\n<td>t1</td>\n</tr>\n</table>\n<p>[[div]]d1</p>\n</li>\n</ul></div>\ntail1[[/div]]<p>para</p>",
            ),
            (
                "rc282-08",
                "[[div_]]\n[[ol]][[li]][[div_]]d1[[/div]][[/li]]\n\ntail1[[/ol]]\n[[/div]]\n\npara",
                "<div><ol>\n<li>[[div_]]d1</li>\n</ol></div>\ntail1<ul>\n<li style=\"list-style: none\">[[/div]]</li>\n</ul><p>para</p>",
            ),
        ];
        for (id, input, expected) in cases {
            assert_eq!(render_wikidot(input), expected, "case {id}");
        }
    }

    #[test]
    fn refcorr280_and_refcorr287_crossed_div_list_tails() {
        let cases = [
            (
                "rc280-10",
                "[[div_]]\n[[ul]][[li]][[div_]]d1[[/div]][[/li]]\n\ntail1[[/ul]]\n[[/div]]",
                "<div><ul>\n<li>[[div_]]d1</li>\n</ul></div>\ntail1[[/div]]",
            ),
            (
                "rc280-11",
                "[[div_]]\n[[ul]][[li]][[div_]]d1[[/div]][[/li]]\ntail1[[/ul]]\n[[/div]]",
                "<div><ul>\n<li>[[div_]]d1</li>\n</ul></div>\ntail1[[/div]]",
            ),
            (
                "rc287-10",
                "[[div]]\n[[ol_]][[li]][[div]]d1[[/div]][[/li]][[li]]i2[[/li]]\n\ntail1[[/ol]]\n[[/div]]\n\npara",
                "<div><ol>\n<li>[[div]]d1</li>\n</ol></div><ul>\n<li>i2tail1</li>\n<li style=\"list-style: none\">[[/div]]</li>\n</ul><p>para</p>",
            ),
            (
                "rc287-11",
                "[[table]][[row]][[cell]][[div]]\n[[ol_]][[li]][[div]]d1[[/div]][[/li]]\n\ntail1[[/ol]]\n[[/div]][[/cell]][[/row]][[/table]]\n\npara",
                "<table>\n<tr>\n<td><div><ol>\n<li>[[div]]d1</li>\n</ol></div>\ntail1 [[/div]]</td>\n</tr>\n</table><p>para</p>",
            ),
            (
                "rc287-12",
                "[[div]]\n[[ol_]][[li]][[div]]d1[[/div]][[/li]][[li]]i2[[/li]][[/ol]]\n[[/div]]\n\npara",
                "<div><ol>\n<li>[[div]]d1</li>\n</ol></div><ul>\n<li>i2</li>\n<li style=\"list-style: none\">[[/div]]</li>\n</ul><p>para</p>",
            ),
        ];
        for (id, input, expected) in cases {
            assert_eq!(render_wikidot(input), expected, "case {id}");
        }
    }

    #[test]
    fn refcorr297_and_refcorr298_table_scored_inline_swallow() {
        let cases = [
            (
                "rc297-07",
                "> || a || b ||\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n> after",
                "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table></blockquote>",
            ),
            (
                "rc297-11",
                "> || a || b ||\n> [[a_ href=\"https://example.com\"]]lk[[/a]] tail",
                "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table></blockquote>",
            ),
            (
                "rc298-01",
                "> || a || b ||\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n>> deeper",
                "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p>deeper</p></blockquote>",
            ),
            (
                "rc298-02",
                "> || a || b ||\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n>> deeper\n> back",
                "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p>deeper</p></blockquote><p>back</p>",
            ),
            (
                "rc298-04",
                "> || c || d ||\n> [[a_ href=\"https://example.com\"]]lk2[[/a]]\n>\n> after",
                "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>c</td>\n<td>d</td>\n</tr>\n</table></blockquote>",
            ),
            (
                "rc298-10",
                "> || a || b ||\n> [[a_ href=\"https://example.com\"]]line1\n> line2[[/a]]",
                "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\nline2</blockquote>",
            ),
            (
                "rc298-11",
                "> || a || b ||\n> [[a_ href=\"https://example.com\"]]line1\n> line2\n> line3[[/a]]",
                "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\nline2<br />\nline3</blockquote>",
            ),
            (
                "rc298-12",
                "> || a || b ||\n> [[a_ href=\"https://example.com\"]]line1\n> line2[[/a]]\n\n> next",
                "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\nline2</blockquote><blockquote><p>next</p></blockquote>",
            ),
            (
                "rc298-16",
                "> || a || b ||\n> [[span_]]s1[[/span]]\n>> deeper",
                "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p>deeper</p></blockquote>",
            ),
        ];
        for (id, input, expected) in cases {
            assert_eq!(render_wikidot(input), expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_invisible_div_spaced_empty_inlines_and_swallowed_closer() {
        let cases = [
            (
                "size-span-pair",
                "[[div]]\n[[size 120%]][[/size]] [[span]][[/span]]\n[[/div]]",
                "<div><p></p></div>",
            ),
            (
                "nested-div-size-span",
                "[[div]]\n[[div]]\n[[size 120%]][[/size]] [[span]][[/span]]\n[[/div]]\n[[/div]]\n\nafter",
                "<div><div><p></p></div></div><p>after</p>",
            ),
            (
                "ws-span-and-angle-raw",
                "[[div]]\n[[span]] [[/span]] @<>@\n[[/div]]",
                "<div><p></p></div>",
            ),
            (
                "two-ws-spans-vs-single",
                "[[div]]\n[[span]] [[/span]] [[span]] [[/span]]\n[[/div]]\n\n[[div]]\n[[span]] [[/span]]\n[[/div]]",
                "<div><p></p></div>\n\n",
            ),
            (
                "plain-raw-pair-preserved-in-attributed-div",
                "[[div class=\"x\"]]\n@@@@ @@@@\n[[/div]]",
                "<div class=\"x\"><p></p></div>",
            ),
            (
                "swallowed-inline-div-closer",
                "[[div]]\na [[div b[[/div]] c]]\n[[/div]]",
                "<div>a",
            ),
        ];
        for (id, input, expected) in cases {
            assert_eq!(render_wikidot(input), expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_scored_div_breaches_mixed_list() {
        let breached_align = render_wikidot(
            "[[div_]]\n* a\n* b\n[[/div]]\n* c\n # d\n* e\n[[=]]\nx\n[[/=]]",
        );
        assert_eq!(
            breached_align,
            "<div>* a\n<ul>\n<li>b</li>\n</ul></div><ul>\n<li>c</li>\n</ul><ol>\n<li>d</li>\n</ol><ul>\n<li>e</li>\n</ul><div style=\"text-align: center;\"><p>x</p></div>"
        );

        let breached_plain =
            render_wikidot("[[div_]]\n* a\n* b\n[[/div]]\n* c\n # d\n* e\nfoo");
        assert_eq!(
            breached_plain,
            "<div>* a\n<ul>\n<li>b</li>\n</ul></div><ul>\n<li>c</li>\n</ul><ol>\n<li>d</li>\n</ol><ul>\n<li>e</li>\n</ul><p>foo</p>"
        );
    }

    #[test]
    fn wikidot_scored_div_inside_unscored_anchor_hoists_space() {
        let rc325_15 = render_wikidot(
            "[[a href=\"#a0\"]]\n[[div_ class=\"u1\"]]\n|| [[a_ href=\"#k\"]]sa[[/a]] || {{mono}} ||\n[[/div]]\n[[/a]]",
        );
        assert_eq!(
            rc325_15,
            "<p><a href=\"#a0\"></a></p><div class=\"u1\"><a href=\"#a0\">||</a><a href=\"#a0\"></a><a href=\"#k\">sa</a> || <tt>mono</tt> ||</div>"
        );

        let rc325_16 = render_wikidot(
            "[[a href=\"#a0\"]]\n[[div_ class=\"u1\"]]\nfoo [[a_ href=\"#k\"]]sa[[/a]] bar\n[[/div]]\n[[/a]]",
        );
        assert_eq!(
            rc325_16,
            "<p><a href=\"#a0\"></a></p><div class=\"u1\"><a href=\"#a0\">foo</a><a href=\"#a0\"></a><a href=\"#k\">sa</a> bar</div>"
        );

        let rc326_07 = render_wikidot(
            "[[a href=\"#a0\"]]\n[[div_ class=\"u1\"]]\n|| [[a href=\"#k1\"]]k1 [[a_ href=\"#k2\"]]k2[[/a]][[/a]] || b ||\n[[/div]]\n[[/a]]",
        );
        assert_eq!(
            rc326_07,
            "<p><a href=\"#a0\"></a></p><div class=\"u1\"><a href=\"#a0\">||</a><a href=\"#a0\"></a> <a href=\"#k1\">k1</a> <a href=\"#k2\">k2</a> || b ||</div>"
        );
    }

    #[test]
    fn wikidot_deflist_backslash_unwraps_plain_div() {
        let plain = render_wikidot(": a : b\\\n[[div]]\n* x\n[[/div]]");
        assert_eq!(
            plain,
            "<dl>\n<dt>a</dt>\n<dd>b</dd>\n</dl>\n<ul>\n<li>x</li>\n</ul>"
        );

        let attributed = render_wikidot(": a : b\\\n[[div class=\"c\"]]\n* x\n[[/div]]");
        assert!(attributed.contains("<div class=\"c\">"));

        let scored = render_wikidot(": a : b\\\n[[div_]]\n* x\n[[/div]]");
        assert!(scored.contains("<div>"));
    }

    #[test]
    fn wikidot_unattributed_div_prunes_empty_raw_pair_paragraph() {
        assert_eq!(render_wikidot("[[div]]\n@@@@ @@@@\n[[/div]]"), "");
        assert_eq!(render_wikidot("[[div_]]\n@@@@ @@@@\n[[/div]]"), "");
        assert_eq!(
            render_wikidot("[[div]]\n[[div]]\n@@@@ @@@@\n[[/div]]\n[[/div]]"),
            ""
        );
        assert_eq!(
            render_wikidot("[[div class=\"x\"]]\n@@@@ @@@@\n[[/div]]"),
            "<div class=\"x\"><p></p></div>"
        );
        assert_eq!(
            render_wikidot("[[div]]\n@@@@\n@@@@\n[[/div]]"),
            "<div><p><br /></p></div>"
        );
    }
}
