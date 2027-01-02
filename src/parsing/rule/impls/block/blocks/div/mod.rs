/*
 * parsing/rule/impls/block/blocks/div/mod.rs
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

mod empty_inline;
mod list_crossing;

#[cfg(all(test, feature = "html"))]
mod tests;

use self::empty_inline::{
    try_parse_wikidot_nested_empty_inline_div,
    wikidot_div_preserves_spaced_empty_inline_paragraph,
    wikidot_div_swallowed_inline_closer_prefix, wikidot_is_control_only_empty_paragraph,
};
use self::list_crossing::{
    consume_wikidot_crossed_scored_div_unscored_list_tail,
    consume_wikidot_crossed_scored_list_nested_div_tail,
    consume_wikidot_crossed_scored_list_tail, flatten_wikidot_scored_div_breached_list,
    mark_wikidot_scored_div_crossed_list_table_tail, wikidot_scored_div_has_close,
    wrap_wikidot_crossed_list_table_div_tail,
};
use super::BLOCK_ANCHOR;
use super::BLOCK_SPAN;
use super::prelude::*;
use super::{
    consume_wikidot_flat_head_break, restore_crossed_li_terminated_body_break,
    trim_wikidot_trailing_explicit_list_break,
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
use crate::parsing::wikidot_block_shapes::{
    contains_ascii_case_insensitive, ends_with_ascii_case_insensitive,
    find_ascii_case_insensitive, starts_with_ascii_case_insensitive,
};
use crate::parsing::wikidot_scan::SourceCursor;
use crate::parsing::wikidot_scored::ScoredConstruct;
use crate::parsing::wikidot_visibility::wikidot_element_has_no_visible_output;
use crate::settings::WikitextMode;
use crate::tree::{
    AcceptsPartial, AttributeMap, ContainerType, ListItem, PartialElement,
    WikidotBlockShell,
};
use std::borrow::Cow;

const WIKIJUMP_DIV_FAILURE_CACHE: &str = "wikijump-div-parse-failure";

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

/// Event table for the `wikidot_attributed_inner_div_spends_outer_close`
/// walk, built once per parse.
///
/// The walk only changes state at two kinds of events: an attributed
/// `[[div ...]]` head at a line start (+1) and a `[[/div]]` closer (-1).
/// Which positions are events does not depend on the running count, so a
/// single pass from the start of the source records them all. A query then
/// resolves the walk from any line-start position with prefix sums: the
/// walk fails exactly when the lowest prefix sum seen at a closer, relative
/// to the query position, cancels the open count carried in, and otherwise
/// ends positive exactly when a closer was spent or opens remain.
#[derive(Debug)]
pub(crate) struct DivSpendsCloseTable {
    positions: Vec<usize>,
    prefix_before: Vec<i64>,
    closer_suffix_min: Vec<i64>,
    total: i64,
}

impl DivSpendsCloseTable {
    pub(crate) fn build(source: &str) -> Self {
        let bytes = source.as_bytes();
        let mut positions = Vec::new();
        let mut values = Vec::new();
        let mut index = 0usize;
        let mut line_start = true;
        while index < bytes.len() {
            if line_start && let Some(next) = line_opener_is_attributed(bytes, index) {
                positions.push(index);
                values.push(1i64);
                index = next;
                line_start = false;
                continue;
            }
            if ScoredConstruct::Div
                .match_closer_at(source, index)
                .is_some()
            {
                positions.push(index);
                values.push(-1i64);
                index += 8;
                continue;
            }
            line_start = bytes[index] == b'\n';
            index += 1;
        }
        let mut prefix_before = Vec::with_capacity(values.len() + 1);
        prefix_before.push(0);
        for &value in &values {
            prefix_before.push(prefix_before.last().copied().unwrap_or(0) + value);
        }
        let total = prefix_before.last().copied().unwrap_or(0);
        let mut closer_suffix_min = vec![i64::MAX; values.len() + 1];
        for i in (0..values.len()).rev() {
            closer_suffix_min[i] = closer_suffix_min[i + 1];
            if values[i] < 0 {
                closer_suffix_min[i] = closer_suffix_min[i].min(prefix_before[i]);
            }
        }
        DivSpendsCloseTable {
            positions,
            prefix_before,
            closer_suffix_min,
            total,
        }
    }

    /// Outcome of the walk started at `start`, a position the walk reaches
    /// at a line start, carrying `inner_open` unspent inner opens and the
    /// `spent_inner_close` flag.
    pub(crate) fn outcome(
        &self,
        start: usize,
        inner_open: usize,
        spent_inner_close: bool,
    ) -> bool {
        let first = self.positions.partition_point(|&pos| pos < start);
        let base = self.prefix_before[first];
        if self.closer_suffix_min[first] <= base - inner_open as i64 {
            return false;
        }
        spent_inner_close
            || self.closer_suffix_min[first] != i64::MAX
            || inner_open as i64 + (self.total - base) > 0
    }

    /// The full `wikidot_attributed_inner_div_spends_outer_close` walk
    /// from `head_end`: byte by byte until the first line break has been
    /// consumed, then via this table (see `outcome`).
    pub(crate) fn walk(&self, source: &str, head_end: usize) -> bool {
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
            if ScoredConstruct::Div
                .match_closer_at(source, index)
                .is_some()
            {
                if inner_open == 0 {
                    return false;
                }
                inner_open -= 1;
                spent_inner_close = true;
                index += 8;
                continue;
            }
            let line_break = bytes[index] == b'\n';
            line_start = line_break;
            index += 1;
            if line_break {
                return self.outcome(index, inner_open, spent_inner_close);
            }
        }
        inner_open > 0 || spent_inner_close
    }
}

fn wikidot_attributed_inner_div_spends_outer_close(
    parser: &Parser<'_, '_>,
    head_end: usize,
) -> bool {
    parser.wikidot_div_spends_close_outcome(head_end)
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
) -> bool {
    let source = parser.full_text().inner();
    let head_end = parser.current().span_start();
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
        .is_some_and(|head| ScoredConstruct::Div.match_closer_at(head, 0).is_some())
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
    let mut index = parser.current().span_start();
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
    let head_end = parser.current().span_start();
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
            ScoredConstruct::List.match_closer_at(close, 0).is_some()
                || close.eq_ignore_ascii_case("[[/ol]]")
        })
    {
        return true;
    }
    parser.accepts_partial() == AcceptsPartial::ListItem
        && prefix
            .get(prefix.len().saturating_sub(8)..)
            .is_some_and(|close| ScoredConstruct::Div.match_closer_at(close, 0).is_some())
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
    if probe.current().token == Token::InputEnd {
        return false;
    }
    probe.step_to_remaining(0);
    while probe.current().token == Token::Whitespace {
        probe.step_to_remaining(0);
    }
    matches!(
        probe.current().token,
        Token::LeftBlock | Token::LeftBlockStar
    ) && probe
        .wikidot_block_pair_at_head_byte(probe.current().span_start())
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
    SourceCursor::from_start(line).starts_with_ci("[[div")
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
    let head_end = parser.current().span_start();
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
    let closes_next = ScoredConstruct::Div
        .match_closer_at(after.trim_start_matches([' ', '\t']), 0)
        .is_some();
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

fn wikidot_div_body_opens_breached_list(body: &str) -> bool {
    let Some(first) = body.find("[[") else {
        return false;
    };
    let rest = &body[first..];
    let list_close_tag = if starts_with_ascii_case_insensitive(rest, "[[ul") {
        "[[/ul]]"
    } else if starts_with_ascii_case_insensitive(rest, "[[ol") {
        "[[/ol]]"
    } else {
        return false;
    };
    let after_open = &rest[4..];
    after_open.starts_with([']', ' ', '\t', '_'])
        && !contains_ascii_case_insensitive(body, list_close_tag)
}

fn try_recover_wikidot_div_literal<'r, 't>(
    parser: &mut Parser<'r, 't>,
    arguments: &mut Arguments<'t>,
    ctx: DivLiteralRecoveryContext,
) -> Result<Option<ParseSuccess<'r, 't, Elements<'t>>>, ParseError> {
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
        let rest_of_line = source[owner_start..].split('\n').next().unwrap_or("");
        let div_close = find_ascii_case_insensitive(rest_of_line, "[[/div]]");
        let list_close = find_ascii_case_insensitive(rest_of_line, "[[/ul]]")
            .into_iter()
            .chain(find_ascii_case_insensitive(rest_of_line, "[[/ol]]"))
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
                                .map(|_| outer.current().span_start());
                            outer_end.is_some_and(|outer_end| {
                                span.current().span_start() < outer_end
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
            let literal_end = parser.current().span_start();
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
        let body_start = parser.current().span_start();
        let mut probe = parser.clone();
        let body_text = probe.get_body_text(&BLOCK_DIV)?;
        let owner_end = probe.current().span_start();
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
            let previous_line =
                source[previous_start..previous_end].trim_end_matches([' ', '\t', '\r']);
            ends_with_ascii_case_insensitive(previous_line, "[[/collapsible]]")
                || ends_with_ascii_case_insensitive(previous_line, "[[/code]]")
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
        if paragraph_safe && !li_body && wikidot_div_body_opens_breached_list(&body_text)
        {
            let literal = Element::Text(discard_wikidot_controls(
                elide_comments_from_literal(&source[literal_start..body_start]),
            ));
            return Ok(Some(ParseSuccess::new(literal.into(), Vec::new(), true)));
        }
        let mut elements = vec![Element::Text(discard_wikidot_controls(
            elide_comments_from_literal(&source[literal_start..body_start]),
        ))];
        let mut errors = Vec::new();
        let mut degraded_from = None;
        while parser.current().span_start() < closer_start {
            let before = parser.current().span_start();
            let checkpoint = parser.clone();
            match consume(parser) {
                Ok(success) => {
                    if parser.current().span_start() == before {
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
            while parser.current().span_start() < owner_end {
                parser.step_to_remaining(0);
            }
            elements.push(Element::Text(discard_wikidot_controls(
                elide_comments_from_literal(&source[from..literal_end]),
            )));
        } else {
            if parser.current().span_start() == closer_start
                && !wikidot_div_close_leaves_end_block_link(source, owner_end)
            {
                while parser.current().span_start() < owner_end {
                    parser.step_to_remaining(0);
                }
                elements.push(Element::Text(discard_wikidot_controls(
                    elide_comments_from_literal(&source[closer_start..owner_end]),
                )));
            }
            if parser.in_wikidot_anchor_body()
                && parser.current().span_start() == owner_end
                && wikidot_next_line_opens_div(source, owner_end)
            {
                while matches!(
                    parser.current().token,
                    Token::Whitespace | Token::LineBreak | Token::ParagraphBreak
                ) {
                    parser.step_to_remaining(0);
                }
            }
            // L85 scope-5: in item bodies the newline after a literal div
            // is left for the real break token (e25/e18/e32 trail it bare);
            if literal_end > owner_end
                && parser.current().span_start() == owner_end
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
    // A mid-line head whose pair body is whitespace-only also forms: the
    // pair scanner only pairs such a head when it sits inside a div body
    // with nothing but whitespace before the closer (the midline pair
    // surgery in block_pairs.rs), which is exactly the shape live forms
    // as a real (usually vanishing) nested div (probes
    // muse-probe-exhibit-d2-*).
    let paired_multiline_head = match body_start {
        BlockBodyStart::NextPhysicalLine => parser
            .wikidot_block_pair_at_head_byte(owner_start)
            .is_some(),
        BlockBodyStart::Inline => {
            !parser.in_wikidot_literal_alias_body()
                && parser
                    .wikidot_block_pair_at_head_byte(owner_start)
                    .is_some_and(|pair| {
                        !pair.exhibited
                            && source
                                .get(parser.current().span_start()..pair.closer_byte)
                                .is_some_and(|between| {
                                    between
                                        .chars()
                                        .all(|c| matches!(c, ' ' | '\t' | '\n' | '\r'))
                                })
                    })
        }
    };
    if parser.in_wikidot_div_body()
        && (!head_started_physical_line
            || inline_scored_line_literal
                && (parser.in_wikidot_literal_alias_body()
                    || parser.has_body_end_block_on_line(&BLOCK_DIV)))
        && !follows_inline_structural_close
        && !paired_multiline_head
    {
        let head_end = parser.current().span_start();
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

fn wikidot_literal_list_item_close_name(text: &str) -> Option<&str> {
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
    Some(inner)
}

fn wikidot_collect_text_for_literal_scan<'t>(elements: &[Element<'t>], out: &mut String) {
    for element in elements {
        match element {
            Element::Text(text) => out.push_str(text.as_ref()),
            Element::Container(container) => {
                wikidot_collect_text_for_literal_scan(container.elements(), out);
            }
            Element::List { items, .. } => {
                for item in items.iter() {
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
    let needle = format!("[[{name}]]");
    contains_ascii_case_insensitive(&hay, &needle)
}

fn wikidot_div_has_plain_opener_listed_close(
    source: &str,
    body_start: usize,
    closer: usize,
) -> bool {
    let body = source.get(body_start..closer).unwrap_or("");
    let mut lines = body.lines().enumerate().collect::<Vec<_>>();
    lines.retain(|(_, line)| !line.trim().is_empty());
    // One forward pass records the last retained position of each marked
    // list closer, so the opener scan below never rescans later lines.
    // Positions are retained-line indices, matching the window the old
    // per-opener `skip(index + 1)` search used over this same vector.
    let mut closer_positions: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    for (position, (_, line)) in lines.iter().enumerate() {
        if let Some(inner) = wikidot_marked_list_close_inner(line) {
            closer_positions
                .entry(inner.to_ascii_lowercase())
                .and_modify(|last| *last = position)
                .or_insert(position);
        }
    }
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
        if closer_positions
            .get(&name.to_ascii_lowercase())
            .is_some_and(|position| *position > *index)
        {
            return true;
        }
    }
    false
}

fn wikidot_marked_list_close_inner(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    let marked = trimmed
        .strip_prefix("* ")
        .or_else(|| trimmed.strip_prefix("# "))?;
    marked
        .trim()
        .strip_prefix("[[/")
        .and_then(|inner| inner.strip_suffix("]]"))
}

fn wikidot_literal_close_list_opener_hoists<'t>(
    items: &[ListItem<'t>],
    prefix: &[Element<'t>],
) -> bool {
    let [
        ListItem::Elements {
            elements: item_elements,
            ..
        },
    ] = items
    else {
        return false;
    };
    let Some(concat) = wikidot_concat_text_literals(item_elements) else {
        return false;
    };
    let Some(close_name) = wikidot_literal_list_item_close_name(&concat) else {
        return false;
    };
    wikidot_prefix_has_literal_block_opener(prefix, close_name)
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
    while let Some(element) = elements.pop() {
        let hoist = match &element {
            Element::List {
                items,
                wikidot_explicit_block: false,
                ..
            } => wikidot_literal_close_list_opener_hoists(items, elements),
            _ => false,
        };
        if hoist {
            hoisted.insert(0, element);
        } else {
            elements.push(element);
            break;
        }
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
    let bare_name = name.trim_end_matches('_');
    bytes.get(head + 2).is_some_and(u8::is_ascii_alphanumeric)
        && !bare_name.eq_ignore_ascii_case("div")
        && !bare_name.eq_ignore_ascii_case("span")
        && !bare_name.eq_ignore_ascii_case("footnote")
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
    let mut input = std::mem::take(elements);
    input.reverse();
    let mut output = Vec::with_capacity(input.len());
    while let Some(element) = input.pop() {
        let blockquote = matches!(
            &element,
            Element::Container(container)
                if container.ctype() == ContainerType::Blockquote
        );
        output.push(element);
        if blockquote && let Some(next) = input.pop() {
            match next {
                Element::Container(container)
                    if container.ctype() == ContainerType::Paragraph =>
                {
                    let inner: Vec<Element<'_>> = (*container).into();
                    output.extend(inner);
                }
                other => input.push(other),
            }
        }
    }
    *elements = output;
}

fn wrap_wikidot_bare_inner_div_literal_paragraph(elements: &mut Vec<Element<'_>>) {
    if elements.len() < 2 {
        return;
    }
    let Some(combined) = wikidot_concat_text_literals(elements) else {
        return;
    };
    let lower = combined.to_ascii_lowercase();
    if !lower.starts_with("[[div]]") || lower.len() == "[[div]]".len() {
        return;
    }
    let wrapped = std::mem::take(elements);
    elements.push(Element::Container(Box::new(Container::new(
        ContainerType::Paragraph,
        wrapped,
        AttributeMap::new(),
    ))));
}

fn skip_wikidot_scored_div_leading_comments<'r, 't>(parser: &mut Parser<'r, 't>) {
    loop {
        let mut probe = parser.clone();
        while matches!(
            probe.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) {
            probe.step_to_remaining(0);
        }
        if probe.current().token == Token::Whitespace {
            probe.step_to_remaining(0);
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
        if probe.current().token == Token::Whitespace {
            probe.step_to_remaining(0);
        }
        if !matches!(
            probe.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) {
            return;
        }
        probe.step_to_remaining(0);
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
    keep_trailing_break: bool,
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
                    unwrapped.extend(Vec::<Element>::from(*container));
                    previous_unwrapped_paragraph = true;
                }
                element => {
                    if index > 0
                        && matches!(
                            &element,
                            Element::Container(container)
                                if matches!(
                                    container.ctype(),
                                    ContainerType::Note | ContainerType::Div
                                )
                        )
                        && unwrapped.len() >= 2
                        && matches!(
                            unwrapped.last(),
                            Some(Element::Text(ws))
                                if !ws.is_empty()
                                    && ws.bytes().all(|b| matches!(b, b' ' | b'\t'))
                        )
                        && matches!(
                            unwrapped.get(unwrapped.len() - 2),
                            Some(Element::LineBreak | Element::LineBreaks(_))
                        )
                    {
                        unwrapped.pop();
                    }
                    if index > 0
                        && !matches!(element, Element::LineBreak | Element::LineBreaks(_))
                        && !matches!(
                            unwrapped.last(),
                            Some(Element::LineBreak | Element::LineBreaks(_))
                        )
                        && !(element.paragraph_safe()
                            && unwrapped.last().is_some_and(Element::paragraph_safe))
                    {
                        unwrapped.push(text!("\n"));
                    }
                    unwrapped.push(element);
                    previous_unwrapped_paragraph = false;
                }
            }
        }
        *elements = unwrapped;
        while !kept_pair_break && matches!(elements.last(), Some(Element::LineBreak)) {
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
                        && next_content.is_none_or(|next| !is_scored_div(next));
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
        if let Some(Element::Text(text)) = elements.last_mut()
            && text.ends_with([' ', '\t'])
        {
            let trimmed = text.trim_end_matches([' ', '\t']);
            if trimmed.is_empty() {
                elements.pop();
            } else {
                *text = Cow::Owned(trimmed.to_owned());
            }
        }
        return;
    }

    wrap_wikidot_bare_inner_div_literal_paragraph(elements);
    if !keep_trailing_break && matches!(elements.last(), Some(Element::LineBreak)) {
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
    trim_blank_before_nested_div(elements);
}

fn trim_blank_before_nested_div(elements: &mut Vec<Element<'_>>) {
    for index in (2..elements.len()).rev() {
        let blank_text = |element: &Element<'_>, allowed: &[char]| {
            matches!(element, Element::Text(text)
                if !text.is_empty() && text.trim_matches(allowed).is_empty())
        };
        let nested_div = matches!(&elements[index], Element::Container(container)
        if container.ctype() == ContainerType::Div
            && !(container.elements().iter().all(Element::is_whitespace)
                && elements.get(index + 1).is_some_and(|next| {
                    !matches!(next, Element::LineBreak | Element::LineBreaks(_))
                })));
        if !nested_div {
            continue;
        }
        let separator = usize::from(blank_text(&elements[index - 1], &['\n']));
        let blank = index - 1 - separator;
        if blank > 0
            && blank_text(&elements[blank], &[' ', '\t'])
            && elements[blank - 1].paragraph_safe()
        {
            elements.remove(blank);
        }
    }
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
                | Element::Partial(
                    PartialElement::WikidotEmptyInlineOwner
                    | PartialElement::WikidotEmptyRawSpan,
                ) => {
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
            if let Element::Text(text) = &items[idx] {
                let run_end = idx + 1;
                let mut run_start = idx;
                let mut parts = vec![text.as_ref()];
                while run_start > 0 {
                    if let Element::Text(previous) = &items[run_start - 1] {
                        parts.push(previous.as_ref());
                        run_start -= 1;
                    } else {
                        break;
                    }
                }
                parts.reverse();
                let combined = parts.concat();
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

fn select_scored_alias_div_head(
    pair_flat: bool,
    has_body_end: impl FnOnce() -> bool,
    flat: ScoredAliasDivHead,
    nested: ScoredAliasDivHead,
) -> Option<ScoredAliasDivHead> {
    if pair_flat {
        Some(flat)
    } else if has_body_end() {
        Some(nested)
    } else {
        None
    }
}

fn advance_wikidot_scored_alias_close_tail(parser: &mut Parser<'_, '_>) -> bool {
    let mut ended_at_newline = false;
    loop {
        match parser.current().token {
            Token::Whitespace => {
                parser.step_to_remaining(0);
            }
            Token::LineBreak | Token::ParagraphBreak => {
                parser.step_to_remaining(0);
                ended_at_newline = true;
                break;
            }
            Token::LeftBlockEnd => {
                let mut probe = parser.clone();
                if probe
                    .get_end_block()
                    .is_ok_and(|end_name| end_name.eq_ignore_ascii_case("div"))
                {
                    parser.update(&probe);
                    continue;
                }
                break;
            }
            _ => break,
        }
    }
    ended_at_newline
}

fn try_consume_wikidot_div_scored_alias_head<'r, 't>(
    parser: &mut Parser<'r, 't>,
    opener_start: usize,
    head_end: usize,
    body_start: BlockBodyStart,
    outer_in_head: bool,
) -> Result<Option<ScoredAliasDivHead>, ParseError> {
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
        let alias_body_start = gap_end.current().span_start();
        let alias_end_byte = scan.current().span_start();
        if let Some(pair) = parser.wikidot_block_pair_at_head_byte(opener_start) {
            if pair.body_start_byte > alias_end_byte {
                let mut close_tail = scan.clone();
                while close_tail.current().token != Token::InputEnd
                    && close_tail.current().span_start() < pair.body_start_byte
                {
                    close_tail.step_to_remaining(0);
                }
                assert_eq!(close_tail.current().span_start(), pair.body_start_byte);
                if let Some(selected) = select_scored_alias_div_head(
                    pair.flat,
                    || wikidot_div_body_end_ahead(&close_tail, &BLOCK_DIV),
                    ScoredAliasDivHead::AbsorbFlatDiv,
                    ScoredAliasDivHead::AbsorbSiblingDiv,
                ) {
                    parser.update(&close_tail);
                    return Ok(Some(selected));
                }
            } else if pair.body_start_byte > alias_body_start
                && pair.body_start_byte < alias_end_byte
            {
                let mut close_tail = gap_end.clone();
                while close_tail.current().token != Token::InputEnd
                    && close_tail.current().span_start() < pair.body_start_byte
                {
                    close_tail.step_to_remaining(0);
                }
                assert_eq!(close_tail.current().span_start(), pair.body_start_byte);
                let orphan_closer = if block.name == BLOCK_ANCHOR.name {
                    "[[/a]]"
                } else {
                    "[[/span]]"
                };
                if let Some(selected) = select_scored_alias_div_head(
                    pair.flat,
                    || wikidot_div_body_end_ahead(&close_tail, &BLOCK_DIV),
                    ScoredAliasDivHead::AbsorbFlatSwallowedAliasBody(
                        orphan_closer,
                        pair.closer_byte,
                    ),
                    ScoredAliasDivHead::AbsorbSwallowedAliasBody(orphan_closer),
                ) {
                    parser.update(&close_tail);
                    return Ok(Some(selected));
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
                    after_alias.step_to_remaining(0);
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
                    after_alias.step_to_remaining(0);
                }
                _ => {
                    after_alias.step_to_remaining(0);
                }
            }
        }
        if found_div_close {
            let after_first_close = after_alias.clone();
            while matches!(
                after_alias.current().token,
                Token::Whitespace | Token::LineBreak | Token::ParagraphBreak
            ) {
                after_alias.step_to_remaining(0);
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
                let ended_at_newline =
                    advance_wikidot_scored_alias_close_tail(&mut close_tail);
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
    let alias_start = gap_end.current().span_start();
    let gap = &source[head_end..alias_start];
    let mut literal = discard_wikidot_controls(elide_comments_from_literal(
        &source[opener_start..head_end],
    ))
    .into_owned();
    if block.name == BLOCK_ANCHOR.name
        && let Some((name, spaces)) = literal
            .strip_suffix("]]")
            .and_then(|head| head.split_once(' '))
        && !spaces.is_empty()
        && spaces.trim().is_empty()
    {
        literal = format!("{name} ]]");
    }
    if !gap.contains(['\r', '\n']) {
        literal.push_str(gap);
    }
    parser.update(&gap_end);
    Ok(Some(ScoredAliasDivHead::LiteralHead(literal)))
}

fn scan_wikidot_div_paired_scored_alias_head<'r, 't>(
    parser: &Parser<'r, 't>,
    body_start: BlockBodyStart,
) -> Option<(Parser<'r, 't>, Parser<'r, 't>, &'static BlockRule)> {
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
                if probe.current().token == Token::Whitespace {
                    probe.step_to_remaining(0);
                }
                if matches!(
                    probe.current().token,
                    Token::LineBreak | Token::ParagraphBreak
                ) {
                    probe.step_to_remaining(0);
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
        scan.step_to_remaining(0);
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
) -> bool {
    if parser.has_body_end_block(block_rule) {
        return true;
    }
    const CACHE_NAME: &str = "wikidot-div-body-end-ahead";
    let mut scan = parser.clone();
    let mut first = true;
    let mut traversed_token_states = Vec::new();
    loop {
        let token_start = scan.current().span_start();
        if let Some(outcome) =
            parser.block_end_scan_outcome((CACHE_NAME, token_start, first))
        {
            parser.cache_block_end_scan_outcomes(
                CACHE_NAME,
                &traversed_token_states,
                outcome,
            );
            return outcome;
        }
        traversed_token_states.push((token_start, first));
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
            parser.cache_block_end_scan_outcomes(
                CACHE_NAME,
                &traversed_token_states,
                true,
            );
            return true;
        }
        if scan.current().token == Token::InputEnd || scan.at_hard_body_end_boundary() {
            parser.cache_block_end_scan_outcomes(
                CACHE_NAME,
                &traversed_token_states,
                false,
            );
            return false;
        }
        scan.step_to_remaining(0);
        first = false;
    }
}

fn wikidot_div_head_follows_joined_div_close<'r, 't>(
    parser: &Parser<'r, 't>,
    opener_start: usize,
) -> bool {
    let source = parser.full_text().inner();
    let (line_start, _) = parser.wikidot_lf_line_bounds(opener_start);
    let mut prefix = source[line_start..opener_start].trim_start_matches([' ', '\t']);
    let mut stripped = false;
    while prefix
        .get(..8)
        .is_some_and(|head| ScoredConstruct::Div.match_closer_at(head, 0).is_some())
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
) -> Option<AbsorbedSiblingDiv> {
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
                        after_close.step_to_remaining(0);
                    }
                    if let Some(absorbed) =
                        try_step_over_wikidot_sibling_div_head(&mut after_close)
                    {
                        parser.update(&after_close);
                        return Some(absorbed);
                    }
                    return None;
                }
                scan.step_to_remaining(0);
            }
            _ => {
                scan.step_to_remaining(0);
            }
        }
    }
    None
}

fn try_step_over_wikidot_sibling_div_head<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<AbsorbedSiblingDiv> {
    if parser.current().token != Token::LeftBlock {
        return None;
    }
    let sibling_opener_start = parser.current().span_start();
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
    let body_start = parser.current().span_start();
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

fn wikidot_list_item_opens_with_block_head<'r, 't>(
    parser: &Parser<'r, 't>,
    opener_start: usize,
) -> bool {
    let (line_start, _) = parser.wikidot_lf_line_bounds(opener_start);
    parser.wikidot_byte_on_list_item_line(opener_start)
        && !parser.full_text().inner()[line_start..opener_start].contains("[[")
}

fn consume_wikidot_list_line_div_head<'r, 't>(
    parser: &mut Parser<'r, 't>,
    flag_score: bool,
) -> Result<Option<&'t str>, ParseError> {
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
        let marker = parser.current_slice();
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
    let mut head_break = parser.clone();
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
    let mut head_end = parser.current().span_start();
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
            parser.current().span_start(),
        )
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    // Scored aliases need a compatible (unscored) closer on both the flat
    // and legacy paths; check before diverting.
    if parser.settings().layout.legacy()
        && flag_score
        && !parser.wikidot_div_has_compatible_close(opener_start)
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
                    head: crate::tree::byte_index_u32(opener_start),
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
                let body_start_byte = parser.current().span_start();
                let (mut elements, errors) = if let Some(target_close) = flat_closer_byte
                {
                    let mut elems = Vec::new();
                    let mut errs = Vec::new();
                    while parser.current().token != Token::InputEnd
                        && parser.current().span_start() < target_close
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
                let closer_byte = parser.current().span_start();
                let trailing_raw = crate::parsing::consume::wikidot_trailing_raw_shape(
                    parser.full_text().inner(),
                    closer_byte,
                );
                let in_deflist_value = wikidot_div_opened_in_deflist_value(
                    parser.full_text().inner(),
                    opener_start,
                );
                let keep_trailing_break = !flag_score
                    && super::wikidot_block_closer_keeps_trailing_break(
                        parser,
                        opener_start,
                        body_start_byte,
                        "[[/div]]",
                        &elements,
                    );
                normalize_wikidot_div_elements(
                    &mut elements,
                    flag_score,
                    trailing_raw,
                    in_deflist_value,
                    keep_trailing_break,
                );
                let mut attributes = wikidot_div_head_attributes(parser, &mut arguments);
                arguments.insert_explicit_empty_marker(&mut attributes);
                if flag_score {
                    attributes.insert(crate::tree::WIKIDOT_SCORED_DIV_MARKER, cow!(""));
                }
                let element = Element::Container(Box::new(Container::new(
                    ContainerType::Div,
                    elements,
                    attributes,
                )));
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
        super::advance_probe_to_physical_line_end(&mut probe);
        parser.update(&probe);
        let mut attributes = wikidot_div_head_attributes(parser, &mut arguments);
        arguments.insert_explicit_empty_marker(&mut attributes);
        parser.set_pending_wikidot_div_closer(true);
        let element = Element::Container(Box::new(Container::new(
            ContainerType::Div,
            Vec::new(),
            attributes,
        )));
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
        assert!(
            pair.body_start_byte > 0,
            "exhibited div pair always records body_start_byte"
        );
        while parser.current().token != Token::InputEnd
            && parser.current().span_start() < pair.body_start_byte
            && parser.current().span_start() != closer_byte
        {
            parser.step_to_remaining(0);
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
        let element = Element::Container(Box::new(Container::new(
            ContainerType::Div,
            elements,
            attributes,
        )));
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
        if !flag_score
            && body_start == BlockBodyStart::NextPhysicalLine
            && parser.in_wikidot_single_line_content()
            && wikidot_list_item_opens_with_block_head(parser, opener_start)
        {
            let body_line = parser.current().span_start();
            while head_break.current().span_end() < body_line {
                head_break.step()?;
            }
            parser.update(&head_break);
        } else if parser.wikidot_byte_on_list_item_line(opener_start) {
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
        if (parser.wikidot_span_body_depth() > 0 || parser.in_wikidot_scored_span_body())
            && !flag_score
            && attributes.get().is_empty()
            && list_line_marker.is_none()
            && source
                .get(parser.current().span_start()..pair.closer_byte)
                .is_some_and(|raw_body| {
                    raw_body.trim_matches([' ', '\t', '\r', '\n']) == "@@@@"
                })
        {
            while parser.current().token != Token::InputEnd
                && parser.current().span_start() < pair.closer_byte
            {
                parser.step()?;
            }
            assert!(
                parser
                    .get_end_block()
                    .is_ok_and(|name| name.eq_ignore_ascii_case("div"))
            );
            let div = Element::Container(Box::new(Container::new(
                ContainerType::Div,
                vec![Element::Container(Box::new(Container::new(
                    ContainerType::Paragraph,
                    vec![Element::Container(Box::new(Container::new(
                        ContainerType::Span,
                        Vec::new(),
                        AttributeMap::new(),
                    )))],
                    AttributeMap::new(),
                )))],
                AttributeMap::new(),
            )));
            return ok!(false; div);
        }
        if parser.wikidot_span_body_depth() > 0
            && attributes.get().is_empty()
            && source
                .get(parser.current().span_start()..pair.closer_byte)
                .is_some_and(|raw_body| {
                    find_ascii_case_insensitive(raw_body, "[[div").is_some()
                })
            && wikidot_enclosing_span_has_id(source, opener_start)
        {
            attributes.insert_raw(
                Cow::Borrowed("data-ftml-id-span-wrapper"),
                Cow::Borrowed(""),
            );
        }
        let shell = WikidotBlockShell::Div {
            head: crate::tree::byte_index_u32(opener_start),
            attributes,
            scored: flag_score,
            outer_close_eof: parser.wikidot_pair_closer_on_heading_line(&pair),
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
        && wikidot_attributed_inner_div_spends_outer_close(parser, head_end)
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
                head: crate::tree::byte_index_u32(sibling_opener_start),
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
        let body_start_byte = parser.current().span_start();
        let body = parser.get_body_elements_with_context(
            &BLOCK_DIV,
            true,
            BlockBodyStart::NextPhysicalLine,
            None,
        );
        parser.leave_wikidot_div_body();
        let (mut elements, errors, _) = body?.into();
        let closer_byte = parser.current().span_start();
        let trailing_raw = crate::parsing::consume::wikidot_trailing_raw_shape(
            parser.full_text().inner(),
            closer_byte,
        );
        let in_deflist_value =
            wikidot_div_opened_in_deflist_value(parser.full_text().inner(), opener_start);
        let keep_trailing_break = !flag_score
            && super::wikidot_block_closer_keeps_trailing_break(
                parser,
                opener_start,
                body_start_byte,
                "[[/div]]",
                &elements,
            );
        normalize_wikidot_div_elements(
            &mut elements,
            flag_score,
            trailing_raw,
            in_deflist_value,
            keep_trailing_break,
        );
        let mut attributes = wikidot_div_head_attributes(parser, &mut arguments);
        arguments.insert_explicit_empty_marker(&mut attributes);
        if flag_score {
            attributes.insert(crate::tree::WIKIDOT_SCORED_DIV_MARKER, cow!(""));
        }
        let element = Element::Container(Box::new(Container::new(
            ContainerType::Div,
            elements,
            attributes,
        )));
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
                && parser.current().span_start() < end_byte
            {
                parser.step_to_remaining(0);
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
            parser.step_to_remaining(0);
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
            .has_runtime_literal_in_range(opener_start..parser.current().span_start())
            || parser.body_has_delayed_input(&BLOCK_DIV))
    {
        let _ = parser.get_body_text(&BLOCK_DIV)?;
        let owner_end = parser.current().span_start();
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
        let head_end = parser.current().span_start();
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

    let body_start_byte = parser.current().span_start();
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
                parser.current().span_start(),
                parser.body_end_boundary_depth(),
            ))
        } else {
            None
        }
    } else {
        None
    };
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
    let body_end_byte = parser.current().span_start();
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
        let keep_trailing_break = !flag_score
            && super::wikidot_block_closer_keeps_trailing_break(
                parser,
                opener_start,
                body_start_byte,
                "[[/div]]",
                &elements,
            );
        normalize_wikidot_div_elements(
            &mut elements,
            flag_score,
            trailing_raw,
            in_deflist_value,
            keep_trailing_break,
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

fn wrap_wikidot_crossed_list_table_div_children(elements: &mut [Element<'_>]) {
    for child in elements {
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
                            if starts_with_ascii_case_insensitive(text, "[[div")
                    )
                {
                    let tail: Vec<_> = elements.drain(table_idx + 1..).collect();
                    elements.push(Element::Container(Box::new(Container::new(
                        ContainerType::Paragraph,
                        tail,
                        AttributeMap::new(),
                    ))));
                }
            }
        }
    }
}

fn wikidot_crossed_list_table_div_output<'t>(
    mut container: Box<Container<'t>>,
    unwrap: bool,
) -> Vec<Element<'t>> {
    if unwrap {
        wrap_wikidot_crossed_list_table_div_children(container.elements_mut());
        (*container).into()
    } else {
        let mut element = Element::Container(container);
        wrap_wikidot_crossed_list_table_div_tail(&mut element);
        vec![element]
    }
}

enum WikidotDivOutput<'t> {
    Single(Box<Container<'t>>),
    Multiple(Box<Container<'t>>, Vec<Element<'t>>),
}

impl<'t> WikidotDivOutput<'t> {
    fn into_success<'r>(
        self,
        unwrap: bool,
        errors: Vec<ParseError>,
    ) -> ParseSuccess<'r, 't, Elements<'t>> {
        match self {
            WikidotDivOutput::Single(container) => {
                if unwrap {
                    let output: Vec<Element<'t>> = (*container).into();
                    ParseSuccess::new(Elements::Multiple(output), errors, false)
                } else {
                    let item = Elements::Single(Element::Container(container));
                    let paragraph_safe = item.paragraph_safe();
                    ParseSuccess::new(item, errors, paragraph_safe)
                }
            }
            WikidotDivOutput::Multiple(container, tail) => {
                if unwrap {
                    let mut output: Vec<Element<'t>> = (*container).into();
                    output.extend(tail);
                    ParseSuccess::new(Elements::Multiple(output), errors, false)
                } else {
                    let mut output = Vec::with_capacity(tail.len() + 1);
                    output.push(Element::Container(container));
                    output.extend(tail);
                    ParseSuccess::new(Elements::Multiple(output), errors, false)
                }
            }
        }
    }
}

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
) -> ParseResult<'r, 't, Elements<'t>> {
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
            head: crate::tree::byte_index_u32(opener_start),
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
                head: crate::tree::byte_index_u32(opener_start),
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
        if elements.iter().all(wikidot_element_has_no_visible_output)
            && wikidot_div_preserves_spaced_empty_inline_paragraph(raw_body)
            && !(elements.len() > 1
                && elements.iter().all(wikidot_is_control_only_empty_paragraph))
        {
            // REFCORR351 (live captures c08, b06): an attributed div keeps
            // the empty paragraph too, not only a bare one.
            let mut p_attrs = AttributeMap::new();
            p_attrs.insert(
                crate::tree::WIKIDOT_CONTROL_ONLY_PARAGRAPH_MARKER,
                Cow::Borrowed(""),
            );
            elements = vec![Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                Vec::new(),
                p_attrs,
            )))];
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
    if parser.settings().layout.legacy()
        && !flag_score
        && !fused_close
        && hoisted.is_none()
        && row_suffix.is_empty()
        && attributes.get().is_empty()
        && (parser.wikidot_span_body_depth() > 0 || parser.in_wikidot_scored_span_body())
        && elements.iter().all(wikidot_element_has_no_visible_output)
        && parser
            .full_text()
            .inner()
            .get(body_start_byte..closer_byte)
            .is_some_and(|raw_body| {
                raw_body.trim_matches([' ', '\t', '\r', '\n']) == "@@@@"
            })
    {
        elements = vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::Container(Box::new(Container::new(
                ContainerType::Span,
                Vec::new(),
                AttributeMap::new(),
            )))],
            AttributeMap::new(),
        )))];
    }
    if parser.settings().layout.legacy()
        && parser.wikidot_span_body_depth() > 0
        && !fused_close
        && hoisted.is_none()
        && row_suffix.is_empty()
        && attributes.get().is_empty()
        && !elements.is_empty()
        && elements.iter().all(|el| {
            matches!(
                el,
                Element::Container(c)
                    if c.ctype() == ContainerType::Div
                        && (c.attributes().get().is_empty()
                            || (c.attributes().get().len() == 1
                                && c.attributes()
                                    .get()
                                    .contains_key("data-ftml-id-span-wrapper")))
            )
        })
        && wikidot_enclosing_span_has_id(parser.full_text().inner(), opener_start)
    {
        attributes.insert_raw(
            Cow::Borrowed("data-ftml-id-span-wrapper"),
            Cow::Borrowed(""),
        );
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
    if parser.settings().layout.legacy()
        && flag_score
        && !fused_close
        && hoisted.is_none()
        && row_suffix.is_empty()
        && parser
            .full_text()
            .inner()
            .get(body_start_byte..closer_byte)
            .is_some_and(|raw_body| {
                mark_wikidot_scored_div_crossed_list_table_tail(&mut elements, raw_body)
            })
    {
        attributes.insert(crate::tree::WIKIDOT_UNCLOSED_DIV_MARKER, Cow::Borrowed(""));
    }
    let container = Box::new(Container::new(ContainerType::Div, elements, attributes));
    if parser.take_wikidot_crossed_ol_tail_sentinel()? {
        let mut tail = Vec::new();
        if let Some(rest) = hoisted {
            tail.extend(rest);
        }
        if fused_close {
            tail.push(text!("]"));
        }
        let crossed_tail = if parser.current().token == Token::InputEnd {
            super::wikidot_crossed_ol_open_element(true)
        } else {
            super::wikidot_crossed_ol_tail_element()
        };
        tail.push(crossed_tail);
        tail.extend(row_suffix);
        return Ok(
            WikidotDivOutput::Multiple(container, tail).into_success(false, errors)
        );
    }
    if parser.take_wikidot_crossed_list_break_sentinel()? {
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
            let mut output = wikidot_crossed_list_table_div_output(container, false);
            output.extend(crossed_tail);
            return ok!(false; output, errors);
        }
        let mut tail = Vec::new();
        if let Some(rest) = hoisted {
            tail.extend(rest);
        }
        if fused_close {
            tail.push(text!("]"));
        }
        tail.push(Element::LineBreak);
        if !flag_score
            && let Some(crossed_tail) = consume_wikidot_crossed_scored_list_tail(
                parser,
                body_start_byte,
                closer_byte,
            )?
        {
            tail.extend(crossed_tail);
        }
        tail.extend(row_suffix);
        return Ok(WikidotDivOutput::Multiple(container, tail)
            .into_success(unwrap_deflist_div, errors));
    }
    if parser.settings().layout.legacy()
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
        let mut tail = Vec::with_capacity(crossed_tail.len() + 1);
        tail.push(Element::LineBreak);
        tail.extend(crossed_tail);
        return Ok(WikidotDivOutput::Multiple(container, tail)
            .into_success(unwrap_deflist_div, errors));
    }
    if parser.settings().layout.legacy()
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
        let mut output =
            wikidot_crossed_list_table_div_output(container, unwrap_deflist_div);
        output.extend(crossed_tail);
        return ok!(false; output, errors);
    }
    if parser.settings().layout.legacy()
        && !fused_close
        && hoisted.is_none()
        && row_suffix.is_empty()
        && let Some((crossed_tail, extra_errors)) =
            super::note::try_consume_wikidot_crossed_li_body_tail(
                parser,
                "div",
                "[[/div]]",
                container.elements(),
            )?
    {
        errors.extend(extra_errors);
        return Ok(WikidotDivOutput::Multiple(container, crossed_tail)
            .into_success(unwrap_deflist_div, errors));
    }
    if parser.settings().layout.legacy()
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
        return Ok(WikidotDivOutput::Multiple(container, crossed_tail)
            .into_success(unwrap_deflist_div, errors));
    }
    if fused_close {
        let mut tail = Vec::new();
        if let Some(rest) = hoisted {
            tail.extend(rest);
        }
        tail.push(text!("]"));
        tail.extend(row_suffix);
        return Ok(WikidotDivOutput::Multiple(container, tail)
            .into_success(unwrap_deflist_div, errors));
    }
    if let Some(rest) = hoisted {
        let mut tail = rest;
        tail.extend(row_suffix);
        return Ok(WikidotDivOutput::Multiple(container, tail)
            .into_success(unwrap_deflist_div, errors));
    }
    if !row_suffix.is_empty() {
        return Ok(WikidotDivOutput::Multiple(container, row_suffix)
            .into_success(unwrap_deflist_div, errors));
    }
    if let Some(inner_ltype) = scored_div_trailing_native_ltype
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
        let mut tail = Vec::new();
        flatten_wikidot_scored_div_items(consumed.item, &mut tail);
        return Ok(WikidotDivOutput::Multiple(container, tail)
            .into_success(unwrap_deflist_div, errors));
    }
    Ok(WikidotDivOutput::Single(container).into_success(unwrap_deflist_div, errors))
}

fn advance_flat_div_closer_gap<'r, 't>(sub: &mut Parser<'r, 't>, closer_byte: usize) {
    while sub.current().span_start() < closer_byte
        && matches!(
            sub.current().token,
            Token::Whitespace | Token::LineBreak | Token::ParagraphBreak
        )
    {
        sub.step_to_remaining(0);
    }
}

fn flatten_wikidot_scored_div_items<'t>(
    item: Elements<'t>,
    output: &mut Vec<Element<'t>>,
) {
    match item {
        Elements::Single(el) => flatten_wikidot_scored_div_breached_list(el, output),
        Elements::Multiple(els) => {
            for el in els {
                flatten_wikidot_scored_div_breached_list(el, output);
            }
        }
        Elements::None => {}
    }
}

fn try_parse_self_contained_wikidot_scored_flat_div<'r, 't>(
    parser: &mut Parser<'r, 't>,
    opener_start: usize,
    body_start: BlockBodyStart,
    pair: crate::parsing::parser::block_pairs::WikidotBlockPair,
    arguments: &mut Arguments<'t>,
) -> Result<Option<ParseSuccess<'r, 't, Elements<'t>>>, ParseError> {
    let source = parser.full_text().inner();
    let in_simple_table_cell = parser.in_wikidot_simple_table_cell();
    if in_simple_table_cell
        && source
            .get(parser.current().span_start()..pair.closer_byte)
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
            .is_some_and(|head| ScoredConstruct::Div.match_closer_at(head, 0).is_some())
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
    let state = parser.get_mutable_state();
    let mut sub = parser.clone();
    if in_simple_table_cell {
        sub.set_in_wikidot_simple_table_cell(false);
    }
    sub.enter_wikidot_div_body();
    sub.enter_wikidot_scored_div_body();
    let saved_direct = sub.enter_wikidot_scored_div_direct_body(
        sub.current().span_start(),
        sub.body_end_boundary_depth(),
    );
    let rule = sub.rule();
    let closer_byte = pair.closer_byte;
    let collected = crate::parsing::paragraph::gather_paragraphs(
        &mut sub,
        rule,
        Some(move |p: &mut Parser<'r, 't>| {
            Ok(p.current().span_start() >= closer_byte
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
        parser.reset_mutable_state(state);
        return Ok(None);
    };
    advance_flat_div_closer_gap(&mut sub, closer_byte);
    if sub.current().span_start() != closer_byte {
        parser.reset_mutable_state(state);
        return Ok(None);
    }
    if sub.get_end_block().is_err() {
        parser.reset_mutable_state(state);
        return Ok(None);
    }
    if !in_simple_table_cell && sub.current().token == Token::LineBreak {
        sub.step_to_remaining(0);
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
        parser.reset_mutable_state(state);
        return Ok(None);
    }
    let trailing_raw =
        crate::parsing::consume::wikidot_trailing_raw_shape(source, closer_byte);
    normalize_wikidot_div_elements(&mut elements, true, trailing_raw, false, false);
    if let Some(block) = only_footnote_block(&elements) {
        parser.update(&sub);
        return Ok(Some(ParseSuccess::new(block.into(), errors, false)));
    }
    let mut attributes = wikidot_div_head_attributes(&sub, arguments);
    arguments.insert_explicit_empty_marker(&mut attributes);
    if in_simple_table_cell {
        attributes.insert(crate::tree::WIKIDOT_SCORED_DIV_MARKER, cow!(""));
    }
    let element = Element::Container(Box::new(Container::new(
        ContainerType::Div,
        elements,
        attributes,
    )));
    parser.update(&sub);
    Ok(Some(ParseSuccess::new(element.into(), errors, false)))
}

fn try_parse_self_contained_wikidot_unscored_flat_div<'r, 't>(
    parser: &mut Parser<'r, 't>,
    opener_start: usize,
    body_start: BlockBodyStart,
    pair: crate::parsing::parser::block_pairs::WikidotBlockPair,
    arguments: &mut Arguments<'t>,
) -> Result<Option<ParseSuccess<'r, 't, Elements<'t>>>, ParseError> {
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
    let Some(body_slice) = source.get(parser.current().span_start()..pair.closer_byte)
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
            .is_some_and(|head| ScoredConstruct::Div.match_closer_at(head, 0).is_some())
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
    let body_start_byte = parser.current().span_start();
    let state = parser.get_mutable_state();
    let mut sub = parser.clone();
    sub.enter_wikidot_div_body();
    let rule = sub.rule();
    let closer_byte = pair.closer_byte;
    let collected = crate::parsing::paragraph::gather_paragraphs(
        &mut sub,
        rule,
        Some(move |p: &mut Parser<'r, 't>| {
            Ok(p.current().span_start() >= closer_byte
                || p.current().token == Token::InputEnd)
        }),
    );
    sub.leave_wikidot_div_body();
    let Ok(body) = collected else {
        parser.reset_mutable_state(state);
        return Ok(None);
    };
    advance_flat_div_closer_gap(&mut sub, closer_byte);
    if sub.current().span_start() != closer_byte {
        parser.reset_mutable_state(state);
        return Ok(None);
    }
    if sub.get_end_block().is_err() {
        parser.reset_mutable_state(state);
        return Ok(None);
    }
    if sub.current().token == Token::LineBreak {
        sub.step_to_remaining(0);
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
        parser.reset_mutable_state(state);
        return Ok(None);
    }
    let trailing_raw =
        crate::parsing::consume::wikidot_trailing_raw_shape(source, closer_byte);
    let keep_trailing_break = super::wikidot_closer_keeps_trailing_break(
        source,
        body_start_byte,
        closer_byte,
        &elements,
    );
    normalize_wikidot_div_elements(
        &mut elements,
        false,
        trailing_raw,
        false,
        keep_trailing_break,
    );
    let mut attributes = wikidot_div_head_attributes(&sub, arguments);
    arguments.insert_explicit_empty_marker(&mut attributes);
    let element = Element::Container(Box::new(Container::new(
        ContainerType::Div,
        elements,
        attributes,
    )));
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
        let close_outer =
            Element::Partial(PartialElement::InlineAnchorClose(Box::new(cow!(""))));
        let reopen_outer =
            Element::Partial(PartialElement::InlineAnchorOpen(outer_attrs, None));
        let close_dup =
            Element::Partial(PartialElement::InlineAnchorClose(Box::new(cow!(""))));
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
                    out.push(Element::Partial(PartialElement::InlineAnchorClose(
                        Box::new(cow!("")),
                    )));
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

fn wikidot_enclosing_span_has_id(source: &str, opener_start: usize) -> bool {
    let bytes = source.as_bytes();
    let mut pos = 0usize;
    let mut stack: Vec<bool> = Vec::new();
    while pos < opener_start {
        if bytes[pos] == b'[' && bytes.get(pos + 1) == Some(&b'[') {
            let rest = &source[pos + 2..];
            if let Some(after_slash) = rest.strip_prefix('/') {
                if let Some(close_rel) = after_slash.find("]]") {
                    let name = after_slash[..close_rel].trim();
                    if name.eq_ignore_ascii_case("span") {
                        stack.pop();
                    }
                    pos += 3 + close_rel + 2;
                    continue;
                }
            } else if rest
                .get(..4)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("span"))
            {
                let after_name = if rest.as_bytes().get(4) == Some(&b'_') {
                    5
                } else {
                    4
                };
                let valid = rest.as_bytes().get(after_name..after_name + 2)
                    == Some(b"]]".as_slice())
                    || rest
                        .as_bytes()
                        .get(after_name)
                        .is_some_and(|b| b.is_ascii_whitespace());
                if valid && let Some(end_rel) = rest[after_name..].find("]]") {
                    let end = pos + 2 + after_name + end_rel + 2;
                    if end <= opener_start {
                        let attrs = &rest[after_name..after_name + end_rel];
                        let has_id = attrs.split_ascii_whitespace().any(|tok| {
                            tok.len() >= 3 && tok[..3].eq_ignore_ascii_case("id=")
                        });
                        stack.push(has_id);
                        pos = end;
                        continue;
                    }
                }
            }
        }
        pos += 1;
    }
    stack.into_iter().any(|has_id| has_id)
}

#[cfg(all(test, feature = "html"))]
mod targeted_div_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::Parser;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        AttributeMap, Container, ContainerType, Element, ListItem, ListType,
        PartialElement, Table, TableType,
    };
    use std::borrow::Cow;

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

    fn list(items: Vec<ListItem<'static>>) -> Element<'static> {
        Element::List {
            ltype: ListType::Bullet,
            items: Box::new(items),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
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

    fn parser_for<'t>(
        source: &'t str,
    ) -> (
        crate::tokenizer::Tokenization<'t>,
        PageInfo<'static>,
        WikitextSettings,
    ) {
        (
            crate::tokenize(source),
            PageInfo::dummy(),
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot),
        )
    }

    #[test]
    fn crossed_list_table_div_output_covers_wrapped_and_unwrapped_shapes() {
        let build_container = || {
            let table = Element::Table(Box::new(Table {
                table_type: TableType::Simple,
                attributes: AttributeMap::new(),
                rows: Vec::new(),
            }));
            Box::new(Container::new(
                ContainerType::Div,
                vec![list(vec![item(vec![
                    table,
                    Element::Text(Cow::Borrowed("[[div x]]tail")),
                ])])],
                AttributeMap::new(),
            ))
        };

        let wrapped = wikidot_crossed_list_table_div_output(build_container(), false);
        assert!(matches!(
            wrapped.as_slice(),
            [Element::Container(container)]
                if container.ctype() == ContainerType::Div
                    && matches!(
                        container.elements(),
                        [Element::List { items, .. }]
                            if matches!(
                                items.first(),
                                Some(ListItem::Elements { elements, .. })
                                    if matches!(
                                        elements.last(),
                                        Some(Element::Container(c))
                                            if c.ctype() == ContainerType::Paragraph
                                    )
                            )
                    )
        ));

        let unwrapped = wikidot_crossed_list_table_div_output(build_container(), true);
        assert!(matches!(
            unwrapped.as_slice(),
            [Element::List { items, .. }]
                if matches!(
                    items.first(),
                    Some(ListItem::Elements { elements, .. })
                        if matches!(
                            elements.last(),
                            Some(Element::Container(c))
                                if c.ctype() == ContainerType::Paragraph
                        )
                )
        ));
    }

    #[test]
    fn wrap_crossed_list_table_div_children_leaves_plain_shapes_unchanged() {
        let mut elements = vec![
            Element::Text(Cow::Borrowed("plain")),
            list(vec![item(vec![Element::Text(Cow::Borrowed("item"))])]),
        ];
        let original = elements.clone();
        wrap_wikidot_crossed_list_table_div_children(&mut elements);
        assert_eq!(elements, original);
    }

    #[test]
    fn line_head_and_footnote_head_helpers_cover_missing_delimiters() {
        assert!(!wikidot_line_head_resolves_to_div("[[iftags x"));
        assert!(!wikidot_line_head_resolves_to_div("[[[!--x--]]div x"));
        assert!(!wikidot_line_head_resolves_to_div("[[[!--c--]][[iftags x"));
        assert!(wikidot_line_head_resolves_to_div("[[div]]"));
        assert!(wikidot_line_head_resolves_to_div("[[div class=\"x\"]]"));
        assert!(wikidot_line_head_resolves_to_div("[[div x]]tail"));

        assert!(!wikidot_div_head_fuses_later_closed_footnote("[[div", 0, 5));
        assert!(!wikidot_div_head_fuses_later_closed_footnote(
            "[[div x]]",
            0,
            5
        ));
        assert!(!wikidot_div_head_fuses_later_closed_footnote(
            "[[div x]]plain",
            0,
            13
        ));
        assert!(!wikidot_div_head_fuses_later_closed_footnote(
            "[[div x]][[footnote]]",
            0,
            21
        ));
        assert!(wikidot_div_head_fuses_later_closed_footnote(
            "x\n[[div x]][[footnote]]\n [[/footnote]]",
            2,
            23
        ));
        assert!(!wikidot_div_head_fuses_later_closed_footnote(
            "[[div x]][[footnote]][[/footnote]]",
            0,
            21
        ));

        assert!(!wikidot_div_head_then_closed_footnote("[[div", 0));
        assert!(!wikidot_div_head_then_closed_footnote(
            "[[div class=\"x\"]] plain",
            0
        ));
        assert!(!wikidot_div_head_then_closed_footnote(
            "[[div class=\"x\"]][[footnote]]x",
            0
        ));
        assert!(!wikidot_div_head_then_closed_footnote(
            "[[div class=\"x\"]][[footnote]]x[[/footnote]]",
            0
        ));
        assert!(wikidot_div_head_then_closed_footnote(
            "[[div class=\"x\"]][[footnote]]x[[/footnote]]\n[[/div]]",
            0
        ));
    }

    #[test]
    fn div_literal_scan_helpers_cover_lists_and_close_names() {
        assert_eq!(wikidot_literal_list_item_close_name("[[]]"), None);
        assert_eq!(wikidot_literal_list_item_close_name("[[/a b]]"), None);
        assert_eq!(wikidot_marked_list_close_inner("* [[/DIV]]"), Some("DIV"));
        assert_eq!(wikidot_marked_list_close_inner("# [[/ol]]"), Some("ol"));
        assert_eq!(wikidot_marked_list_close_inner("** [[/div]]"), None);
        assert_eq!(wikidot_marked_list_close_inner("## [[/div]]"), None);
        assert_eq!(wikidot_marked_list_close_inner("* plain"), None);
        assert_eq!(
            wikidot_literal_list_item_close_name("[[/DIV]]"),
            Some("DIV")
        );
        assert!(
            wikidot_concat_text_literals(&[Element::Text(Cow::Borrowed("a"))]).is_some()
        );
        assert!(wikidot_concat_text_literals(&[Element::LineBreak]).is_none());

        let mut text = String::new();
        wikidot_collect_text_for_literal_scan(
            &[
                Element::Text(Cow::Borrowed("a")),
                list(vec![
                    ListItem::SubList {
                        element: Box::new(list(vec![item(vec![Element::Text(
                            Cow::Borrowed("x"),
                        )])])),
                    },
                    item(vec![Element::Text(Cow::Borrowed("b"))]),
                ]),
            ],
            &mut text,
        );
        assert_eq!(text, "ab");

        let mut elements = vec![list(vec![ListItem::SubList {
            element: Box::new(list(vec![])),
        }])];
        assert!(
            wikidot_div_try_hoist_trailing_literal_close_lists(
                &mut elements,
                &AttributeMap::new(),
                false
            )
            .is_none()
        );
        let mut elements = vec![list(vec![item(vec![Element::Text(Cow::Borrowed(
            "[[/div]]",
        ))])])];
        assert!(
            wikidot_div_try_hoist_trailing_literal_close_lists(
                &mut elements,
                &AttributeMap::new(),
                false
            )
            .is_none()
        );
    }

    #[test]
    fn footnote_and_normalization_helpers_cover_paragraph_wrapping() {
        let block = footnote_block();
        assert!(only_footnote_block(std::slice::from_ref(&block)).is_some());
        assert!(
            only_footnote_block(&[container(ContainerType::Paragraph, vec![block])])
                .is_some()
        );
        assert!(
            only_footnote_block(&[container(
                ContainerType::Paragraph,
                vec![Element::Text(Cow::Borrowed("x"))]
            )])
            .is_none()
        );
        assert!(only_footnote_block(&[]).is_none());

        let mut elements = vec![
            Element::Text(Cow::Borrowed("a")),
            Element::Text(Cow::Borrowed(" ")),
            Element::LineBreak,
            Element::Text(Cow::Borrowed(" ")),
            container(ContainerType::Note, vec![]),
        ];
        normalize_wikidot_div_elements(
            &mut elements,
            true,
            crate::tree::WikidotTrailingRawShape::Other,
            false,
            false,
        );
        assert!(elements.len() >= 3);

        let mut elements = vec![
            container(ContainerType::Div, vec![]),
            Element::LineBreak,
            Element::Text(Cow::Borrowed("[[div_]]x")),
        ];
        normalize_wikidot_div_elements(
            &mut elements,
            false,
            crate::tree::WikidotTrailingRawShape::Other,
            false,
            false,
        );
        assert!(matches!(elements[1], Element::Text(ref text) if text == "\n"));

        let mut elements =
            vec![container(ContainerType::Div, vec![]), Element::LineBreak];
        normalize_wikidot_div_elements(
            &mut elements,
            false,
            crate::tree::WikidotTrailingRawShape::Other,
            false,
            true,
        );
        assert_eq!(elements.len(), 2);
    }

    #[test]
    fn strip_swallowed_alias_orphan_closer_covers_raw_and_space_trimming() {
        let mut elements = vec![
            Element::Text(Cow::Borrowed("x")),
            Element::Raw(Cow::Borrowed("")),
            Element::Text(Cow::Borrowed("[[/a]]")),
        ];
        strip_swallowed_alias_orphan_closer(&mut elements, "[[/a]]", false);
        assert_eq!(elements.len(), 1);

        let mut elements = vec![
            Element::Text(Cow::Borrowed("x  ")),
            Element::LineBreak,
            Element::Text(Cow::Borrowed("[[/a]]")),
        ];
        strip_swallowed_alias_orphan_closer(&mut elements, "[[/a]]", false);
        assert!(matches!(
            elements.first(),
            Some(Element::Text(text)) if text == "x"
        ));

        let mut elements = vec![Element::Text(Cow::Borrowed("a[[/a]]b"))];
        strip_swallowed_alias_orphan_closer(&mut elements, "[[/a]]", false);
        assert_eq!(elements.len(), 2);

        let mut elements = vec![Element::Text(Cow::Borrowed("[[/a]]"))];
        strip_swallowed_alias_orphan_closer(&mut elements, "[[/a]]", false);
        assert!(elements.is_empty());
    }

    #[test]
    fn enclosing_anchor_and_span_helpers_cover_quote_and_bracket_edges() {
        assert!(wikidot_enclosing_unscored_anchor_before_scored_div("[[/a", 4).is_none());
        assert!(
            wikidot_enclosing_unscored_anchor_before_scored_div("[[a]]x", 2).is_none()
        );
        assert!(
            wikidot_enclosing_unscored_anchor_before_scored_div("x[[a]]\n[[div_]]", 6)
                .is_none()
        );
        let uppercase = "[[A href=\"x\"]]\n[[div_]]";
        let attrs = wikidot_enclosing_unscored_anchor_before_scored_div(
            uppercase,
            uppercase.find("[[div_]]").expect("div opener"),
        );
        assert!(attrs.is_some());
        let unterminated_double = "[[a href=\"x]]\n[[div_]]";
        assert!(
            wikidot_enclosing_unscored_anchor_before_scored_div(
                unterminated_double,
                unterminated_double.find("[[div_]]").expect("div opener")
            )
            .is_none()
        );
        let unterminated_single = "[[a href='x]]\n[[div_]]";
        assert!(
            wikidot_enclosing_unscored_anchor_before_scored_div(
                unterminated_single,
                unterminated_single.find("[[div_]]").expect("div opener")
            )
            .is_none()
        );
        let single = "[[a href='x']]\n[[div_]]";
        assert!(
            wikidot_enclosing_unscored_anchor_before_scored_div(
                single,
                single.find("[[div_]]").expect("div opener")
            )
            .is_some()
        );
        let empty_key = "[[a =\"x\"]]\n[[div_]]";
        assert!(
            wikidot_enclosing_unscored_anchor_before_scored_div(
                empty_key,
                empty_key.find("[[div_]]").expect("div opener")
            )
            .is_none()
        );

        assert!(!wikidot_enclosing_span_has_id("[[/span", 7));
        let span_underscore = "[[span_ id=\"x\"]]x";
        assert!(wikidot_enclosing_span_has_id(
            span_underscore,
            span_underscore.len()
        ));
        let span_plain = "[[span id=\"x\"]]x";
        assert!(!wikidot_enclosing_span_has_id(span_plain, 5));
        assert!(wikidot_enclosing_span_has_id(span_plain, span_plain.len()));
        let span_no_id = "[[span class=\"x\"]]x";
        assert!(!wikidot_enclosing_span_has_id(span_no_id, span_no_id.len()));
    }

    #[test]
    fn pop_and_hoist_anchor_space_helpers_cover_edge_elements() {
        let mut elements = vec![
            Element::Text(Cow::Borrowed("  ")),
            Element::Text(Cow::Borrowed("\n")),
        ];
        assert!(wikidot_pop_trailing_hws_past_nl(&mut elements).is_none());
        assert!(
            elements
                .iter()
                .any(|element| matches!(element, Element::Text(t) if t == "  "))
        );

        let mut elements = vec![
            Element::Partial(PartialElement::InlineAnchorOpen(AttributeMap::new(), None)),
            Element::Text(Cow::Borrowed("x")),
        ];
        wikidot_hoist_scored_div_outer_anchor_space(&mut elements, AttributeMap::new());
        assert_eq!(elements.len(), 2);

        let mut elements = vec![
            Element::Text(Cow::Borrowed("x ")),
            Element::Text(Cow::Borrowed("\n")),
            Element::Partial(PartialElement::InlineAnchorOpen(AttributeMap::new(), None)),
        ];
        wikidot_hoist_scored_div_outer_anchor_space(&mut elements, AttributeMap::new());
        assert!(elements.len() >= 3);
    }

    #[test]
    fn div_parser_helpers_cover_input_end_and_invalid_ranges() {
        let (tokenization, page_info, settings) = parser_for("abc");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!wikidot_div_head_recovers_as_plain_fallback(&parser, 5));
        while parser.current().token != Token::InputEnd {
            parser.step().expect("advance to input end");
        }
        assert!(!wikidot_div_block_follows_break(&parser));

        let (tokenization, page_info, settings) = parser_for("\n  [[div]]\nx\n[[/div]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("line break");
        assert!(wikidot_div_block_follows_break(&parser));

        let (tokenization, page_info, settings) = parser_for("[[div]]\nx\n[[/div]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::InputEnd {
            parser.step().expect("advance to input end");
        }
        assert!(!wikidot_div_body_has_deeper_quote_line(&parser, 0, 0));

        assert!(!wikidot_div_head_has_unquoted_raw("abc", 5, 2));
        assert!(wikidot_div_head_has_unquoted_raw("a @@x@@", 0, 7));
        assert!(!wikidot_div_head_has_unquoted_raw("a \"@@x@@\"", 0, 9));
        assert!(!wikidot_div_head_has_unquoted_raw("a [!-- @@ --]", 0, 13));
        assert!(!wikidot_div_head_has_unquoted_raw("a [!-- open", 0, 11));

        let table = Element::Table(Box::new(Table {
            table_type: TableType::Simple,
            attributes: AttributeMap::new(),
            rows: Vec::new(),
        }));
        assert!(!wikidot_scored_div_ends_with_pipe_row(
            "abc",
            10,
            2,
            std::slice::from_ref(&table)
        ));
        assert!(!wikidot_preceded_by_backslash_continued_deflist("abc", 10));
        let deflist = ": k : v\\\n[[div]]";
        assert!(wikidot_preceded_by_backslash_continued_deflist(
            deflist,
            deflist.find("[[div]]").expect("div opener")
        ));
    }

    #[test]
    fn div_body_end_ahead_finds_closer_inside_multiline_raw_run() {
        // `has_body_end_block` skips over a raw run whose continuation
        // line starts with `@@`, jumping past the `[[/div]]` inside it,
        // so it reports no body end for this source. The body-end-ahead
        // scan only skips same-line raw segments, so it steps through
        // the run and finds the closer itself.
        let (tokenization, page_info, settings) =
            parser_for("[[div]]\n@@ [[/div]]\n@@ rest @@");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(wikidot_div_body_end_ahead(&parser, &BLOCK_DIV));
    }

    #[test]
    fn div_parser_helpers_cover_list_line_heads_and_iftags_scan() {
        let (tokenization, page_info, settings) = parser_for(" \n[[div]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::Whitespace {
            parser.step().expect("advance to whitespace");
        }
        assert!(
            consume_wikidot_list_line_div_head(&mut parser, true)
                .expect("list head consume")
                .is_none()
        );

        let (tokenization, page_info, settings) = parser_for(" \n\n[[div]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::Whitespace {
            parser.step().expect("advance to whitespace");
        }
        assert!(
            consume_wikidot_list_line_div_head(&mut parser, true)
                .expect("list head consume")
                .is_none()
        );

        let (tokenization, page_info, settings) =
            parser_for("[[iftags +missing]]body[[/iftags]]");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!wikidot_div_body_end_ahead(&parser, &BLOCK_DIV));

        let (tokenization, page_info, settings) = parser_for("[!-- unclosed");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftComment
            && parser.current().token != Token::InputEnd
        {
            parser.step().expect("advance to comment");
        }
        skip_wikidot_scored_div_leading_comments(&mut parser);
    }

    #[test]
    fn div_parse_covers_literal_scored_and_crossed_shapes() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[div]]\n[[div]]\n[[/div]]\n[[/div]]",
            "[[div class=\"x\"]] tail [[/div]]",
            "[[div class=\"x\"]]\n[[footnote]]f[[/footnote]]\n[[/div]]",
            "[[div]]\n[[footnote]]f[[/footnote]]\n[[/div]]",
            "[[span]]\n[[div]]\n@@@@\n[[/div]]\n[[/span]]",
            "[[div_]]\na\n* l\n[[/div]]\n* next",
            "[[div_]]\nx\n||a||b||\n[[/div]]",
            "[[div_]]\nx\n||a||b||\n[[/div]]]",
            "[[div_]]\n[[ul]][[li]]0[[/li]][[li]]text\n|| h ||\n|| second ||\n[[/li]][[/ul]]\n[[/div]]",
            "[[div_]]\n[[ul]][[li]]0[[/li]][[li]]text\n|| h ||\n|| second ||[[/li]][[/ul]]\n[[/div]]",
            "[[div_]]\n[[note]]\n* l\n[[/note]]\n[[/div]]",
            "[[div_]]\na\n[[=]]\nm\n[[/=]]\n[[/div]]",
            "[[div_]]\n[[gallery]]\n[[/div]]",
            "[[div_]]\n[[ul]][[li class=\"folded\"]][[div class=\"colmod-link-top\"]]\n[[/div]][[/div]]\n||~ Anomaly Class ||\n|| Astaroth ||\n[[/li]][[/ul]]\n[[/div]]",
            "[[div_]]\n[[ul]][[li class=\"folded\"]][[ul]]_[[/ul]][[div class=\"colmod-link-top\"]]\n[[/div]][[/div]]\n[[=]]\ninside\n[[/li]][[/=]]\n[[/li]][[/ul]]\n[[/div]]",
            "> [[div_]]\n> in div\n> [[/div]]\n> [[ul_]]\n> [[li]]l1[[/li]]\n> [[/ul]]",
            "[[div_]]\nin div\n[[/div]]\n[[ul_]]\n[[li]]l1[[/li]]\n[[/ul]]",
            "[[div]]\n> quoted line [[/div]]\nafter text",
            "> [[div]]\n> hello\n> [[/div]]\n> world",
            ": term : [[div]]x[[/div]]",
            "[[div]]\n[[a_ href=\"#x\"]]body[[/a]]\n[[/div]]",
            "[[div_]]\n[[a href=\"#x\"]]body[[/a]]\n[[/div]]",
            "[[div]]\n@@@\n[[/div]]",
            "[[span]]\n[[div_]]x[[/div]]\n[[/span]]",
            "[[div_]]\nx\n||a||b||\n[[/div]]]",
            "[[div_]]\na\n* l\n[[/div]]\n# next",
            "> [[div_]]\n> [[a_ href=\"#x\"]]x[[/a]]\n> [[/div]]",
            "[[div_]]\n[[a_ href=\"#x\"]]x[[/a]]\n[[/div]]",
            ": term : [[div]]x[[/div]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (_tree, _errors) = crate::parse(&tokenization, &info, &settings).into();
        }
        let modern = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        for source in [
            "[[div]]\nbody\n[[/div]]",
            "[[div]]\nbody",
            "[[div_]]\nbody\n[[/div]]",
            "[[div_]]\n[[ul]][[li]]a[[/li]][[/ul]]\n[[/div]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (_tree, _errors) = crate::parse(&tokenization, &info, &modern).into();
        }
    }

    #[test]
    fn div_remaining_helper_branches_cover_heads_recovery_and_comments() {
        assert!(!wikidot_line_head_resolves_to_div(
            "\u{5b}\u{5b}[!--c--]div"
        ));
        assert!(!wikidot_line_head_resolves_to_div(
            "\u{5b}\u{5b}[!--c--]\u{5b}\u{5b}iftags x"
        ));
        assert_eq!(
            wikidot_literal_list_item_close_name("\u{5b}\u{5b}/]]"),
            None
        );

        let (tokenization, page_info, settings) = parser_for("\u{5b}\u{5b}div]]x");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::RightBlock {
            parser.step().expect("advance to right block");
        }
        parser.set_head_had_segment(true);
        let mut arguments = Arguments::new();
        let result = try_recover_wikidot_div_literal(
            &mut parser,
            &mut arguments,
            DivLiteralRecoveryContext {
                owner_start: 0,
                body_start: BlockBodyStart::Inline,
                flag_score: false,
                follows_inline_structural_close: false,
                inline_surplus: false,
            },
        );
        assert!(matches!(result, Ok(None)));

        for source in [
            "[!-- unclosed",
            "[!--x--]",
            "[!--x--]\n",
            "[!--x--] \n",
            "[!--x--]\ntext",
            "[!--x--] [!--y--]\n",
        ] {
            let (tokenization, page_info, settings) = parser_for(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token != Token::LeftComment
                && parser.current().token != Token::InputEnd
            {
                parser.step().expect("advance to comment");
            }
            skip_wikidot_scored_div_leading_comments(&mut parser);
        }

        assert!(!wikidot_enclosing_span_has_id("\u{5b}\u{5b}span]]x", 3));
        assert!(wikidot_enclosing_span_has_id("\u{5b}\u{5b}span id=x]]", 13));
        assert!(!wikidot_enclosing_span_has_id("\u{5b}\u{5b}span id=x", 6));
        assert!(
            wikidot_enclosing_unscored_anchor_before_scored_div("\u{5b}\u{5b}a]]x", 3)
                .is_none()
        );
        let anchor_div = "\u{5b}\u{5b}a href=\"x\"]]\n\u{5b}\u{5b}div_]]";
        assert!(
            wikidot_enclosing_unscored_anchor_before_scored_div(
                anchor_div,
                anchor_div.find("\u{5b}\u{5b}div_]]").expect("div opener")
            )
            .is_some()
        );
        assert!(
            wikidot_enclosing_unscored_anchor_before_scored_div(
                "\u{5b}\u{5b}a href=\"x\"]]x",
                4
            )
            .is_none()
        );
    }

    #[test]
    fn div_parse_covers_cache_footnote_fused_and_finalize_branches() {
        let info = PageInfo::dummy();
        let modern = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let source = "\u{5b}\u{5b}div]]x";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &info, &modern);
        while parser.current().token != Token::LeftBlock {
            parser.step().expect("advance to left block");
        }
        let snapshot = parser.clone();
        let first =
            crate::parsing::rule::impls::block::RULE_BLOCK.try_consume(&mut parser);
        parser.update(&snapshot);
        let second =
            crate::parsing::rule::impls::block::RULE_BLOCK.try_consume(&mut parser);
        assert!(first.is_err());
        assert!(second.is_err());

        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let sources = [
            "\u{5b}\u{5b}div x]]\u{5b}\u{5b}footnote]]\n \u{5b}\u{5b}/footnote]]",
            "\u{5b}\u{5b}span]]\n\u{5b}\u{5b}div]]\n@@@@\n\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/span]]",
            "\u{5b}\u{5b}span_]]\n\u{5b}\u{5b}div]]\n@@@@\n\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/span]]",
            ": k : v\\\n\u{5b}\u{5b}div]]x\u{5b}\u{5b}/div]]",
            ": k : v\\\n\u{5b}\u{5b}div]]\nx\n\u{5b}\u{5b}/div]]",
            ": k : v\\\n\u{5b}\u{5b}div]]x\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}div]]y\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div_]]\na\n* l\n\u{5b}\u{5b}/div]]\n# next",
            "\u{5b}\u{5b}div_]]\na\n: k : v\n\u{5b}\u{5b}/div]]\n* next",
            "\u{5b}\u{5b}div_]]\na\n* l\n\u{5b}\u{5b}/div]]\n* next",
            "\u{5b}\u{5b}div_]]\na\n# l\n\u{5b}\u{5b}/div]]\n# next",
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}div]]\n\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div_]]\nx\n||a||b||\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div_]]\nx\n||a||b||\n\u{5b}\u{5b}/div]]]",
            "> \u{5b}\u{5b}div_]]\n> \u{5b}\u{5b}a_ href=\"#x\"]]x\u{5b}\u{5b}/a]]\n> \u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}ul]]\u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div_]]\n\u{5b}\u{5b}ul]]\u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div_]]\n\u{5b}\u{5b}ol]]\u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ol]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div_]]\n\u{5b}\u{5b}ul]]\u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/div]]]",
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}a_ href=\"#x\"]]x\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}a href=\"#x\"]]x\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div class=\"x\"]] tail \u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}collapsible show=\"a\" hide=\"b\"]]\nx\n\u{5b}\u{5b}/collapsible]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}collapsible show=\"a\" hide=\"b\"]]\nx\n\u{5b}\u{5b}/collapsible]]\n* \u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div]]\n* \u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}ul]]\n* \u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}ul]]\n* \u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/ul]]",
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}ul_]]\u{5b}\u{5b}li]]item\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}ul_]]\u{5b}\u{5b}li]]item\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}ul_]]\u{5b}\u{5b}li]]item\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}ul_]]\u{5b}\u{5b}li]]x\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]",
            "\u{5b}\u{5b}span id=\"x\"]]\n\u{5b}\u{5b}div]]\nx\n\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/span]]",
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}span id=\"x\"]]\n\u{5b}\u{5b}div]]x\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/span]]\n\u{5b}\u{5b}/div]]",
        ];
        for source in sources {
            let tokenization = crate::tokenize(source);
            let (_tree, _errors) = crate::parse(&tokenization, &info, &settings).into();
        }
    }

    #[test]
    fn scored_div_normalization_and_comment_helpers_cover_edges() {
        let mut elements = vec![
            container(ContainerType::Blockquote, vec![]),
            container(
                ContainerType::Paragraph,
                vec![
                    Element::Text(Cow::Borrowed("a")),
                    Element::Text(Cow::Borrowed("b")),
                ],
            ),
        ];
        unwrap_wikidot_scored_div_paragraph_after_blockquote(&mut elements);
        assert_eq!(elements.len(), 3);
        assert!(matches!(
            &elements[1],
            Element::Text(text) if text == "a"
        ));

        let source = "  [!-- c --] \n|| a ||";
        let (tokenization, page_info, settings) = parser_for(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftComment {
            parser.step().expect("comment token");
        }
        skip_wikidot_scored_div_leading_comments(&mut parser);

        let source = "[!--\n\u{5b}\u{5b}/div]]\n--]";
        let (tokenization, page_info, settings) = parser_for(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftComment {
            parser.step().expect("comment token");
        }
        parser.set_discarding_hidden_body(true);
        parser.push_hidden_body_boundary(&["div"], true);
        skip_wikidot_scored_div_leading_comments(&mut parser);
        parser.pop_hidden_body_boundary();
        parser.set_discarding_hidden_body(false);

        let source = "  [!-- c --] \n|| a ||";
        let (tokenization, page_info, settings) = parser_for(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::Whitespace {
            parser.step().expect("advance to whitespace");
        }
        assert!(
            scan_wikidot_div_paired_scored_alias_head(
                &parser,
                BlockBodyStart::NextPhysicalLine,
            )
            .is_none()
        );

        for source in [
            "  \n",
            "  [[",
            "\n[!--c--]\n[[span_]]x[[/span]]",
            "  [[span_]]x",
        ] {
            let (tokenization, page_info, settings) = parser_for(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            parser.step().expect("first source token");
            assert!(
                scan_wikidot_div_paired_scored_alias_head(
                    &parser,
                    BlockBodyStart::NextPhysicalLine,
                )
                .is_none(),
                "{source}"
            );
        }
    }

    #[test]
    fn finalize_div_output_covers_crossed_list_tail() {
        let source = "[[div]]\n[[ul_]][[li]]item\n[[/div]]\ntail[[/li]]\n[[/ul]]";
        let (tokenization, page_info, settings) = parser_for(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let closer_start = source.find("[[/div]]").expect("div closer");
        let closer_end = closer_start + "[[/div]]".len();
        while parser.current().span_start() < closer_end {
            parser.step().expect("advance past div closer");
        }
        let result = finalize_wikidot_div_output(
            &mut parser,
            0,
            source.find("[[ul_]]").expect("list opener"),
            closer_start,
            false,
            AttributeMap::new(),
            vec![Element::Text(Cow::Borrowed("item"))],
            None,
            Vec::new(),
            Vec::new(),
        )
        .expect("crossed list finalize");
        assert!(matches!(
            result.item,
            Elements::Multiple(ref items)
                if matches!(
                    items.first(),
                    Some(Element::Container(container))
                        if container.ctype() == ContainerType::Div
                ) && items.iter().any(|element| {
                    matches!(element, Element::Text(text) if text == "tail")
                })
        ));
    }

    #[test]
    fn finalize_div_output_covers_fused_pipe_deflist_and_sentinel_tails() {
        let source = "\u{5b}\u{5b}div_]]\n||a||\n\u{5b}\u{5b}/div]]]";
        let (tokenization, page_info, settings) = parser_for(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::InputEnd {
            parser.step().expect("advance to input end");
        }
        let table = Element::Table(Box::new(Table {
            table_type: TableType::Simple,
            attributes: AttributeMap::new(),
            rows: Vec::new(),
        }));
        let result = finalize_wikidot_div_output(
            &mut parser,
            0,
            source.find("||a||").expect("pipe row"),
            source.find("\u{5b}\u{5b}/div]]]").expect("closer"),
            true,
            AttributeMap::new(),
            vec![table],
            None,
            Vec::new(),
            Vec::new(),
        )
        .expect("fused pipe finalize");
        assert!(matches!(
            result.item,
            Elements::Multiple(ref items)
                if items.iter().any(|element| matches!(element, Element::Text(text) if text == "]"))
        ));

        let source = ": a : b\\\n\u{5b}\u{5b}div]]\nx\n\u{5b}\u{5b}/div]]\n";
        let (tokenization, page_info, settings) = parser_for(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::InputEnd {
            parser.step().expect("advance to input end");
        }
        let result = finalize_wikidot_div_output(
            &mut parser,
            source.find("\u{5b}\u{5b}div]]").expect("opener"),
            source.find('x').expect("body"),
            source.find("\u{5b}\u{5b}/div]]").expect("closer"),
            false,
            AttributeMap::new(),
            vec![Element::Text(Cow::Borrowed("x"))],
            None,
            vec![Element::Text(Cow::Borrowed("tail"))],
            Vec::new(),
        )
        .expect("deflist finalize");
        assert!(!result.paragraph_safe);
        assert!(matches!(
            result.item,
            Elements::Multiple(ref items)
                if matches!(
                    items.as_slice(),
                    [Element::Text(a), Element::Text(b)] if a == "x" && b == "tail"
                )
        ));
        let single_result = finalize_wikidot_div_output(
            &mut parser,
            source.find("\u{5b}\u{5b}div]]").expect("opener"),
            source.find('x').expect("body"),
            source.find("\u{5b}\u{5b}/div]]").expect("closer"),
            false,
            AttributeMap::new(),
            vec![Element::Text(Cow::Borrowed("x"))],
            None,
            Vec::new(),
            Vec::new(),
        )
        .expect("single deflist finalize");
        assert!(!single_result.paragraph_safe);
        assert!(matches!(
            single_result.item,
            Elements::Multiple(ref items)
                if matches!(items.as_slice(), [Element::Text(a)] if a == "x")
        ));

        let source = "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}/div]]][!--ftml-crossed-ol-tail--]";
        let (tokenization, page_info, settings) = parser_for(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftComment {
            parser.step().expect("advance to sentinel");
        }
        let result = finalize_wikidot_div_output(
            &mut parser,
            source.find("\u{5b}\u{5b}div]]").expect("opener"),
            8,
            source.find("\u{5b}\u{5b}/div]]]").expect("closer"),
            false,
            AttributeMap::new(),
            vec![Element::Text(Cow::Borrowed("x"))],
            Some(vec![Element::Text(Cow::Borrowed("h"))]),
            Vec::new(),
            Vec::new(),
        )
        .expect("ol tail sentinel finalize");
        assert!(matches!(
            result.item,
            Elements::Multiple(ref items)
                if items.iter().any(|element| matches!(element, Element::Text(text) if text == "h"))
                    && items.iter().any(|element| matches!(element, Element::Text(text) if text == "]"))
        ));

        let source = "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}ul_]]\u{5b}\u{5b}li]]\u{5b}\u{5b}div]]d1\u{5b}\u{5b}/div]]\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/div]][!--ftml-crossed-list-break--]\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]";
        let (tokenization, page_info, settings) = parser_for(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftComment {
            parser.step().expect("advance to sentinel");
        }
        let result = finalize_wikidot_div_output(
            &mut parser,
            source.find("\u{5b}\u{5b}div]]").expect("opener"),
            source.find("\u{5b}\u{5b}ul_]]").expect("body"),
            source.rfind("\u{5b}\u{5b}/div]]").expect("closer"),
            false,
            AttributeMap::new(),
            vec![Element::Text(Cow::Borrowed("x"))],
            None,
            Vec::new(),
            Vec::new(),
        )
        .expect("nested list tail finalize");
        assert!(matches!(
            result.item,
            Elements::Multiple(ref items)
                if items.iter().any(|element| matches!(element, Element::Text(text) if text == "\u{5b}\u{5b}/li]]"))
        ));

        let source =
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}/div]]][!--ftml-crossed-list-break--]";
        let (tokenization, page_info, settings) = parser_for(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftComment {
            parser.step().expect("advance to sentinel");
        }
        let result = finalize_wikidot_div_output(
            &mut parser,
            source.find("\u{5b}\u{5b}div]]").expect("opener"),
            8,
            source.find("\u{5b}\u{5b}/div]]]").expect("closer"),
            false,
            AttributeMap::new(),
            vec![Element::Text(Cow::Borrowed("x"))],
            Some(vec![Element::Text(Cow::Borrowed("h"))]),
            Vec::new(),
            Vec::new(),
        )
        .expect("list break sentinel finalize");
        assert!(matches!(
            result.item,
            Elements::Multiple(ref items)
                if items.iter().any(|element| matches!(element, Element::Text(text) if text == "h"))
                    && items.iter().any(|element| matches!(element, Element::Text(text) if text == "]"))
        ));

        let source = "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}ul_]]\u{5b}\u{5b}li]]x\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/div]][!--ftml-crossed-list-break--]tail\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]";
        let (tokenization, page_info, settings) = parser_for(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftComment {
            parser.step().expect("advance to sentinel");
        }
        let result = finalize_wikidot_div_output(
            &mut parser,
            source.find("\u{5b}\u{5b}div]]").expect("opener"),
            source.find("\u{5b}\u{5b}ul_]]").expect("body"),
            source.rfind("\u{5b}\u{5b}/div]]").expect("closer"),
            false,
            AttributeMap::new(),
            vec![Element::Text(Cow::Borrowed("x"))],
            None,
            Vec::new(),
            Vec::new(),
        )
        .expect("scored list tail finalize");
        assert!(matches!(
            result.item,
            Elements::Multiple(ref items)
                if items.iter().any(|element| matches!(element, Element::Text(text) if text.contains("tail")))
        ));

        let source = "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}/div]]]";
        let (tokenization, page_info, settings) = parser_for(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::InputEnd {
            parser.step().expect("advance to input end");
        }
        let result = finalize_wikidot_div_output(
            &mut parser,
            source.find("\u{5b}\u{5b}div]]").expect("opener"),
            8,
            source.find("\u{5b}\u{5b}/div]]]").expect("closer"),
            false,
            AttributeMap::new(),
            vec![Element::Text(Cow::Borrowed("x"))],
            Some(vec![Element::Text(Cow::Borrowed("h"))]),
            Vec::new(),
            Vec::new(),
        )
        .expect("fused hoisted finalize");
        assert!(matches!(
            result.item,
            Elements::Multiple(ref items)
                if items.iter().any(|element| matches!(element, Element::Text(text) if text == "h"))
                    && items.iter().any(|element| matches!(element, Element::Text(text) if text == "]"))
        ));

        let source = "\u{5b}\u{5b}div_]]\n\u{5b}\u{5b}/div]]\n* b";
        let bullet = source.find("* b").expect("bullet");
        let (tokenization, page_info, settings) = parser_for(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while !(parser.current().token == Token::LineBreak
            && parser
                .look_ahead(0)
                .is_some_and(|token| token.span_start() == bullet))
        {
            parser.step().expect("advance to list break");
        }
        let generic = Element::List {
            ltype: ListType::Generic,
            items: Box::new(Vec::new()),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let result = finalize_wikidot_div_output(
            &mut parser,
            source.find("\u{5b}\u{5b}div_]]").expect("opener"),
            source.find("\u{5b}\u{5b}/div]]").expect("closer"),
            source.find("\u{5b}\u{5b}/div]]").expect("closer") + 8,
            true,
            AttributeMap::new(),
            vec![generic],
            None,
            Vec::new(),
            Vec::new(),
        )
        .expect("generic list finalize");
        assert!(matches!(
            result.item,
            Elements::Single(Element::Container(ref container))
                if container.ctype() == ContainerType::Div
                    && matches!(
                        container.elements(),
                        [Element::List { ltype: ListType::Generic, .. }]
                    )
        ));
    }

    #[test]
    fn enclosing_anchor_rejects_invalid_head_shapes() {
        assert!(
            wikidot_enclosing_unscored_anchor_before_scored_div(
                "\u{5b}\u{5b}a!\u{5b}\u{5b}\n\u{5b}\u{5b}div_]]",
                12,
            )
            .is_none()
        );
        assert!(
            wikidot_enclosing_unscored_anchor_before_scored_div("\u{5b}\u{5b}a", 3,)
                .is_none()
        );
    }

    #[test]
    fn modern_div_failure_cache_returns_end_of_input() {
        let info = PageInfo::dummy();
        let modern = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        for source in [
            "\u{5b}\u{5b}div]]x",
            "\u{5b}\u{5b}div]]\nbody",
            "\u{5b}\u{5b}div]]\nbody\n\u{5b}\u{5b}/div",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &info, &modern);
            while parser.current().token != Token::LeftBlock {
                parser.step().expect("advance to left block");
            }
            let opener_start = parser.current().span_start();
            let snapshot = parser.clone();
            let first =
                crate::parsing::rule::impls::block::RULE_BLOCK.try_consume(&mut parser);
            let first = first.expect_err("unclosed div should fail");
            assert_eq!(first.kind(), crate::parsing::ParseErrorKind::EndOfInput);
            assert_eq!(
                parser.block_end_scan_outcome((
                    WIKIJUMP_DIV_FAILURE_CACHE,
                    opener_start,
                    false,
                )),
                Some(false)
            );
            parser.update(&snapshot);
            let second =
                crate::parsing::rule::impls::block::RULE_BLOCK.try_consume(&mut parser);
            assert!(second.is_err());
        }

        let source = "\u{5b}\u{5b}div]]x";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &info, &modern);
        while parser.current().token != Token::LeftBlock {
            parser.step().expect("advance to left block");
        }
        let opener_start = parser.current().span_start();
        parser.cache_block_end_scan_outcomes(
            WIKIJUMP_DIV_FAILURE_CACHE,
            &[(opener_start, false)],
            false,
        );
        let error = crate::parsing::rule::impls::block::RULE_BLOCK
            .try_consume(&mut parser)
            .expect_err("cached failure should return end of input");
        assert_eq!(error.kind(), crate::parsing::ParseErrorKind::EndOfInput);
    }

    #[test]
    fn self_contained_flat_div_helpers_cover_closer_and_footnote_edges() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for (source, expect_some) in [
            ("|| \u{5b}\u{5b}div_]]\na\n\u{5b}\u{5b}/div]] ||", true),
            (
                "|| \u{5b}\u{5b}div_]]\n\u{5b}\u{5b}footnoteblock]]\n\u{5b}\u{5b}/div]] ||",
                true,
            ),
            ("|| \u{5b}\u{5b}div_]]\na\n\u{5b}\u{5b}/div_]] ||", false),
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &info, &settings);
            while parser.current().token != Token::LeftBlock {
                parser.step().expect("advance to head");
            }
            let opener_start = parser.current().span_start();
            let pair = parser
                .wikidot_block_pair_at_head_byte(opener_start)
                .expect("scored pair");
            if !expect_some {
                assert_eq!(
                    pair.closer_byte,
                    source.find("\u{5b}\u{5b}/div_]]").expect("scored closer"),
                );
            }
            let body_start = source.find('\n').expect("body newline") + 1;
            parser.set_in_wikidot_simple_table_cell(true);
            while parser.current().span_start() < body_start {
                parser.step().expect("advance to body");
            }
            let mut arguments = Arguments::new();
            let parsed = try_parse_self_contained_wikidot_scored_flat_div(
                &mut parser,
                opener_start,
                BlockBodyStart::NextPhysicalLine,
                pair,
                &mut arguments,
            )
            .expect("scored flat helper");
            assert_eq!(parsed.is_some(), expect_some, "{source}");
            if source.contains("footnoteblock") {
                assert!(matches!(
                    parsed.map(|success| success.item),
                    Some(Elements::Single(Element::FootnoteBlock { .. }))
                ));
            }
        }

        let source = "|| \u{5b}\u{5b}div_]]\n\u{5b}\u{5b}note]]x\u{5b}\u{5b}/note]]\n\u{5b}\u{5b}/div]] ||";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new_with_recursion_limit_and_user_info(
            &tokenization,
            &info,
            &settings,
            0,
            &crate::render::SHARED_HANDLE,
        );
        while parser.current().token != Token::LeftBlock {
            parser.step().expect("advance to head");
        }
        let opener_start = parser.current().span_start();
        let pair = parser
            .wikidot_block_pair_at_head_byte(opener_start)
            .expect("scored pair");
        let body_start = source.find('\n').expect("body newline") + 1;
        parser.set_in_wikidot_simple_table_cell(true);
        while parser.current().span_start() < body_start {
            parser.step().expect("advance to body");
        }
        let mut arguments = Arguments::new();
        assert!(
            try_parse_self_contained_wikidot_scored_flat_div(
                &mut parser,
                opener_start,
                BlockBodyStart::NextPhysicalLine,
                pair,
                &mut arguments,
            )
            .expect("scored flat helper")
            .is_none()
        );

        for (source, expect_some) in [
            (
                "\u{5b}\u{5b}div]]\npara\n\u{5b}\u{5b}a_ href=\"#x\"]]x\u{5b}\u{5b}/a]]\n+ Head\n\u{5b}\u{5b}/div_]]",
                false,
            ),
            (
                "\u{5b}\u{5b}div]]\n+ Head\n\u{5b}\u{5b}a_ href=\"#x\"]]x\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}/div]]\n",
                true,
            ),
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &info, &settings);
            while parser.current().token != Token::LeftBlock {
                parser.step().expect("advance to head");
            }
            let opener_start = parser.current().span_start();
            let pair = parser
                .wikidot_block_pair_at_head_byte(opener_start)
                .expect("unscored pair");
            if !expect_some {
                assert_eq!(
                    pair.closer_byte,
                    source.find("\u{5b}\u{5b}/div_]]").expect("unscored closer"),
                );
            }
            let body_start = source.find('\n').expect("body newline") + 1;
            while parser.current().span_start() < body_start {
                parser.step().expect("advance to body");
            }
            let mut arguments = Arguments::new();
            let parsed = try_parse_self_contained_wikidot_unscored_flat_div(
                &mut parser,
                opener_start,
                BlockBodyStart::NextPhysicalLine,
                pair,
                &mut arguments,
            )
            .expect("unscored flat helper");
            assert_eq!(parsed.is_some(), expect_some, "{source}");
        }

        let source = "\u{5b}\u{5b}div]]\n+ Head\n\u{5b}\u{5b}a_ href=\"#x\"]]x\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}note]]x\u{5b}\u{5b}/note]]\n\u{5b}\u{5b}/div]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new_with_recursion_limit_and_user_info(
            &tokenization,
            &info,
            &settings,
            0,
            &crate::render::SHARED_HANDLE,
        );
        while parser.current().token != Token::LeftBlock {
            parser.step().expect("advance to head");
        }
        let opener_start = parser.current().span_start();
        let pair = parser
            .wikidot_block_pair_at_head_byte(opener_start)
            .expect("unscored pair");
        let body_start = source.find('\n').expect("body newline") + 1;
        while parser.current().span_start() < body_start {
            parser.step().expect("advance to body");
        }
        let mut arguments = Arguments::new();
        assert!(
            try_parse_self_contained_wikidot_unscored_flat_div(
                &mut parser,
                opener_start,
                BlockBodyStart::NextPhysicalLine,
                pair,
                &mut arguments,
            )
            .expect("unscored flat helper")
            .is_none()
        );
    }

    #[test]
    fn div_parse_covers_alias_exhibit_crossed_and_table_shapes() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let sources = [
            "\u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]\n  \u{5b}\u{5b}div]]x\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]",
            "\u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]\n\u{5b}\u{5b}collapsible]]\nx\n\u{5b}\u{5b}/collapsible]]\n\u{5b}\u{5b}div]]x\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]",
            "\u{5b}\u{5b}div x]]\n\u{5b}\u{5b}footnote]]\n\u{5b}\u{5b}/footnote]]",
            "\u{5b}\u{5b}div class=\"x\"]]\n{{\u{5b}\u{5b}div class=\"y\"]]}}\n\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}collapsible show=\"S\" hide=\"H\"]]\n\u{5b}\u{5b}/collapsible]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div class=\"bq\"]]\nAAA {{\u{5b}\u{5b}div class=\"bq\"]]}} BBB {{\u{5b}\u{5b}/div]]}} CCC\n\u{5b}\u{5b}div class=\"n\"]]\nDDD\n\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}=]]\n\u{5b}\u{5b}div class=\"card\"]]\ncard title\n\u{5b}\u{5b}collapsible show=\"details\"]]\n\u{5b}\u{5b}/=]]\n\u{5b}\u{5b}div style=\"text-align: left\"]]body\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/collapsible]]\n\u{5b}\u{5b}/div]]\noutside",
            "{{\u{5b}\u{5b}div_ class=\"y\"]]}}\n\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}collapsible show=\"a\" hide=\"b\"]]\n\u{5b}\u{5b}div class=\"x\"]] tail \u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/=]]\n\u{5b}\u{5b}/collapsible]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div\u{5b}\u{5b}iftags -x]]x\u{5b}\u{5b}/iftags]]]]\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}div_]]\u{5b}\u{5b}/span]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}span]]\n> \u{5b}\u{5b}div]]\n@@@@\n\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/span]]",
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}ul]]\n* \u{5b}\u{5b}collapsible]]\n* x\n* \u{5b}\u{5b}/collapsible]]\n* y\n\u{5b}\u{5b}/ul]]\nx \u{5b}\u{5b}div]]\n* \u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/div]]",
            "|| \u{5b}\u{5b}div_]]\n\u{5b}\u{5b}footnoteblock]]\n\u{5b}\u{5b}/div]] ||",
            "|| \u{5b}\u{5b}div]]a\u{5b}\u{5b}a_ href=\"#x\"]]x\u{5b}\u{5b}/a]]\u{5b}\u{5b}/div]] ||",
            "> \u{5b}\u{5b}div_]]\n> \u{5b}\u{5b}a_ href=\"/u\"]]k\u{5b}\u{5b}/a]]\n> \u{5b}\u{5b}/div]]\n> \u{5b}\u{5b}a_ href=\"/u\"]]a\u{5b}\u{5b}/a]]",
            "\u{5b}\u{5b}div_]]\n* a\n\u{5b}\u{5b}/div]]\n* ",
            "\u{5b}\u{5b}div_]]\n||a||\n\u{5b}\u{5b}/div]]]",
            "\u{5b}\u{5b}div_ class=\"shell\"]]\n\u{5b}\u{5b}div class=\"in\"]]\n\u{5b}\u{5b}span_ class=\"in2\"]]\nmix\n\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/span]]\ntail\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div_ class=\"shell\"]]\n\u{5b}\u{5b}tabview]]\n\u{5b}\u{5b}tab cross]]\n\u{5b}\u{5b}div class=\"in\"]]\n\u{5b}\u{5b}span_ class=\"in2\"]]\nmix\n\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/span]]\n\u{5b}\u{5b}/tab]]\n\u{5b}\u{5b}/tabview]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div class=\"shell\"]]\n\u{5b}\u{5b}div class=\"in\"]]\n\u{5b}\u{5b}span_ class=\"in2\"]]\nmix\n\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/span]]\n\u{5b}\u{5b}/tab]]\ntail\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div_ class=\"shell\"]]\n\u{5b}\u{5b}div class=\"in\"]]\n\u{5b}\u{5b}a_ href=\"#x\"]]\nmix\n\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}/note]]\ntail\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div_ class=\"shell\"]]\n\u{5b}\u{5b}div class=\"in\"]]\n\u{5b}\u{5b}span_ class=\"in2\"]]\nmix\n\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/span]]\n\u{5b}\u{5b}/tab]]\nbody\n\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div class=\"l2\"]]\n\u{5b}\u{5b}a_ href=\"http://example.com/d\"]]\n@@@@ pre\n\u{5b}\u{5b}note]]\nbody\n\u{5b}\u{5b}/note]]\npost @@@@\n\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div class=\"l2\"]]\n\u{5b}\u{5b}a_ href=\"http://example.com/d\"]]\nbody\n\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div class=\"sw1\"]]\n\u{5b}\u{5b}a_ href=\"#s1\"]]\n\u{5b}\u{5b}image https://example.com/a.png]]\ntext before clear\n\u{5b}\u{5b}/a]]\n~~~~\n\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}div class=\"sw2\"]]\n\u{5b}\u{5b}a_ href=\"#s2\"]]\n\u{5b}\u{5b}image https://example.com/b.png]]\ntext before heading\n\u{5b}\u{5b}/a]]\n+ Heading After\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div class=\"sw3\"]]\n\u{5b}\u{5b}a_ href=\"#s3\"]]\n\u{5b}\u{5b}image https://example.com/c.png]]\n@@raw@@\n\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}code]]\nx = 1\n\u{5b}\u{5b}/code]]\n\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}div class=\"sw4\"]]\n\u{5b}\u{5b}a_ href=\"#s4\"]]\n\u{5b}\u{5b}image https://example.com/d.png]]\n@@raw2@@\n\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}math]]\ny = 2\n\u{5b}\u{5b}/math]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}ol_]]\u{5b}\u{5b}li]]\u{5b}\u{5b}table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]t1\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/table]]\u{5b}\u{5b}div]]d1\u{5b}\u{5b}/div]]\u{5b}\u{5b}/li]]\n\ntail1\u{5b}\u{5b}/ol]]\n\u{5b}\u{5b}/div]]\n\npara",
            "\u{5b}\u{5b}div_]]\n\u{5b}\u{5b}ul]]\u{5b}\u{5b}li]]\u{5b}\u{5b}div_]]d1\u{5b}\u{5b}/div]]\u{5b}\u{5b}/li]]\n\ntail1\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}ol_]]\u{5b}\u{5b}li]]\u{5b}\u{5b}div]]d1\u{5b}\u{5b}/div]]\u{5b}\u{5b}/li]]\u{5b}\u{5b}li]]i2\u{5b}\u{5b}/li]]\n\ntail1\u{5b}\u{5b}/ol]]\n\u{5b}\u{5b}/div]]\n\npara",
            "|| \u{5b}\u{5b}div_]]\na\n\u{5b}\u{5b}/div]] ||",
            "|| \u{5b}\u{5b}div_]]\n\u{5b}\u{5b}footnote]]f\u{5b}\u{5b}/footnote]]\n\u{5b}\u{5b}/div]] ||",
            "|| \u{5b}\u{5b}div]]a\u{5b}\u{5b}a_ href=\"#x\"]]x\u{5b}\u{5b}/a]]\u{5b}\u{5b}/div]] ||",
            "|| \u{5b}\u{5b}div]]a\u{5b}\u{5b}a_ href=\"#x\"]]x\u{5b}\u{5b}/a]]\u{5b}\u{5b}span]]\n\u{5b}\u{5b}/div]] ||",
            "\u{5b}\u{5b}div]]\npara\n\u{5b}\u{5b}a_ href=\"#x\"]]x\u{5b}\u{5b}/a]]\n+ Head\n\u{5b}\u{5b}/div_]]",
            "\u{5b}\u{5b}div_]]\npara\n+ Head\n\u{5b}\u{5b}/div_]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}=]]\n\u{5b}\u{5b}div class=\"card\"]]\ncard title\n\u{5b}\u{5b}collapsible show=\"details\"]]\n\u{5b}\u{5b}/=]]\n\u{5b}\u{5b}div style=\"text-align: left\"]]body\u{5b}\u{5b}/div]]\n\n\u{5b}\u{5b}/collapsible]]\n\u{5b}\u{5b}/div]]\noutside",
            "\u{5b}\u{5b}di\u{5b}\u{5b}iftags -zzz]]\u{5b}\u{5b}/iftags]]v]]x\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div class=x]]\n\u{5b}\u{5b}footnote]]\n\u{5b}\u{5b}/footnote]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div class=\"x\"]]\n\u{5b}\u{5b}a_ href=\"#x\"]]body\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}/div]]\u{5b}\u{5b}/span]]",
            "\u{5b}\u{5b}div class=\"x\"]]\n\u{5b}\u{5b}a_ href=\"#x\"]]body\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}/div]]\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div class=\"l2\"]]\n\u{5b}\u{5b}span_]]\n@@@@ pre\n\u{5b}\u{5b}note]]\nbody\n\u{5b}\u{5b}/note]]\npost @@@@\n\u{5b}\u{5b}/span]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}ul]]\n* \u{5b}\u{5b}collapsible]]\n* x\n* \u{5b}\u{5b}/collapsible]]\n* y\n\u{5b}\u{5b}/ul]]\nx \u{5b}\u{5b}span]]\n* \u{5b}\u{5b}/span]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}ul]]\n* \u{5b}\u{5b}collapsible]]\n* x\n* \u{5b}\u{5b}/collapsible]]\n* y\n\u{5b}\u{5b}/ul]]\nx \u{5b}\u{5b}foo]]\n* \u{5b}\u{5b}/foo]]\n\u{5b}\u{5b}/div]]",
        ];
        for raw in sources {
            let raw_tokenization = crate::tokenize(raw);
            let (_tree, _errors) =
                crate::parse(&raw_tokenization, &info, &settings).into();
            let mut source = raw.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (_tree, _errors) = crate::parse(&tokenization, &info, &settings).into();
        }
    }
    #[test]
    fn div_literal_recovery_covers_li_bare_after_block() {
        let source = "\u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]\n\u{5b}\u{5b}collapsible]]\nx\n\u{5b}\u{5b}/collapsible]]\n\u{5b}\u{5b}div]]x\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]";
        let (tokenization, page_info, settings) = parser_for(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let owner_start = source.find("\u{5b}\u{5b}div]]x").expect("div line");
        let body_start = owner_start + "\u{5b}\u{5b}div]]".len();
        while parser.current().span_start() < body_start {
            parser.step().expect("advance to body");
        }
        parser.set_wikidot_line_follows_block(true);
        parser.push_body_end_boundary(&["li"], false);
        let mut arguments = Arguments::new();
        let result = try_recover_wikidot_div_literal(
            &mut parser,
            &mut arguments,
            DivLiteralRecoveryContext {
                owner_start,
                body_start: BlockBodyStart::Inline,
                flag_score: false,
                follows_inline_structural_close: false,
                inline_surplus: false,
            },
        )
        .expect("literal recovery");
        assert!(result.is_some());
    }

    #[test]
    fn div_literal_recovery_covers_anchor_body_followed_by_div() {
        let source = "[[div]]x[[/div]]\n  [[div]]y[[/div]]";
        let (tokenization, page_info, settings) = parser_for(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let body_start = source.find('x').expect("body");
        while parser.current().span_start() < body_start {
            parser.step().expect("advance to body");
        }
        parser.enter_wikidot_anchor_body();
        let mut arguments = Arguments::new();
        let result = try_recover_wikidot_div_literal(
            &mut parser,
            &mut arguments,
            DivLiteralRecoveryContext {
                owner_start: 0,
                body_start: BlockBodyStart::Inline,
                flag_score: false,
                follows_inline_structural_close: false,
                inline_surplus: false,
            },
        )
        .expect("literal recovery");
        assert!(result.is_some());
    }

    #[test]
    fn scored_alias_head_covers_span_swallow_and_post_close_edges() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for (source, expected) in [
            (
                "\u{5b}\u{5b}div class=\"l2\"]]\n\u{5b}\u{5b}span_]]\n@@@@ pre\n\u{5b}\u{5b}note]]\nbody\n\u{5b}\u{5b}/note]]\npost @@@@\n\u{5b}\u{5b}/span]]\n\u{5b}\u{5b}/div]]",
                "swallowed-span",
            ),
            (
                "\u{5b}\u{5b}div class=\"x\"]]\n\u{5b}\u{5b}a_ href=\"#x\"]]body\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}/div]]\u{5b}\u{5b}/span]]",
                "literal",
            ),
            (
                "\u{5b}\u{5b}div class=\"x\"]]\n\u{5b}\u{5b}a_ href=\"#x\"]]body\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}/div]]\u{5b}\u{5b}/div]]",
                "literal",
            ),
            (
                "\u{5b}\u{5b}div class=\"x\"]]\n\u{5b}\u{5b}a_ href=\"#x\"]]body\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}/div]] \n\u{5b}\u{5b}/div]]",
                "absorb",
            ),
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &info, &settings);
            while parser.current().token != Token::LeftBlock {
                parser.step().expect("advance to head");
            }
            let opener_start = parser.current().span_start();
            let head = parser.get_block_name(false).expect("head");
            let in_head = head.in_head;
            let (_arguments, body_start) = parser
                .get_head_map_with_body_start_wikidot(&BLOCK_DIV, in_head)
                .expect("head map");
            let mut head_end = parser.current().span_start();
            let bytes = source.as_bytes();
            while head_end > opener_start
                && matches!(bytes[head_end - 1], b' ' | b'\t' | b'\r' | b'\n')
            {
                head_end -= 1;
            }
            let outcome = try_consume_wikidot_div_scored_alias_head(
                &mut parser,
                opener_start,
                head_end,
                body_start,
                in_head,
            )
            .expect("alias head");
            assert!(
                (expected == "swallowed-span"
                    && matches!(
                        outcome,
                        Some(ScoredAliasDivHead::AbsorbSwallowedAliasBody(closer))
                            if closer == "\u{5b}\u{5b}/span]]"
                    ))
                    || (expected == "literal"
                        && matches!(outcome, Some(ScoredAliasDivHead::LiteralHead(_))))
                    || (expected == "absorb"
                        && matches!(outcome, Some(ScoredAliasDivHead::AbsorbSiblingDiv))),
                "unexpected outcome for {expected}"
            );
        }
    }

    #[test]
    fn finalize_div_output_covers_blockquote_scored_anchor_literal() {
        let source = "\u{5b}\u{5b}div_]]\n\u{5b}\u{5b}/div]]";
        let (tokenization, page_info, settings) = parser_for(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::InputEnd {
            parser.step().expect("advance to input end");
        }
        parser.set_native_blockquote_depth(Some(1));
        let mut anchor_attributes = AttributeMap::new();
        anchor_attributes.insert(
            crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE,
            Cow::Borrowed(""),
        );
        let elements = vec![
            Element::Partial(PartialElement::InlineAnchorOpen(anchor_attributes, None)),
            Element::Text(Cow::Borrowed("\n")),
            Element::Text(Cow::Borrowed(" body\n")),
        ];
        let closer = source.find("\u{5b}\u{5b}/div]]").expect("closer");
        let result = finalize_wikidot_div_output(
            &mut parser,
            0,
            closer,
            closer,
            true,
            AttributeMap::new(),
            elements,
            None,
            Vec::new(),
            Vec::new(),
        )
        .expect("blockquote scored anchor finalize");
        assert!(result.paragraph_safe);
        assert!(matches!(
            result.item,
            Elements::Multiple(ref items)
                if matches!(items.first(), Some(Element::Text(text)) if text == "\u{5b}\u{5b}div_]]")
                    && matches!(items.last(), Some(Element::Text(text)) if text == "\u{5b}\u{5b}/div]]")
        ));
    }

    #[test]
    fn parse_fn_covers_span_flat_empty_raw_and_scored_body_closer() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "|| \u{5b}\u{5b}div]]\n@@@@\n\u{5b}\u{5b}/div]] ||";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &info, &settings);
        let opener_start = source.find("\u{5b}\u{5b}div]]").expect("head");
        while parser.current().token != Token::LeftBlock
            || parser.current().span_start() != opener_start
        {
            parser.step().expect("advance to head");
        }
        parser.set_rule(crate::parsing::rule::impls::block::RULE_BLOCK);
        parser.get_block_name(false).expect("head");
        parser.enter_wikidot_span_body(false);
        let result = parse_fn(&mut parser, "div", opener_start, false, false, false)
            .expect("span flat parse");
        assert!(matches!(
            result.item,
            Elements::Single(Element::Container(ref container))
                if container.ctype() == ContainerType::Div
                    && matches!(
                        container.elements(),
                        [Element::Container(paragraph)]
                            if paragraph.ctype() == ContainerType::Paragraph
                                && matches!(
                                    paragraph.elements(),
                                    [Element::Container(span)]
                                        if span.ctype() == ContainerType::Span
                                )
                    )
        ));

        let source =
            "\u{5b}\u{5b}/ul]] \u{5b}\u{5b}div_]]\u{5b}\u{5b}/span]]\n\u{5b}\u{5b}/div]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &info, &settings);
        let opener_start = source.find("\u{5b}\u{5b}div_]]").expect("head");
        while parser.current().token != Token::LeftBlock
            || parser.current().span_start() != opener_start
        {
            parser.step().expect("advance to head");
        }
        parser.set_rule(crate::parsing::rule::impls::block::RULE_BLOCK);
        parser.get_block_name(false).expect("head");
        parser.enter_wikidot_div_body();
        assert_eq!(parser.current().token, Token::LeftBlockEnd);
        assert!(parser.wikidot_div_has_compatible_close(opener_start));
        let _ = parse_fn(&mut parser, "div", opener_start, false, true, false);
    }

    #[test]
    fn parse_fn_covers_iftags_head_segment() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}div]]x\u{5b}\u{5b}/div]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &info, &settings);
        while parser.current().token != Token::LeftBlock {
            parser.step().expect("advance to head");
        }
        let opener_start = parser.current().span_start();
        parser.set_rule(crate::parsing::rule::impls::block::RULE_BLOCK);
        parser.get_block_name(false).expect("head");
        parser.set_head_had_segment(true);
        let error = parse_fn(&mut parser, "div", opener_start, false, false, false)
            .expect_err("segment head should fail");
        assert_eq!(error.kind(), crate::parsing::ParseErrorKind::RuleFailed);
    }

    #[test]
    fn parse_fn_in_exhibited_body_consumes_line_break() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}div]]\nx\u{5b}\u{5b}/div]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &info, &settings);
        while parser.current().token != Token::LeftBlock {
            parser.step().expect("advance to head");
        }
        let opener_start = parser.current().span_start();
        parser.set_rule(crate::parsing::rule::impls::block::RULE_BLOCK);
        parser.get_block_name(false).expect("head");
        parser.enter_exhibited_body();
        let parsed = parse_fn(&mut parser, "div", opener_start, false, false, false)
            .expect("exhibited div should succeed");
        assert!(matches!(parsed.item, Elements::None));
        assert_eq!(parser.current_slice(), "x");
    }

    #[test]
    fn parse_fn_in_exhibited_body_consumes_trailing_line_break_token() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}div]]\n\nx";
        let base = crate::tokenize(source);
        let synthetic = base.with_tokens(vec![
            crate::parsing::ExtractedToken::new(Token::LeftBlock, "\u{5b}\u{5b}", 0..2),
            crate::parsing::ExtractedToken::new(Token::Identifier, "div", 2..5),
            crate::parsing::ExtractedToken::new(Token::RightBlock, "]]", 5..7),
            crate::parsing::ExtractedToken::new(Token::LineBreak, "\n", 7..8),
            crate::parsing::ExtractedToken::new(Token::LineBreak, "\n", 8..9),
            crate::parsing::ExtractedToken::new(Token::Identifier, "x", 9..10),
            crate::parsing::ExtractedToken::new(Token::InputEnd, "", 10..10),
        ]);
        let mut parser = Parser::new(&synthetic, &info, &settings);
        parser.set_rule(crate::parsing::rule::impls::block::RULE_BLOCK);
        parser.get_block_name(false).expect("head");
        parser.enter_exhibited_body();
        let parsed = parse_fn(&mut parser, "div", 0, false, false, false)
            .expect("exhibited div should succeed");
        assert!(matches!(parsed.item, Elements::None));
        assert_eq!(parser.current_slice(), "x");
    }

    #[test]
    fn finalize_wikidot_div_output_extends_hoisted_on_pipe_row() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}div_]]\n||a||\n\u{5b}\u{5b}/div]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &info, &settings);
        let body_start = source.find("||a||").expect("pipe row");
        let closer = source.find("\u{5b}\u{5b}/div]]").expect("closer");
        let table = Element::Table(Box::new(Table {
            table_type: TableType::Simple,
            attributes: AttributeMap::new(),
            rows: Vec::new(),
        }));
        let parsed = finalize_wikidot_div_output(
            &mut parser,
            0,
            body_start,
            closer,
            true,
            AttributeMap::new(),
            vec![table],
            Some(vec![text!("hoisted")]),
            Vec::new(),
            Vec::new(),
        )
        .expect("pipe row finalize");
        assert!(matches!(
            parsed.item,
            Elements::Multiple(ref items) if items.contains(&text!("hoisted"))
        ));
    }

    #[test]
    fn finalize_wikidot_div_output_keeps_untrimmed_text_in_blockquote() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}div_]]\nx\n\u{5b}\u{5b}/div]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &info, &settings);
        parser.set_native_blockquote_depth(Some(1));
        let mut anchor_attrs = AttributeMap::new();
        anchor_attrs.insert(
            crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE,
            cow!(""),
        );
        let parsed = finalize_wikidot_div_output(
            &mut parser,
            0,
            0,
            source.len(),
            true,
            AttributeMap::new(),
            vec![
                Element::Partial(PartialElement::InlineAnchorOpen(anchor_attrs, None)),
                text!("trimmed"),
            ],
            None,
            Vec::new(),
            Vec::new(),
        )
        .expect("blockquote finalize");
        assert!(matches!(
            parsed.item,
            Elements::Multiple(ref items)
                if items.first() == Some(&text!("\u{5b}\u{5b}div_]]"))
                    && items.last() == Some(&text!("\u{5b}\u{5b}/div]]"))
                    && items.contains(&text!("trimmed"))
        ));
    }

    #[test]
    fn flatten_wikidot_scored_div_items_handles_all_variants() {
        let mut output = Vec::new();
        flatten_wikidot_scored_div_items(Elements::None, &mut output);
        assert!(output.is_empty());

        flatten_wikidot_scored_div_items(Elements::Single(text!("one")), &mut output);
        assert_eq!(output, vec![text!("one")]);

        flatten_wikidot_scored_div_items(
            Elements::Multiple(vec![text!("two"), text!("three")]),
            &mut output,
        );
        assert_eq!(output, vec![text!("one"), text!("two"), text!("three")]);
    }

    #[test]
    fn select_scored_alias_div_head_covers_all_outcomes() {
        let no_body_end = || false;
        assert!(matches!(
            select_scored_alias_div_head(
                true,
                no_body_end,
                ScoredAliasDivHead::AbsorbFlatDiv,
                ScoredAliasDivHead::AbsorbSiblingDiv,
            ),
            Some(ScoredAliasDivHead::AbsorbFlatDiv)
        ));
        assert!(matches!(
            select_scored_alias_div_head(
                false,
                || true,
                ScoredAliasDivHead::AbsorbFlatDiv,
                ScoredAliasDivHead::AbsorbSiblingDiv,
            ),
            Some(ScoredAliasDivHead::AbsorbSiblingDiv)
        ));
        assert!(
            select_scored_alias_div_head(
                false,
                no_body_end,
                ScoredAliasDivHead::AbsorbFlatDiv,
                ScoredAliasDivHead::AbsorbSiblingDiv,
            )
            .is_none()
        );
    }

    #[test]
    fn scored_alias_close_tail_tracks_newlines_and_rejects_other_tokens() {
        let source = " \nx";
        let (tokenization, page_info, settings) = parser_for(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("space");
        assert!(advance_wikidot_scored_alias_close_tail(&mut parser));
        assert_eq!(parser.current_slice(), "x");

        for source in ["x", "\u{5b}\u{5b}/span]]x"] {
            let (tokenization, page_info, settings) = parser_for(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            parser.step().expect("tail token");
            assert!(!advance_wikidot_scored_alias_close_tail(&mut parser));
            assert_eq!(parser.current().span_start(), 0);
        }
    }

    #[test]
    fn advance_flat_div_closer_gap_skips_whitespace_and_breaks() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokens = crate::tokenize(" \n x");
        let mut parser = Parser::new(&tokens, &info, &settings);
        parser.step().expect("space");
        advance_flat_div_closer_gap(&mut parser, 3);
        assert_eq!(parser.current_slice(), "x");
    }

    #[test]
    fn scored_flat_div_reject_paths_roll_back_registries() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[div_ class=\"o\"]]\npara[[footnote]]n1[[/footnote]]\n[[/div]]";
        let closer_byte = source.find("[[/div]]").expect("closer");
        let body_start = source.find('\n').expect("body newline") + 1;

        // Gap mismatch: the gather stops at an early InputEnd before the
        // closer byte, so the speculative body is rejected.
        let base = crate::tokenize(source);
        let mut gap_tokens: Vec<_> = base
            .tokens()
            .iter()
            .filter(|token| token.span_start() < closer_byte)
            .cloned()
            .collect();
        gap_tokens.push(crate::parsing::ExtractedToken::new(
            Token::InputEnd,
            "",
            closer_byte - 1..closer_byte - 1,
        ));
        let gap_custom = base.with_tokens(gap_tokens);

        // End-block error: a whitespace token after the closer marker makes
        // get_end_block fail in the Wikidot layout.
        let base = crate::tokenize(source);
        let mut end_tokens = Vec::new();
        for token in base.tokens() {
            end_tokens.push(token.clone());
            if token.token == Token::LeftBlockEnd {
                end_tokens.push(crate::parsing::ExtractedToken::new(
                    Token::Whitespace,
                    " ",
                    closer_byte + 3..closer_byte + 4,
                ));
            }
        }
        let end_custom = base.with_tokens(end_tokens);

        for tokenization in [&gap_custom, &end_custom] {
            let mut parser = Parser::new(tokenization, &info, &settings);
            let pair = crate::parsing::parser::block_pairs::WikidotBlockPair {
                kind: crate::parsing::parser::block_pairs::WikidotBlockKind::Div,
                scored: true,
                head: 0,
                head_end: 0,
                head_byte: 0,
                closer: 0,
                closer_end: 0,
                closer_byte,
                flat: true,
                exhibited: false,
                body_start_byte: body_start,
            };
            while parser.current().span_start() < body_start {
                parser.step().expect("advance to body");
            }
            let mut arguments = Arguments::new();
            let parsed = try_parse_self_contained_wikidot_scored_flat_div(
                &mut parser,
                0,
                BlockBodyStart::NextPhysicalLine,
                pair,
                &mut arguments,
            )
            .expect("scored flat helper");
            assert!(parsed.is_none());
            // The speculative gather reached the footnote; the reject must
            // have rolled the registry back to empty.
            assert_eq!(parser.push_footnote(Vec::new()), 1);
        }
    }

    #[test]
    fn unscored_flat_div_returns_none_when_closer_precedes_cursor() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}div]]\nx\n\u{5b}\u{5b}/div]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &info, &settings);
        parser.step().expect("advance");
        parser.step().expect("past start");
        let pair = crate::parsing::parser::block_pairs::WikidotBlockPair {
            kind: crate::parsing::parser::block_pairs::WikidotBlockKind::Div,
            scored: false,
            head: 0,
            head_end: 0,
            head_byte: 0,
            closer: 0,
            closer_end: 0,
            closer_byte: 0,
            flat: true,
            exhibited: false,
            body_start_byte: 0,
        };
        let mut arguments = Arguments::new_case_sensitive();
        let result = try_parse_self_contained_wikidot_unscored_flat_div(
            &mut parser,
            0,
            BlockBodyStart::NextPhysicalLine,
            pair,
            &mut arguments,
        );
        assert!(matches!(result, Ok(None)));
    }

    #[test]
    fn probe_div_mod_b51() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let fn_src = "x\n[[div x]][[footnote]]\n [[/footnote]]";
        let fn_base = crate::tokenize(fn_src);
        let mut fn_toks = Vec::new();
        let merge_start = fn_src.find("[[footnote]]").expect("footnote open");
        let merge_end = merge_start + "[[footnote]]".len();
        for tok in fn_base.tokens() {
            if tok.token != Token::InputEnd && tok.span_start() == merge_start {
                fn_toks.push(ExtractedToken::new(
                    Token::Whitespace,
                    &fn_src[merge_start..merge_end],
                    merge_start..merge_end,
                ));
            } else if tok.token != Token::InputEnd
                && tok.span_start() > merge_start
                && tok.span_end() <= merge_end
            {
                continue;
            } else {
                fn_toks.push(tok.clone());
            }
        }
        let fn_custom = fn_base.with_tokens(fn_toks);
        let mut p_fn = Parser::new(&fn_custom, &info, &settings);
        while p_fn.current().span_start() < 2 && p_fn.current().token != Token::InputEnd {
            p_fn.step().expect("advance to div");
        }
        let _ = p_fn.get_block_name(false);
        assert!(parse_fn(&mut p_fn, "div", 2, false, false, true).is_err());

        let at4_src = "[[span]]\n[[div]]\n@@@@\n[[/span]]\n[[/span]]";
        let at4_base = crate::tokenize(at4_src);
        let at4_toks = at4_base.tokens().to_vec();
        let at4_custom = at4_base.with_tokens(at4_toks);
        let (tree, _) =
            crate::parsing::parse_for_test(&at4_custom, &info, &settings).into();
        assert!(!tree.elements.is_empty());

        for src in [
            "[[div x]]\n[[span_]]\n[[/div]]\n[[div]]\ny\n[[/span]]\n",
            "[[div x]]\n[[span_]]\n[[/div]]\n[[div]]\ny\n[[/span]]",
            "[[div x]]\n[[a_]]\n[[/div]]\n[[div]]\ny\n[[/a]]",
            "[[div_ class=\"x\"]][!--c--]\nfirst[[/div]]\n[[div_]]\nsecond[[/div]]",
        ] {
            let toks = crate::tokenize(src);
            let (tree, _) =
                crate::parsing::parse_for_test(&toks, &info, &settings).into();
            assert!(!tree.elements.is_empty(), "{src}");
        }

        for bound_src in [
            "[[div class=\"a\"]]\n[[span_]]\n[[note]]\n[[/note]]\n[[/span]]\n[[/cell]]\n[[/div]]",
            "[[div class=\"a\"]]\n[[span_]]\n[[/div]]\n[[/span]]\n[[/tab]]\n[[/cell]]\n[[/div]]",
            "[[div class=\"x\"]] [[span_]]a[[/span]] [[/div]][[div]]\n[[/cell]]\n[[/div]]",
        ] {
            let toks = crate::tokenize(bound_src);
            let mut p = Parser::new(&toks, &info, &settings);
            p.step().expect("advance past input start");
            let head = p.get_block_name(false).expect("div head");
            p.push_body_end_boundary(&["cell"], true);
            let _ = parse_fn(&mut p, "div", 0, false, false, head.in_head);
            p.pop_body_end_boundary();
        }
    }
}
