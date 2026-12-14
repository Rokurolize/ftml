/*
 * parsing/rule/impls/block/blocks/anchor.rs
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
use super::{
    clear_wikidot_space_only_fused_open, follows_separator_or_line_start,
    is_ascii_separator,
};
use crate::parsing::inline_scope::{
    WIKIDOT_LITERAL_NESTED_ANCHOR_ATTRIBUTE,
    WIKIDOT_SCORE_ANCHOR_AFTER_ANCHOR_BLANK_ATTRIBUTE,
    WIKIDOT_SCORE_ANCHOR_AFTER_ANCHOR_BREAK_ATTRIBUTE,
    WIKIDOT_SCORE_ANCHOR_AFTER_LIST_ATTRIBUTE, WIKIDOT_SCORE_ANCHOR_ATTRIBUTE,
    WIKIDOT_SCORE_ANCHOR_UNWRAPPED_ATTRIBUTE, WIKIDOT_SCORE_KEEP_CLOSING_BREAK_ATTRIBUTE,
    WIKIDOT_SCORE_KEEP_PRECEDING_BREAK_ATTRIBUTE,
    WIKIDOT_SCORE_KEEP_TRAILING_BREAK_ATTRIBUTE,
};
use crate::parsing::strip_newlines;
use crate::tree::{AnchorTarget, AttributeMap, Container, ContainerType, PartialElement};
use std::borrow::Cow;

pub const BLOCK_ANCHOR: BlockRule = BlockRule {
    kind: BlockKind::Anchor,
    name: "block-anchor",
    accepts_names: &["a", "anchor"],
    accepts_star: true,
    accepts_score: true,
    accepts_newlines_outside_body: false,
    parse_fn,
};

fn wikidot_preceded_by_underscore_break(
    source: &str,
    pos: usize,
    max_newlines: usize,
) -> bool {
    let Some(prefix) = source.get(..pos) else {
        return false;
    };
    let trimmed = prefix.trim_end_matches(['\r', '\n']);
    let nl_count = prefix[trimmed.len()..]
        .bytes()
        .filter(|&b| b == b'\n')
        .count();
    if nl_count == 0 || nl_count > max_newlines {
        return false;
    }
    let bytes = trimmed.as_bytes();
    bytes.len() >= 2
        && bytes[bytes.len() - 1] == b'_'
        && matches!(bytes[bytes.len() - 2], b' ' | b'\t')
}

fn wikidot_matching_anchor_close_start(source: &str, body_start: usize) -> Option<usize> {
    let tail = source.get(body_start..)?.to_ascii_lowercase();
    let mut depth = 1usize;
    let mut pos = 0usize;
    while let Some(rel) = tail[pos..].find("[[") {
        let idx = pos + rel;
        let rest = &tail[idx..];
        if rest.starts_with("[[/a]]") {
            depth -= 1;
            if depth == 0 {
                return Some(body_start + idx);
            }
            pos = idx + 6;
        } else if rest.starts_with("[[a")
            && rest
                .as_bytes()
                .get(3)
                .is_some_and(|&b| matches!(b, b'_' | b' ' | b'\t' | b']'))
        {
            depth += 1;
            pos = idx + 3;
        } else {
            pos = idx + 2;
        }
    }
    None
}

fn wikidot_scored_anchor_leads_explicit_list_with_scored_tail(
    source: &str,
    body_source_start: usize,
) -> bool {
    let Some(rest) = source.get(body_source_start..) else {
        return false;
    };
    let line_end = rest.find('\n').unwrap_or(rest.len());
    let line = &rest[..line_end];
    let Some(close_rel) = line.to_ascii_lowercase().find("[[/a]]") else {
        return false;
    };
    if !line[close_rel + 6..]
        .trim_matches([' ', '\t', '\r'])
        .is_empty()
    {
        return false;
    }
    let Some(after_anchor_nl) = rest.get(line_end + 1..) else {
        return false;
    };
    let list_start = after_anchor_nl.trim_start_matches([' ', '\t']);
    let Some(list_line_end) = list_start.find('\n') else {
        return false;
    };
    let list_head = list_start[..list_line_end].trim_end_matches([' ', '\t', '\r']);
    let Some(tag_rest) = list_head.strip_prefix("[[") else {
        return false;
    };
    if !tag_rest.ends_with("]]") {
        return false;
    }
    let inner = &tag_rest[..tag_rest.len() - 2];
    let name_end = inner
        .find(|c: char| c.is_ascii_whitespace())
        .unwrap_or(inner.len());
    let raw_name = &inner[..name_end];
    let base_name = raw_name.strip_suffix('_').unwrap_or(raw_name);
    let (open_prefix, close_tag) = if base_name.eq_ignore_ascii_case("ol") {
        ("[[ol", "[[/ol]]")
    } else if base_name.eq_ignore_ascii_case("ul") {
        ("[[ul", "[[/ul]]")
    } else {
        return false;
    };
    let mut depth = 1usize;
    let mut pos = list_line_end + 1;
    let lower = list_start.to_ascii_lowercase();
    while pos < lower.len() {
        let Some(rel) = lower[pos..].find("[[") else {
            return false;
        };
        let idx = pos + rel;
        if lower[idx..].starts_with(close_tag) {
            depth -= 1;
            let after_close = idx + close_tag.len();
            if depth == 0 {
                let tail = &list_start[after_close..];
                let nls = tail.bytes().take_while(|&b| b == b'\n').count();
                return (1..=2).contains(&nls)
                    && crate::parsing::paragraph::wikidot_after_scored_anchor_has_trailing_text(
                        &tail[nls..],
                    );
            }
            pos = after_close;
        } else if lower[idx..].starts_with(open_prefix)
            && lower
                .as_bytes()
                .get(idx + open_prefix.len())
                .is_some_and(|&b| matches!(b, b'_' | b' ' | b'\t' | b']'))
        {
            depth += 1;
            pos = idx + open_prefix.len();
        } else {
            pos = idx + 2;
        }
    }
    false
}

/// REFCORR259 (#705): when a scored `[[a_]]...[[/a]]` is preceded by a
/// demoted `[[div]]\n` opener and followed by `\n\n[[ul]]/[[ol]]...[[/ul]]/[[/ol]]\n[[/div]]`,
/// the trailing `[[/div]]` keeps the preceding `<p>[[div]]<a ...>x</a></p>` wrapped.
#[inline(never)]
fn wikidot_scored_anchor_in_demoted_div_before_explicit_list(
    source: &str,
    opener_start: usize,
    body_source_start: usize,
) -> bool {
    let Some(before) = source.get(..opener_start) else {
        return false;
    };
    let Some(before_nl) = before.strip_suffix('\n') else {
        return false;
    };
    let prev_line = before_nl
        .rsplit('\n')
        .next()
        .unwrap_or(before_nl)
        .trim_matches([' ', '\t', '\r'])
        .to_ascii_lowercase();
    if !(prev_line == "[[div]]"
        || (prev_line.starts_with("[[div ") && prev_line.ends_with("]]")))
    {
        return false;
    }
    let Some(rest) = source.get(body_source_start..) else {
        return false;
    };
    let line_end = rest.find('\n').unwrap_or(rest.len());
    let Some(close_rel) = rest[..line_end].to_ascii_lowercase().find("[[/a]]") else {
        return false;
    };
    if !rest[close_rel + 6..line_end]
        .trim_matches([' ', '\t', '\r'])
        .is_empty()
    {
        return false;
    }
    let after = rest.get(line_end..).unwrap_or("");
    if !after.starts_with("\n\n") {
        return false;
    }
    let list_part = after[2..].trim_start_matches([' ', '\t']);
    let lower = list_part.to_ascii_lowercase();
    let close_tag = if lower.starts_with("[[ul")
        && matches!(lower.as_bytes().get(4), Some(b' ' | b'\t' | b']' | b'_'))
    {
        "[[/ul]]"
    } else if lower.starts_with("[[ol")
        && matches!(lower.as_bytes().get(4), Some(b' ' | b'\t' | b']' | b'_'))
    {
        "[[/ol]]"
    } else {
        return false;
    };
    let Some(close_pos) = lower.find(close_tag) else {
        return false;
    };
    let after_list = list_part[close_pos + close_tag.len()..]
        .trim_start_matches([' ', '\t', '\r', '\n']);
    after_list
        .get(..8)
        .is_some_and(|head| head.eq_ignore_ascii_case("[[/div]]"))
}

fn wikidot_immediately_after_explicit_list(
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
    newlines <= 1
}

fn wikidot_classify_scored_anchor_nested_unscored_split(
    source: &str,
    body_start: usize,
    inner_open_start: usize,
    inner_open_end: usize,
) -> Option<WikidotScoredAnchorBlockKind> {
    let bytes = source.as_bytes();
    let mut openers = vec![(
        inner_open_start,
        inner_open_end,
        bytes.get(inner_open_start + 3) == Some(&b'_'),
    )];
    let mut pos = inner_open_end;
    let mut closers = Vec::new();
    while pos + 6 <= source.len() {
        if bytes[pos] == b'[' {
            if let Some(open_end) = wikidot_anchor_opener_end(source, pos) {
                openers.push((pos, open_end, bytes.get(pos + 3) == Some(&b'_')));
                pos = open_end;
                continue;
            }
            if let Some(end) = wikidot_anchor_closer_end(source, pos) {
                closers.push((pos, end));
                pos = end;
                break;
            }
        }
        pos += 1;
    }
    if closers.is_empty() {
        return None;
    }
    let needed_closers = openers.len() + 1;
    while closers.len() < needed_closers && pos + 6 <= source.len() {
        if bytes[pos] == b'[' {
            if wikidot_anchor_opener_end(source, pos).is_some() {
                return None;
            }
            if let Some(end) = wikidot_anchor_closer_end(source, pos) {
                closers.push((pos, end));
                pos = end;
                continue;
            }
        }
        pos += 1;
    }
    if closers.len() != needed_closers {
        return None;
    }
    if openers.len() == 1
        && let Some(kind) = wikidot_classify_scored_anchor_nested_block_lead_split(
            source, body_start, openers[0], closers[0], closers[1],
        )
    {
        return Some(kind);
    }
    // Innermost opener is scored (`[[a_ ...]]`): handle blank-line, block-tail, or mixed-unscored splits.
    if openers.last().is_some_and(|&(_, _, is_scored)| is_scored) {
        return wikidot_classify_scored_anchor_nested_scored_split(
            source, body_start, openers, closers,
        );
    }
    let lead = &source[body_start..inner_open_start];
    if lead.contains("\n\n") || wikidot_span_contains_block_opener(lead) {
        return None;
    }
    for (idx, &(_, open_end, _)) in openers.iter().enumerate() {
        let seg_end = if idx + 1 < openers.len() {
            openers[idx + 1].0
        } else {
            closers[0].0
        };
        let seg = &source[open_end..seg_end];
        if seg.contains("\n\n") || wikidot_span_contains_block_opener(seg) {
            return None;
        }
    }
    let mut has_tail = false;
    let mut trailing_blank_before_scored = false;
    let mut inline_tail_before_align = false;
    for ci in 0..openers.len() {
        let tail_start = closers[ci].1;
        let tail_end = closers[ci + 1].0;
        let tail = &source[tail_start..tail_end];
        if wikidot_span_contains_block_opener_except_early(tail) {
            return None;
        }
        let is_last = ci + 1 == openers.len();
        if !tail.trim_matches([' ', '\t', '\n']).is_empty() {
            has_tail = true;
        }
        if is_last {
            if !tail.ends_with('\n') {
                let outer_close_end = closers.last()?.1;
                let after_outer = &source[outer_close_end..];
                if has_tail && wikidot_after_nl_starts_divalign(after_outer) {
                    inline_tail_before_align = true;
                } else {
                    return None;
                }
            }
            if tail.ends_with("\n\n") {
                let before_blank = tail.trim_end_matches('\n');
                if before_blank.contains("\n\n") || !has_tail {
                    return None;
                }
                trailing_blank_before_scored = true;
            } else if tail.contains("\n\n") {
                return None;
            }
        } else if tail.contains("\n\n") {
            return None;
        }
    }
    let outer_close_end = closers.last()?.1;
    let after_outer = &source[outer_close_end..];
    let next_is_scored_anchor = after_outer
        .strip_prefix('\n')
        .is_some_and(wikidot_starts_with_scored_anchor_opener);
    if trailing_blank_before_scored && !next_is_scored_anchor {
        return None;
    }
    if !has_tail && !next_is_scored_anchor && !inline_tail_before_align {
        return None;
    }
    Some(WikidotScoredAnchorBlockKind::NestedUnscoredSplit {
        openers,
        closers,
        has_tail,
        trailing_blank_before_scored,
    })
}

fn wikidot_after_nl_starts_divalign(after_outer: &str) -> bool {
    let Some(after_nl) = after_outer
        .strip_prefix("\r\n")
        .or_else(|| after_outer.strip_prefix('\n'))
    else {
        return false;
    };
    let line = after_nl
        .split('\n')
        .next()
        .unwrap_or(after_nl)
        .trim_matches([' ', '\t', '\r']);
    matches!(line, "[[=]]" | "[[<]]" | "[[>]]" | "[[==]]")
}

fn is_wikidot_tail_block_line(line: &str) -> bool {
    is_wikidot_heading_line(line) || is_wikidot_void_block_line(line) || {
        let gt = line.bytes().take_while(|&b| b == b'>').count();
        gt > 0 && line.as_bytes().get(gt) == Some(&b' ')
    }
}

fn wikidot_classify_scored_anchor_nested_scored_split(
    source: &str,
    body_start: usize,
    openers: Vec<(usize, usize, bool)>,
    closers: Vec<(usize, usize)>,
) -> Option<WikidotScoredAnchorBlockKind> {
    let lead = &source[body_start..openers[0].0];
    if wikidot_span_contains_block_opener(lead) {
        return None;
    }
    for (idx, &(_, open_end, _)) in openers.iter().enumerate() {
        let seg_end = if idx + 1 < openers.len() {
            openers[idx + 1].0
        } else {
            closers[0].0
        };
        let seg = &source[open_end..seg_end];
        if seg.contains("\n\n") || wikidot_span_contains_block_opener(seg) {
            return None;
        }
    }
    let mut needs_split = openers[..openers.len() - 1]
        .iter()
        .any(|&(_, _, is_scored)| !is_scored);
    let mut tail_ends_with_block = false;
    for ci in 0..openers.len() {
        let tail = &source[closers[ci].1..closers[ci + 1].0];
        if wikidot_span_contains_block_opener(tail) {
            return None;
        }
        if let Some(after_blank) = tail.strip_prefix("\n\n") {
            let trimmed = after_blank.trim_end_matches('\n');
            if trimmed.is_empty() || trimmed.contains("\n\n") {
                return None;
            }
            needs_split = true;
        } else if tail.contains("\n\n") {
            return None;
        }
        if tail.split('\n').any(is_wikidot_void_block_line) {
            needs_split = true;
        }
        if ci + 1 == openers.len()
            && let Some(before_nl) = tail.strip_suffix('\n')
            && let Some(last_line) = before_nl.rsplit('\n').next()
            && is_wikidot_tail_block_line(last_line)
        {
            tail_ends_with_block = true;
            needs_split = true;
        }
    }
    if lead.contains("\n\n")
        && (!tail_ends_with_block || lead.trim_matches('\n').contains("\n\n"))
    {
        return None;
    }
    needs_split.then_some(WikidotScoredAnchorBlockKind::NestedScoredSplit {
        openers,
        closers,
        tail_ends_with_block,
    })
}

fn wikidot_classify_scored_anchor_nested_block_lead_split(
    source: &str,
    body_start: usize,
    inner_open: (usize, usize, bool),
    inner_close: (usize, usize),
    outer_close: (usize, usize),
) -> Option<WikidotScoredAnchorBlockKind> {
    let (inner_open_start, inner_open_end, inner_scored) = inner_open;
    let (inner_close_start, inner_close_end) = inner_close;
    let (outer_close_start, outer_close_end) = outer_close;
    let lead = &source[body_start..inner_open_start];
    let mut rest = lead;
    let mut stripped_nl = false;
    loop {
        let after_ws = rest.trim_start_matches([' ', '\t']);
        if let Some(after_nl) = after_ws.strip_prefix('\n') {
            rest = after_nl;
            stripped_nl = true;
        } else {
            break;
        }
    }
    if !stripped_nl || !rest.ends_with('\n') || rest.contains("\n\n") {
        return None;
    }
    let trimmed_lead = rest.trim_end_matches('\n');
    let lead_kind = if !trimmed_lead.contains('\n')
        && is_wikidot_heading_line(trimmed_lead)
    {
        WikidotNestedBlockLeadKind::Heading
    } else if !trimmed_lead.contains('\n') && is_wikidot_void_block_line(trimmed_lead) {
        WikidotNestedBlockLeadKind::VoidBlock
    } else if !trimmed_lead.is_empty()
        && trimmed_lead.split('\n').all(|line| {
            let gt = line.bytes().take_while(|&b| b == b'>').count();
            gt > 0 && line.as_bytes().get(gt) == Some(&b' ')
        })
    {
        WikidotNestedBlockLeadKind::Blockquote
    } else {
        return None;
    };
    let inner = &source[inner_open_end..inner_close_start];
    if inner.contains("\n\n") || wikidot_span_contains_block_opener(inner) {
        return None;
    }
    let tail = &source[inner_close_end..outer_close_start];
    if tail.contains("\n\n") || wikidot_span_contains_block_opener_except_early(tail) {
        return None;
    }
    let next_is_scored_anchor = source[outer_close_end..]
        .strip_prefix('\n')
        .is_some_and(wikidot_starts_with_scored_anchor_opener);
    Some(WikidotScoredAnchorBlockKind::NestedUnscoredBlockLeadSplit(
        WikidotNestedBlockLeadSplit {
            inner_open_start,
            inner_close_start,
            outer_close_start,
            lead_kind,
            inner_scored,
            next_is_scored_anchor,
        },
    ))
}

type WikidotAnchorOpenersAndClosers = (Vec<(usize, usize, bool)>, Vec<(usize, usize)>);

fn wikidot_classify_unscored_anchor_nested_scored_split(
    source: &str,
    body_start: usize,
) -> Option<WikidotAnchorOpenersAndClosers> {
    let bytes = source.as_bytes();
    let mut pos = body_start;
    let mut openers = Vec::new();
    let mut closers = Vec::new();
    while pos + 6 <= source.len() {
        if bytes[pos] == b'[' {
            if let Some(open_end) = wikidot_anchor_opener_end(source, pos) {
                openers.push((pos, open_end, bytes.get(pos + 3) == Some(&b'_')));
                pos = open_end;
                continue;
            }
            if let Some(end) = wikidot_anchor_closer_end(source, pos) {
                closers.push((pos, end));
                pos = end;
                break;
            }
        }
        pos += 1;
    }
    if openers.is_empty()
        || closers.is_empty()
        || !openers.iter().any(|&(_, _, is_scored)| is_scored)
    {
        return None;
    }
    let needed_closers = openers.len() + 1;
    while closers.len() < needed_closers && pos + 6 <= source.len() {
        if bytes[pos] == b'[' {
            if wikidot_anchor_opener_end(source, pos).is_some() {
                return None;
            }
            if let Some(end) = wikidot_anchor_closer_end(source, pos) {
                closers.push((pos, end));
                pos = end;
                continue;
            }
        }
        pos += 1;
    }
    if closers.len() != needed_closers {
        return None;
    }
    let lead = &source[body_start..openers[0].0];
    if lead.contains("\n\n") || wikidot_span_contains_block_opener(lead) {
        return None;
    }
    let single_scored_inner_inline_tail_before_blank = openers.len() == 1
        && openers[0].2
        && lead == "\n"
        && source[closers[0].1..closers[1].0].starts_with('\n')
        && source[closers[0].1..closers[1].0].ends_with('\n')
        && source[closers[1].1..]
            .strip_prefix("\n\n")
            .is_some_and(|after| {
                !after.is_empty()
                    && !after.starts_with('\n')
                    && !wikidot_line_starts_block(after)
            });
    for (idx, &(_, open_end, _)) in openers.iter().enumerate() {
        let seg_end = if idx + 1 < openers.len() {
            openers[idx + 1].0
        } else {
            closers[0].0
        };
        let seg = &source[open_end..seg_end];
        let single_scored_inner_with_tail = openers.len() == 1
            && openers[0].2
            && seg.starts_with('\n')
            && source[closers[0].1..closers[1].0].starts_with('\n')
            && source[closers[0].1..closers[1].0].ends_with('\n');
        if (idx + 1 == openers.len()
            && !seg.ends_with('\n')
            && !single_scored_inner_with_tail
            && !single_scored_inner_inline_tail_before_blank)
            || seg.contains("\n\n")
            || wikidot_span_contains_block_opener(seg)
        {
            return None;
        }
    }
    for ci in 0..openers.len() {
        let tail = &source[closers[ci].1..closers[ci + 1].0];
        let is_last_scored_block_tail = ci + 1 == openers.len()
            && openers.last().is_some_and(|&(_, _, is_scored)| is_scored)
            && wikidot_line_starts_block(tail.trim_start_matches('\n'));
        if tail.contains("\n\n")
            || (!is_last_scored_block_tail && wikidot_span_contains_block_opener(tail))
        {
            return None;
        }
    }
    let outer_close_end = closers.last()?.1;
    let last_tail = &source[closers[openers.len() - 1].1..closers[openers.len()].0];
    let innermost_scored_block_tail =
        openers.last().is_some_and(|&(_, _, is_scored)| is_scored)
            && (wikidot_span_ends_with_block_line(last_tail)
                || wikidot_line_starts_block(last_tail.trim_start_matches('\n')));
    if !innermost_scored_block_tail
        && !single_scored_inner_inline_tail_before_blank
        && !source[outer_close_end..]
            .trim_matches([' ', '\t', '\r', '\n'])
            .is_empty()
    {
        return None;
    }
    Some((openers, closers))
}

fn wikidot_span_ends_with_block_line(span: &str) -> bool {
    let trimmed = span.strip_suffix('\n').unwrap_or(span);
    let last_line = trimmed.rsplit('\n').next().unwrap_or("");
    is_wikidot_void_block_line(last_line)
        || is_wikidot_heading_line(last_line)
        || last_line.starts_with("> ")
}

fn wikidot_starts_with_scored_anchor_opener(text: &str) -> bool {
    let Some(rest) = text.get(4..).filter(|_| {
        text.get(..4)
            .is_some_and(|head| head.eq_ignore_ascii_case("[[a_"))
    }) else {
        return false;
    };
    matches!(
        rest.as_bytes().first(),
        Some(b' ' | b'\t' | b'\r' | b'\n' | b']')
    )
}

fn wikidot_newlines_after_anchor_close(
    source: &str,
    opener_start: usize,
) -> Option<usize> {
    let prefix = source.get(..opener_start)?;
    let trimmed = prefix.trim_end_matches([' ', '\t', '\r', '\n']);
    let gap = &prefix[trimmed.len()..];
    let newlines = gap.bytes().filter(|&b| b == b'\n').count();
    if newlines == 0 {
        return None;
    }
    let ends_with_anchor_close = trimmed
        .get(trimmed.len().saturating_sub(6)..)
        .is_some_and(|tail| tail.eq_ignore_ascii_case("[[/a]]"));
    if !ends_with_anchor_close {
        return None;
    }
    if newlines == 1 {
        let before_close = &trimmed[..trimmed.len() - 6];
        if before_close.ends_with('\n') {
            let prev_trimmed = before_close.trim_end_matches([' ', '\t', '\r', '\n']);
            if prev_trimmed
                .get(prev_trimmed.len().saturating_sub(6)..)
                .is_some_and(|tail| tail.eq_ignore_ascii_case("[[/a]]"))
            {
                return None;
            }
        }
    }
    Some(newlines)
}

fn wikidot_accurate_anchor_shielded(
    parser: &Parser<'_, '_>,
) -> Option<(
    crate::preproc::LiteralRegionIndex,
    Vec<std::ops::Range<usize>>,
)> {
    let source = parser.full_text().inner();
    if !source.to_ascii_lowercase().contains("[[module") {
        return None;
    }
    let base = crate::preproc::LiteralRegionIndex::for_parser_functions(source);
    let mut mod_ranges = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    let mut offset = 0usize;
    let bytes = source.as_bytes();
    while offset < source.len() {
        let line_end = source[offset..]
            .find('\n')
            .map_or(source.len(), |rel| offset + rel + 1);
        let has_newline = line_end > offset && bytes[line_end - 1] == b'\n';
        let line_body = if has_newline {
            source[offset..line_end - 1]
                .strip_suffix('\r')
                .unwrap_or(&source[offset..line_end - 1])
        } else {
            source[offset..line_end]
                .strip_suffix('\r')
                .unwrap_or(&source[offset..line_end])
        };
        if !base.contains(offset) {
            if line_body
                .get(.."[[/module]]".len())
                .is_some_and(|head| head.eq_ignore_ascii_case("[[/module]]"))
            {
                if let Some(&body_start) = stack.last()
                    && offset > body_start
                {
                    stack.pop();
                    if !source[body_start..offset].trim().is_empty() {
                        mod_ranges.push(body_start..offset);
                    }
                }
            } else if has_newline
                && line_body
                    .get(.."[[module".len())
                    .is_some_and(|head| head.eq_ignore_ascii_case("[[module"))
                && line_body
                    .as_bytes()
                    .get("[[module".len())
                    .is_some_and(|b| b.is_ascii_whitespace())
                && line_body.trim_end_matches([' ', '\t']).ends_with("]]")
            {
                stack.push(line_end);
            }
        }
        offset = line_end;
    }
    Some((base, mod_ranges))
}

fn wikidot_anchor_pos_is_shielded(
    parser: &Parser<'_, '_>,
    accurate: &Option<(
        crate::preproc::LiteralRegionIndex,
        Vec<std::ops::Range<usize>>,
    )>,
    offset: usize,
) -> bool {
    if !parser.wikidot_anchor_shielded_region_contains(offset) {
        return false;
    }
    match accurate {
        None => true,
        Some((base, mod_ranges)) => {
            base.contains(offset)
                || mod_ranges.iter().any(|range| range.contains(&offset))
        }
    }
}

fn wikidot_unshielded_anchor_has_closer(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> bool {
    let Some(accurate) = wikidot_accurate_anchor_shielded(parser) else {
        return false;
    };
    let accurate = Some(accurate);
    let source = parser.full_text().inner();
    let mut remaining = 0usize;
    let mut pos = opener_start.min(source.len());
    while let Some(rel) = source.get(pos..).and_then(|s| s.find("[[/")) {
        let marker_start = pos + rel;
        let start = marker_start + 3;
        let Some(rest) = source.get(start..) else {
            break;
        };
        let Some(close_rel) = rest.find("]]") else {
            break;
        };
        let name = rest[..close_rel].trim();
        if (name.eq_ignore_ascii_case("a") || name.eq_ignore_ascii_case("anchor"))
            && !wikidot_anchor_pos_is_shielded(parser, &accurate, marker_start)
        {
            remaining += 1;
        }
        pos = start + close_rel + 2;
    }
    let end = opener_start.min(source.len());
    let prefix = &source[..end];
    let mut depth_before = 0usize;
    let mut search = 0usize;
    while let Some(rel) = prefix[search..].find("[[") {
        let idx = search + rel;
        if idx + 2 >= end {
            break;
        }
        if prefix.as_bytes().get(idx + 2) == Some(&b'/') {
            let name_start = idx + 3;
            let Some(tail) = prefix.get(name_start..) else {
                break;
            };
            let Some(close_rel) = tail.find("]]") else {
                break;
            };
            let name = tail[..close_rel].trim();
            if (name.eq_ignore_ascii_case("a") || name.eq_ignore_ascii_case("anchor"))
                && !wikidot_anchor_pos_is_shielded(parser, &accurate, idx)
            {
                depth_before = depth_before.saturating_sub(1);
            }
            search = name_start + close_rel + 2;
            continue;
        }
        let Some(after) = prefix.get(idx + 2..) else {
            break;
        };
        let Some(head_rel) = after.find("]]") else {
            break;
        };
        let first = after[..head_rel]
            .split(|c: char| c.is_whitespace() || c == ']')
            .next()
            .unwrap_or("");
        let anchor_name = first.strip_suffix('_').unwrap_or(first);
        if (anchor_name.eq_ignore_ascii_case("a")
            || anchor_name.eq_ignore_ascii_case("anchor"))
            && !wikidot_anchor_pos_is_shielded(parser, &accurate, idx)
        {
            depth_before += 1;
            search = idx + 2 + head_rel + 2;
            continue;
        }
        search = idx + 2;
    }
    remaining > depth_before
}

fn anchor_closers_eaten_by_code_token(parser: &Parser<'_, '_>, from: usize) -> bool {
    let source = parser.full_text().inner();
    let mut accurate = None;
    let mut accurate_loaded = false;
    let mut saw_closer = false;
    let mut pos = from.min(source.len());
    while let Some(rel) = source.get(pos..).and_then(|suffix| suffix.find("[[/")) {
        let start = pos + rel;
        let Some(rest) = source.get(start + 3..) else {
            break;
        };
        let Some(close_rel) = rest.find("]]") else {
            break;
        };
        let name = rest[..close_rel].trim();
        let end = start + 3 + close_rel + 2;
        if name.eq_ignore_ascii_case("a") || name.eq_ignore_ascii_case("anchor") {
            saw_closer = true;
            if !parser.wikidot_anchor_shielded_region_contains(start) {
                return false;
            }
            if !accurate_loaded {
                accurate = wikidot_accurate_anchor_shielded(parser);
                accurate_loaded = true;
            }
            if !wikidot_anchor_pos_is_shielded(parser, &accurate, start) {
                return false;
            }
        }
        pos = end;
    }
    saw_closer
}

fn wikidot_anchor_opener_end(source: &str, pos: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    if bytes.get(pos..pos + 2) != Some(b"[[".as_slice()) {
        return None;
    }
    if !bytes
        .get(pos + 2)
        .is_some_and(|b| b.eq_ignore_ascii_case(&b'a'))
    {
        return None;
    }
    let mut cursor = pos + 3;
    if bytes.get(cursor) == Some(&b'_') {
        cursor += 1;
    }
    if bytes.get(cursor..cursor + 2) == Some(b"]]".as_slice()) {
        return Some(cursor + 2);
    }
    if !bytes
        .get(cursor)
        .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
    {
        return None;
    }
    while bytes
        .get(cursor)
        .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
    {
        cursor += 1;
    }
    if bytes.get(cursor) == Some(&b']') {
        return None;
    }
    let rel_close = source.get(cursor..)?.find(']')?;
    let close_pos = cursor + rel_close;
    (bytes.get(close_pos..close_pos + 2) == Some(b"]]".as_slice()))
        .then_some(close_pos + 2)
}

fn wikidot_anchor_closer_end(source: &str, pos: usize) -> Option<usize> {
    source
        .as_bytes()
        .get(pos..pos + 6)
        .is_some_and(|slice| slice.eq_ignore_ascii_case(b"[[/a]]"))
        .then_some(pos + 6)
}

fn wikidot_span_contains_block_opener(span: &str) -> bool {
    wikidot_span_contains_named_block_opener(
        span,
        &[
            "table",
            "div",
            "ul",
            "ol",
            "collapsible",
            "note",
            "tabview",
            "code",
            "html",
        ],
    )
}

fn wikidot_span_contains_block_opener_except_early(span: &str) -> bool {
    wikidot_span_contains_named_block_opener(
        span,
        &["table", "div", "ul", "ol", "collapsible", "note", "tabview"],
    )
}

fn wikidot_span_contains_named_block_opener(span: &str, names: &[&str]) -> bool {
    let mut pos = 0usize;
    while let Some(rel) = span[pos..].find("[[") {
        let after = &span[pos + rel + 2..];
        let lower_len = after.floor_char_boundary(after.len().min(16));
        let head = after[..lower_len].to_ascii_lowercase();
        for &name in names {
            if let Some(rest) = head.strip_prefix(name)
                && rest.as_bytes().first().is_none_or(|b| {
                    matches!(b, b'_' | b']' | b' ' | b'\t' | b'\r' | b'\n')
                })
            {
                return true;
            }
        }
        pos += rel + 2;
    }
    false
}

fn wikidot_anchor_body_single_line(source: &str, from: usize) -> bool {
    let Some(rest) = source.get(from..) else {
        return false;
    };
    let Some(pos) = rest
        .as_bytes()
        .windows(6)
        .position(|w| w.eq_ignore_ascii_case(b"[[/a]]"))
    else {
        return false;
    };
    !rest[..pos].contains('\n')
}

fn wikidot_anchor_close_followed_by_horiz_ws_break(source: &str, from: usize) -> bool {
    let Some(rest) = source.get(from..) else {
        return false;
    };
    let Some(pos) = rest
        .as_bytes()
        .windows(6)
        .position(|w| w.eq_ignore_ascii_case(b"[[/a]]"))
    else {
        return false;
    };
    let after = &rest[pos + 6..];
    let trimmed = after.trim_start_matches([' ', '\t']);
    trimmed.len() != after.len() && trimmed.starts_with(['\n', '\r'])
}

fn wikidot_nested_scored_inner_anchor_ends_at_eof(
    parser: &Parser<'_, '_>,
    opener_start: usize,
    body_start: usize,
) -> bool {
    let depth_before = crate::parsing::parser::wikidot_anchor_block_open_depth_before(
        parser,
        opener_start,
    );
    if depth_before == 0 {
        return false;
    }
    let source = parser.full_text().inner();
    let line_start = source[..opener_start].rfind('\n').map_or(0, |idx| idx + 1);
    let line_prefix = &source[line_start..opener_start];
    let gt_count = line_prefix.bytes().take_while(|&b| b == b'>').count();
    if gt_count > 0 && line_prefix.as_bytes().get(gt_count) == Some(&b' ') {
        return false;
    }
    let needed_closers = depth_before + 1;
    let mut closers_seen = 0usize;
    let mut pos = body_start;
    let bytes = source.as_bytes();
    let mut rel_depth = 0usize;
    while pos + 6 <= source.len() {
        if bytes[pos] == b'[' && !parser.wikidot_anchor_shielded_region_contains(pos) {
            if let Some(open_end) = wikidot_anchor_opener_end(source, pos) {
                if closers_seen == 0 {
                    return false;
                }
                rel_depth += 1;
                pos = open_end;
                continue;
            }
            if let Some(close_end) = wikidot_anchor_closer_end(source, pos) {
                pos = close_end;
                if rel_depth > 0 {
                    rel_depth -= 1;
                } else {
                    closers_seen += 1;
                    if closers_seen == needed_closers {
                        let span = &source[body_start..pos];
                        if wikidot_span_contains_block_opener(span) {
                            return false;
                        }
                        return source[pos..].bytes().all(|b| matches!(b, b'\n' | b'\r'));
                    }
                }
                continue;
            }
        }
        pos += 1;
    }
    false
}

fn wikidot_anchor_at_block_start(prefix: &str) -> bool {
    if prefix.trim_matches('\n').is_empty() || prefix.ends_with("\n\n") {
        return true;
    }
    let Some(before_nl) = prefix.strip_suffix('\n') else {
        return false;
    };
    let line_start = before_nl.rfind('\n').map_or(0, |idx| idx + 1);
    let line = before_nl[line_start..].trim_end_matches([' ', '\t']);
    let Some(without_close) = line.strip_suffix("]]") else {
        return false;
    };
    let Some(open_rel) = without_close.rfind("[[") else {
        return false;
    };
    let before_open = &without_close[..open_rel];
    if !before_open.is_empty() {
        let Some(prev_close) = before_open.strip_suffix("]]") else {
            return false;
        };
        let Some(prev_open) = prev_close.rfind("[[/") else {
            return false;
        };
        let prev_name = &prev_close[prev_open + 3..];
        if prev_name.is_empty()
            || !prev_name
                .bytes()
                .all(|b| b.is_ascii_alphabetic() || b == b'_')
        {
            return false;
        }
    }
    let inner = &without_close[open_rel + 2..];
    if inner.contains(']') {
        return false;
    }
    let tag_end = inner
        .find(|c: char| c.is_ascii_whitespace())
        .unwrap_or(inner.len());
    let tag = &inner[..tag_end];
    [
        "div",
        "div_",
        "span",
        "span_",
        "size",
        "li",
        "cell",
        "hcell",
        "note",
        "collapsible",
        "tab",
        "quote",
    ]
    .iter()
    .any(|name| tag.eq_ignore_ascii_case(name))
}

fn wikidot_nested_anchor_stays_literal(source: &str, opener_start: usize) -> bool {
    let Some(prefix) = source.get(..opener_start) else {
        return false;
    };
    let para_start = prefix.rfind("\n\n").map_or(0, |idx| idx + 2);
    let bytes = source.as_bytes();
    let mut pos = para_start;
    let mut depth = 0usize;
    let mut outer_start = None;
    let mut outer_body_start = 0usize;
    while pos < opener_start {
        if bytes[pos] == b'[' {
            if let Some(end) = wikidot_anchor_opener_end(source, pos)
                && end <= opener_start
            {
                if depth == 0 {
                    outer_start = Some(pos);
                    outer_body_start = end;
                }
                depth += 1;
                pos = end;
                continue;
            }
            if let Some(end) = wikidot_anchor_closer_end(source, pos)
                && end <= opener_start
            {
                if depth > 0 {
                    depth -= 1;
                    if depth == 0 {
                        outer_start = None;
                    }
                }
                pos = end;
                continue;
            }
        }
        pos += 1;
    }
    let Some(outer_start) = outer_start else {
        return false;
    };
    if depth == 0 || wikidot_anchor_at_block_start(&source[..outer_start]) {
        return false;
    }
    let mut first_close_start = None;
    let mut scan = outer_body_start;
    while scan + 6 <= source.len() {
        if bytes[scan] == b'[' && wikidot_anchor_closer_end(source, scan).is_some() {
            first_close_start = Some(scan);
            break;
        }
        scan += 1;
    }
    let Some(first_close_start) = first_close_start else {
        return false;
    };
    if opener_start >= first_close_start {
        return false;
    }
    let body = &source[outer_body_start..first_close_start];
    if body.contains("\n\n") {
        return false;
    }
    let mut num_inner = 0usize;
    let mut body_pos = outer_body_start;
    while body_pos < first_close_start {
        if bytes[body_pos] == b'['
            && let Some(end) = wikidot_anchor_opener_end(source, body_pos)
            && end <= first_close_start
        {
            num_inner += 1;
            body_pos = end;
            continue;
        }
        body_pos += 1;
    }
    if num_inner <= 1 {
        return false;
    }
    let mut close_count = 0usize;
    let mut has_consumed_text = false;
    let mut tail_pos = first_close_start + 6;
    while close_count < num_inner && tail_pos + 6 <= source.len() {
        let mut next_close = None;
        let mut probe = tail_pos;
        while probe < source.len() {
            if bytes[probe] == b'[' {
                if wikidot_anchor_opener_end(source, probe).is_some() {
                    break;
                }
                if wikidot_anchor_closer_end(source, probe).is_some() {
                    next_close = Some(probe);
                    break;
                }
            }
            probe += 1;
        }
        let Some(close_pos) = next_close else {
            break;
        };
        if close_pos > tail_pos {
            has_consumed_text = true;
        }
        close_count += 1;
        tail_pos = close_pos + 6;
    }
    close_count > 0 && !(close_count == num_inner && !has_consumed_text)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WikidotAnchorOpenerSim {
    Claimed {
        pass: usize,
        close_end: usize,
        outer_unscored_inner_with_sibling: bool,
        is_inner_split: bool,
        inner_has_unsplit_literal: bool,
        inner_scored_before_distant_blank_close: bool,
    },
    LiteralWithUrls,
}

fn wikidot_after_sibling_scored_registers_score(
    source: &str,
    opener_start: usize,
    close_end: usize,
) -> bool {
    let line_start = source[..opener_start].rfind('\n').map_or(0, |i| i + 1);
    let line_prefix = &source[line_start..opener_start];
    let gt = line_prefix.bytes().take_while(|&b| b == b'>').count();
    if gt > 0 && line_prefix.as_bytes().get(gt) == Some(&b' ') {
        return false;
    }
    let Some(after) = source.get(close_end..) else {
        return false;
    };
    let rest = if let Some(r) = after.strip_prefix("\n\n") {
        r
    } else if let Some(r) = after.strip_prefix('\n') {
        r
    } else {
        return false;
    };
    let line_end = rest.find('\n').unwrap_or(rest.len());
    let line = &rest[..line_end];
    let trimmed = line.trim_start_matches([' ', '\t']);
    if is_wikidot_heading_line(line) || is_wikidot_void_block_line(line) {
        return true;
    }
    let lgt = line.bytes().take_while(|&b| b == b'>').count();
    if lgt > 0 && line.as_bytes().get(lgt) == Some(&b' ') {
        return true;
    }
    if let Some(after_open) = trimmed.strip_prefix("[[") {
        let tag = after_open
            .split([' ', '\t', '\n', ']'])
            .next()
            .unwrap_or("");
        if tag.eq_ignore_ascii_case("collapsible") || tag.eq_ignore_ascii_case("note") {
            return true;
        }
    }
    false
}

fn wikidot_simulate_anchor_opener(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> Option<WikidotAnchorOpenerSim> {
    let source = parser.full_text().inner();
    if source.len() > 65536 {
        return None;
    }
    let accurate = wikidot_accurate_anchor_shielded(parser);
    let bytes = source.as_bytes();
    let mut tags: Vec<(usize, usize, bool)> = Vec::new();
    let mut pos = 0usize;
    let mut target_idx = None;
    while pos + 5 <= source.len() {
        if bytes[pos] == b'[' && bytes.get(pos + 1) == Some(&b'[') {
            if !wikidot_anchor_pos_is_shielded(parser, &accurate, pos) {
                if let Some(end) = wikidot_anchor_opener_end(source, pos) {
                    if pos == opener_start {
                        target_idx = Some(tags.len());
                    }
                    tags.push((pos, end, true));
                    pos = end;
                    continue;
                }
                if let Some(end) = wikidot_anchor_closer_end(source, pos) {
                    tags.push((pos, end, false));
                    pos = end;
                    continue;
                }
            }
            pos += 2;
            continue;
        }
        pos += 1;
    }
    let target_idx = target_idx?;
    if tags.len() < 3 {
        return None;
    }
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum TagState {
        Free,
        Claimed(usize),
        LiteralWithUrls,
        LiteralPlain,
    }
    let mut state = vec![TagState::Free; tags.len()];
    let mut close_end_for = vec![0usize; tags.len()];
    let mut outer_unscored_inner_with_sibling = vec![false; tags.len()];
    let mut is_inner_split = vec![false; tags.len()];
    let mut inner_has_unsplit_literal = vec![false; tags.len()];
    let mut inner_scored_before_distant_blank_close = vec![false; tags.len()];
    for pass in 0..16 {
        let mut changed = false;
        let mut i = 0usize;
        while i < tags.len() {
            if !tags[i].2 || state[i] != TagState::Free {
                i += 1;
                continue;
            }
            let Some(j) =
                ((i + 1)..tags.len()).find(|&k| !tags[k].2 && state[k] == TagState::Free)
            else {
                break;
            };
            if pass > 0 && ((i + 1)..j).any(|k| matches!(state[k], TagState::Claimed(_)))
            {
                i += 1;
                continue;
            }
            let inner: Vec<usize> = ((i + 1)..j)
                .filter(|&k| tags[k].2 && state[k] == TagState::Free)
                .collect();
            if inner.is_empty() {
                state[i] = TagState::Claimed(pass);
                state[j] = TagState::Claimed(pass);
                close_end_for[i] = tags[j].1;
                changed = true;
                i = j + 1;
                continue;
            }
            let num_inner = inner.len();
            let mut close_count = 0usize;
            let mut extra_closers = Vec::new();
            let mut consumed_text_empty = true;
            let mut prev_close_end = tags[j].1;
            let mut scan_idx = j + 1;
            while close_count < num_inner {
                let mut found = false;
                let modes: &[bool] = if close_count == 0 {
                    &[true, false]
                } else {
                    &[true]
                };
                for &balanced_mode in modes {
                    let mut rel_depth = 0usize;
                    let mut k = scan_idx;
                    while k < tags.len() {
                        if state[k] != TagState::Free {
                            k += 1;
                            continue;
                        }
                        if !tags[k].2 {
                            if rel_depth > 0 {
                                rel_depth -= 1;
                            } else {
                                if tags[k].0 > prev_close_end {
                                    consumed_text_empty = false;
                                }
                                extra_closers.push(k);
                                prev_close_end = tags[k].1;
                                scan_idx = k + 1;
                                close_count += 1;
                                found = true;
                                break;
                            }
                        } else if balanced_mode || rel_depth == 0 {
                            rel_depth += 1;
                        }
                        k += 1;
                    }
                    if found {
                        break;
                    }
                }
                if !found {
                    break;
                }
            }
            let _ = consumed_text_empty;
            let split_count = close_count;
            state[i] = TagState::Claimed(pass);
            state[j] = TagState::Claimed(pass);
            close_end_for[i] = tags[j].1;
            if pass == 0
                && split_count > 0
                && !extra_closers.is_empty()
                && inner.last().is_some_and(|&in_k| {
                    source.as_bytes().get(tags[in_k].0 + 3) != Some(&b'_')
                })
                && let Some(&last_ec) = extra_closers.last()
                && ((j + 1)..last_ec).any(|k| tags[k].2 && state[k] == TagState::Free)
            {
                outer_unscored_inner_with_sibling[i] = true;
            }
            for &ec in &extra_closers {
                state[ec] = TagState::Claimed(pass);
            }
            let has_unclosed = close_count < num_inner;
            for (idx, &in_k) in inner.iter().enumerate() {
                if idx < split_count {
                    state[in_k] = TagState::Claimed(pass);
                    close_end_for[in_k] = tags[j].1;
                    is_inner_split[in_k] = true;
                    if has_unclosed && idx + 1 == split_count {
                        inner_has_unsplit_literal[in_k] = true;
                    }
                    if idx + 1 == split_count
                        && source.as_bytes().get(tags[i].0 + 3) != Some(&b'_')
                        && source.as_bytes().get(tags[in_k].0 + 3) == Some(&b'_')
                        && let Some(&first_ec) = extra_closers.first()
                        && source[tags[j].1..tags[first_ec].0].starts_with("\n\n")
                        && !source[tags[j].1..tags[first_ec].0].trim().is_empty()
                    {
                        inner_scored_before_distant_blank_close[in_k] = true;
                    }
                } else if has_unclosed {
                    state[in_k] = TagState::LiteralWithUrls;
                } else {
                    state[in_k] = TagState::LiteralPlain;
                }
            }
            changed = true;
            i = scan_idx;
        }
        if !changed {
            break;
        }
    }
    match state[target_idx] {
        TagState::Claimed(pass) => Some(WikidotAnchorOpenerSim::Claimed {
            pass,
            close_end: close_end_for[target_idx],
            outer_unscored_inner_with_sibling: outer_unscored_inner_with_sibling
                [target_idx],
            is_inner_split: is_inner_split[target_idx],
            inner_has_unsplit_literal: inner_has_unsplit_literal[target_idx],
            inner_scored_before_distant_blank_close:
                inner_scored_before_distant_blank_close[target_idx],
        }),
        TagState::LiteralWithUrls => Some(WikidotAnchorOpenerSim::LiteralWithUrls),
        TagState::Free | TagState::LiteralPlain => None,
    }
}

fn parse_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Parsing anchor block (name '{name}', in-head {in_head}, star {flag_star})");
    assert_block_name(&BLOCK_ANCHOR, name);
    if parser.settings().layout.legacy() && flag_star {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let arguments = parser.get_head_map_wikidot(&BLOCK_ANCHOR, in_head)?;
    let injected_footer = parser.settings().layout.legacy()
        && parser.full_text().inner()[opener_start..parser.current().span.start]
            .contains(crate::tree::WIKIDOT_FOOTNOTE_ATTRIBUTE_INJECTION_SENTINEL);
    if injected_footer {
        parser.set_footnote_block();
    }
    if parser.settings().layout.legacy()
        && parser.fused_name_residual().is_some()
        && clear_wikidot_space_only_fused_open(parser, opener_start, name)?
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy() && !parser.has_body_end_block(&BLOCK_ANCHOR) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let sim_opener =
        if parser.settings().layout.legacy() && name.eq_ignore_ascii_case("a") {
            wikidot_simulate_anchor_opener(parser, opener_start)
        } else {
            None
        };
    if parser.settings().layout.legacy()
        && name.eq_ignore_ascii_case("a")
        && matches!(sim_opener, Some(WikidotAnchorOpenerSim::LiteralWithUrls))
    {
        return Err(parser.make_err(ParseErrorKind::AnchorBlockWithInsufficientClosers));
    }
    if (name.eq_ignore_ascii_case("a") || name.eq_ignore_ascii_case("anchor"))
        && !flag_score
    {
        let remaining = crate::parsing::parser::wikidot_remaining_anchor_closer_markers(
            parser,
            opener_start,
            parser.settings().layout.legacy(),
        );
        let depth_before = crate::parsing::parser::wikidot_anchor_block_open_depth_before(
            parser,
            opener_start,
        );
        if remaining <= depth_before
            && !matches!(sim_opener, Some(WikidotAnchorOpenerSim::Claimed { .. }))
            && !(parser.settings().layout.legacy()
                && wikidot_unshielded_anchor_has_closer(parser, opener_start))
        {
            return Err(
                parser.make_err(ParseErrorKind::AnchorBlockWithInsufficientClosers)
            );
        }
    }
    // A greedy iframe URL tail can absorb the anchor's only closer; live then
    // leaves the opener literal instead of dropping the open tag.
    if parser.settings().layout.legacy()
        && parser.wikidot_greedy_tail_eats_closers(opener_start, &["a", "anchor"])
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && (name.eq_ignore_ascii_case("a") || name.eq_ignore_ascii_case("anchor"))
        && anchor_closers_eaten_by_code_token(parser, opener_start)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let mut attributes = if parser.settings().layout.legacy() {
        arguments.to_wikidot_anchor_attribute_map(parser.settings())
    } else {
        arguments.to_attribute_map(parser.settings())
    };
    if injected_footer {
        attributes.insert_raw(
            cow!(crate::tree::WIKIDOT_FOOTNOTE_ATTRIBUTE_INJECTION_MARKER),
            cow!(""),
        );
    }

    let target = if flag_star {
        Some(AnchorTarget::NewTab)
    } else {
        None
    };

    let legacy = parser.settings().layout.legacy();
    let source = parser.full_text().inner();
    let body_source_start = parser.current().span.start;
    let anchor_body_start = source
        .get(..body_source_start)
        .and_then(|source| source.rfind("]]"))
        .map(|close| close + 2);

    if legacy && name.eq_ignore_ascii_case("a") {
        if !matches!(sim_opener, Some(WikidotAnchorOpenerSim::Claimed { .. }))
            && wikidot_nested_anchor_stays_literal(source, opener_start)
            && let Some(head_source) = source.get(opener_start..body_source_start)
        {
            let mut literal_attributes = AttributeMap::new();
            literal_attributes.insert(
                WIKIDOT_LITERAL_NESTED_ANCHOR_ATTRIBUTE,
                Cow::Borrowed(head_source),
            );
            parser.enter_wikidot_anchor_body();
            return ok!(Element::Partial(PartialElement::InlineAnchorOpen(
                literal_attributes,
                None,
            )));
        }
        let is_inner_split = matches!(
            sim_opener,
            Some(WikidotAnchorOpenerSim::Claimed {
                is_inner_split: true,
                ..
            })
        );
        if flag_score
            && !is_inner_split
            && let Some(kind) = wikidot_classify_scored_anchor_block_body(
                source,
                opener_start,
                body_source_start,
            )
        {
            return parse_wikidot_scored_anchor_block_body(
                parser,
                opener_start,
                attributes,
                target,
                kind,
            );
        }
        if flag_score
            && !is_inner_split
            && let Some((inner_open_start, inner_close_start, outer_close_start)) =
                wikidot_classify_scored_anchor_inline_bq_nested_anchor(
                    source,
                    opener_start,
                    body_source_start,
                )
        {
            return parse_wikidot_scored_anchor_inline_bq_nested_anchor(
                parser,
                attributes,
                target,
                inner_open_start,
                inner_close_start,
                outer_close_start,
            );
        }
        if flag_score
            && !is_inner_split
            && let Some(spec) = wikidot_classify_scored_anchor_sibling_native_list_split(
                source,
                body_source_start,
            )
        {
            return parse_wikidot_scored_anchor_sibling_native_list_split(
                parser, attributes, target, spec,
            );
        }
        if flag_score
            && !is_inner_split
            && let Some(spec) =
                wikidot_classify_scored_anchor_nested_unscored_native_list_split(
                    source,
                    body_source_start,
                )
        {
            return parse_wikidot_scored_anchor_nested_unscored_native_list_split(
                parser, attributes, target, spec,
            );
        }
        if flag_score
            && !is_inner_split
            && let Some(spec) =
                wikidot_classify_scored_anchor_nested_deflist_sibling_split(
                    source,
                    body_source_start,
                )
        {
            return parse_wikidot_scored_anchor_nested_deflist_sibling_split(
                parser, attributes, target, spec,
            );
        }
        if flag_score
            && !is_inner_split
            && (parser.wikidot_line_follows_block()
                || source[..opener_start]
                    .strip_suffix('\n')
                    .and_then(|before| before.rsplit('\n').next())
                    .is_some_and(is_wikidot_heading_line))
            && source[..opener_start].ends_with('\n')
            && !parser.in_wikidot_collapsible()
            && !parser.in_footnote()
            && !wikidot_anchor_close_followed_by_horiz_ws_break(
                source,
                parser.current().span.start,
            )
            && let Some((close_start, close_end)) =
                wikidot_post_block_scored_anchor_blank_tail(source, body_source_start)
        {
            return parse_wikidot_post_block_scored_anchor_blank_tail(
                parser,
                attributes,
                target,
                close_start,
                close_end,
            );
        }
        if !flag_score
            && let Some((openers, closers)) =
                wikidot_classify_unscored_anchor_native_list_scored_split(
                    source,
                    opener_start,
                    body_source_start,
                )
        {
            return parse_wikidot_unscored_anchor_native_list_scored_split(
                parser, attributes, target, &openers, &closers,
            );
        }
        if !flag_score
            && let Some((openers, closers)) =
                wikidot_classify_unscored_anchor_nested_scored_split(
                    source,
                    body_source_start,
                )
        {
            return parse_wikidot_unscored_anchor_nested_scored_split(
                parser, attributes, target, &openers, &closers,
            );
        }
        if !flag_score
            && let Some((inner_open_start, inner_close_start, outer_close_start)) =
                wikidot_classify_unscored_anchor_distant_scored_split(
                    source,
                    body_source_start,
                )
        {
            return parse_wikidot_unscored_anchor_distant_scored_split(
                parser,
                attributes,
                target,
                inner_open_start,
                inner_close_start,
                outer_close_start,
            );
        }
        let mut attributes = attributes;
        let after_explicit_list =
            flag_score && wikidot_immediately_after_explicit_list(parser, opener_start);
        let line_start_for_bq = source[..opener_start].rfind('\n').map_or(0, |i| i + 1);
        let bq_prefix = &source[line_start_for_bq..opener_start];
        let bq_gt = bq_prefix.bytes().take_while(|&b| b == b'>').count();
        let in_bq_line = bq_gt > 0 && bq_prefix.as_bytes().get(bq_gt) == Some(&b' ');
        let suppress_sibling_score = flag_score
            && !in_bq_line
            && matches!(
                sim_opener,
                Some(WikidotAnchorOpenerSim::Claimed { pass, close_end, .. })
                    if pass > 0
                        && !wikidot_after_sibling_scored_registers_score(
                            source,
                            opener_start,
                            close_end,
                        )
            );
        let suppress_outer_sibling_score = flag_score
            && !in_bq_line
            && matches!(
                sim_opener,
                Some(WikidotAnchorOpenerSim::Claimed {
                    pass: 0,
                    outer_unscored_inner_with_sibling: true,
                    ..
                })
            );
        let suppress_distant_blank_inner_score = flag_score
            && matches!(
                sim_opener,
                Some(WikidotAnchorOpenerSim::Claimed {
                    inner_scored_before_distant_blank_close: true,
                    ..
                })
            );
        let unsplit_scored_inner = flag_score
            && matches!(
                sim_opener,
                Some(WikidotAnchorOpenerSim::Claimed {
                    inner_has_unsplit_literal: true,
                    ..
                })
            );
        if suppress_sibling_score
            && let Some(WikidotAnchorOpenerSim::Claimed { close_end, .. }) = sim_opener
        {
            let line_start = source[..opener_start].rfind('\n').map_or(0, |i| i + 1);
            let line_prefix =
                source[line_start..opener_start].trim_start_matches([' ', '\t']);
            let in_list_line = line_prefix.starts_with("* ")
                || line_prefix.starts_with("# ")
                || (line_prefix.starts_with(':') && line_prefix[1..].contains(": "));
            let in_deferred_outer_list_line = in_list_line && {
                let lower = line_prefix.to_ascii_lowercase();
                let opens = lower.matches("[[a ").count()
                    + lower.matches("[[a_").count()
                    + lower.matches("[[a]]").count();
                let closes = lower.matches("[[/a]]").count();
                opens == closes
            };
            let after = source.get(close_end..).unwrap_or("");
            let collapses_single_nl = !in_list_line
                && after.starts_with('\n')
                && !after.starts_with("\n\n")
                && after.len() > 1;
            let collapses_deferred_list_nl = in_deferred_outer_list_line
                && after.starts_with('\n')
                && !after.starts_with("\n\n\n")
                && {
                    let rest = after.strip_prefix("\n\n").unwrap_or(&after[1..]);
                    let next_line = rest.split('\n').next().unwrap_or("");
                    let next_trimmed = next_line.trim_start_matches([' ', '\t']);
                    next_trimmed.starts_with("* ")
                        || next_trimmed.starts_with("# ")
                        || (next_trimmed.starts_with(':')
                            && next_trimmed[1..].contains(": "))
                };
            if collapses_single_nl || collapses_deferred_list_nl {
                let close_start = close_end - 6;
                let mut body_elements = Vec::new();
                let mut errors = Vec::new();
                while parser.current().token != Token::InputEnd
                    && parser.current().span.start < close_start
                {
                    let (elems, errs, _) =
                        crate::parsing::consume::consume(parser)?.into();
                    errors.extend(errs);
                    body_elements.extend(elems);
                }
                let _ = parser.get_end_block()?;
                let mut trailing_marker = None;
                if matches!(
                    parser.current().token,
                    Token::LineBreak | Token::ParagraphBreak
                ) {
                    parser.step()?;
                    parser.clear_start_of_line();
                    if collapses_deferred_list_nl
                        && matches!(
                            parser.current().token,
                            Token::BulletItem | Token::NumberedItem
                        )
                    {
                        trailing_marker = Some(parser.current().slice);
                        parser.step()?;
                        parser.clear_start_of_line();
                    }
                }
                let anchor_elem = Element::Anchor {
                    elements: body_elements,
                    attributes,
                    target,
                };
                if let Some(marker) = trailing_marker {
                    return ok!(
                        true;
                        Elements::Multiple(vec![anchor_elem, Element::Text(Cow::Borrowed(marker))]),
                        errors
                    );
                }
                return ok!(true; anchor_elem, errors);
            }
        }
        let nested_scored_eof = flag_score
            && !suppress_sibling_score
            && !suppress_distant_blank_inner_score
            && wikidot_nested_scored_inner_anchor_ends_at_eof(
                parser,
                opener_start,
                body_source_start,
            );
        if flag_score {
            if !suppress_sibling_score
                && !suppress_outer_sibling_score
                && !suppress_distant_blank_inner_score
                && !wikidot_scored_anchor_leads_explicit_list_with_scored_tail(
                    source,
                    body_source_start,
                )
                && !wikidot_scored_anchor_in_demoted_div_before_explicit_list(
                    source,
                    opener_start,
                    body_source_start,
                )
            {
                attributes.insert(WIKIDOT_SCORE_ANCHOR_ATTRIBUTE, cow!(""));
            }
            if wikidot_preceded_by_underscore_break(source, opener_start, 2) {
                attributes.insert(WIKIDOT_SCORE_KEEP_PRECEDING_BREAK_ATTRIBUTE, cow!(""));
            }
            if suppress_distant_blank_inner_score {
                attributes.insert_raw(cow!("data-ftml-distant-scored-close"), cow!(""));
            }
            if unsplit_scored_inner {
                attributes.insert_raw(cow!("data-ftml-unsplit-scored-anchor"), cow!(""));
            }
            if let Some(close_start) =
                wikidot_matching_anchor_close_start(source, body_source_start)
            {
                if wikidot_preceded_by_underscore_break(source, close_start, 1) {
                    attributes
                        .insert(WIKIDOT_SCORE_KEEP_CLOSING_BREAK_ATTRIBUTE, cow!(""));
                }
                if let Some(after_close) = source.get(close_start + 6..) {
                    let bytes = after_close.as_bytes();
                    if bytes.len() >= 3
                        && matches!(bytes[0], b' ' | b'\t')
                        && bytes[1] == b'_'
                        && matches!(bytes[2], b'\r' | b'\n')
                    {
                        attributes.insert(
                            WIKIDOT_SCORE_KEEP_TRAILING_BREAK_ATTRIBUTE,
                            cow!(""),
                        );
                    }
                }
            }
            if after_explicit_list {
                attributes.insert(WIKIDOT_SCORE_ANCHOR_AFTER_LIST_ATTRIBUTE, cow!(""));
            }
            match wikidot_newlines_after_anchor_close(source, opener_start) {
                Some(1) => {
                    attributes.insert(
                        WIKIDOT_SCORE_ANCHOR_AFTER_ANCHOR_BREAK_ATTRIBUTE,
                        cow!(""),
                    );
                }
                Some(n) if n >= 2 => {
                    attributes.insert(
                        WIKIDOT_SCORE_ANCHOR_AFTER_ANCHOR_BLANK_ATTRIBUTE,
                        cow!(""),
                    );
                }
                _ => {}
            }
            let starts_next_physical_line = matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak
            );
            if starts_next_physical_line || arguments.has_empty_key() {
                attributes.insert(WIKIDOT_SCORE_ANCHOR_UNWRAPPED_ATTRIBUTE, cow!(""));
            }
        }
        let source = parser.full_text().inner();
        let head_start = opener_start + 2;
        let fused_surplus = parser.fused_name_residual().is_some_and(|position| {
            position == head_start + name.len() + 3
                && source.get(head_start..head_start + name.len()) == Some(name)
                && source.as_bytes().get(head_start + name.len()) == Some(&b']')
        });
        if fused_surplus {
            parser.clear_fused_name_residual();
        }
        if nested_scored_eof
            || (flag_score
                && parser.wikidot_line_follows_block()
                && source[..opener_start].ends_with('\n')
                && !wikidot_anchor_close_followed_by_horiz_ws_break(
                    source,
                    parser.current().span.start,
                ))
            || (flag_score
                && !parser.in_wikidot_collapsible()
                && !parser.in_footnote()
                && !wikidot_prefix_has_unclosed_tab_or_collapsible(
                    &source[..opener_start],
                )
                && wikidot_scored_anchor_followed_by_bare_block(
                    source,
                    body_source_start,
                ))
        {
            parser.mark_wikidot_bare_div_literal();
        }
        parser.enter_wikidot_anchor_body();
        let anchor =
            Element::Partial(PartialElement::InlineAnchorOpen(attributes, target));
        if fused_surplus {
            return ok!(Elements::Multiple(vec![anchor, text!("]")]));
        }
        if flag_score {
            let starts_with_blank_line = parser.current().token == Token::ParagraphBreak
                || (parser.current().token == Token::Whitespace
                    && parser
                        .look_ahead(0)
                        .is_some_and(|token| token.token == Token::ParagraphBreak));
            if starts_with_blank_line {
                loop {
                    if parser.current().token == Token::Whitespace
                        && parser.look_ahead(0).is_some_and(|token| {
                            matches!(
                                token.token,
                                Token::LineBreak | Token::ParagraphBreak
                            )
                        })
                    {
                        parser.step()?;
                    }
                    if matches!(
                        parser.current().token,
                        Token::LineBreak | Token::ParagraphBreak
                    ) {
                        parser.step()?;
                    } else {
                        break;
                    }
                }
                return ok!(anchor);
            }
            if parser.current().token == Token::LineBreak
                && (wikidot_next_line_starts_native_list(parser)
                    || wikidot_next_line_starts_pipe_table_or_deflist(parser)
                    || (parser.in_wikidot_single_line_content()
                        && wikidot_preceded_by_native_list_or_deflist_line(
                            &source[..opener_start],
                        )
                        && wikidot_next_line_is_scored_anchor_inline_cont(parser)))
            {
                parser.step()?;
                parser.clear_start_of_line();
                return ok!(anchor);
            }
        }
        let skip_leading_ws = if flag_score {
            true
        } else {
            follows_separator_or_line_start(&parser.full_text().inner()[..opener_start])
        };
        if flag_score && in_head {
            wikidot_skip_scored_anchor_blank_leading_ws(parser, opener_start);
        }
        if in_head
            && parser.current().token == Token::Whitespace
            && skip_leading_ws
            && !parser.look_ahead(0).is_some_and(|token| {
                matches!(token.token, Token::LineBreak | Token::ParagraphBreak)
            })
            && wikidot_anchor_body_single_line(
                parser.full_text().inner(),
                parser.current().span.end,
            )
        {
            parser.step()?;
        }
        let leading_break_separator = in_head
            && !flag_score
            && parser.current().token == Token::Whitespace
            && parser
                .look_ahead(0)
                .is_some_and(|token| token.token == Token::LineBreak);
        if !in_head || leading_break_separator {
            let source = parser.full_text().inner();
            let leading_separator = source[..parser.current().span.start]
                .rfind("]]")
                .map(|close| close + 2)
                .is_some_and(|body_start| {
                    source[body_start..].starts_with(is_ascii_separator)
                        && !follows_separator_or_line_start(&source[..opener_start])
                });
            if leading_separator {
                return ok!(Elements::Multiple(vec![text!(" "), anchor]));
            }
        }
        if let Some(outer_attrs) =
            wikidot_deferred_outer_anchor_duplicate_prefix(source, opener_start)
        {
            let close_outer =
                Element::Partial(PartialElement::InlineAnchorClose(cow!("")));
            let reopen_outer =
                Element::Partial(PartialElement::InlineAnchorOpen(outer_attrs, None));
            return ok!(Elements::Multiple(vec![close_outer, reopen_outer, anchor]));
        }
        return ok!(anchor);
    }

    let (mut elements, errors, paragraph_safe) =
        parser.get_body_elements(&BLOCK_ANCHOR, false)?.into();
    let fused_close = parser.wikidot_body_closed_with_fused_close(&BLOCK_ANCHOR);
    let body_source = anchor_body_start.and_then(|start| {
        let close_end = parser.current().span.start;
        let close_start = source.get(..close_end)?.rfind("[[/")?;
        source.get(start..close_start)
    });
    let body_has_content =
        body_source.is_some_and(|body| !body.trim_matches(is_ascii_separator).is_empty());
    let leading_separator = legacy
        && body_source.is_some_and(|body| body.starts_with(is_ascii_separator))
        && !follows_separator_or_line_start(&source[..opener_start]);
    let trailing_separator = legacy
        && body_has_content
        && body_source.is_some_and(|body| body.ends_with(is_ascii_separator))
        && !matches!(
            parser.current().token,
            Token::Whitespace
                | Token::LineBreak
                | Token::ParagraphBreak
                | Token::InputEnd
        );
    if legacy && body_source.is_some_and(|body| body.starts_with(is_ascii_separator)) {
        trim_leading_separator(&mut elements);
    }
    if legacy && body_source.is_some_and(|body| body.ends_with(is_ascii_separator)) {
        trim_trailing_separator(&mut elements);
    }
    if flag_score {
        strip_newlines(&mut elements);
        if parser.settings().layout.legacy()
            && matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak
            )
        {
            parser.step()?;
        }
    }

    let element = Element::Anchor {
        elements,
        attributes,
        target,
    };
    let output = match (leading_separator, trailing_separator) {
        (false, false) => Elements::Single(element),
        (true, false) => Elements::Multiple(vec![text!(" "), element]),
        (false, true) => Elements::Multiple(vec![element, text!(" ")]),
        (true, true) => Elements::Multiple(vec![text!(" "), element, text!(" ")]),
    };

    let output = if fused_close {
        match output {
            Elements::Single(element) => Elements::Multiple(vec![element, text!("]")]),
            Elements::Multiple(mut elements) => {
                elements.push(text!("]"));
                Elements::Multiple(elements)
            }
            Elements::None => Elements::Multiple(vec![text!("]")]),
        }
    } else {
        output
    };

    success_elements_with_paragraph_safety(
        paragraph_safe || (flag_score && parser.settings().layout.legacy()),
        output,
        errors,
    )
}

#[inline(never)]
fn wikidot_prefix_has_unclosed_span_or_size(prefix: &str) -> bool {
    let lower = prefix.to_ascii_lowercase();
    let span_opens = lower.matches("[[span").count();
    let span_closes = lower.matches("[[/span]]").count();
    let size_opens = lower.matches("[[size").count();
    let size_closes = lower.matches("[[/size]]").count();
    span_opens > span_closes || size_opens > size_closes
}

#[inline(never)]
fn wikidot_deferred_outer_anchor_duplicate_prefix<'t>(
    source: &'t str,
    opener_start: usize,
) -> Option<AttributeMap<'t>> {
    let line_start = source[..opener_start].rfind('\n').map_or(0, |i| i + 1);
    let line_prefix = &source[line_start..opener_start];
    let trimmed_prefix = line_prefix.trim_start_matches([' ', '\t']);
    let is_list_marker = trimmed_prefix == "* " || trimmed_prefix == "# ";
    let is_bq_marker = {
        let gt = line_prefix.bytes().take_while(|&b| b == b'>').count();
        gt > 0
            && line_prefix.as_bytes().get(gt) == Some(&b' ')
            && line_prefix[gt + 1..]
                .bytes()
                .all(|b| b == b' ' || b == b'\t')
    };
    if !is_list_marker && !is_bq_marker {
        return None;
    }
    // Scan from start of paragraph/block to find the enclosing unclosed unscored [[a ...]]
    let bytes = source.as_bytes();
    let mut pos = 0usize;
    let mut stack: Vec<(usize, usize, bool)> = Vec::new();
    while pos < opener_start {
        if bytes[pos] == b'[' {
            if let Some(end) = wikidot_anchor_opener_end(source, pos)
                && end <= opener_start
            {
                let is_scored = bytes.get(pos + 3) == Some(&b'_');
                stack.push((pos, end, is_scored));
                pos = end;
                continue;
            }
            if let Some(end) = wikidot_anchor_closer_end(source, pos)
                && end <= opener_start
            {
                stack.pop();
                pos = end;
                continue;
            }
        }
        pos += 1;
    }
    if stack.len() != 1 {
        return None;
    }
    let (outer_start, outer_end, outer_scored) = stack[0];
    if outer_scored
        || wikidot_prefix_has_unclosed_span_or_size(&source[..outer_start])
        || !wikidot_anchor_at_block_start(&source[..outer_start])
    {
        return None;
    }
    let between = &source[outer_end..opener_start];
    if !between.starts_with('\n') || between.contains("\n\n") || between.contains("[[") {
        return None;
    }
    if is_bq_marker {
        let before_this_line = &source[outer_end..line_start];
        if before_this_line.lines().any(|l| l.starts_with("> ")) {
            return None;
        }
        let this_line_end = source[opener_start..]
            .find('\n')
            .map_or(source.len(), |i| opener_start + i);
        if let Some(next_line) = source.get(this_line_end + 1..)
            && next_line.starts_with("> ")
        {
            return None;
        }
    }
    // Parse simple key="value" attributes from the outer [[a ...]] head
    let head = source[outer_start + 2..outer_end - 2].trim();
    let rest = head
        .strip_prefix("a")
        .or_else(|| head.strip_prefix("A"))?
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
            let end = cur
                .find(|c: char| c.is_ascii_whitespace())
                .unwrap_or(cur.len());
            (&cur[..end], &cur[end..])
        };
        if !key.is_empty() {
            attrs.insert_raw(Cow::Borrowed(key), Cow::Borrowed(val));
        }
        cur = next;
    }
    Some(attrs)
}

#[inline(never)]
fn wikidot_classify_unscored_anchor_native_list_scored_split(
    source: &str,
    opener_start: usize,
    body_start: usize,
) -> Option<WikidotAnchorOpenersAndClosers> {
    if wikidot_prefix_has_unclosed_span_or_size(&source[..opener_start])
        || !wikidot_anchor_at_block_start(&source[..opener_start])
    {
        return None;
    }
    let bytes = source.as_bytes();
    let mut pos = body_start;
    let mut openers = Vec::new();
    let mut closers = Vec::new();
    while pos + 6 <= source.len() {
        if bytes[pos] == b'[' {
            if let Some(open_end) = wikidot_anchor_opener_end(source, pos) {
                openers.push((pos, open_end, bytes.get(pos + 3) == Some(&b'_')));
                pos = open_end;
                continue;
            }
            if let Some(end) = wikidot_anchor_closer_end(source, pos) {
                closers.push((pos, end));
                pos = end;
                break;
            }
        }
        pos += 1;
    }
    if openers.is_empty()
        || closers.is_empty()
        || !openers.last().is_some_and(|&(_, _, is_scored)| is_scored)
    {
        return None;
    }
    // Find remaining closers (allowing balanced sibling [[a...]]...[[/a]] pairs in tail)
    let needed_closers = openers.len() + 1;
    let mut rel_depth = 0usize;
    while closers.len() < needed_closers && pos + 6 <= source.len() {
        if bytes[pos] == b'[' {
            if let Some(open_end) = wikidot_anchor_opener_end(source, pos) {
                rel_depth += 1;
                pos = open_end;
                continue;
            }
            if let Some(end) = wikidot_anchor_closer_end(source, pos) {
                if rel_depth > 0 {
                    rel_depth -= 1;
                } else {
                    closers.push((pos, end));
                }
                pos = end;
                continue;
            }
        }
        pos += 1;
    }
    if closers.len() != needed_closers || rel_depth != 0 {
        return None;
    }
    let lead = &source[body_start..openers[0].0];
    if !lead.starts_with('\n') || lead.contains("\n\n") || lead.contains("[[") {
        return None;
    }
    let lead_lines: Vec<&str> = lead[1..].split('\n').collect();
    if lead_lines.is_empty() {
        return None;
    }
    for (idx, line) in lead_lines.iter().enumerate() {
        let is_list = line.starts_with("* ") || line.starts_with("# ");
        if !is_list {
            return None;
        }
        if idx + 1 == lead_lines.len() && *line != "* " && *line != "# " {
            return None;
        }
    }
    for (idx, &(_, open_end, _)) in openers.iter().enumerate() {
        let seg_end = if idx + 1 < openers.len() {
            openers[idx + 1].0
        } else {
            closers[0].0
        };
        let seg = &source[open_end..seg_end];
        if seg.contains('\n') || seg.contains("[[") {
            return None;
        }
    }
    let last_tail = &source[closers[openers.len() - 1].1..closers[openers.len()].0];
    if !last_tail.ends_with('\n') || last_tail.contains("\n\n") {
        return None;
    }
    // Ensure intermediate closers have empty or inline-only gaps
    for ci in 0..(openers.len() - 1) {
        let gap = &source[closers[ci].1..closers[ci + 1].0];
        if gap.contains('\n') || gap.contains("[[") {
            return None;
        }
    }
    Some((openers, closers))
}

#[inline(never)]
fn parse_wikidot_unscored_anchor_native_list_scored_split<'r, 't>(
    parser: &mut Parser<'r, 't>,
    outer_attributes: AttributeMap<'t>,
    outer_target: Option<AnchorTarget>,
    openers: &[(usize, usize, bool)],
    closers: &[(usize, usize)],
) -> ParseResult<'r, 't, Elements<'t>> {
    let source = parser.full_text().inner();
    let lead_start = parser.current().span.start;
    let lead = &source[lead_start..openers[0].0];
    // Advance parser cursor to openers[0].0 without triggering List rule
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < openers[0].0
    {
        parser.step()?;
    }
    let mut outer_elements = Vec::new();
    let trimmed_lead = lead.strip_suffix(' ').unwrap_or(lead);
    let hoisted_space = trimmed_lead.len() != lead.len();
    for (idx, part) in trimmed_lead.split('\n').enumerate() {
        if idx > 0 {
            outer_elements.push(Element::LineBreak);
        }
        if !part.is_empty() {
            outer_elements.push(Element::Text(Cow::Borrowed(part)));
        }
    }
    let mut out = Vec::new();
    out.push(Element::Anchor {
        elements: outer_elements,
        attributes: outer_attributes,
        target: outer_target,
    });
    if hoisted_space {
        out.push(text!(" "));
    }
    let mut errors = Vec::new();
    for (idx, &(_, _, seg_scored)) in openers.iter().enumerate() {
        let block_head = parser.get_block_name(false)?;
        let seg_args = parser.get_head_map_wikidot(&BLOCK_ANCHOR, block_head.in_head)?;
        let mut seg_attributes =
            seg_args.to_wikidot_anchor_attribute_map(parser.settings());
        if seg_scored {
            seg_attributes.insert(WIKIDOT_SCORE_ANCHOR_ATTRIBUTE, cow!(""));
        }
        let seg_end = if idx + 1 < openers.len() {
            openers[idx + 1].0
        } else {
            closers[0].0
        };
        let mut seg_elements = Vec::new();
        while parser.current().token != Token::InputEnd
            && parser.current().span.start < seg_end
        {
            let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
            errors.extend(errs);
            seg_elements.extend(elems);
        }
        let mut seg_hoisted = false;
        if let Some(Element::Text(last)) = seg_elements.last_mut() {
            let trimmed = last.trim_end_matches(' ');
            if trimmed.len() != last.len() {
                seg_hoisted = true;
                if trimmed.is_empty() {
                    seg_elements.pop();
                } else {
                    let len = trimmed.len();
                    last.to_mut().truncate(len);
                }
            }
        }
        out.push(Element::Anchor {
            elements: seg_elements,
            attributes: seg_attributes,
            target: None,
        });
        if seg_hoisted {
            out.push(text!(" "));
        }
    }
    // Consume all inner closers
    for ci in 0..openers.len() {
        let _ = parser.get_end_block()?;
        if ci + 1 < openers.len() {
            let next_close = closers[ci + 1].0;
            while parser.current().token != Token::InputEnd
                && parser.current().span.start < next_close
            {
                let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
                errors.extend(errs);
                out.extend(elems);
            }
        }
    }
    // Consume tail up to outer closer
    let outer_close_start = closers[openers.len()].0;
    let mut tail_elements = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < outer_close_start
    {
        let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        tail_elements.extend(elems);
    }
    let _ = parser.get_end_block()?;
    while matches!(
        tail_elements.last(),
        Some(Element::LineBreak | Element::LineBreaks(_))
    ) {
        tail_elements.pop();
    }
    out.extend(tail_elements);
    ok!(false; Elements::Multiple(out), errors)
}

fn trim_leading_separator(elements: &mut Vec<Element<'_>>) {
    while let Some(Element::Text(text)) = elements.first_mut() {
        let trimmed = text.trim_start_matches(is_ascii_separator).len();
        if trimmed == text.len() {
            return;
        }
        if trimmed == 0 {
            elements.remove(0);
        } else {
            let start = text.len() - trimmed;
            text.to_mut().drain(..start);
            return;
        }
    }
}

fn wikidot_prefix_has_unclosed_tab_or_collapsible(prefix: &str) -> bool {
    let lower = prefix.to_ascii_lowercase();
    let open_tabs = lower.matches("[[tab ").count() + lower.matches("[[tab]").count();
    let close_tabs = lower.matches("[[/tab]]").count();
    if open_tabs > close_tabs {
        return true;
    }
    let open_col = lower.matches("[[collapsible").count();
    let close_col = lower.matches("[[/collapsible]]").count();
    open_col > close_col
}

fn wikidot_scored_anchor_followed_by_bare_block(source: &str, body_start: usize) -> bool {
    let bytes = source.as_bytes();
    let mut pos = body_start;
    let mut close_end = None;
    while pos + 6 <= source.len() {
        if bytes[pos] == b'[' {
            if wikidot_anchor_opener_end(source, pos).is_some() {
                return false;
            }
            if let Some(end) = wikidot_anchor_closer_end(source, pos) {
                close_end = Some(end);
                break;
            }
        }
        pos += 1;
    }
    let Some(close_end) = close_end else {
        return false;
    };
    let after = &source[close_end..];
    let after_nl = after.trim_start_matches('\n');
    if after_nl.len() == after.len() {
        return false;
    }
    let line = after_nl.split('\n').next().unwrap_or("");
    if is_wikidot_void_block_line(line)
        || is_wikidot_heading_line(line)
        || line.starts_with("> ")
    {
        return true;
    }
    let trimmed = line.trim_start_matches([' ', '\t']);
    let starts_tag = |tag: &str| {
        trimmed
            .get(..tag.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(tag))
            && trimmed
                .as_bytes()
                .get(tag.len())
                .is_some_and(|&b| matches!(b, b' ' | b'\t' | b']' | b'\r' | b'\n'))
    };
    let starts_standalone_block_head = |tag: &str| {
        starts_tag(tag)
            && trimmed.find("]]").is_some_and(|end| {
                trimmed[end + 2..]
                    .trim_matches([' ', '\t', '\r'])
                    .is_empty()
            })
    };
    starts_tag("[[code")
        || starts_tag("[[math")
        || starts_standalone_block_head("[[note")
        || ((starts_standalone_block_head("[[div")
            || starts_standalone_block_head("[[div_"))
            && wikidot_div_head_is_not_demoted_by_scored_child(after_nl))
}

/// REFCORR302 (#877): a `[[div]]`/`[[div_]]` whose next line starts with a
/// scored `[[a_]]`/`[[span_]]` (or that lacks a matching `[[/div]]`) is demoted
/// to literal text on live Wikidot and does not act as a bare following block.
#[inline(never)]
fn wikidot_div_head_is_not_demoted_by_scored_child(after_nl: &str) -> bool {
    let Some(nl_pos) = after_nl.find('\n') else {
        return false;
    };
    let body = &after_nl[nl_pos + 1..];
    !wikidot_starts_with_scored_anchor_or_span(body)
        && body.to_ascii_lowercase().contains("[[/div]]")
}

/// REFCORR307 (#896): skip leading single newline and/or HTML comment before
/// horizontal whitespace inside a scored `[[a_]]` that joined onto a preceding
/// line across a blank line (`\n\n`) when multiline or comment-prefixed.
#[inline(never)]
fn wikidot_skip_scored_anchor_blank_leading_ws<'r, 't>(
    parser: &mut Parser<'r, 't>,
    opener_start: usize,
) where
    'r: 't,
{
    let before = &parser.full_text().inner()[..opener_start];
    if !(before.ends_with("\n\n") && !before.ends_with("\n\n\n")) {
        return;
    }
    let mut probe = parser.clone();
    let mut saw_nl_or_comment = false;
    if probe.current().token == Token::LineBreak {
        saw_nl_or_comment = true;
        let _ = probe.step();
    }
    while probe.current().token == Token::LeftComment {
        saw_nl_or_comment = true;
        let pos = probe.current().span.start;
        if crate::parsing::consume::consume(&mut probe).is_err()
            || probe.current().span.start == pos
        {
            break;
        }
    }
    if probe.current().token == Token::Whitespace
        && !probe.look_ahead(0).is_some_and(|token| {
            matches!(token.token, Token::LineBreak | Token::ParagraphBreak)
        })
    {
        let after_ws = &probe.full_text().inner()[probe.current().span.end..];
        if let Some(close_rel) = after_ws.to_ascii_lowercase().find("[[/a]]") {
            let inner = &after_ws[..close_rel];
            let has_trailing_nl = inner.ends_with('\n');
            if (saw_nl_or_comment || has_trailing_nl)
                && !inner.trim_end_matches('\n').contains('\n')
            {
                let _ = probe.step();
                parser.update(&probe);
            }
        }
    }
}

fn wikidot_line_starts_block(after_nl: &str) -> bool {
    let line = after_nl.split('\n').next().unwrap_or("");
    if is_wikidot_void_block_line(line)
        || is_wikidot_heading_line(line)
        || line.starts_with("> ")
    {
        return true;
    }
    let trimmed = line.trim_start_matches([' ', '\t']);
    if !trimmed.starts_with("[[") {
        return false;
    }
    let inner = trimmed[2..].strip_prefix('/').unwrap_or(&trimmed[2..]);
    let lower_len = inner.floor_char_boundary(inner.len().min(16));
    let head = inner[..lower_len].to_ascii_lowercase();
    for name in [
        "div",
        "ul",
        "ol",
        "collapsible",
        "note",
        "code",
        "math",
        "html",
        "toc",
        "f<toc",
        "f>toc",
        "==",
        "=",
        ">",
        "<",
    ] {
        if let Some(rest) = head.strip_prefix(name)
            && rest
                .as_bytes()
                .first()
                .is_none_or(|b| matches!(b, b'_' | b']' | b' ' | b'\t' | b'\r' | b'\n'))
        {
            return true;
        }
    }
    false
}

#[inline(never)]
fn wikidot_preceded_by_native_list_or_deflist_line(before: &str) -> bool {
    let trimmed = before.trim_end_matches([' ', '\t', '\r', '\n']);
    let line = trimmed.rsplit('\n').next().unwrap_or(trimmed);
    let line = line.trim_start_matches([' ', '\t']);
    line.starts_with("* ") || line.starts_with("# ") || line.starts_with(": ")
}

fn wikidot_next_line_is_scored_anchor_inline_cont(parser: &Parser<'_, '_>) -> bool {
    let source = parser.full_text().inner();
    let after_nl_start = parser.current().span.end;
    let Some(rest) = source.get(after_nl_start..) else {
        return false;
    };
    let Some(nl_pos) = rest.find('\n') else {
        return false;
    };
    let line = rest[..nl_pos].trim_end_matches('\r');
    let trimmed = line.trim_start_matches([' ', '\t']);
    if trimmed.is_empty() || wikidot_line_starts_block(rest) || trimmed.starts_with("[[")
    {
        return false;
    }
    let after_line = &rest[nl_pos + 1..];
    let next_trimmed = after_line
        .split('\n')
        .next()
        .unwrap_or("")
        .trim_matches([' ', '\t', '\r']);
    next_trimmed.len() >= 6 && next_trimmed[..6].eq_ignore_ascii_case("[[/a]]")
}

fn wikidot_next_line_starts_native_list(parser: &Parser<'_, '_>) -> bool {
    let mut probe = parser.clone();
    if probe.step().is_err() {
        return false;
    }
    if probe.current().token == Token::Whitespace && probe.step().is_err() {
        return false;
    }
    matches!(
        probe.current().token,
        Token::BulletItem | Token::NumberedItem
    ) && probe
        .look_ahead(0)
        .is_some_and(|token| token.token == Token::Whitespace)
}

fn wikidot_next_line_starts_pipe_table_or_deflist(parser: &Parser<'_, '_>) -> bool {
    let Some(next) = parser.look_ahead(0) else {
        return false;
    };
    let rest =
        parser.full_text().inner()[next.span.start..].trim_start_matches([' ', '\t']);
    rest.starts_with("||")
        || (rest.starts_with(':')
            && rest
                .as_bytes()
                .get(1)
                .is_some_and(|b| matches!(b, b' ' | b'\t')))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WikidotNestedBlockLeadKind {
    Heading,
    Blockquote,
    VoidBlock,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WikidotNestedBlockLeadSplit {
    inner_open_start: usize,
    inner_close_start: usize,
    outer_close_start: usize,
    lead_kind: WikidotNestedBlockLeadKind,
    inner_scored: bool,
    next_is_scored_anchor: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum WikidotScoredAnchorBlockKind {
    VoidBlockOnly,
    VoidBlockBody,
    HeadingBody,
    TrailingBlankInline,
    ListBeforeBlockquoteInline,
    NestedUnscoredSplit {
        openers: Vec<(usize, usize, bool)>,
        closers: Vec<(usize, usize)>,
        has_tail: bool,
        trailing_blank_before_scored: bool,
    },
    NestedScoredSplit {
        openers: Vec<(usize, usize, bool)>,
        closers: Vec<(usize, usize)>,
        tail_ends_with_block: bool,
    },
    NestedUnscoredBlockLeadSplit(WikidotNestedBlockLeadSplit),
}

fn is_wikidot_heading_line(line: &str) -> bool {
    let plus_count = line.bytes().take_while(|&b| b == b'+').count();
    if !(1..=6).contains(&plus_count) {
        return false;
    }
    let mut rest = &line[plus_count..];
    if let Some(after_star) = rest.strip_prefix('*') {
        rest = after_star;
    }
    let after_ws = rest.trim_start_matches([' ', '\t']);
    after_ws.len() < rest.len() && !after_ws.is_empty()
}

fn is_wikidot_void_block_line(line: &str) -> bool {
    if line.len() >= 4 && line.bytes().all(|b| b == b'-') {
        return true;
    }
    let tilde_part = line
        .strip_suffix('<')
        .or_else(|| line.strip_suffix('>'))
        .unwrap_or(line);
    if tilde_part.len() >= 4 && tilde_part.bytes().all(|b| b == b'~') {
        return true;
    }
    if let Some(inner) = line.strip_prefix("[[").and_then(|s| s.strip_suffix("]]"))
        && !inner.contains("]]")
    {
        let lowered = inner.to_ascii_lowercase();
        for prefix in ["toc", "f<toc", "f>toc", "footnoteblock"] {
            if let Some(after) = lowered.strip_prefix(prefix)
                && (after.is_empty() || after.starts_with(' '))
            {
                return true;
            }
        }
    }
    false
}

fn wikidot_classify_scored_anchor_block_body(
    source: &str,
    opener_start: usize,
    body_start: usize,
) -> Option<WikidotScoredAnchorBlockKind> {
    let bytes = source.as_bytes();
    let mut pos = body_start;
    let mut close_start = None;
    let mut close_end = None;
    while pos + 6 <= source.len() {
        if bytes[pos] == b'[' {
            if let Some(inner_open_end) = wikidot_anchor_opener_end(source, pos) {
                return wikidot_classify_scored_anchor_nested_unscored_split(
                    source,
                    body_start,
                    pos,
                    inner_open_end,
                );
            }
            if let Some(end) = wikidot_anchor_closer_end(source, pos) {
                close_start = Some(pos);
                close_end = Some(end);
                break;
            }
        }
        pos += 1;
    }
    let raw_body = &source[body_start..close_start?];
    let after_close = &source[close_end?..];
    if wikidot_body_has_only_plain_inline_lines(raw_body) {
        if wikidot_after_close_is_nl_blockquote(after_close)
            && wikidot_preceded_by_native_list_line(&source[..opener_start])
        {
            return Some(WikidotScoredAnchorBlockKind::ListBeforeBlockquoteInline);
        }
        if wikidot_has_trailing_blank_lines_only(raw_body) {
            return Some(WikidotScoredAnchorBlockKind::TrailingBlankInline);
        }
    }
    let mut rest = raw_body;
    let mut stripped_nl = false;
    loop {
        let after_ws = rest.trim_start_matches([' ', '\t']);
        if let Some(after_nl) = after_ws.strip_prefix('\n') {
            rest = after_nl;
            stripped_nl = true;
        } else {
            break;
        }
    }
    if !stripped_nl {
        return None;
    }
    let trimmed_end = rest.trim_end_matches('\n');
    if !trimmed_end.contains('\n') && is_wikidot_void_block_line(trimmed_end) {
        return Some(WikidotScoredAnchorBlockKind::VoidBlockOnly);
    }
    if is_wikidot_single_note_block_body(trimmed_end) {
        return Some(WikidotScoredAnchorBlockKind::VoidBlockOnly);
    }
    if (opener_start == 0 || source.as_bytes().get(opener_start - 1) == Some(&b'\n'))
        && !trimmed_end.is_empty()
        && !trimmed_end.contains("\n\n")
        && !trimmed_end.contains("[[")
        && trimmed_end.split('\n').all(|line| {
            let gt = line.bytes().take_while(|&b| b == b'>').count();
            gt > 0 && line.as_bytes().get(gt) == Some(&b' ')
        })
    {
        return Some(WikidotScoredAnchorBlockKind::VoidBlockOnly);
    }
    if trimmed_end.contains('\n')
        && !trimmed_end.contains("\n\n")
        && wikidot_is_void_block_mixed_body(trimmed_end)
    {
        return Some(WikidotScoredAnchorBlockKind::VoidBlockBody);
    }
    let quote_depth = wikidot_opener_quote_depth(&source[..opener_start]);
    let mut saw_heading = false;
    for raw_line in trimmed_end.split('\n') {
        let line = wikidot_strip_quote_prefix(raw_line, quote_depth);
        if line.is_empty() {
            continue;
        }
        if is_wikidot_heading_line(line) {
            saw_heading = true;
            continue;
        }
        if is_wikidot_void_block_line(line) {
            continue;
        }
        let ltrim = line.trim_start_matches([' ', '\t']);
        if ltrim.starts_with('>')
            || ltrim.starts_with("[[")
            || ltrim.starts_with("||")
            || ltrim.starts_with(": ")
            || ltrim.starts_with("* ")
            || ltrim.starts_with("# ")
        {
            return None;
        }
    }
    saw_heading.then_some(WikidotScoredAnchorBlockKind::HeadingBody)
}

fn wikidot_is_void_block_mixed_body(trimmed_end: &str) -> bool {
    let mut lines = trimmed_end.split('\n');
    let Some(first) = lines.next() else {
        return false;
    };
    if !is_wikidot_void_block_line(first) {
        return false;
    }
    for line in lines {
        if line.is_empty() || is_wikidot_void_block_line(line) {
            continue;
        }
        let ltrim = line.trim_start_matches([' ', '\t']);
        if ltrim.starts_with('>')
            || ltrim.starts_with("[[")
            || ltrim.starts_with("||")
            || ltrim.starts_with(": ")
            || ltrim.starts_with("* ")
            || ltrim.starts_with("# ")
            || is_wikidot_heading_line(line)
        {
            return false;
        }
    }
    true
}

fn is_wikidot_single_note_block_body(body: &str) -> bool {
    let trimmed = body.trim_matches([' ', '\t', '\r']);
    let Some(after_open) = trimmed.get(8..).filter(|_| {
        trimmed
            .get(..8)
            .is_some_and(|head| head.eq_ignore_ascii_case("[[note]]"))
    }) else {
        return false;
    };
    let Some(after_nl) = after_open
        .strip_prefix("\r\n")
        .or_else(|| after_open.strip_prefix('\n'))
    else {
        return false;
    };
    if wikidot_starts_with_scored_anchor_or_span(after_nl) {
        return false;
    }
    let Some(close_start) = after_nl.len().checked_sub(9) else {
        return false;
    };
    after_nl
        .get(close_start..)
        .is_some_and(|tail| tail.eq_ignore_ascii_case("[[/note]]"))
        && after_nl
            .get(..close_start)
            .is_some_and(|head| !head.to_ascii_lowercase().contains("[[/note]]"))
}

fn wikidot_starts_with_scored_anchor_or_span(text: &str) -> bool {
    if let Some(rest) = text.get(4..).filter(|_| {
        text.get(..4)
            .is_some_and(|head| head.eq_ignore_ascii_case("[[a_"))
    }) {
        return matches!(rest.as_bytes().first(), Some(b' ' | b'\t' | b']'));
    }
    if let Some(rest) = text.get(7..).filter(|_| {
        text.get(..7)
            .is_some_and(|head| head.eq_ignore_ascii_case("[[span_"))
    }) {
        return matches!(rest.as_bytes().first(), Some(b' ' | b'\t' | b']'));
    }
    false
}

fn wikidot_body_has_only_plain_inline_lines(raw_body: &str) -> bool {
    for line in raw_body.split('\n') {
        let ltrim = line.trim_start_matches([' ', '\t', '\r']);
        if ltrim.is_empty() {
            continue;
        }
        if is_wikidot_heading_line(ltrim)
            || is_wikidot_void_block_line(line)
            || ltrim.starts_with('>')
            || ltrim.starts_with("[[")
            || ltrim.starts_with("||")
            || ltrim.starts_with(": ")
            || ltrim.starts_with("* ")
            || ltrim.starts_with("# ")
        {
            return false;
        }
    }
    true
}

fn wikidot_has_trailing_blank_lines_only(raw_body: &str) -> bool {
    let mut rest = raw_body;
    let mut trailing_nls = 0usize;
    loop {
        let trimmed = rest.trim_end_matches([' ', '\t', '\r']);
        if let Some(before) = trimmed.strip_suffix('\n') {
            trailing_nls += 1;
            rest = before;
        } else {
            break;
        }
    }
    if trailing_nls < 2 {
        return false;
    }
    let mut inner = rest;
    loop {
        let trimmed = inner.trim_start_matches([' ', '\t', '\r']);
        if let Some(after) = trimmed.strip_prefix('\n') {
            inner = after;
        } else {
            break;
        }
    }
    if inner.trim().is_empty() {
        return false;
    }
    // Reject internal blank lines so multi-paragraph anchors keep paragraph splitting.
    let mut prev_blank = false;
    for line in inner.split('\n') {
        let is_blank = line.trim_matches([' ', '\t', '\r']).is_empty();
        if is_blank && prev_blank {
            return false;
        }
        if is_blank {
            return false;
        }
        prev_blank = is_blank;
    }
    true
}

fn wikidot_after_close_is_nl_blockquote(after_close: &str) -> bool {
    let mut rest = after_close;
    let mut saw_nl = false;
    while let Some(stripped) = rest.strip_prefix('\r').or_else(|| rest.strip_prefix('\n'))
    {
        if rest.starts_with('\n') {
            saw_nl = true;
        }
        rest = stripped;
    }
    saw_nl && rest.starts_with('>')
}

fn wikidot_preceded_by_native_list_line(before: &str) -> bool {
    let trimmed_nl = before.trim_end_matches(['\r', '\n']);
    let last_line = trimmed_nl.rsplit('\n').next().unwrap_or(trimmed_nl);
    let trimmed = last_line.trim_start_matches([' ', '\t']);
    let markers = trimmed
        .bytes()
        .take_while(|byte| matches!(byte, b'*' | b'#'))
        .count();
    markers > 0 && trimmed.as_bytes().get(markers) == Some(&b' ')
}

fn wikidot_opener_quote_depth(before: &str) -> usize {
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    let prefix = &before[line_start..];
    let gt = prefix.bytes().take_while(|&b| b == b'>').count();
    if gt > 0 && prefix[gt..].bytes().all(|b| matches!(b, b' ' | b'\t')) {
        gt
    } else {
        0
    }
}

fn wikidot_strip_quote_prefix(line: &str, depth: usize) -> &str {
    if depth == 0 {
        return line;
    }
    let mut rest = line;
    for _ in 0..depth {
        if let Some(after) = rest.strip_prefix('>') {
            rest = after;
        } else {
            break;
        }
    }
    rest.strip_prefix(' ')
        .or_else(|| rest.strip_prefix('\t'))
        .unwrap_or(rest)
}

fn wikidot_scored_anchor_joined_prev_text(before: &str) -> bool {
    if before.is_empty() {
        return false;
    }
    let quote_depth = wikidot_opener_quote_depth(before);
    let mut rest = if quote_depth > 0 {
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        &before[..line_start]
    } else {
        before
    };
    let mut newlines = 0usize;
    while let Some(stripped) = rest.strip_suffix('\n') {
        newlines += 1;
        rest = stripped.trim_end_matches([' ', '\t', '\r']);
    }
    if newlines == 0 || newlines > 2 || rest.is_empty() {
        return false;
    }
    let raw_last = rest.rsplit('\n').next().unwrap_or(rest);
    let last_line = if quote_depth > 0 {
        let gt = raw_last.bytes().take_while(|&b| b == b'>').count();
        if gt < quote_depth {
            return false;
        }
        wikidot_strip_quote_prefix(raw_last, quote_depth)
    } else {
        raw_last
    };
    let trimmed = last_line.trim_start_matches([' ', '\t']);
    !trimmed.is_empty()
        && !(is_wikidot_heading_line(trimmed)
            || is_wikidot_void_block_line(last_line)
            || trimmed.starts_with('>')
            || trimmed.starts_with("[["))
}

fn wikidot_rest_is_eof_whitespace(parser: &Parser<'_, '_>) -> bool {
    std::iter::once(parser.current())
        .chain(parser.remaining().iter())
        .all(|token| {
            matches!(
                token.token,
                Token::Whitespace
                    | Token::LineBreak
                    | Token::ParagraphBreak
                    | Token::InputEnd
            )
        })
}

fn wikidot_after_scored_anchor_is_block(parser: &Parser<'_, '_>) -> bool {
    let Some(next) = parser.look_ahead(0) else {
        return true;
    };
    if next.token == Token::InputEnd {
        return true;
    }
    let rest = &parser.full_text().inner()[next.span.start..];
    let line = rest.split('\n').next().unwrap_or(rest);
    let trimmed = line.trim_start_matches([' ', '\t']);
    if is_wikidot_heading_line(trimmed)
        || is_wikidot_void_block_line(line)
        || trimmed.starts_with('>')
    {
        return true;
    }
    if let Some(after_open) = trimmed.strip_prefix("[[") {
        if after_open.starts_with('/') {
            return true;
        }
        let lowered = after_open.to_ascii_lowercase();
        for prefix in [
            "div",
            "ul",
            "ol",
            "collapsible",
            "==",
            "=",
            ">",
            "<",
            "tabview",
            "toc",
            "f<toc",
            "f>toc",
        ] {
            if lowered.starts_with(prefix) {
                return true;
            }
        }
        if lowered.starts_with("note]]") {
            let rest_trimmed = rest.trim_start_matches([' ', '\t']);
            if let Some(after_note) = rest_trimmed.get(8..)
                && let Some(after_nl) = after_note
                    .strip_prefix("\r\n")
                    .or_else(|| after_note.strip_prefix('\n'))
                && !wikidot_starts_with_scored_anchor_or_span(after_nl)
                && after_nl.to_ascii_lowercase().contains("[[/note]]")
            {
                return true;
            }
        }
    }
    false
}

fn parse_wikidot_scored_anchor_nested_unscored_split<'r, 't>(
    parser: &mut Parser<'r, 't>,
    outer_attributes: AttributeMap<'t>,
    outer_target: Option<AnchorTarget>,
    openers: &[(usize, usize, bool)],
    closers: &[(usize, usize)],
    has_tail: bool,
    trailing_blank_before_scored: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    loop {
        if parser.current().token == Token::Whitespace
            && parser.look_ahead(0).is_some_and(|token| {
                matches!(token.token, Token::LineBreak | Token::ParagraphBreak)
            })
        {
            parser.step()?;
        }
        if matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) {
            parser.step()?;
        } else {
            break;
        }
    }
    let mut errors = Vec::new();
    let mut out = Vec::new();
    let mut outer_elements = Vec::new();
    let first_inner_start = openers[0].0;
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < first_inner_start
    {
        let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        outer_elements.extend(elems);
    }
    let mut hoisted_space = false;
    if openers[0].2 {
        while matches!(
            outer_elements.last(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        ) {
            outer_elements.pop();
        }
    } else if matches!(outer_elements.last(), Some(Element::LineBreak)) {
        hoisted_space = true;
    }
    if !hoisted_space && let Some(Element::Text(last)) = outer_elements.last_mut() {
        let trimmed = last.trim_end_matches(' ');
        if trimmed.len() != last.len() {
            hoisted_space = true;
            if trimmed.is_empty() {
                outer_elements.pop();
            } else {
                let len = trimmed.len();
                last.to_mut().truncate(len);
            }
        }
    }
    out.push(Element::Anchor {
        elements: outer_elements,
        attributes: outer_attributes,
        target: outer_target,
    });
    if hoisted_space {
        out.push(text!(" "));
    }
    for (idx, &(_, _, seg_scored)) in openers.iter().enumerate() {
        let block_head = parser.get_block_name(false)?;
        let seg_args = parser.get_head_map_wikidot(&BLOCK_ANCHOR, block_head.in_head)?;
        let seg_attributes = seg_args.to_wikidot_anchor_attribute_map(parser.settings());
        if seg_scored {
            loop {
                if parser.current().token == Token::Whitespace
                    && parser.look_ahead(0).is_some_and(|token| {
                        matches!(token.token, Token::LineBreak | Token::ParagraphBreak)
                    })
                {
                    parser.step()?;
                }
                if matches!(
                    parser.current().token,
                    Token::LineBreak | Token::ParagraphBreak
                ) {
                    parser.step()?;
                } else {
                    break;
                }
            }
        }
        let seg_end = if idx + 1 < openers.len() {
            openers[idx + 1].0
        } else {
            closers[0].0
        };
        let mut seg_elements = Vec::new();
        while parser.current().token != Token::InputEnd
            && parser.current().span.start < seg_end
        {
            let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
            errors.extend(errs);
            seg_elements.extend(elems);
        }
        let mut seg_hoisted = false;
        if idx + 1 < openers.len() {
            if openers[idx + 1].2 {
                while matches!(
                    seg_elements.last(),
                    Some(Element::LineBreak | Element::LineBreaks(_))
                ) {
                    seg_elements.pop();
                }
            } else if matches!(seg_elements.last(), Some(Element::LineBreak)) {
                seg_hoisted = true;
            }
            if !seg_hoisted && let Some(Element::Text(last)) = seg_elements.last_mut() {
                let trimmed = last.trim_end_matches(' ');
                if trimmed.len() != last.len() {
                    seg_hoisted = true;
                    if trimmed.is_empty() {
                        seg_elements.pop();
                    } else {
                        let len = trimmed.len();
                        last.to_mut().truncate(len);
                    }
                }
            }
        } else if matches!(seg_elements.last(), Some(Element::LineBreak)) {
            seg_elements.pop();
        }
        out.push(Element::Anchor {
            elements: seg_elements,
            attributes: seg_attributes,
            target: None,
        });
        if seg_hoisted {
            out.push(text!(" "));
        }
    }
    let _ = parser.get_end_block()?;
    let mut tail_elements = Vec::new();
    let mut trim_next_leading_space = false;
    for ci in 0..openers.len() {
        let close_start = closers[ci + 1].0;
        let mut part = Vec::new();
        while parser.current().token != Token::InputEnd
            && parser.current().span.start < close_start
        {
            let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
            errors.extend(errs);
            part.extend(elems);
        }
        let _ = parser.get_end_block()?;
        if trim_next_leading_space {
            if let Some(Element::Text(first)) = part.first_mut() {
                let trimmed = first.trim_start_matches([' ', '\t']);
                if trimmed.is_empty() {
                    part.remove(0);
                } else if trimmed.len() != first.len() {
                    *first = Cow::Owned(trimmed.to_owned());
                }
            }
            trim_next_leading_space = false;
        }
        let is_last = ci + 1 == openers.len();
        if !is_last {
            // Intermediate closer `closers[ci + 1]` closes `openers[openers.len() - 2 - ci]`.
            let closed_is_scored = openers[openers.len() - 2 - ci].2;
            if closed_is_scored && matches!(part.last(), Some(Element::LineBreak)) {
                part.pop();
            } else if matches!(part.last(), Some(Element::LineBreak)) {
                trim_next_leading_space = true;
            }
        }
        tail_elements.extend(part);
    }
    if matches!(tail_elements.first(), Some(Element::LineBreak)) {
        tail_elements.remove(0);
    }
    while matches!(
        tail_elements.last(),
        Some(Element::LineBreak | Element::LineBreaks(_))
    ) {
        tail_elements.pop();
    }
    let is_tail_block = |elem: &Element<'_>| {
        matches!(
            elem,
            Element::HorizontalRule
                | Element::ClearFloat(_)
                | Element::Math { .. }
                | Element::TableOfContents { .. }
        ) || matches!(
            elem,
            Element::Container(c)
                if matches!(
                    c.ctype(),
                    ContainerType::Header(_) | ContainerType::Blockquote
                )
        )
    };
    if has_tail
        && !trailing_blank_before_scored
        && matches!(tail_elements.first(), Some(Element::Code { .. }))
    {
        out.extend(tail_elements);
        if parser.current().token == Token::LineBreak {
            let after_nl = &parser.full_text().inner()[parser.current().span.end..];
            if !after_nl.is_empty()
                && !after_nl.starts_with('\n')
                && !wikidot_line_starts_block(after_nl)
            {
                parser.step()?;
                out.push(Element::LineBreaks(
                    std::num::NonZeroU32::new(2).expect("non-zero"),
                ));
                while !matches!(
                    parser.current().token,
                    Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
                ) {
                    let (elems, errs, _) =
                        crate::parsing::consume::consume(parser)?.into();
                    errors.extend(errs);
                    out.extend(elems);
                }
            }
        }
        return ok!(false; Elements::Multiple(out), errors);
    }
    if has_tail
        && !trailing_blank_before_scored
        && matches!(tail_elements.first(), Some(Element::Html { .. }))
    {
        out.extend(tail_elements);
        out.push(Element::LineBreak);
        if parser.current().token == Token::LineBreak {
            let after_nl = &parser.full_text().inner()[parser.current().span.end..];
            if !after_nl.is_empty()
                && !after_nl.starts_with('\n')
                && !wikidot_line_starts_block(after_nl)
            {
                parser.step()?;
                out.push(Element::LineBreak);
                while !matches!(
                    parser.current().token,
                    Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
                ) {
                    let (elems, errs, _) =
                        crate::parsing::consume::consume(parser)?.into();
                    errors.extend(errs);
                    out.extend(elems);
                }
            }
        }
        let para = Element::Container(Container::new(
            ContainerType::Paragraph,
            out,
            AttributeMap::new(),
        ));
        return ok!(false; Elements::Single(para), errors);
    }
    if has_tail
        && !trailing_blank_before_scored
        && tail_elements.first().is_some_and(is_tail_block)
    {
        let mut pending_inline = Vec::new();
        let mut prev_was_block = false;
        for elem in tail_elements {
            if is_tail_block(&elem) {
                if !pending_inline.is_empty() {
                    out.push(Element::Container(Container::new(
                        ContainerType::Paragraph,
                        std::mem::take(&mut pending_inline),
                        AttributeMap::new(),
                    )));
                }
                out.push(elem);
                prev_was_block = true;
            } else {
                if prev_was_block
                    && matches!(elem, Element::LineBreak | Element::LineBreaks(_))
                {
                    prev_was_block = false;
                    continue;
                }
                prev_was_block = false;
                pending_inline.push(elem);
            }
        }
        if !pending_inline.is_empty() {
            pending_inline.push(Element::LineBreak);
            pending_inline.push(Element::Text(Cow::Borrowed("")));
            out.push(Element::Container(Container::new(
                ContainerType::Paragraph,
                pending_inline,
                AttributeMap::new(),
            )));
        } else if parser.current().token == Token::LineBreak
            && parser.look_ahead(0).is_some_and(|token| {
                !matches!(
                    token.token,
                    Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
                )
            })
            && !wikidot_line_starts_block(
                &parser.full_text().inner()[parser.current().span.end..],
            )
        {
            parser.step()?;
            let mut after_elems = vec![Element::LineBreak];
            while !matches!(
                parser.current().token,
                Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
            ) {
                let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
                errors.extend(errs);
                after_elems.extend(elems);
            }
            out.push(Element::Container(Container::new(
                ContainerType::Paragraph,
                after_elems,
                AttributeMap::new(),
            )));
        }
        return ok!(false; Elements::Multiple(out), errors);
    }
    if has_tail {
        out.extend(tail_elements);
        if !trailing_blank_before_scored {
            out.push(Element::LineBreak);
            out.push(Element::Text(Cow::Borrowed("")));
            if parser.current().token == Token::LineBreak
                && wikidot_after_nl_starts_divalign(
                    &parser.full_text().inner()[parser.current().span.start..],
                )
            {
                let para = Element::Container(Container::new(
                    ContainerType::Paragraph,
                    out,
                    AttributeMap::new(),
                ));
                return ok!(false; Elements::Single(para), errors);
            }
        }
    }
    if !trailing_blank_before_scored && parser.current().token == Token::LineBreak {
        let after_nl = &parser.full_text().inner()[parser.current().span.end..];
        if wikidot_starts_with_scored_anchor_opener(after_nl) {
            parser.step()?;
        }
    }
    if trailing_blank_before_scored {
        let para = Element::Container(Container::new(
            ContainerType::Paragraph,
            out,
            AttributeMap::new(),
        ));
        if parser.current().token == Token::LineBreak {
            parser.step()?;
        }
        // Parse the immediately following plain scored `[[a_]]` into a direct
        // unwrapped `Element::Anchor` so `inline_scope` does not unwrap `para`.
        let mut next_probe = parser.clone();
        if next_probe.current().token == Token::LeftBlock
            && let Ok(next_head) = next_probe.get_block_name(false)
            && next_head.name.eq_ignore_ascii_case("a_")
            && let Ok(next_args) =
                next_probe.get_head_map_wikidot(&BLOCK_ANCHOR, next_head.in_head)
        {
            let next_attrs =
                next_args.to_wikidot_anchor_attribute_map(next_probe.settings());
            let next_body_start = next_probe.current().span.start;
            let full = next_probe.full_text().inner();
            let mut scan = next_body_start;
            let mut close_start = None;
            while scan + 6 <= full.len() {
                if full.as_bytes()[scan] == b'[' {
                    if wikidot_anchor_opener_end(full, scan).is_some() {
                        close_start = None;
                        break;
                    }
                    if wikidot_anchor_closer_end(full, scan).is_some() {
                        close_start = Some(scan);
                        break;
                    }
                }
                scan += 1;
            }
            if let Some(next_close_start) = close_start
                && !full[next_body_start..next_close_start].contains("\n\n")
                && !wikidot_span_contains_block_opener(
                    &full[next_body_start..next_close_start],
                )
            {
                parser.update(&next_probe);
                loop {
                    if parser.current().token == Token::Whitespace
                        && parser.look_ahead(0).is_some_and(|token| {
                            matches!(
                                token.token,
                                Token::LineBreak | Token::ParagraphBreak
                            )
                        })
                    {
                        parser.step()?;
                    }
                    if matches!(
                        parser.current().token,
                        Token::LineBreak | Token::ParagraphBreak
                    ) {
                        parser.step()?;
                    } else {
                        break;
                    }
                }
                let mut next_elements = Vec::new();
                while parser.current().token != Token::InputEnd
                    && parser.current().span.start < next_close_start
                {
                    let (elems, errs, _) =
                        crate::parsing::consume::consume(parser)?.into();
                    errors.extend(errs);
                    next_elements.extend(elems);
                }
                let _ = parser.get_end_block()?;
                while matches!(
                    next_elements.last(),
                    Some(Element::LineBreak | Element::LineBreaks(_))
                ) {
                    next_elements.pop();
                }
                let next_anchor = Element::Anchor {
                    elements: next_elements,
                    attributes: next_attrs,
                    target: None,
                };
                return ok!(false; Elements::Multiple(vec![para, next_anchor]), errors);
            }
        }
        return ok!(false; Elements::Single(para), errors);
    }
    ok!(true; Elements::Multiple(out), errors)
}

fn parse_wikidot_scored_anchor_nested_scored_split<'r, 't>(
    parser: &mut Parser<'r, 't>,
    outer_attributes: AttributeMap<'t>,
    outer_target: Option<AnchorTarget>,
    openers: &[(usize, usize, bool)],
    closers: &[(usize, usize)],
    tail_ends_with_block: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    loop {
        if parser.current().token == Token::Whitespace
            && parser.look_ahead(0).is_some_and(|token| {
                matches!(token.token, Token::LineBreak | Token::ParagraphBreak)
            })
        {
            parser.step()?;
        }
        if matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) {
            parser.step()?;
        } else {
            break;
        }
    }
    let mut errors = Vec::new();
    let mut out = Vec::new();
    let mut outer_elements = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < openers[0].0
    {
        let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        outer_elements.extend(elems);
    }
    if outer_elements.len() == 1
        && let Element::Container(container) = &mut outer_elements[0]
        && container.ctype() == ContainerType::Paragraph
    {
        outer_elements = std::mem::take(container.elements_mut());
    }
    let mut hoisted_space = false;
    if openers[0].2 {
        while matches!(
            outer_elements.last(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        ) {
            outer_elements.pop();
        }
    } else if matches!(outer_elements.last(), Some(Element::LineBreak)) {
        hoisted_space = true;
    }
    if !hoisted_space && let Some(Element::Text(last)) = outer_elements.last_mut() {
        let trimmed = last.trim_end_matches(' ');
        if trimmed.len() != last.len() {
            hoisted_space = true;
            if trimmed.is_empty() {
                outer_elements.pop();
            } else {
                let len = trimmed.len();
                last.to_mut().truncate(len);
            }
        }
    }
    out.push(Element::Anchor {
        elements: outer_elements,
        attributes: outer_attributes,
        target: outer_target,
    });
    if hoisted_space {
        out.push(text!(" "));
    }
    for (idx, &(_, _, seg_scored)) in openers.iter().enumerate() {
        let block_head = parser.get_block_name(false)?;
        let seg_args = parser.get_head_map_wikidot(&BLOCK_ANCHOR, block_head.in_head)?;
        let seg_attributes = seg_args.to_wikidot_anchor_attribute_map(parser.settings());
        if seg_scored {
            loop {
                if parser.current().token == Token::Whitespace
                    && parser.look_ahead(0).is_some_and(|token| {
                        matches!(token.token, Token::LineBreak | Token::ParagraphBreak)
                    })
                {
                    parser.step()?;
                }
                if matches!(
                    parser.current().token,
                    Token::LineBreak | Token::ParagraphBreak
                ) {
                    parser.step()?;
                } else {
                    break;
                }
            }
        }
        let seg_end = if idx + 1 < openers.len() {
            openers[idx + 1].0
        } else {
            closers[0].0
        };
        let mut seg_elements = Vec::new();
        while parser.current().token != Token::InputEnd
            && parser.current().span.start < seg_end
        {
            let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
            errors.extend(errs);
            seg_elements.extend(elems);
        }
        let mut seg_hoisted = false;
        if idx + 1 < openers.len() {
            if openers[idx + 1].2 {
                while matches!(
                    seg_elements.last(),
                    Some(Element::LineBreak | Element::LineBreaks(_))
                ) {
                    seg_elements.pop();
                }
            } else if matches!(seg_elements.last(), Some(Element::LineBreak)) {
                seg_hoisted = true;
            }
        } else {
            while matches!(
                seg_elements.last(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            ) {
                seg_elements.pop();
            }
        }
        if !seg_hoisted
            && idx + 1 < openers.len()
            && let Some(Element::Text(last)) = seg_elements.last_mut()
        {
            let trimmed = last.trim_end_matches(' ');
            if trimmed.len() != last.len() {
                seg_hoisted = true;
                if trimmed.is_empty() {
                    seg_elements.pop();
                } else {
                    let len = trimmed.len();
                    last.to_mut().truncate(len);
                }
            }
        }
        out.push(Element::Anchor {
            elements: seg_elements,
            attributes: seg_attributes,
            target: None,
        });
        if seg_hoisted {
            out.push(text!(" "));
        }
    }
    let _ = parser.get_end_block()?;
    let has_unscored_intermediate = openers[..openers.len() - 1]
        .iter()
        .any(|&(_, _, is_scored)| !is_scored);
    for ci in 0..openers.len() {
        let close_start = closers[ci + 1].0;
        let prev_closed_scored = openers[openers.len() - 1 - ci].2;
        let next_closing_scored = if ci + 1 < openers.len() {
            openers[openers.len() - 2 - ci].2
        } else {
            true
        };
        if prev_closed_scored
            && matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak
            )
        {
            parser.step()?;
        }
        let mut tail_part = Vec::new();
        while parser.current().token != Token::InputEnd
            && parser.current().span.start < close_start
        {
            let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
            errors.extend(errs);
            tail_part.extend(elems);
        }
        let _ = parser.get_end_block()?;
        if next_closing_scored {
            while matches!(
                tail_part.last(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            ) {
                tail_part.pop();
            }
        }
        let mut prev_was_block = false;
        for elem in tail_part {
            if prev_was_block
                && matches!(elem, Element::LineBreak | Element::LineBreaks(_))
            {
                prev_was_block = false;
                continue;
            }
            prev_was_block = matches!(
                elem,
                Element::HorizontalRule | Element::ClearFloat(_)
            ) || matches!(
                elem,
                Element::Container(ref c)
                    if matches!(c.ctype(), ContainerType::Header(_) | ContainerType::Blockquote)
            );
            if prev_was_block
                && matches!(
                    out.last(),
                    Some(Element::LineBreak | Element::LineBreaks(_))
                )
            {
                out.pop();
            }
            if matches!(elem, Element::LineBreak)
                && matches!(out.last(), Some(Element::LineBreak))
            {
                *out.last_mut().unwrap() =
                    Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap());
                continue;
            }
            out.push(elem);
        }
    }
    if tail_ends_with_block
        && parser.current().token == Token::LineBreak
        && parser.look_ahead(0).is_some_and(|token| {
            !matches!(
                token.token,
                Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
            )
        })
    {
        parser.step()?;
        while !matches!(
            parser.current().token,
            Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
        ) {
            let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
            errors.extend(errs);
            out.extend(elems);
        }
        return ok!(false; Elements::Multiple(out), errors);
    }
    if has_unscored_intermediate
        && parser.current().token == Token::LineBreak
        && parser.look_ahead(0).is_some_and(|token| {
            !matches!(
                token.token,
                Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
            )
        })
    {
        parser.step()?;
        return ok!(true; Elements::Multiple(out), errors);
    }
    ok!(false; Elements::Multiple(out), errors)
}

fn parse_wikidot_scored_anchor_nested_block_lead_split<'r, 't>(
    parser: &mut Parser<'r, 't>,
    outer_attributes: AttributeMap<'t>,
    outer_target: Option<AnchorTarget>,
    spec: WikidotNestedBlockLeadSplit,
) -> ParseResult<'r, 't, Elements<'t>> {
    let WikidotNestedBlockLeadSplit {
        inner_open_start,
        inner_close_start,
        outer_close_start,
        lead_kind,
        inner_scored,
        next_is_scored_anchor,
    } = spec;
    loop {
        if parser.current().token == Token::Whitespace
            && parser.look_ahead(0).is_some_and(|token| {
                matches!(token.token, Token::LineBreak | Token::ParagraphBreak)
            })
        {
            parser.step()?;
        }
        if matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) {
            parser.step()?;
        } else {
            break;
        }
    }
    let mut errors = Vec::new();
    let mut out = Vec::new();
    if lead_kind != WikidotNestedBlockLeadKind::Heading {
        out.push(Element::Anchor {
            elements: Vec::new(),
            attributes: outer_attributes.clone(),
            target: outer_target,
        });
    }
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < inner_open_start
    {
        let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        for elem in elems {
            match elem {
                Element::LineBreak | Element::LineBreaks(_) => {}
                Element::Container(mut container)
                    if lead_kind == WikidotNestedBlockLeadKind::Heading
                        && matches!(container.ctype(), ContainerType::Header(_)) =>
                {
                    let inner = std::mem::take(container.elements_mut());
                    let label = Container::new(
                        ContainerType::HeadingLabel,
                        inner,
                        AttributeMap::new(),
                    );
                    container.elements_mut().push(Element::Anchor {
                        elements: vec![Element::Container(label)],
                        attributes: outer_attributes.clone(),
                        target: outer_target,
                    });
                    out.push(Element::Container(container));
                }
                other => out.push(other),
            }
        }
    }
    let block_head = parser.get_block_name(false)?;
    let inner_args = parser.get_head_map_wikidot(&BLOCK_ANCHOR, block_head.in_head)?;
    let inner_attributes = inner_args.to_wikidot_anchor_attribute_map(parser.settings());
    if inner_scored {
        loop {
            if parser.current().token == Token::Whitespace
                && parser.look_ahead(0).is_some_and(|token| {
                    matches!(token.token, Token::LineBreak | Token::ParagraphBreak)
                })
            {
                parser.step()?;
            }
            if matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak
            ) {
                parser.step()?;
            } else {
                break;
            }
        }
    }
    let mut inner_elements = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < inner_close_start
    {
        let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        inner_elements.extend(elems);
    }
    if inner_scored {
        while matches!(
            inner_elements.last(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        ) {
            inner_elements.pop();
        }
    } else if matches!(inner_elements.last(), Some(Element::LineBreak)) {
        inner_elements.pop();
    }
    let _ = parser.get_end_block()?;
    let mut tail_elements = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < outer_close_start
    {
        let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        tail_elements.extend(elems);
    }
    let _ = parser.get_end_block()?;
    if matches!(tail_elements.first(), Some(Element::LineBreak)) {
        tail_elements.remove(0);
    }
    while matches!(
        tail_elements.last(),
        Some(Element::LineBreak | Element::LineBreaks(_))
    ) {
        tail_elements.pop();
    }
    let mut trailing_elements = Vec::new();
    if lead_kind == WikidotNestedBlockLeadKind::Heading {
        trailing_elements.push(Element::Anchor {
            elements: Vec::new(),
            attributes: outer_attributes,
            target: outer_target,
        });
    }
    trailing_elements.push(Element::Anchor {
        elements: inner_elements,
        attributes: inner_attributes,
        target: None,
    });
    let tail_starts_with_block = tail_elements.first().is_some_and(|elem| {
        matches!(
            elem,
            Element::HorizontalRule
                | Element::ClearFloat(_)
                | Element::Code { .. }
                | Element::Math { .. }
                | Element::TableOfContents { .. }
        ) || matches!(
            elem,
            Element::Container(c)
                if matches!(
                    c.ctype(),
                    ContainerType::Header(_) | ContainerType::Blockquote
                )
        )
    });
    let tail_is_code = matches!(tail_elements.first(), Some(Element::Code { .. }));
    let tail_is_math = matches!(tail_elements.first(), Some(Element::Math { .. }));
    trailing_elements.extend(tail_elements);
    let keep_bare = inner_scored
        || tail_starts_with_block
        || (lead_kind == WikidotNestedBlockLeadKind::VoidBlock && next_is_scored_anchor);
    if keep_bare {
        if lead_kind == WikidotNestedBlockLeadKind::VoidBlock
            && next_is_scored_anchor
            && parser.current().token == Token::LineBreak
        {
            parser.step()?;
        }
        out.extend(trailing_elements);
        if !inner_scored
            && (tail_is_code || tail_is_math)
            && parser.current().token == Token::LineBreak
        {
            let after_nl = &parser.full_text().inner()[parser.current().span.end..];
            if !after_nl.is_empty()
                && !after_nl.starts_with('\n')
                && !wikidot_line_starts_block(after_nl)
            {
                parser.step()?;
                if tail_is_code {
                    out.push(Element::LineBreaks(
                        std::num::NonZeroU32::new(2).expect("non-zero"),
                    ));
                    while !matches!(
                        parser.current().token,
                        Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
                    ) {
                        let (elems, errs, _) =
                            crate::parsing::consume::consume(parser)?.into();
                        errors.extend(errs);
                        out.extend(elems);
                    }
                } else {
                    let mut after_elems = vec![Element::LineBreak];
                    while !matches!(
                        parser.current().token,
                        Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
                    ) {
                        let (elems, errs, _) =
                            crate::parsing::consume::consume(parser)?.into();
                        errors.extend(errs);
                        after_elems.extend(elems);
                    }
                    out.push(Element::Container(Container::new(
                        ContainerType::Paragraph,
                        after_elems,
                        AttributeMap::new(),
                    )));
                }
            }
        }
    } else {
        out.push(Element::Container(Container::new(
            ContainerType::Paragraph,
            trailing_elements,
            AttributeMap::new(),
        )));
    }
    ok!(false; Elements::Multiple(out), errors)
}

fn parse_wikidot_unscored_anchor_nested_scored_split<'r, 't>(
    parser: &mut Parser<'r, 't>,
    outer_attributes: AttributeMap<'t>,
    outer_target: Option<AnchorTarget>,
    openers: &[(usize, usize, bool)],
    closers: &[(usize, usize)],
) -> ParseResult<'r, 't, Elements<'t>> {
    let mut errors = Vec::new();
    let mut outer_elements = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < openers[0].0
    {
        let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        outer_elements.extend(elems);
    }
    let mut hoisted_space = false;
    if openers[0].2 {
        while matches!(
            outer_elements.last(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        ) {
            outer_elements.pop();
        }
    } else if openers.len() >= 2
        && matches!(outer_elements.last(), Some(Element::LineBreak))
    {
        hoisted_space = true;
    }
    if !hoisted_space && let Some(Element::Text(last)) = outer_elements.last_mut() {
        let trimmed = last.trim_end_matches(' ');
        if trimmed.len() != last.len() {
            hoisted_space = true;
            if trimmed.is_empty() {
                outer_elements.pop();
            } else {
                let len = trimmed.len();
                last.to_mut().truncate(len);
            }
        }
    }
    let mut out = Vec::new();
    out.push(Element::Anchor {
        elements: outer_elements,
        attributes: outer_attributes,
        target: outer_target,
    });
    if hoisted_space {
        out.push(text!(" "));
    }
    for (idx, &(_, _, seg_scored)) in openers.iter().enumerate() {
        let block_head = parser.get_block_name(false)?;
        let seg_args = parser.get_head_map_wikidot(&BLOCK_ANCHOR, block_head.in_head)?;
        let seg_attributes = seg_args.to_wikidot_anchor_attribute_map(parser.settings());
        if seg_scored {
            loop {
                if parser.current().token == Token::Whitespace
                    && parser.look_ahead(0).is_some_and(|token| {
                        matches!(token.token, Token::LineBreak | Token::ParagraphBreak)
                    })
                {
                    parser.step()?;
                }
                if matches!(
                    parser.current().token,
                    Token::LineBreak | Token::ParagraphBreak
                ) {
                    parser.step()?;
                } else {
                    break;
                }
            }
        }
        let seg_end = if idx + 1 < openers.len() {
            openers[idx + 1].0
        } else {
            closers[0].0
        };
        let mut seg_elements = Vec::new();
        while parser.current().token != Token::InputEnd
            && parser.current().span.start < seg_end
        {
            let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
            errors.extend(errs);
            seg_elements.extend(elems);
        }
        let mut seg_hoisted = false;
        if idx + 1 < openers.len() {
            if openers[idx + 1].2 {
                while matches!(
                    seg_elements.last(),
                    Some(Element::LineBreak | Element::LineBreaks(_))
                ) {
                    seg_elements.pop();
                }
            } else if matches!(seg_elements.last(), Some(Element::LineBreak)) {
                seg_hoisted = true;
            }
        }
        out.push(Element::Anchor {
            elements: seg_elements,
            attributes: seg_attributes,
            target: None,
        });
        if seg_hoisted {
            out.push(text!(" "));
        }
    }
    let _ = parser.get_end_block()?;
    let mut tail_elements = Vec::new();
    for ci in 0..openers.len() {
        let close_start = closers[ci + 1].0;
        let prev_closed_scored = openers[openers.len() - 1 - ci].2;
        let next_closing_scored = if ci + 1 < openers.len() {
            openers[openers.len() - 2 - ci].2
        } else {
            false
        };
        if openers.len() >= 2
            && prev_closed_scored
            && parser.current().token == Token::LineBreak
        {
            parser.step()?;
        }
        let mut tail_part = Vec::new();
        while parser.current().token != Token::InputEnd
            && parser.current().span.start < close_start
        {
            let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
            errors.extend(errs);
            tail_part.extend(elems);
        }
        let _ = parser.get_end_block()?;
        if next_closing_scored || openers.len() == 1 {
            while matches!(
                tail_part.last(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            ) {
                tail_part.pop();
            }
        }
        tail_elements.extend(tail_part);
    }
    let innermost_scored = openers.last().is_some_and(|&(_, _, is_scored)| is_scored);
    let is_tail_block = |elem: &Element<'_>| {
        matches!(
            elem,
            Element::HorizontalRule
                | Element::ClearFloat(_)
                | Element::Code { .. }
                | Element::Math { .. }
                | Element::TableOfContents { .. }
        ) || matches!(
            elem,
            Element::Container(c)
                if matches!(
                    c.ctype(),
                    ContainerType::Header(_)
                        | ContainerType::Blockquote
                        | ContainerType::Div
                        | ContainerType::Note
                )
        )
    };
    let first_non_break = if matches!(tail_elements.first(), Some(Element::LineBreak)) {
        tail_elements.get(1)
    } else {
        tail_elements.first()
    };
    let tail_is_html = matches!(first_non_break, Some(Element::Html { .. }));
    if innermost_scored
        && (tail_elements.last().is_some_and(is_tail_block)
            || first_non_break.is_some_and(is_tail_block)
            || tail_is_html)
    {
        if matches!(tail_elements.first(), Some(Element::LineBreak)) {
            tail_elements.remove(0);
        }
        while matches!(
            tail_elements.last(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        ) {
            tail_elements.pop();
        }
        if openers.len() == 1
            && let Some(Element::Anchor { elements, .. }) = out.first_mut()
        {
            while matches!(
                elements.last(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            ) {
                elements.pop();
            }
        }
        if let Some(Element::Anchor { elements, .. }) = out.last_mut()
            && !matches!(elements.last(), Some(Element::LineBreak))
        {
            elements.push(Element::LineBreak);
        }
        let mut result = vec![Element::Container(Container::new(
            ContainerType::Paragraph,
            out,
            AttributeMap::new(),
        ))];
        if tail_is_html {
            if parser.current().token == Token::LineBreak {
                let after_nl = &parser.full_text().inner()[parser.current().span.end..];
                if !after_nl.is_empty()
                    && !after_nl.starts_with('\n')
                    && !wikidot_line_starts_block(after_nl)
                {
                    parser.step()?;
                    while !matches!(
                        parser.current().token,
                        Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
                    ) {
                        let (elems, errs, _) =
                            crate::parsing::consume::consume(parser)?.into();
                        errors.extend(errs);
                        tail_elements.extend(elems);
                    }
                }
            }
            result.push(Element::Container(Container::new(
                ContainerType::Paragraph,
                tail_elements,
                AttributeMap::new(),
            )));
            return ok!(false; Elements::Multiple(result), errors);
        }
        result.extend(tail_elements);
        if parser.current().token == Token::LineBreak {
            let after_nl = &parser.full_text().inner()[parser.current().span.end..];
            if !after_nl.is_empty()
                && !after_nl.starts_with('\n')
                && !wikidot_line_starts_block(after_nl)
            {
                parser.step()?;
                parser.mark_wikidot_bare_div_literal();
            }
        }
        return ok!(false; Elements::Multiple(result), errors);
    }
    if !innermost_scored && first_non_break.is_some_and(is_tail_block) {
        if matches!(tail_elements.first(), Some(Element::LineBreak)) {
            tail_elements.remove(0);
        }
        let mut result = vec![Element::Container(Container::new(
            ContainerType::Paragraph,
            out,
            AttributeMap::new(),
        ))];
        let mut pending_inline = Vec::new();
        let mut prev_was_block = false;
        for elem in tail_elements {
            if is_tail_block(&elem) {
                if !pending_inline.is_empty() {
                    result.push(Element::Container(Container::new(
                        ContainerType::Paragraph,
                        std::mem::take(&mut pending_inline),
                        AttributeMap::new(),
                    )));
                }
                result.push(elem);
                prev_was_block = true;
            } else {
                if prev_was_block
                    && matches!(elem, Element::LineBreak | Element::LineBreaks(_))
                {
                    prev_was_block = false;
                    continue;
                }
                prev_was_block = false;
                pending_inline.push(elem);
            }
        }
        if !pending_inline.is_empty() {
            if matches!(pending_inline.last(), Some(Element::LineBreak)) {
                pending_inline.push(Element::Text(Cow::Borrowed("")));
            }
            result.push(Element::Container(Container::new(
                ContainerType::Paragraph,
                pending_inline,
                AttributeMap::new(),
            )));
        }
        return ok!(false; Elements::Multiple(result), errors);
    }
    out.extend(tail_elements);
    if innermost_scored
        && openers.len() == 1
        && parser.current().token == Token::ParagraphBreak
    {
        let after_blank = &parser.full_text().inner()[parser.current().span.end..];
        if !after_blank.is_empty()
            && !after_blank.starts_with('\n')
            && !wikidot_line_starts_block(after_blank)
        {
            parser.step()?;
            parser.clear_start_of_line();
            return ok!(true; Elements::Multiple(out), errors);
        }
    }
    ok!(!innermost_scored; Elements::Multiple(out), errors)
}

#[inline(never)]
fn wikidot_classify_scored_anchor_inline_bq_nested_anchor(
    source: &str,
    opener_start: usize,
    body_start: usize,
) -> Option<(usize, usize, usize)> {
    let line_start = source[..opener_start].rfind('\n').map_or(0, |i| i + 1);
    let prefix = &source[line_start..opener_start];
    let gt = prefix.bytes().take_while(|&b| b == b'>').count();
    if gt > 0 && prefix.as_bytes().get(gt) == Some(&b' ') {
        return None;
    }
    let after_nl = source.get(body_start..)?.strip_prefix('\n')?;
    let bq_gt = after_nl.bytes().take_while(|&b| b == b'>').count();
    if bq_gt == 0 || after_nl.as_bytes().get(bq_gt) != Some(&b' ') {
        return None;
    }
    let inner_open_start = body_start + 1 + bq_gt + 1;
    let inner_open_end = wikidot_anchor_opener_end(source, inner_open_start)?;
    if source.as_bytes().get(inner_open_start + 3) == Some(&b'_') {
        return None;
    }
    let mut pos = inner_open_end;
    let mut inner_close_start = None;
    while pos + 6 <= source.len() {
        if source.as_bytes()[pos] == b'[' {
            if wikidot_anchor_opener_end(source, pos).is_some() {
                return None;
            }
            if wikidot_anchor_closer_end(source, pos).is_some() {
                inner_close_start = Some(pos);
                break;
            }
        }
        pos += 1;
    }
    let inner_close_start = inner_close_start?;
    if source[inner_open_end..inner_close_start].contains('\n') {
        return None;
    }
    let after_inner = source.get(inner_close_start + 6..)?;
    let outer_close_start = inner_close_start + 6 + 1;
    if !after_inner.starts_with('\n')
        || wikidot_anchor_closer_end(source, outer_close_start).is_none()
    {
        return None;
    }
    if !source[outer_close_start + 6..]
        .trim_matches([' ', '\t', '\r', '\n'])
        .is_empty()
    {
        return None;
    }
    Some((inner_open_start, inner_close_start, outer_close_start))
}

#[inline(never)]
fn parse_wikidot_scored_anchor_inline_bq_nested_anchor<'r, 't>(
    parser: &mut Parser<'r, 't>,
    outer_attributes: AttributeMap<'t>,
    outer_target: Option<AnchorTarget>,
    inner_open_start: usize,
    inner_close_start: usize,
    outer_close_start: usize,
) -> ParseResult<'r, 't, Elements<'t>> {
    let mut errors = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < inner_open_start
    {
        parser.step()?;
    }
    let block_head = parser.get_block_name(false)?;
    let inner_args = parser.get_head_map_wikidot(&BLOCK_ANCHOR, block_head.in_head)?;
    let inner_attrs = inner_args.to_wikidot_anchor_attribute_map(parser.settings());
    let mut inner_elements = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < inner_close_start
    {
        let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        inner_elements.extend(elems);
    }
    let _ = parser.get_end_block()?;
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < outer_close_start
    {
        parser.step()?;
    }
    let _ = parser.get_end_block()?;
    let out = vec![
        Element::Anchor {
            elements: Vec::new(),
            attributes: outer_attributes,
            target: outer_target,
        },
        Element::Container(Container::new(
            ContainerType::Blockquote,
            vec![Element::Anchor {
                elements: inner_elements,
                attributes: inner_attrs,
                target: None,
            }],
            AttributeMap::new(),
        )),
    ];
    ok!(false; Elements::Multiple(out), errors)
}

#[inline(never)]
fn wikidot_classify_unscored_anchor_distant_scored_split(
    source: &str,
    body_start: usize,
) -> Option<(usize, usize, usize)> {
    let bytes = source.as_bytes();
    let mut pos = body_start;
    let mut inner_open = None;
    let mut inner_close = None;
    while pos + 6 <= source.len() {
        if bytes[pos] == b'[' {
            if let Some(open_end) = wikidot_anchor_opener_end(source, pos) {
                if inner_open.is_some() || bytes.get(pos + 3) != Some(&b'_') {
                    return None;
                }
                inner_open = Some((pos, open_end));
                pos = open_end;
                continue;
            }
            if let Some(close_end) = wikidot_anchor_closer_end(source, pos) {
                inner_close = Some((pos, close_end));
                pos = close_end;
                break;
            }
        }
        pos += 1;
    }
    let (inner_open_start, inner_open_end) = inner_open?;
    let (inner_close_start, inner_close_end) = inner_close?;
    if source[body_start..inner_open_start].contains("\n\n")
        || source[inner_open_end..inner_close_start].contains("\n\n")
        || wikidot_span_contains_block_opener(&source[body_start..inner_close_start])
    {
        return None;
    }
    let mut outer_close = None;
    while pos + 6 <= source.len() {
        if bytes[pos] == b'[' {
            if wikidot_anchor_opener_end(source, pos).is_some() {
                return None;
            }
            if let Some(close_end) = wikidot_anchor_closer_end(source, pos) {
                outer_close = Some((pos, close_end));
                break;
            }
        }
        pos += 1;
    }
    let (outer_close_start, outer_close_end) = outer_close?;
    let tail = &source[inner_close_end..outer_close_start];
    if !tail.starts_with("\n\n")
        || !tail.ends_with("\n\n")
        || wikidot_span_contains_block_opener(tail)
    {
        return None;
    }
    let trimmed_tail = tail.trim_matches('\n');
    if trimmed_tail.is_empty()
        || trimmed_tail
            .split('\n')
            .any(|l| !l.is_empty() && wikidot_line_starts_block(l))
    {
        return None;
    }
    if !source[outer_close_end..]
        .trim_matches([' ', '\t', '\r', '\n'])
        .is_empty()
    {
        return None;
    }
    Some((inner_open_start, inner_close_start, outer_close_start))
}

#[inline(never)]
fn parse_wikidot_unscored_anchor_distant_scored_split<'r, 't>(
    parser: &mut Parser<'r, 't>,
    outer_attributes: AttributeMap<'t>,
    outer_target: Option<AnchorTarget>,
    inner_open_start: usize,
    inner_close_start: usize,
    outer_close_start: usize,
) -> ParseResult<'r, 't, Elements<'t>> {
    let mut errors = Vec::new();
    let mut outer_elements = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < inner_open_start
    {
        let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        outer_elements.extend(elems);
    }
    let mut hoisted_space = false;
    if let Some(Element::Text(last)) = outer_elements.last_mut() {
        let trimmed = last.trim_end_matches(' ');
        if trimmed.len() != last.len() {
            hoisted_space = true;
            if trimmed.is_empty() {
                outer_elements.pop();
            } else {
                let len = trimmed.len();
                last.to_mut().truncate(len);
            }
        }
    }
    let block_head = parser.get_block_name(false)?;
    let inner_args = parser.get_head_map_wikidot(&BLOCK_ANCHOR, block_head.in_head)?;
    let inner_attrs = inner_args.to_wikidot_anchor_attribute_map(parser.settings());
    let mut inner_elements = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < inner_close_start
    {
        let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        inner_elements.extend(elems);
    }
    let _ = parser.get_end_block()?;
    let mut lead_para = vec![Element::Anchor {
        elements: outer_elements,
        attributes: outer_attributes,
        target: outer_target,
    }];
    if hoisted_space {
        lead_para.push(text!(" "));
    }
    lead_para.push(Element::Anchor {
        elements: inner_elements,
        attributes: inner_attrs,
        target: None,
    });
    let mut out = vec![Element::Container(Container::new(
        ContainerType::Paragraph,
        lead_para,
        AttributeMap::new(),
    ))];
    let mut paras: Vec<Vec<Element<'t>>> = Vec::new();
    let mut cur_para: Vec<Element<'t>> = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < outer_close_start
    {
        if parser.current().token == Token::ParagraphBreak {
            parser.step()?;
            if !cur_para.is_empty() {
                paras.push(std::mem::take(&mut cur_para));
            }
            continue;
        }
        let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        cur_para.extend(elems);
    }
    if !cur_para.is_empty() {
        paras.push(cur_para);
    }
    let _ = parser.get_end_block()?;
    let last_idx = paras.len().saturating_sub(1);
    for (idx, para) in paras.into_iter().enumerate() {
        if idx < last_idx {
            out.push(Element::Container(Container::new(
                ContainerType::Paragraph,
                para,
                AttributeMap::new(),
            )));
        } else {
            out.extend(para);
        }
    }
    ok!(false; Elements::Multiple(out), errors)
}

struct WikidotSiblingNativeListSpec {
    first_inner_open: usize,
    first_inner_close: usize,
    second_inner_open: usize,
    second_inner_close: usize,
    second_item_start: usize,
    outer_close_start: usize,
    is_ordered: bool,
}

/// REFCORR270: outer scored `[[a_]]` wrapping an unscored inner `[[a]]...[[/a]]`
/// and a sibling scored `[[a_]]...[[/a]]` followed by `\n* Item1\n* Item2\n[[/a]]`
/// (or `# `) emits `<p><a>Out</a> <a>In1</a> <a>In2</a>* Item1</p>` followed by
/// a native `<ul>`/`<ol>` for the remaining list items.
#[inline(never)]
fn wikidot_classify_scored_anchor_sibling_native_list_split(
    source: &str,
    body_start: usize,
) -> Option<WikidotSiblingNativeListSpec> {
    let bytes = source.as_bytes();
    let mut pos = body_start;
    let mut tags: Vec<(usize, usize, bool, bool)> = Vec::new();
    while pos + 6 <= source.len() && tags.len() < 5 {
        if bytes[pos] == b'[' {
            if let Some(end) = wikidot_anchor_opener_end(source, pos) {
                let scored = bytes.get(pos + 3) == Some(&b'_');
                tags.push((pos, end, true, scored));
                pos = end;
                continue;
            }
            if let Some(end) = wikidot_anchor_closer_end(source, pos) {
                tags.push((pos, end, false, false));
                pos = end;
                continue;
            }
        }
        pos += 1;
    }
    if tags.len() < 5 {
        return None;
    }
    if !(tags[0].2
        && !tags[0].3
        && !tags[1].2
        && tags[2].2
        && tags[2].3
        && !tags[3].2
        && !tags[4].2)
    {
        return None;
    }
    let lead = &source[body_start..tags[0].0];
    let between = &source[tags[1].1..tags[2].0];
    if lead.contains('\n') || between.contains('\n') {
        return None;
    }
    let tail = &source[tags[3].1..tags[4].0];
    let after_first_nl = tail.strip_prefix('\n')?;
    let (marker, is_ordered) = if after_first_nl.starts_with("* ") {
        ("* ", false)
    } else if after_first_nl.starts_with("# ") {
        ("# ", true)
    } else {
        return None;
    };
    let first_item_nl = after_first_nl.find('\n')?;
    let second_rel = first_item_nl + 1;
    let rest_items = &after_first_nl[second_rel..];
    let rest_trimmed = rest_items.strip_suffix('\n')?;
    if rest_trimmed.is_empty()
        || !rest_trimmed
            .split('\n')
            .all(|line| line.starts_with(marker))
    {
        return None;
    }
    Some(WikidotSiblingNativeListSpec {
        first_inner_open: tags[0].0,
        first_inner_close: tags[1].0,
        second_inner_open: tags[2].0,
        second_inner_close: tags[3].0,
        second_item_start: tags[3].1 + 1 + second_rel,
        outer_close_start: tags[4].0,
        is_ordered,
    })
}

#[inline(never)]
fn parse_wikidot_scored_anchor_sibling_native_list_split<'r, 't>(
    parser: &mut Parser<'r, 't>,
    outer_attributes: AttributeMap<'t>,
    outer_target: Option<AnchorTarget>,
    spec: WikidotSiblingNativeListSpec,
) -> ParseResult<'r, 't, Elements<'t>> {
    let mut errors = Vec::new();
    let mut para_elems = Vec::new();

    let mut consume_until = |parser: &mut Parser<'r, 't>,
                             end: usize|
     -> Result<Vec<Element<'t>>, ParseError> {
        let mut elems = Vec::new();
        while parser.current().token != Token::InputEnd
            && parser.current().span.start < end
        {
            let (e, errs, _) = crate::parsing::consume::consume(parser)?.into();
            errors.extend(errs);
            elems.extend(e);
        }
        Ok(elems)
    };

    let mut outer_elems = consume_until(parser, spec.first_inner_open)?;
    let mut hoisted_space = false;
    if let Some(Element::Text(last)) = outer_elems.last_mut() {
        let trimmed = last.trim_end_matches(' ');
        if trimmed.len() != last.len() {
            hoisted_space = true;
            if trimmed.is_empty() {
                outer_elems.pop();
            } else {
                let len = trimmed.len();
                last.to_mut().truncate(len);
            }
        }
    }
    para_elems.push(Element::Anchor {
        elements: outer_elems,
        attributes: outer_attributes,
        target: outer_target,
    });
    if hoisted_space {
        para_elems.push(text!(" "));
    }

    let h1 = parser.get_block_name(false)?;
    let a1 = parser.get_head_map_wikidot(&BLOCK_ANCHOR, h1.in_head)?;
    let attrs1 = a1.to_wikidot_anchor_attribute_map(parser.settings());
    let elems1 = consume_until(parser, spec.first_inner_close)?;
    let _ = parser.get_end_block()?;
    para_elems.push(Element::Anchor {
        elements: elems1,
        attributes: attrs1,
        target: None,
    });

    let between_elems = consume_until(parser, spec.second_inner_open)?;
    para_elems.extend(between_elems);

    let h2 = parser.get_block_name(false)?;
    let a2 = parser.get_head_map_wikidot(&BLOCK_ANCHOR, h2.in_head)?;
    let attrs2 = a2.to_wikidot_anchor_attribute_map(parser.settings());
    let elems2 = consume_until(parser, spec.second_inner_close)?;
    let _ = parser.get_end_block()?;
    para_elems.push(Element::Anchor {
        elements: elems2,
        attributes: attrs2,
        target: None,
    });

    if parser.current().token == Token::LineBreak {
        parser.step()?;
        parser.clear_start_of_line();
    }
    let first_item_elems = consume_until(parser, spec.second_item_start - 1)?;
    para_elems.extend(first_item_elems);
    while matches!(
        para_elems.last(),
        Some(Element::LineBreak | Element::LineBreaks(_))
    ) {
        para_elems.pop();
    }
    if parser.current().token == Token::LineBreak {
        parser.step()?;
    }

    let mut list_items = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < spec.outer_close_start
    {
        if matches!(
            parser.current().token,
            Token::BulletItem | Token::NumberedItem
        ) {
            parser.step()?;
            if parser.current().token == Token::Whitespace {
                parser.step()?;
            }
        }
        let mut item_elems = Vec::new();
        while !matches!(
            parser.current().token,
            Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
        ) && parser.current().span.start < spec.outer_close_start
        {
            let (e, errs, _) = crate::parsing::consume::consume(parser)?.into();
            errors.extend(errs);
            item_elems.extend(e);
        }
        if parser.current().token == Token::LineBreak
            && parser.current().span.start < spec.outer_close_start
        {
            parser.step()?;
        }
        list_items.push(crate::tree::ListItem::Elements {
            elements: item_elems,
            attributes: AttributeMap::new(),
        });
    }
    let _ = parser.get_end_block()?;

    let para = Element::Container(Container::new(
        ContainerType::Paragraph,
        para_elems,
        AttributeMap::new(),
    ));
    let list = Element::List {
        ltype: if spec.is_ordered {
            crate::tree::ListType::Numbered
        } else {
            crate::tree::ListType::Bullet
        },
        items: list_items,
        attributes: AttributeMap::new(),
        wikidot_explicit_block: false,
        wikidot_unclosed: false,
        wikidot_marker_head_spawn: false,
    };
    ok!(false; Elements::Multiple(vec![para, list]), errors)
}

struct WikidotNestedUnscoredNativeListSpec {
    inner_open: usize,
    inner_close: usize,
    second_item_start: usize,
    outer_close_start: usize,
}

/// REFCORR332 (#968/#969): outer scored `[[a_]]` wrapping an unscored inner
/// `[[a]]...[[/a]]` followed by `\n{1,2}(* |# )...\n(* |# )...[[/a]]` strips
/// the 1–2 leading newlines after inner `[[/a]]` so the first list line joins
/// inline onto `<p><a></a><a>...</a>* ...</p>` and subsequent list lines parse
/// as a native list.
#[inline(never)]
fn wikidot_classify_scored_anchor_nested_unscored_native_list_split(
    source: &str,
    body_start: usize,
) -> Option<WikidotNestedUnscoredNativeListSpec> {
    let bytes = source.as_bytes();
    let mut pos = body_start;
    let mut tags: Vec<(usize, usize, bool, bool)> = Vec::new();
    while pos + 6 <= source.len() && tags.len() < 3 {
        if bytes[pos] == b'[' {
            if let Some(end) = wikidot_anchor_opener_end(source, pos) {
                let scored = bytes.get(pos + 3) == Some(&b'_');
                tags.push((pos, end, true, scored));
                pos = end;
                continue;
            }
            if let Some(end) = wikidot_anchor_closer_end(source, pos) {
                tags.push((pos, end, false, false));
                pos = end;
                continue;
            }
        }
        pos += 1;
    }
    if tags.len() < 3 || !(tags[0].2 && !tags[0].3 && !tags[1].2 && !tags[2].2) {
        return None;
    }
    let lead = &source[body_start..tags[0].0];
    let inner = &source[tags[0].1..tags[1].0];
    if lead.contains("\n\n")
        || wikidot_span_contains_block_opener(lead)
        || inner.contains("\n\n")
        || wikidot_span_contains_block_opener(inner)
    {
        return None;
    }
    let tail = &source[tags[1].1..tags[2].0];
    let (nl_len, after_nl) = if let Some(rest) = tail.strip_prefix("\n\n") {
        (2usize, rest)
    } else {
        (1usize, tail.strip_prefix('\n')?)
    };
    if after_nl.starts_with('\n') {
        return None;
    }
    if !(after_nl.starts_with("* ") || after_nl.starts_with("# ")) {
        return None;
    }
    let first_item_nl = after_nl.find('\n')?;
    let second_rel = first_item_nl + 1;
    let rest_items = &after_nl[second_rel..];
    if rest_items.is_empty()
        || rest_items.ends_with('\n')
        || rest_items.contains("\n\n")
        || !rest_items
            .split('\n')
            .all(|line| line.starts_with("* ") || line.starts_with("# "))
    {
        return None;
    }
    Some(WikidotNestedUnscoredNativeListSpec {
        inner_open: tags[0].0,
        inner_close: tags[1].0,
        second_item_start: tags[1].1 + nl_len + second_rel,
        outer_close_start: tags[2].0,
    })
}

#[inline(never)]
fn parse_wikidot_scored_anchor_nested_unscored_native_list_split<'r, 't>(
    parser: &mut Parser<'r, 't>,
    outer_attributes: AttributeMap<'t>,
    outer_target: Option<AnchorTarget>,
    spec: WikidotNestedUnscoredNativeListSpec,
) -> ParseResult<'r, 't, Elements<'t>> {
    let mut errors = Vec::new();
    let mut para_elems = Vec::new();

    let mut outer_elems = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < spec.inner_open
    {
        let (e, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        outer_elems.extend(e);
    }
    para_elems.push(Element::Anchor {
        elements: outer_elems,
        attributes: outer_attributes,
        target: outer_target,
    });

    let h1 = parser.get_block_name(false)?;
    let a1 = parser.get_head_map_wikidot(&BLOCK_ANCHOR, h1.in_head)?;
    let attrs1 = a1.to_wikidot_anchor_attribute_map(parser.settings());
    let mut inner_elems = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < spec.inner_close
    {
        let (e, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        inner_elems.extend(e);
    }
    let _ = parser.get_end_block()?;
    para_elems.push(Element::Anchor {
        elements: inner_elems,
        attributes: attrs1,
        target: None,
    });

    if matches!(
        parser.current().token,
        Token::LineBreak | Token::ParagraphBreak
    ) {
        parser.step()?;
        parser.clear_start_of_line();
    }
    let first_line_end = spec.second_item_start - 1;
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < first_line_end
    {
        let (e, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        para_elems.extend(e);
    }
    while matches!(
        para_elems.last(),
        Some(Element::LineBreak | Element::LineBreaks(_))
    ) {
        para_elems.pop();
    }
    if parser.current().token == Token::LineBreak {
        parser.step()?;
    }

    let mut out = vec![Element::Container(Container::new(
        ContainerType::Paragraph,
        para_elems,
        AttributeMap::new(),
    ))];
    let mut current_ltype: Option<crate::tree::ListType> = None;
    let mut current_items: Vec<crate::tree::ListItem<'t>> = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < spec.outer_close_start
    {
        let item_ltype = match parser.current().token {
            Token::BulletItem => Some(crate::tree::ListType::Bullet),
            Token::NumberedItem => Some(crate::tree::ListType::Numbered),
            _ => None,
        };
        if let Some(ltype) = item_ltype {
            if let Some(prev) = current_ltype
                && prev != ltype
                && !current_items.is_empty()
            {
                out.push(Element::List {
                    ltype: prev,
                    items: std::mem::take(&mut current_items),
                    attributes: AttributeMap::new(),
                    wikidot_explicit_block: false,
                    wikidot_unclosed: false,
                    wikidot_marker_head_spawn: false,
                });
            }
            current_ltype = Some(ltype);
            parser.step()?;
            if parser.current().token == Token::Whitespace {
                parser.step()?;
            }
            let mut item_elems = Vec::new();
            while !matches!(
                parser.current().token,
                Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
            ) && parser.current().span.start < spec.outer_close_start
            {
                let (e, errs, _) = crate::parsing::consume::consume(parser)?.into();
                errors.extend(errs);
                item_elems.extend(e);
            }
            if parser.current().token == Token::LineBreak
                && parser.current().span.start < spec.outer_close_start
            {
                parser.step()?;
            }
            current_items.push(crate::tree::ListItem::Elements {
                elements: item_elems,
                attributes: AttributeMap::new(),
            });
        } else {
            let (e, errs, _) = crate::parsing::consume::consume(parser)?.into();
            errors.extend(errs);
            out.extend(e);
        }
    }
    if let Some(ltype) = current_ltype
        && !current_items.is_empty()
    {
        out.push(Element::List {
            ltype,
            items: current_items,
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        });
    }
    let _ = parser.get_end_block()?;
    ok!(false; Elements::Multiple(out), errors)
}

#[inline(never)]
fn wikidot_post_block_scored_anchor_blank_tail(
    source: &str,
    body_start: usize,
) -> Option<(usize, usize)> {
    let bytes = source.as_bytes();
    let mut pos = body_start;
    let mut close_start = None;
    let mut close_end = None;
    while pos + 6 <= source.len() {
        if bytes[pos] == b'[' {
            if wikidot_anchor_opener_end(source, pos).is_some() {
                return None;
            }
            if let Some(end) = wikidot_anchor_closer_end(source, pos) {
                close_start = Some(pos);
                close_end = Some(end);
                break;
            }
        }
        pos += 1;
    }
    let close_start = close_start?;
    let close_end = close_end?;
    let raw_body = &source[body_start..close_start];
    if raw_body.contains("\n\n") || raw_body.contains("[[") {
        return None;
    }
    let trimmed = raw_body.strip_prefix('\n').unwrap_or(raw_body);
    let trimmed = trimmed.strip_suffix('\n').unwrap_or(trimmed);
    if trimmed.is_empty()
        || trimmed.contains('\n')
        || is_wikidot_void_block_line(trimmed)
        || is_wikidot_heading_line(trimmed)
        || trimmed.starts_with("> ")
    {
        return None;
    }
    let after_close = &source[close_end..];
    if !after_close.starts_with("\n\n") {
        return None;
    }
    let after_nl = after_close.trim_start_matches('\n');
    if after_nl.is_empty() || wikidot_line_starts_block(after_nl) {
        return None;
    }
    Some((close_start, close_end))
}

#[inline(never)]
fn parse_wikidot_post_block_scored_anchor_blank_tail<'r, 't>(
    parser: &mut Parser<'r, 't>,
    attributes: AttributeMap<'t>,
    target: Option<AnchorTarget>,
    close_start: usize,
    _close_end: usize,
) -> ParseResult<'r, 't, Elements<'t>> {
    parser.mark_wikidot_bare_div_literal();
    if parser.current().token == Token::LineBreak {
        parser.step()?;
        parser.clear_start_of_line();
    }
    if parser.current().token == Token::Whitespace
        && parser.current().span.start < close_start
    {
        parser.step()?;
    }
    let mut body_elements = Vec::new();
    let mut errors = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < close_start
    {
        if parser.current().token == Token::LineBreak
            && parser.current().span.end >= close_start
        {
            parser.step()?;
            break;
        }
        let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        body_elements.extend(elems);
    }
    while matches!(body_elements.last(), Some(Element::LineBreak)) {
        body_elements.pop();
    }
    let _ = parser.get_end_block()?;
    while matches!(
        parser.current().token,
        Token::LineBreak | Token::ParagraphBreak
    ) {
        parser.step()?;
    }
    parser.clear_start_of_line();
    let anchor = Element::Anchor {
        elements: body_elements,
        attributes,
        target,
    };
    ok!(true; Elements::Single(anchor), errors)
}

struct WikidotNestedDeflistSibling {
    open: usize,
    close: usize,
    has_list: bool,
}

struct WikidotNestedDeflistSiblingSpec {
    inner_open: usize,
    inner_close: usize,
    siblings: Vec<WikidotNestedDeflistSibling>,
    outer_close: usize,
}

/// REFCORR332 (#968/#969): outer scored `[[a_]]` wrapping an unscored inner
/// `[[a]]...\n: k : v\n[[/a]]` followed by `\n{1,2}[[a_?]]...[[/a]]` sibling(s)
/// strips the 1–2 newlines after inner `[[/a]]` so the sibling anchor glues
/// directly onto the final `<dd>` of the definition list (and any following
/// scored sibling glues onto the preceding native list item).
#[inline(never)]
fn wikidot_classify_scored_anchor_nested_deflist_sibling_split(
    source: &str,
    body_start: usize,
) -> Option<WikidotNestedDeflistSiblingSpec> {
    let bytes = source.as_bytes();
    let mut pos = body_start;
    let mut depth = 1usize;
    let mut children: Vec<(usize, usize, usize, usize, bool, bool)> = Vec::new();
    let mut cur_child: Option<(usize, usize, bool, bool)> = None;
    let mut outer_close = None;
    while pos + 6 <= source.len() {
        if bytes[pos] == b'[' {
            if let Some(end) = wikidot_anchor_opener_end(source, pos) {
                let scored = bytes.get(pos + 3) == Some(&b'_');
                if depth == 1 {
                    cur_child = Some((pos, end, scored, false));
                } else if let Some((_, _, _, ref mut has_nested)) = cur_child {
                    *has_nested = true;
                }
                depth += 1;
                pos = end;
                continue;
            }
            if let Some(end) = wikidot_anchor_closer_end(source, pos) {
                if depth == 1 {
                    outer_close = Some(pos);
                    break;
                }
                depth -= 1;
                if depth == 1
                    && let Some((c_open, c_open_end, c_scored, c_nested)) =
                        cur_child.take()
                {
                    children.push((c_open, c_open_end, pos, end, c_scored, c_nested));
                }
                pos = end;
                continue;
            }
        }
        pos += 1;
    }
    let outer_close = outer_close?;
    if children.len() < 2 {
        return None;
    }
    let (
        inner_open,
        inner_open_end,
        inner_close,
        inner_close_end,
        inner_scored,
        inner_nested,
    ) = children[0];
    if inner_scored || inner_nested {
        return None;
    }
    let lead = &source[body_start..inner_open];
    let inner = &source[inner_open_end..inner_close];
    if lead.contains('\n') || !inner.ends_with('\n') || !inner.contains("\n:") {
        return None;
    }
    let last_line = inner.strip_suffix('\n')?.rsplit('\n').next()?;
    let trimmed = last_line.trim_start_matches([' ', '\t']);
    if !(trimmed.starts_with(':') && trimmed[1..].contains(": ")) {
        return None;
    }

    let (sib0_open, sib0_open_end, sib0_close, sib0_close_end, sib0_scored, sib0_nested) =
        children[1];
    let between0 = &source[inner_close_end..sib0_open];
    if !matches!(between0, "\n" | "\n\n") {
        return None;
    }
    let sib0_body = &source[sib0_open_end..sib0_close];
    let after_sib0 = &source[sib0_close_end..outer_close];

    // Simple case (refcorr332-09): single inline sibling immediately followed by outer [[/a]].
    if children.len() == 2
        && !sib0_nested
        && !sib0_body.contains('\n')
        && after_sib0.is_empty()
    {
        return Some(WikidotNestedDeflistSiblingSpec {
            inner_open,
            inner_close,
            siblings: vec![WikidotNestedDeflistSibling {
                open: sib0_open,
                close: sib0_close,
                has_list: false,
            }],
            outer_close,
        });
    }

    // Extended case (refcorr332-08): scored sib0 with inline line + native list line(s),
    // optionally followed by additional scored siblings glued onto the list item and
    // trailing blocks before outer [[/a]].
    if !sib0_scored || sib0_nested {
        return None;
    }
    let sib0_nl = sib0_body.find('\n')?;
    let sib0_rest = sib0_body[sib0_nl + 1..].trim_end_matches('\n');
    if sib0_rest.is_empty()
        || !sib0_rest.lines().all(|line| {
            let t = line.trim_start_matches([' ', '\t']);
            t.starts_with("* ") || t.starts_with("# ")
        })
    {
        return None;
    }
    let mut siblings = vec![WikidotNestedDeflistSibling {
        open: sib0_open,
        close: sib0_close,
        has_list: true,
    }];
    let mut prev_close_end = sib0_close_end;
    for &(c_open, _, c_close, c_close_end, c_scored, _) in &children[2..] {
        let gap = &source[prev_close_end..c_open];
        if !c_scored || !matches!(gap, "\n" | "\n\n") {
            return None;
        }
        siblings.push(WikidotNestedDeflistSibling {
            open: c_open,
            close: c_close,
            has_list: false,
        });
        prev_close_end = c_close_end;
    }
    Some(WikidotNestedDeflistSiblingSpec {
        inner_open,
        inner_close,
        siblings,
        outer_close,
    })
}

#[inline(never)]
fn parse_wikidot_scored_anchor_nested_deflist_sibling_split<'r, 't>(
    parser: &mut Parser<'r, 't>,
    outer_attributes: AttributeMap<'t>,
    outer_target: Option<AnchorTarget>,
    spec: WikidotNestedDeflistSiblingSpec,
) -> ParseResult<'r, 't, Elements<'t>> {
    let mut errors = Vec::new();
    let mut outer_elems = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < spec.inner_open
    {
        let (e, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        outer_elems.extend(e);
    }
    let outer_anchor = Element::Anchor {
        elements: outer_elems,
        attributes: outer_attributes,
        target: outer_target,
    };

    let h1 = parser.get_block_name(false)?;
    let a1 = parser.get_head_map_wikidot(&BLOCK_ANCHOR, h1.in_head)?;
    let attrs1 = a1.to_wikidot_anchor_attribute_map(parser.settings());
    let mut inner_all = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < spec.inner_close
    {
        let (e, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        inner_all.extend(e);
    }
    let _ = parser.get_end_block()?;

    let sib0 = &spec.siblings[0];
    while matches!(
        parser.current().token,
        Token::LineBreak | Token::ParagraphBreak
    ) && parser.current().span.start < sib0.open
    {
        parser.step()?;
    }

    let h2 = parser.get_block_name(false)?;
    let a2 = parser.get_head_map_wikidot(&BLOCK_ANCHOR, h2.in_head)?;
    let attrs2 = a2.to_wikidot_anchor_attribute_map(parser.settings());

    let mut sib0_inline = Vec::new();
    let mut sib0_lists: Vec<Element<'t>> = Vec::new();
    if !sib0.has_list {
        while parser.current().token != Token::InputEnd
            && parser.current().span.start < sib0.close
        {
            let (e, errs, _) = crate::parsing::consume::consume(parser)?.into();
            errors.extend(errs);
            sib0_inline.extend(e);
        }
        let _ = parser.get_end_block()?;
        let _ = parser.get_end_block()?;
    } else {
        while !matches!(
            parser.current().token,
            Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
        ) && parser.current().span.start < sib0.close
        {
            let (e, errs, _) = crate::parsing::consume::consume(parser)?.into();
            errors.extend(errs);
            sib0_inline.extend(e);
        }
        if parser.current().token == Token::LineBreak
            && parser.current().span.start < sib0.close
        {
            parser.step()?;
        }
        let mut current_ltype: Option<crate::tree::ListType> = None;
        let mut current_items: Vec<crate::tree::ListItem<'t>> = Vec::new();
        while parser.current().token != Token::InputEnd
            && parser.current().span.start < sib0.close
        {
            let ltype = match parser.current().token {
                Token::BulletItem => Some(crate::tree::ListType::Bullet),
                Token::NumberedItem => Some(crate::tree::ListType::Numbered),
                _ => None,
            };
            if let Some(ltype) = ltype {
                if let Some(prev) = current_ltype
                    && prev != ltype
                    && !current_items.is_empty()
                {
                    sib0_lists.push(Element::List {
                        ltype: prev,
                        items: std::mem::take(&mut current_items),
                        attributes: AttributeMap::new(),
                        wikidot_explicit_block: false,
                        wikidot_unclosed: false,
                        wikidot_marker_head_spawn: false,
                    });
                }
                current_ltype = Some(ltype);
                parser.step()?;
                if parser.current().token == Token::Whitespace {
                    parser.step()?;
                }
                let mut item_elems = Vec::new();
                while !matches!(
                    parser.current().token,
                    Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
                ) && parser.current().span.start < sib0.close
                {
                    let (e, errs, _) = crate::parsing::consume::consume(parser)?.into();
                    errors.extend(errs);
                    item_elems.extend(e);
                }
                if parser.current().token == Token::LineBreak
                    && parser.current().span.start < sib0.close
                {
                    parser.step()?;
                }
                current_items.push(crate::tree::ListItem::Elements {
                    elements: vec![Element::Anchor {
                        elements: item_elems,
                        attributes: attrs2.clone(),
                        target: None,
                    }],
                    attributes: AttributeMap::new(),
                });
            } else {
                parser.step()?;
            }
        }
        if let Some(ltype) = current_ltype
            && !current_items.is_empty()
        {
            sib0_lists.push(Element::List {
                ltype,
                items: current_items,
                attributes: AttributeMap::new(),
                wikidot_explicit_block: false,
                wikidot_unclosed: false,
                wikidot_marker_head_spawn: false,
            });
        }
        let _ = parser.get_end_block()?;

        for sib in &spec.siblings[1..] {
            while matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak
            ) && parser.current().span.start < sib.open
            {
                parser.step()?;
            }
            let hs = parser.get_block_name(false)?;
            let as_ = parser.get_head_map_wikidot(&BLOCK_ANCHOR, hs.in_head)?;
            let sib_attrs = as_.to_wikidot_anchor_attribute_map(parser.settings());
            let mut glued = vec![Element::Anchor {
                elements: Vec::new(),
                attributes: sib_attrs,
                target: None,
            }];
            while parser.current().token != Token::InputEnd
                && parser.current().span.start < sib.close
            {
                if parser.current().token == Token::LineBreak {
                    parser.step()?;
                    parser.clear_start_of_line();
                    continue;
                }
                let (e, errs, _) = crate::parsing::consume::consume(parser)?.into();
                errors.extend(errs);
                glued.extend(e);
            }
            let _ = parser.get_end_block()?;
            if let Some(Element::List { items, .. }) = sib0_lists.last_mut()
                && let Some(crate::tree::ListItem::Elements { elements, .. }) =
                    items.last_mut()
            {
                elements.extend(glued);
            } else {
                sib0_lists.extend(glued);
            }
        }
    }

    let sib_anchor = Element::Anchor {
        elements: sib0_inline,
        attributes: attrs2,
        target: None,
    };

    let mut out = vec![outer_anchor];
    if let Some(dl_pos) = inner_all
        .iter()
        .position(|e| matches!(e, Element::DefinitionList(_)))
    {
        let mut tail = inner_all.split_off(dl_pos);
        if !matches!(inner_all.last(), Some(Element::LineBreak)) {
            inner_all.push(Element::LineBreak);
        }
        out.push(Element::Anchor {
            elements: inner_all,
            attributes: attrs1,
            target: None,
        });
        if let Some(Element::DefinitionList(items)) = tail.last_mut()
            && let Some(last) = items.last_mut()
        {
            last.value_elements.push(sib_anchor);
        } else {
            tail.push(sib_anchor);
        }
        out.extend(tail);
    } else {
        out.push(Element::Anchor {
            elements: inner_all,
            attributes: attrs1,
            target: None,
        });
        out.push(sib_anchor);
    }
    out.extend(sib0_lists);

    if sib0.has_list {
        while matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) && parser.current().span.start < spec.outer_close
        {
            parser.step()?;
        }
        if parser.current().span.start < spec.outer_close {
            let (trailing, trail_errs, _) =
                parser.get_body_elements(&BLOCK_ANCHOR, false)?.into();
            errors.extend(trail_errs);
            out.extend(trailing);
        } else {
            let _ = parser.get_end_block()?;
        }
    }
    ok!(false; Elements::Multiple(out), errors)
}

fn parse_wikidot_scored_anchor_block_body<'r, 't>(
    parser: &mut Parser<'r, 't>,
    opener_start: usize,
    attributes: AttributeMap<'t>,
    target: Option<AnchorTarget>,
    kind: WikidotScoredAnchorBlockKind,
) -> ParseResult<'r, 't, Elements<'t>> {
    if let WikidotScoredAnchorBlockKind::NestedUnscoredSplit {
        openers,
        closers,
        has_tail,
        trailing_blank_before_scored,
    } = kind
    {
        return parse_wikidot_scored_anchor_nested_unscored_split(
            parser,
            attributes,
            target,
            &openers,
            &closers,
            has_tail,
            trailing_blank_before_scored,
        );
    }
    if let WikidotScoredAnchorBlockKind::NestedScoredSplit {
        openers,
        closers,
        tail_ends_with_block,
    } = kind
    {
        return parse_wikidot_scored_anchor_nested_scored_split(
            parser,
            attributes,
            target,
            &openers,
            &closers,
            tail_ends_with_block,
        );
    }
    if let WikidotScoredAnchorBlockKind::NestedUnscoredBlockLeadSplit(spec) = kind {
        return parse_wikidot_scored_anchor_nested_block_lead_split(
            parser, attributes, target, spec,
        );
    }
    let joined_prev_text = wikidot_scored_anchor_joined_prev_text(
        &parser.full_text().inner()[..opener_start],
    );
    loop {
        if parser.current().token == Token::Whitespace
            && parser.look_ahead(0).is_some_and(|token| {
                matches!(token.token, Token::LineBreak | Token::ParagraphBreak)
            })
        {
            parser.step()?;
        }
        if matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) {
            parser.step()?;
        } else {
            break;
        }
    }
    let prev_single_line = parser.in_wikidot_single_line_content();
    if matches!(
        kind,
        WikidotScoredAnchorBlockKind::TrailingBlankInline
            | WikidotScoredAnchorBlockKind::ListBeforeBlockquoteInline
    ) {
        parser.set_in_wikidot_single_line_content(false);
    }
    let (body_elements, mut errors, _) =
        parser.get_body_elements(&BLOCK_ANCHOR, false)?.into();
    if matches!(
        kind,
        WikidotScoredAnchorBlockKind::TrailingBlankInline
            | WikidotScoredAnchorBlockKind::ListBeforeBlockquoteInline
    ) {
        parser.set_in_wikidot_single_line_content(prev_single_line);
    }

    match kind {
        WikidotScoredAnchorBlockKind::TrailingBlankInline
        | WikidotScoredAnchorBlockKind::ListBeforeBlockquoteInline => {
            let mut inline = Vec::new();
            for element in body_elements {
                match element {
                    Element::Container(mut container)
                        if container.ctype() == ContainerType::Paragraph =>
                    {
                        inline.extend(std::mem::take(container.elements_mut()));
                    }
                    other => inline.push(other),
                }
            }
            while matches!(
                inline.first(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            ) {
                inline.remove(0);
            }
            while matches!(
                inline.last(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            ) {
                inline.pop();
            }
            let anchor = Element::Anchor {
                elements: inline,
                attributes,
                target,
            };
            if matches!(kind, WikidotScoredAnchorBlockKind::TrailingBlankInline) {
                if wikidot_rest_is_eof_whitespace(parser) {
                    while matches!(
                        parser.current().token,
                        Token::Whitespace | Token::LineBreak | Token::ParagraphBreak
                    ) {
                        parser.step()?;
                    }
                } else if matches!(
                    parser.current().token,
                    Token::LineBreak | Token::ParagraphBreak
                ) && !wikidot_after_scored_anchor_is_block(parser)
                {
                    parser.step()?;
                }
            }
            ok!(true; Elements::Single(anchor), errors)
        }
        WikidotScoredAnchorBlockKind::VoidBlockOnly => {
            let mut out = Vec::with_capacity(body_elements.len() + 2);
            out.push(Element::Anchor {
                elements: Vec::new(),
                attributes,
                target,
            });
            out.push(Element::Delayed(
                crate::delayed::DelayedElement::typography_boundary(),
            ));
            for element in body_elements {
                if element != Element::LineBreak {
                    out.push(element);
                }
            }
            parser.record_wikidot_a2_crossed_follower_bare(false);
            if matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak
            ) && !wikidot_after_scored_anchor_is_block(parser)
            {
                parser.step()?;
                if prev_single_line {
                    parser.clear_start_of_line();
                }
                parser.record_wikidot_crossed_ol_anchor_bare();
            }
            ok!(false; Elements::Multiple(out), errors)
        }
        WikidotScoredAnchorBlockKind::VoidBlockBody => {
            finish_wikidot_scored_anchor_void_block_body(
                parser,
                body_elements,
                attributes,
                target,
                errors,
            )
        }
        WikidotScoredAnchorBlockKind::HeadingBody => {
            let quote_depth =
                wikidot_opener_quote_depth(&parser.full_text().inner()[..opener_start]);
            let mut body_elements = body_elements;
            if quote_depth > 0 {
                let mut unwrapped = Vec::with_capacity(body_elements.len());
                for el in body_elements {
                    match el {
                        Element::Container(mut c)
                            if c.ctype() == ContainerType::Blockquote =>
                        {
                            unwrapped.extend(std::mem::take(c.elements_mut()));
                        }
                        other => unwrapped.push(other),
                    }
                }
                body_elements = unwrapped;
            }
            let preceded_by_underscore = wikidot_preceded_by_underscore_break(
                parser.full_text().inner(),
                opener_start,
                2,
            );
            let has_void_block = body_elements
                .iter()
                .any(|el| matches!(el, Element::HorizontalRule | Element::ClearFloat(_)));
            let first_is_block = matches!(
                body_elements.first(),
                Some(Element::HorizontalRule | Element::ClearFloat(_))
            ) || matches!(
                body_elements.first(),
                Some(Element::Container(c)) if matches!(c.ctype(), ContainerType::Header(_))
            );
            let last_is_block = matches!(
                body_elements.last(),
                Some(Element::HorizontalRule | Element::ClearFloat(_))
            ) || matches!(
                body_elements.last(),
                Some(Element::Container(c)) if matches!(c.ctype(), ContainerType::Header(_))
            );
            let mut out = Vec::with_capacity(body_elements.len() + 3);
            let mut seam_bounded = false;
            if first_is_block && (joined_prev_text || preceded_by_underscore) {
                if !preceded_by_underscore {
                    out.push(text!(" "));
                }
                out.push(Element::Anchor {
                    elements: Vec::new(),
                    attributes: attributes.clone(),
                    target,
                });
                if !has_void_block && quote_depth == 0 && !preceded_by_underscore {
                    out.push(Element::Delayed(
                        crate::delayed::DelayedElement::typography_boundary(),
                    ));
                    seam_bounded = true;
                }
                parser.record_wikidot_a2_crossed_follower_bare(false);
            }
            let mut saw_heading = false;
            let mut saw_void_block = false;
            let mut emitted_list_split_marker = false;
            let mut pending_inline: Vec<Element<'t>> = Vec::new();
            let flush_inline = |pending: &mut Vec<Element<'t>>,
                                out: &mut Vec<Element<'t>>,
                                after_heading: bool,
                                after_void_block: bool,
                                seam_bounded: bool,
                                parser: &Parser<'r, 't>| {
                while matches!(pending.first(), Some(Element::LineBreak)) {
                    pending.remove(0);
                }
                while matches!(pending.last(), Some(Element::LineBreak)) {
                    pending.pop();
                }
                if pending.is_empty() {
                    return;
                }
                let wrapped = Element::Anchor {
                    elements: std::mem::take(pending),
                    attributes: attributes.clone(),
                    target,
                };
                if after_heading && !after_void_block {
                    out.push(wrapped);
                    if seam_bounded {
                        parser.record_wikidot_crossed_ol_anchor_bare();
                    }
                } else {
                    out.push(Element::Container(Container::new(
                        ContainerType::Paragraph,
                        vec![wrapped],
                        AttributeMap::new(),
                    )));
                }
            };
            for element in body_elements {
                match element {
                    Element::HorizontalRule => {
                        flush_inline(
                            &mut pending_inline,
                            &mut out,
                            saw_heading,
                            saw_void_block,
                            seam_bounded,
                            parser,
                        );
                        if prev_single_line && saw_heading && !emitted_list_split_marker {
                            out.push(Element::Delayed(
                                crate::delayed::DelayedElement::typography_boundary(),
                            ));
                            emitted_list_split_marker = true;
                        }
                        saw_void_block = true;
                        out.push(Element::HorizontalRule);
                    }
                    Element::ClearFloat(cf) => {
                        flush_inline(
                            &mut pending_inline,
                            &mut out,
                            saw_heading,
                            saw_void_block,
                            seam_bounded,
                            parser,
                        );
                        if prev_single_line && saw_heading && !emitted_list_split_marker {
                            out.push(Element::Delayed(
                                crate::delayed::DelayedElement::typography_boundary(),
                            ));
                            emitted_list_split_marker = true;
                        }
                        saw_void_block = true;
                        let mut div_attrs = AttributeMap::new();
                        div_attrs.insert(
                            "style",
                            std::borrow::Cow::Borrowed(cf.wd_html_style()),
                        );
                        out.push(Element::Container(Container::new(
                            ContainerType::Div,
                            vec![Element::Anchor {
                                elements: Vec::new(),
                                attributes: attributes.clone(),
                                target,
                            }],
                            div_attrs,
                        )));
                    }
                    Element::Container(mut container)
                        if matches!(container.ctype(), ContainerType::Header(_)) =>
                    {
                        flush_inline(
                            &mut pending_inline,
                            &mut out,
                            saw_heading,
                            saw_void_block,
                            seam_bounded,
                            parser,
                        );
                        if prev_single_line && saw_heading && !emitted_list_split_marker {
                            out.push(Element::Delayed(
                                crate::delayed::DelayedElement::typography_boundary(),
                            ));
                            emitted_list_split_marker = true;
                        }
                        saw_heading = true;
                        if !saw_void_block {
                            let inner = std::mem::take(container.elements_mut());
                            let label = Container::new(
                                ContainerType::HeadingLabel,
                                inner,
                                AttributeMap::new(),
                            );
                            container.elements_mut().push(Element::Anchor {
                                elements: vec![Element::Container(label)],
                                attributes: attributes.clone(),
                                target,
                            });
                        }
                        out.push(Element::Container(container));
                    }
                    Element::Container(mut container)
                        if container.ctype() == ContainerType::Paragraph =>
                    {
                        pending_inline.extend(std::mem::take(container.elements_mut()));
                    }
                    other => pending_inline.push(other),
                }
            }
            while matches!(pending_inline.first(), Some(Element::LineBreak)) {
                pending_inline.remove(0);
            }
            while matches!(pending_inline.last(), Some(Element::LineBreak)) {
                pending_inline.pop();
            }
            if saw_void_block && !pending_inline.is_empty() {
                let mut p_elems = vec![Element::Anchor {
                    elements: std::mem::take(&mut pending_inline),
                    attributes: attributes.clone(),
                    target,
                }];
                if matches!(
                    parser.current().token,
                    Token::LineBreak | Token::ParagraphBreak
                ) && !wikidot_after_scored_anchor_is_block(parser)
                {
                    parser.step()?;
                    while !matches!(
                        parser.current().token,
                        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                    ) {
                        let before = parser.current().span.start;
                        let (tail_elems, mut tail_errs, tail_safe) =
                            crate::parsing::consume::consume(parser)?.into();
                        errors.append(&mut tail_errs);
                        if !tail_safe {
                            p_elems.extend(tail_elems);
                            break;
                        }
                        p_elems.extend(tail_elems);
                        if parser.current().span.start <= before {
                            break;
                        }
                    }
                }
                out.push(Element::Container(Container::new(
                    ContainerType::Paragraph,
                    p_elems,
                    AttributeMap::new(),
                )));
            } else {
                flush_inline(
                    &mut pending_inline,
                    &mut out,
                    saw_heading,
                    saw_void_block,
                    seam_bounded,
                    parser,
                );
                let step_allowed = if quote_depth > 0 {
                    parser.current().token == Token::LineBreak
                } else {
                    matches!(
                        parser.current().token,
                        Token::LineBreak | Token::ParagraphBreak
                    )
                };
                if last_is_block
                    && step_allowed
                    && !wikidot_after_scored_anchor_is_block(parser)
                {
                    parser.step()?;
                    if prev_single_line {
                        parser.clear_start_of_line();
                    }
                    parser.record_wikidot_crossed_ol_anchor_bare();
                }
            }
            ok!(false; Elements::Multiple(out), errors)
        }
        WikidotScoredAnchorBlockKind::NestedUnscoredSplit { .. }
        | WikidotScoredAnchorBlockKind::NestedScoredSplit { .. }
        | WikidotScoredAnchorBlockKind::NestedUnscoredBlockLeadSplit(_) => {
            unreachable!()
        }
    }
}

#[inline(never)]
fn finish_wikidot_scored_anchor_void_block_body<'r, 't>(
    parser: &mut Parser<'r, 't>,
    body_elements: Vec<Element<'t>>,
    attributes: AttributeMap<'t>,
    target: Option<AnchorTarget>,
    mut errors: Vec<ParseError>,
) -> ParseResult<'r, 't, Elements<'t>>
where
    'r: 't,
{
    let mut out = Vec::with_capacity(body_elements.len() + 3);
    out.push(Element::Anchor {
        elements: Vec::new(),
        attributes,
        target,
    });
    out.push(Element::Delayed(
        crate::delayed::DelayedElement::typography_boundary(),
    ));
    let mut pending_inline: Vec<Element<'t>> = Vec::new();
    for element in body_elements {
        if matches!(element, Element::HorizontalRule | Element::ClearFloat(_)) {
            while matches!(pending_inline.first(), Some(Element::LineBreak)) {
                pending_inline.remove(0);
            }
            while matches!(pending_inline.last(), Some(Element::LineBreak)) {
                pending_inline.pop();
            }
            if !pending_inline.is_empty() {
                out.push(Element::Container(Container::new(
                    ContainerType::Paragraph,
                    std::mem::take(&mut pending_inline),
                    AttributeMap::new(),
                )));
            }
            out.push(element);
        } else {
            pending_inline.push(element);
        }
    }
    while matches!(pending_inline.first(), Some(Element::LineBreak)) {
        pending_inline.remove(0);
    }
    while matches!(pending_inline.last(), Some(Element::LineBreak)) {
        pending_inline.pop();
    }
    parser.record_wikidot_a2_crossed_follower_bare(false);
    if pending_inline.is_empty() {
        if matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) && !wikidot_after_scored_anchor_is_block(parser)
        {
            parser.step()?;
            parser.record_wikidot_crossed_ol_anchor_bare();
        }
    } else {
        if matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) && !wikidot_after_scored_anchor_is_block(parser)
        {
            parser.step()?;
            while !matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
            ) {
                let before = parser.current().span.start;
                let (tail_elems, mut tail_errs, tail_safe) =
                    crate::parsing::consume::consume(parser)?.into();
                errors.append(&mut tail_errs);
                if !tail_safe {
                    pending_inline.extend(tail_elems);
                    break;
                }
                pending_inline.extend(tail_elems);
                if parser.current().span.start <= before {
                    break;
                }
            }
        }
        out.push(Element::Container(Container::new(
            ContainerType::Paragraph,
            pending_inline,
            AttributeMap::new(),
        )));
    }
    ok!(false; Elements::Multiple(out), errors)
}

fn trim_trailing_separator(elements: &mut Vec<Element<'_>>) {
    while let Some(Element::Text(text)) = elements.last_mut() {
        let trimmed = text.trim_end_matches(is_ascii_separator).len();
        if trimmed == text.len() {
            return;
        }
        if trimmed == 0 {
            elements.pop();
        } else {
            text.to_mut().truncate(trimmed);
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn render_with_layout(source: &str, layout: Layout) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    fn render(source: &str) -> String {
        render_with_layout(source, Layout::Wikidot)
    }

    #[test]
    fn wikidot_scored_anchor_counts_toward_nested_closer_budget() {
        assert_eq!(
            render(r#"[[a_ href="/1"]]a [[span]]x[[/span]] [[a href="/2"]]b[[/a]]"#),
            r#"<a href="/1">a <span>x</span> [[a href=&quot;/2&quot;]]b</a>"#,
        );
        assert_eq!(
            render(r#"[[a_ href="/1"]]a [[a href="/2"]]b[[/a]] c[[/a]]"#),
            r#"<p><a href="/1">a</a> <a href="/2">b</a> c</p>"#,
        );
    }

    #[test]
    fn wikidot_plain_anchor_adopts_unclosed_nested_opener() {
        assert_eq!(
            render(r#"[[a href="/A"]]x[[a href="/B"]]y[[/a]]"#),
            r#"<p><a href="/A">x[[a href=&quot;/B&quot;]]y</a></p>"#,
        );
    }

    #[test]
    fn wikidot_plain_anchor_adopts_only_first_nested_opener() {
        assert_eq!(
            render(
                r#"[[a href="/1"]]a [[a href="/2"]]b [[a href="/3"]]c[[/a]] d[[/a]] e[[/a]]"#
            ),
            r#"<p><a href="/1">a</a> <a href="/2">b</a> <a href="/3">c</a> d e</p>"#,
        );
        assert_eq!(
            render(r#"[[a href="/1"]]a [[a_ href="/2"]]b[[/a]] c[[/a]]"#),
            r#"<a href="/1">a</a> <a href="/2">b</a> c"#,
        );
    }

    #[test]
    fn wikidot_anchor_preserves_relative_href() {
        assert_eq!(
            render(r#"[[a href="some-page"]]click[[/a]]"#),
            r#"<p><a href="some-page">click</a></p>"#,
        );
    }

    #[test]
    fn wikidot_anchor_moves_authored_boundary_whitespace_outside() {
        let cases = [
            (
                "leading space inside second anchor",
                "[[a]]one[[/a]][[a]] two[[/a]]",
                "<p><a href=\"\">one</a> <a href=\"\">two</a></p>",
            ),
            (
                "leading space after text",
                "x[[a]] one[[/a]]y",
                "<p>x <a href=\"\">one</a>y</p>",
            ),
            (
                "leading space merges with authored space",
                "x [[a]]  two[[/a]]",
                "<p>x <a href=\"\">two</a></p>",
            ),
            (
                "leading space at line start is dropped",
                "[[a]] one [[/a]]",
                "<p><a href=\"\">one</a></p>",
            ),
            (
                "trailing space before text",
                "x [[a]]one [[/a]]y",
                "<p>x <a href=\"\">one</a> y</p>",
            ),
            (
                "repeated trailing whitespace collapses once",
                "x [[a]]one \t[[/a]]y",
                "<p>x <a href=\"\">one</a> y</p>",
            ),
            (
                "trailing space merges with authored space",
                "x [[a]]one [[/a]] y",
                "<p>x <a href=\"\">one</a> y</p>",
            ),
            (
                "trailing space at line end is dropped",
                "x [[a]]one [[/a]]\ny",
                "<p>x <a href=\"\">one</a><br />\ny</p>",
            ),
            (
                "adjacent anchors share one separator",
                "[[a]]x[[/a]][[a]] one [[/a]][[a]] two [[/a]]",
                "<p><a href=\"\">x</a> <a href=\"\">one</a> <a href=\"\">two</a></p>",
            ),
            (
                "space between anchors",
                "[[a]]one[[/a]] [[a]]two[[/a]]",
                "<p><a href=\"\">one</a> <a href=\"\">two</a></p>",
            ),
            (
                "truly adjacent anchors",
                "[[a]]one[[/a]][[a]]two[[/a]]",
                "<p><a href=\"\">one</a><a href=\"\">two</a></p>",
            ),
            (
                "formatting before trailing space",
                "x [[a]]**one** [[/a]]y",
                "<p>x <a href=\"\"><strong>one</strong></a> y</p>",
            ),
            (
                "nested formatting after leading space",
                "x[[a]] **two**[[/a]]",
                "<p>x <a href=\"\"><strong>two</strong></a></p>",
            ),
            (
                "CJK label after leading space",
                "x[[a]] 日本語[[/a]]",
                "<p>x <a href=\"\">日本語</a></p>",
            ),
            (
                "whitespace-only body",
                "x [[a]] [[/a]]y",
                "<p>x <a href=\"\"></a>y</p>",
            ),
            (
                "nonbreaking spaces stay inside",
                "x [[a]]\u{a0}two\u{a0}[[/a]]y",
                "<p>x <a href=\"\">&nbsp;two&nbsp;</a>y</p>",
            ),
            (
                "tab",
                "x[[a]]\ttwo\t[[/a]]y",
                "<p>x <a href=\"\">two</a> y</p>",
            ),
        ];

        for (case, source, expected) in cases {
            assert_eq!(render(source), expected, "{case}");
        }
    }

    #[test]
    fn wikidot_anchor_discards_title_attribute() {
        let source = r#"[[a href="https://example.com/" title="Label"]]Label[[/a]]"#;
        assert_eq!(
            render(source),
            r#"<p><a href="https://example.com/">Label</a></p>"#,
        );
        assert_eq!(
            render_with_layout(source, Layout::Wikijump),
            r#"<p><a class="wj-anchor" href="https://example.com/" title="Label">Label</a></p>"#,
        );
    }

    #[test]
    fn wikijump_anchor_alias_remains_active() {
        assert_eq!(
            render_with_layout(
                r#"[[anchor href="some-page"]]click[[/anchor]]"#,
                Layout::Wikijump,
            ),
            r#"<p><a class="wj-anchor" href="/some-page">click</a></p>"#,
        );
        assert_eq!(
            render_with_layout(
                r#"[[a href="some-page"]]click[[/anchor]]"#,
                Layout::Wikijump,
            ),
            r#"<p><a class="wj-anchor" href="/some-page">click</a></p>"#,
        );
        assert_eq!(
            render_with_layout(
                r#"[[anchor href="some-page"]]click[[/a]]"#,
                Layout::Wikijump,
            ),
            r#"<p><a class="wj-anchor" href="/some-page">click</a></p>"#,
        );
    }

    #[test]
    fn wikidot_canonical_anchor_rejects_alias_closer() {
        assert_eq!(
            render(r#"[[a href="https://example.com"]]Canonical opener[[/anchor]]"#),
            concat!(
                r#"<p>[[a href=&quot;<a href="https://example.com">https://example.com</a>"#,
                r#"&quot;]]Canonical opener[[/anchor]]</p>"#,
            ),
        );
    }

    #[test]
    fn wikidot_star_anchor_stays_literal() {
        let html = render(r#"[[*a href="some-page"]]click[[/a]]"#);
        assert!(
            html.contains("[[*a href=&quot;some-page&quot;]]click[[/a]]"),
            "{html}"
        );
    }

    #[test]
    fn wikidot_anchor_preserves_live_dangerous_href_normalization() {
        for (href, expected) in [
            ("javascript:alert(1)", "javascript:alert-1"),
            ("javascript: alert(1)", "javascript:alert-1"),
            ("javascript : alert(1)", "javascript:alert-1"),
            ("java script:alert(1)", "java-script:alert-1"),
        ] {
            assert_eq!(
                render(&format!(r#"[[a href="{href}"]]click[[/a]]"#)),
                format!(r#"<p><a href="{expected}">click</a></p>"#),
            );
        }
    }

    #[test]
    fn wikidot_anchor_star_href_verbatim_opens_new_tab() {
        assert_eq!(
            render(
                r#"[[a href="*https://creativecommons.org/licenses/by-sa/3.0/deed.ja" class="cc cc-by-sa"]]@@@@[[/a]]"#,
            ),
            r#"<p><a class="cc cc-by-sa" href="https://creativecommons.org/licenses/by-sa/3.0/deed.ja" target="_blank"></a></p>"#,
        );
        for (href, expected_href) in [
            ("*#frag", "#frag"),
            ("*/some-path", "/some-path"),
            ("*mailto:someone@example.com", "mailto:someone@example.com"),
            ("*ftp://example.com/f", "ftp://example.com/f"),
        ] {
            assert_eq!(
                render(&format!(r#"[[a href="{href}"]]click[[/a]]"#)),
                format!(r#"<p><a href="{expected_href}" target="_blank">click</a></p>"#),
                "{href}",
            );
        }
    }

    #[test]
    fn wikidot_anchor_star_href_non_verbatim_gets_no_target() {
        for (href, expected_href) in [
            ("*some-page", "some-page"),
            ("*javascript:alert(1)", "javascript:alert-1"),
            ("*page name with spaces", "page-name-with-spaces"),
            ("**https://example.com/", "https:example-com"),
            ("*", ""),
        ] {
            assert_eq!(
                render(&format!(r#"[[a href="{href}"]]click[[/a]]"#)),
                format!(r#"<p><a href="{expected_href}">click</a></p>"#),
                "{href}",
            );
        }
    }

    #[test]
    fn wikidot_anchor_star_href_yields_to_authored_target() {
        assert_eq!(
            render(r#"[[a href="*https://example.com/" target="_self"]]click[[/a]]"#),
            r#"<p><a href="https://example.com/" target="_self">click</a></p>"#,
        );
    }

    #[test]
    fn wikidot_score_anchor_consumes_following_newlines() {
        let html = render(concat!(
            "EMPTY [[a_]][[/a]]\n",
            "BASIC [[a_ href=\"some-page\"]]\nclick\n[[/a]]\n",
            "ATTRS [[a_ href=\"https://example.com\"]]my link[[/a]]\n\n",
            "**BOTH**",
        ));
        assert_eq!(
            html,
            concat!(
                "<p>EMPTY <a href=\"\"></a>",
                "BASIC <a href=\"some-page\">click</a>",
                "ATTRS <a href=\"https://example.com\">my link</a>",
                "<strong>BOTH</strong></p>",
            ),
        );
    }

    #[test]
    fn wikidot_score_anchor_multiline_blank_line_and_div_body() {
        assert_eq!(
            render("[[a_ href=\"/my-page\"]]\nLine 1\n\nLine 2\n[[/a]]"),
            "<p><a href=\"/my-page\">Line 1</a></p><a href=\"/my-page\">Line 2</a>",
        );
        assert_eq!(
            render("[[a_ href=\"/x\"]]\n[[div]]\nhi\n[[/div]]\n[[/a]]"),
            "<a href=\"/x\"></a><div><p>hi</p></div>",
        );
    }

    #[test]
    fn wikidot_inline_delimiters_wrapping_literal_div() {
        let cases = [
            (
                "monospace",
                "{{a\n[[div]]b[[/div]]\nc}}",
                "<p><tt>a<br />\n[[div]]b[[/div]]<br />\nc</tt></p>",
            ),
            (
                "superscript",
                "^^a\n[[div]]b[[/div]]\nc^^",
                "<p><sup>a<br />\n[[div]]b[[/div]]<br />\nc</sup></p>",
            ),
            (
                "subscript",
                ",,a\n[[div]]b[[/div]]\nc,,",
                "<p><sub>a<br />\n[[div]]b[[/div]]<br />\nc</sub></p>",
            ),
            (
                "color",
                "##red|a\n[[div]]b[[/div]]\nc##",
                "<p><span style=\"color: red\">a<br />\n[[div]]b[[/div]]<br />\nc</span></p>",
            ),
            (
                "strikethrough",
                "--\n[[div]]b[[/div]]\n--",
                "<p><span style=\"text-decoration: line-through;\"><br />\n[[div]]b[[/div]]<br /></span></p>",
            ),
        ];
        for (name, source, expected) in cases {
            assert_eq!(render(source), expected, "{name}");
        }
    }

    #[test]
    fn wikidot_anchor_wrapping_literal_div() {
        let cases = [
            (
                "adjacent divs",
                "[[a href=\"http://example.com\"]]\n[[div]]one[[/div]]\n[[div]]two[[/div]]\n[[/a]]",
                "<p><a href=\"http://example.com\"><br />\n[[div]]one[[/div]][[div]]two[[/div]]<br /></a></p>",
            ),
            (
                "nested link inside literal div",
                "[[a href=\"http://a.com\"]]\n[[div]]pre [http://b.com mid] post[[/div]]\n[[/a]]",
                "<p><a href=\"http://a.com\"><br />\n[[div]]pre</a> <a href=\"http://b.com\">mid</a> post[[/div]]<br /></p>",
            ),
            (
                "crossed span and anchor around literal div",
                "[[span class=\"x\"]]a [[a href=\"http://example.com\"]]b\n[[div]]c[[/div]]\nd[[/span]] e[[/a]]",
                "<p><span class=\"x\">a <a href=\"http://example.com\">b<br />\n[[div]]c[[/div]]<br />\nd e</a></span></p>",
            ),
        ];
        for (name, source, expected) in cases {
            assert_eq!(render(source), expected, "{name}");
        }
    }

    #[test]
    fn wikidot_refcorr158_nested_and_scored_anchor_parity() {
        let cases = [
            (
                "i306-live-witness-note-nested-anchor-closer",
                "[[note]] \n[[a href=\"#a\"]]\n\n[[a href=\"#b\"]]x[[/a]]\n[[/a]]\n[[/note]]",
                "<p>[[note]]<br />\n<a href=\"#a\"></a></p><p><a href=\"#a\"></a><a href=\"#b\">x</a><br />\n<br />\n[[/note]]</p>",
            ),
            (
                "i307-live-witness-ol-scored-nested-a-blank-size",
                "[[ol]]\n[[li]]a[[/li]]\n[[/ol]]\n[[a_ href=\"#a\"]]\n\n[[a href=\"#b\"]]b[[/a]]\n[[/a]]\n\n[[size 120%]]x[[/size]]",
                "<ol>\n<li>a</li>\n</ol><a href=\"#a\"></a><a href=\"#b\">b</a><p><span style=\"font-size:120%;\">x</span></p>",
            ),
            (
                "i307-live-witness-ol-scored-nested-a-pipe-table",
                "[[ol]]\n[[li]]a[[/li]]\n[[/ol]]\n[[a_ href=\"#a\"]]\n\n[[a href=\"#b\"]]b[[/a]]\n[[/a]] \n||||||",
                "<ol>\n<li>a</li>\n</ol><a href=\"#a\"></a><a href=\"#b\">b</a><br />\n<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n</tr>\n</table>",
            ),
            (
                "i307-probe-scored-nested-a-blank-size-no-ol",
                "[[a_ href=\"#a\"]]\n\n[[a href=\"#b\"]]b[[/a]]\n[[/a]]\n\n[[size 120%]]x[[/size]]",
                "<p><a href=\"#a\"></a><a href=\"#b\">b</a></p><p><span style=\"font-size:120%;\">x</span></p>",
            ),
            (
                "ctrl-i307-probe-ol-scored-nested-a-single-nl-size",
                "[[ol]]\n[[li]]a[[/li]]\n[[/ol]]\n[[a_ href=\"#a\"]]\n\n[[a href=\"#b\"]]b[[/a]]\n[[/a]]\n[[size 120%]]x[[/size]]",
                "<ol>\n<li>a</li>\n</ol><a href=\"#a\"></a><a href=\"#b\">b</a><br />\n<span style=\"font-size:120%;\">x</span>",
            ),
            (
                "i309-live-witness-anchor-raw-scored-anchor-blank",
                "[[a]]  @@ @<bar>@ @@  [[/a]]\n[[a_]]  \n\ny\n[[/a]]",
                "<a href=\"\"></a><br />\n<a href=\"\">y</a>",
            ),
            (
                "i309-probe-empty-anchor-scored-anchor-blank",
                "[[a]]    [[/a]]\n[[a_]]  \n\ny\n[[/a]]",
                "<a href=\"\"></a><br />\n<a href=\"\">y</a>",
            ),
            (
                "i309-probe-text-anchor-scored-anchor-blank",
                "[[a]]x[[/a]]\n[[a_]]  \n\ny\n[[/a]]",
                "<a href=\"\">x</a><br />\n<a href=\"\">y</a>",
            ),
            (
                "i309-probe-standalone-scored-anchor-blank",
                "[[a_]]  \n\ny\n[[/a]]",
                "<a href=\"\">y</a>",
            ),
            (
                "i309-probe-text-anchor-scored-anchor-no-blank",
                "[[a]]x[[/a]]\n[[a_]]y[[/a]]",
                "<a href=\"\">x</a><br />\n<a href=\"\">y</a>",
            ),
            (
                "i309-probe-prose-scored-anchor-blank",
                "foo\n[[a_]]  \n\ny\n[[/a]]",
                "foo<a href=\"\">y</a>",
            ),
            (
                "i309-probe-text-anchor-blank-scored-anchor-blank",
                "[[a]]x[[/a]]\n\n[[a_]]  \n\ny\n[[/a]]",
                "<p><a href=\"\">x</a></p><a href=\"\">y</a>",
            ),
            (
                "ctrl-i309-prose-scored-anchor-single-nl",
                "foo\n[[a_]]y[[/a]]",
                "foo<a href=\"\">y</a>",
            ),
        ];
        for (name, source, expected) in cases {
            assert_eq!(render(source), expected, "{name}");
        }
    }

    #[test]
    fn wikidot_refcorr125_anchor_leftovers() {
        let render_preprocessed = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };
        let cases = [
            (
                "i195-scored-anchor-after-blank-split",
                "[[a href=\"https://example.com\"]][[/a]]\n\n[[a href=\"https://example.com\"]]   [[/a]]\n\n[[a href=\"https://example.com\"]]\n\n[[/a]]\n\n[[a_ href=\"https://example.com\"]][[/a]]",
                "<p><a href=\"https://example.com\"></a></p><p><a href=\"https://example.com\"></a></p><p><a href=\"https://example.com\"></a></p><p><a href=\"https://example.com\"></a></p><a href=\"https://example.com\"></a>",
            ),
            (
                "i198-three-deep-midline-nested-anchor",
                "[[a href=\"https://example.com\" data-Foo=\"  bar  \" id=\"my id\"]]link[[/a]]\n\nmid [[a href=\"#1\"]]a [[a href=\"#2\"]]b [[a href=\"#3\"]]c[[/a]][[/a]][[/a]] end\n\n[[a_ href=\"#1\"]]a[[/a]]\n[[a_ href=\"#2\"]]b[[/a]]",
                "<p><a id=\"u-my id\" data-foo=\"bar\" href=\"https://example.com\">link</a></p>\nmid <a href=\"#1\">a</a> <a href=\"#2\">b</a> <a href=\"#3\">c</a> end<a href=\"#1\">a</a><a href=\"#2\">b</a>",
            ),
            (
                "i195-ctrl-scored-anchor-after-text",
                "hello\n\n[[a_ href=\"https://example.com\"]]x[[/a]]",
                "hello<a href=\"https://example.com\">x</a>",
            ),
            (
                "i198-ctrl-three-deep-midline-text-between-closers",
                "x [[a href=\"/1\"]]a [[a href=\"/2\"]]b [[a href=\"/3\"]]c[[/a]] d[[/a]] e[[/a]]",
                "<p>x <a href=\"/1\">a</a> <a href=\"/2\">b</a> <a href=\"/3\">c</a> d e</p>",
            ),
        ];
        for (name, source, expected) in cases {
            assert_eq!(render_preprocessed(source), expected, "{name}");
        }
    }

    #[test]
    fn wikidot_refcorr162_nested_scored_inner_anchor() {
        let cases = [
            (
                "i327-live-witness-nested-a-scored-inner",
                "[[a]]one[[a_]]two[[/a]]\n[[/a]]\nthree",
                "<p><a href=\"\">one</a><a href=\"\">two</a>three</p>",
            ),
            (
                "i327-live-witness-nested-a-scored-inner-trail-ws",
                "[[a]]one[[a_]]two[[/a]]\t \n[[/a]]\nthree",
                "<p><a href=\"\">one</a><a href=\"\">two</a>three</p>",
            ),
            (
                "i327-probe-nested-a-scored-inner-blank-before-close",
                "[[a]]one[[a_]]two[[/a]]\n\n[[/a]]\nthree",
                "<p><a href=\"\">one</a><a href=\"\">two</a>three</p>",
            ),
            (
                "i327-probe-nested-a-scored-inner-blank-after-close",
                "[[a]]one[[a_]]two[[/a]]\n[[/a]]\n\nthree",
                "<p><a href=\"\">one</a><a href=\"\">two</a>three</p>",
            ),
            (
                "i327-probe-nested-a-scored-inner-mid-text",
                "[[a]]one[[a_]]two[[/a]]mid\n[[/a]]\nthree",
                "<p><a href=\"\">one</a><a href=\"\">two</a>midthree</p>",
            ),
            (
                "ctrl-i327-nested-a-both-unscored",
                "[[a]]one[[a]]two[[/a]]\n[[/a]]\nthree",
                "<p><a href=\"\">one</a><a href=\"\">two</a><br />\n<br />\nthree</p>",
            ),
        ];
        for (name, source, expected) in cases {
            assert_eq!(render(source), expected, "{name}");
        }
    }

    #[test]
    fn wikidot_refcorr158_list_heading_anchor_cross() {
        let source = "[[div]]\n[[ul]]\n[[li]]\nx\n[[a href=\"http://example.org\"]]\n\n[[a href=\"http://example.org\"]]\n+ h[[/div]]\n[[/a]]\n[[/a]]\n[[/li]]\n[[/ul]]\n[[/div]]\n";
        assert_eq!(
            render(source),
            concat!(
                "<div><ul>\n",
                "<li>x<br />\n",
                "<a href=\"http://example.org\"></a>\n",
                "<p><a href=\"http://example.org\"></a></p>\n",
                "<h1 id=\"toc0\"><a href=\"http://example.org\"><span>h</span></a></h1>\n",
                "<p><a href=\"http://example.org\"></a></p>\n",
                "</li>\n",
                "</ul><br />\n",
                "[[/div]]",
            ),
        );
    }

    #[test]
    fn wikidot_refcorr169_nested_scored_anchor_and_footnoteblock_anchor() {
        let cases = [
            (
                "i348-w55-s3-min-06-table-nested-scored-anchor",
                "[[table]][[row]][[cell]]c1[[/cell]][[/row]][[/table]]\n[[a href=\"#1\"]]a1[[a_ href=\"#2\"]]a2[[/a]][[/a]]",
                "<table>\n<tr>\n<td>c1</td>\n</tr>\n</table><a href=\"#1\">a1</a><a href=\"#2\">a2</a>",
            ),
            (
                "i348-w56-s4-var-standalone-nested-scored-anchor",
                "[[a href=\"#1\"]]a1[[a_ href=\"#2\"]]a2[[/a]][[/a]]",
                "<a href=\"#1\">a1</a><a href=\"#2\">a2</a>",
            ),
            (
                "ctrl-i348-nested-a-scored-inner-with-tail",
                "[[a]]one[[a_]]two[[/a]]\n[[/a]]\nthree",
                "<p><a href=\"\">one</a><a href=\"\">two</a>three</p>",
            ),
            (
                "i351-w55-s3-min-09-footnoteblock-blank-scored-anchor",
                "[[footnoteblock]]\n\n[[a_ href=\"#r1\"]]a[[/a]]\n\nx[[footnote]]f[[/footnote]]",
                "<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. f</div></div><a href=\"#r1\">a</a>x<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup>",
            ),
            (
                "ctrl-i351-footnoteblock-singlenl-scored-anchor",
                "[[footnoteblock]]\n[[a_ href=\"#r1\"]]a[[/a]]\n\nx[[footnote]]f[[/footnote]]",
                "<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. f</div></div><a href=\"#r1\">a</a>x<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup>",
            ),
            (
                "empty-footnoteblock-blank-scored-anchor-keeps-paragraph",
                "[[footnoteblock]]\n\n[[a_ href=\"#r1\"]]a[[/a]]\n\nx",
                "<p><a href=\"#r1\">a</a>x</p>",
            ),
        ];
        for (name, source, expected) in cases {
            assert_eq!(render(source), expected, "{name}");
        }
    }

    #[test]
    fn wikidot_historical_refcorr85_refcorr94_refcorr119_live_anchor_parity() {
        let cases = [
            // refcorr85 (superseded by refcorr87 / refcorr96 live captures)
            (
                "1897-strikethrough-span-end-after-opener",
                "[[span]]a --[[/span]]b--\n",
                "<p><span>a b</span></p>",
            ),
            (
                "1951-anchor-scored-two-openers-two-closers",
                "[[a_ href=\"/1\"]]a [[a href=\"/2\"]]b[[/a]] c[[/a]]",
                "<p><a href=\"/1\">a</a> <a href=\"/2\">b</a> c</p>",
            ),
            // refcorr94 (superseded by refcorr96 standalone live captures)
            (
                "i2458-anchor-one-close",
                "[[a href=\"/A\"]]x[[a href=\"/B\"]]y[[/a]]",
                "<p><a href=\"/A\">x[[a href=&quot;/B&quot;]]y</a></p>",
            ),
            (
                "i2458-anchor-space-one-close",
                "[[a href=\"/A\"]]x [[a href=\"/B\"]]y[[/a]]",
                "<p><a href=\"/A\">x [[a href=&quot;/B&quot;]]y</a></p>",
            ),
            // refcorr119 (live reopens anchor across blockquote blank line; no digit leak)
            (
                "leak-minimal",
                "> [[a]]\n> \n> [[ul]]\n> [[/ul]]\n> [[/a]]",
                "<blockquote><p><a href=\"\"></a></p><p><a href=\"\"></a></p></blockquote>",
            ),
            (
                "corpus-quote-row-anchor",
                "> [[a href=\"#x\"]]\n> \n> [[ul]]\n> [[li]]x[[/li]]\n> [[/ul]]\n> [[/a]]",
                "<blockquote><p><a href=\"#x\"></a></p><p><a href=\"#x\"></a></p><ul>\n<li>x</li>\n</ul></blockquote>",
            ),
            (
                "ak002-shape",
                "> [[a href=\"#x\"]]\n> [[ul]]\n> [[li]]i[[/li]]\n> [[/ul]]\n> [[/a]]",
                "<blockquote><p><a href=\"#x\"><br /></a></p><ul>\n<li>i</li>\n</ul></blockquote>",
            ),
        ];
        for (name, source, expected) in cases {
            assert_eq!(render(source), expected, "{name}");
        }
    }

    #[test]
    fn wikidot_refcorr176_scored_anchor_before_table() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let cases = [
            (
                "i388-w61-s3-min-04-scored-anchor-before-table",
                "hello[[a_ href=\"#1\"]]g[[/a]]\n[[table]][[row]][[cell]]i[[/cell]][[/row]][[/table]]",
                "<p>hello<a href=\"#1\">g</a></p><table>\n<tr>\n<td>i</td>\n</tr>\n</table>",
            ),
            (
                "i388-var-standalone-scored-anchor-before-table",
                "[[a_ href=\"#1\"]]g[[/a]]\n[[table]][[row]][[cell]]i[[/cell]][[/row]][[/table]]",
                "<p><a href=\"#1\">g</a></p><table>\n<tr>\n<td>i</td>\n</tr>\n</table>",
            ),
            (
                "i388-var-scored-anchor-blank-line-before-table",
                "hello[[a_ href=\"#1\"]]g[[/a]]\n\n[[table]][[row]][[cell]]i[[/cell]][[/row]][[/table]]",
                "<p>hello<a href=\"#1\">g</a></p><table>\n<tr>\n<td>i</td>\n</tr>\n</table>",
            ),
            (
                "ctrl-i388-scored-anchor-eof-no-table",
                "hello[[a_ href=\"#1\"]]g[[/a]]",
                "hello<a href=\"#1\">g</a>",
            ),
        ];
        let mut failures = Vec::new();
        for (name, source, expected) in cases {
            let actual = render(source);
            if actual != expected {
                failures.push(format!(
                    "{name}:\n  expected: {expected:?}\n  actual:   {actual:?}"
                ));
            }
        }
        assert!(failures.is_empty(), "failures:\n{}", failures.join("\n"));
    }

    /// Refcorr184 (#413): scored `[[a_ ...]]` wrapping native `*`/`#` list items.
    #[test]
    fn wikidot_refcorr184_scored_anchor_native_lists() {
        let render = |source: &str| {
            let mut text = source.to_owned();
            crate::preprocess(&mut text);
            let tokens = crate::tokenize(&text);
            let page = crate::data::PageInfo::dummy();
            let settings = crate::settings::WikitextSettings::from_mode(
                crate::settings::WikitextMode::Page,
                crate::layout::Layout::Wikidot,
            );
            let (tree, _) = crate::parse(&tokens, &page, &settings).into();
            use crate::render::Render;
            crate::render::html::HtmlRender
                .render(&tree, &page, &settings)
                .body
        };
        let cases = [
            (
                "i413-ul-eof",
                "[[a_ href=\"https://example.org\"]]\n* item A\n* item B\n[[/a]]",
                "<a href=\"https://example.org\">* item A<br />\n* item B</a>",
            ),
            (
                "i413-ol-eof",
                "[[a_ href=\"https://example.org\"]]\n# item A\n# item B\n[[/a]]",
                "<a href=\"https://example.org\"># item A<br />\n# item B</a>",
            ),
            (
                "i413-24-before-span-table",
                "[[a href=\"https://example.com\"]]\n|| link1 || link2 ||\n[[/a]]\n\n[[a_ href=\"https://example.org\"]]\n* item A\n* item B\n[[/a]]\n\n[[span_ class=\"x\"]]\n[[table]][[row]][[cell]]inside[[/cell]][[/row]][[/table]]\n[[/span]]",
                "<a href=\"https://example.com\"><br /></a><table class=\"wiki-content-table\">\n<tr>\n<td>link1</td>\n<td>link2</td>\n</tr>\n</table><p><a href=\"https://example.org\">* item A<br />\n* item B</a></p><table>\n<tr>\n<td>inside</td>\n</tr>\n</table>",
            ),
            (
                "i413-same-line-span-table",
                "[[a_ href=\"https://example.org\"]]\n* item A\n* item B\n[[/a]][[span_ class=\"x\"]]\n[[table]][[row]][[cell]]inside[[/cell]][[/row]][[/table]]\n[[/span]]",
                "<p><a href=\"https://example.org\">* item A<br />\n* item B</a></p><table>\n<tr>\n<td>inside</td>\n</tr>\n</table>",
            ),
            (
                "i413-before-span-text-eof",
                "[[a_ href=\"https://example.org\"]]\n* item A\n* item B\n[[/a]]\n\n[[span_ class=\"x\"]]hello[[/span]]",
                "<a href=\"https://example.org\">* item A<br />\n* item B</a><span class=\"x\">hello</span>",
            ),
            (
                "i413-before-direct-table",
                "[[a_ href=\"https://example.org\"]]\n* item A\n* item B\n[[/a]]\n\n[[table]][[row]][[cell]]inside[[/cell]][[/row]][[/table]]",
                "<p><a href=\"https://example.org\">* item A</a></p><ul>\n<li><a href=\"https://example.org\">item B</a><table>\n<tr>\n<td>inside</td>\n</tr>\n</table></li>\n</ul>",
            ),
            (
                "i413-three-items-eof",
                "[[a_ href=\"https://example.org\"]]\n* item A\n* item B\n* item C\n[[/a]]",
                "<a href=\"https://example.org\">* item A<br />\n* item B<br />\n* item C</a>",
            ),
            (
                "i413-ol-before-span-table",
                "[[a_ href=\"https://example.org\"]]\n# item A\n# item B\n[[/a]]\n\n[[span_ class=\"x\"]]\n[[table]][[row]][[cell]]inside[[/cell]][[/row]][[/table]]\n[[/span]]",
                "<p><a href=\"https://example.org\"># item A<br />\n# item B</a></p><table>\n<tr>\n<td>inside</td>\n</tr>\n</table>",
            ),
            (
                "ctrl-three-items-tail",
                "[[a_ href=\"https://example.org\"]]\n* item A\n* item B\n* item C\n[[/a]]\n\ntail",
                "<p><a href=\"https://example.org\">* item A</a></p><ul>\n<li><a href=\"https://example.org\">item B</a></li>\n<li><a href=\"https://example.org\">item C</a>tail</li>\n</ul>",
            ),
            (
                "ctrl-before-span-text-tail",
                "[[a_ href=\"https://example.org\"]]\n* item A\n* item B\n[[/a]]\n\n[[span_ class=\"x\"]]hello[[/span]]\n\ntail",
                "<p><a href=\"https://example.org\">* item A</a></p><ul>\n<li><a href=\"https://example.org\">item B</a><span class=\"x\">hello</span>tail</li>\n</ul>",
            ),
        ];
        for (name, source, expected) in cases {
            assert_eq!(render(source), expected, "{name}");
        }
    }

    /// Refcorr185 (#415): scored `[[a_ ...]]` inner newlines for headings, `----`, `~~~~`, and `[[toc]]`.
    #[test]
    fn wikidot_refcorr185_scored_anchor_blocks() {
        let render = |source: &str| {
            let mut text = source.to_owned();
            crate::preprocess(&mut text);
            let tokens = crate::tokenize(&text);
            let page = crate::data::PageInfo::dummy();
            let settings = crate::settings::WikitextSettings::from_mode(
                crate::settings::WikitextMode::Page,
                crate::layout::Layout::Wikidot,
            );
            let (tree, _) = crate::parse(&tokens, &page, &settings).into();
            use crate::render::Render;
            crate::render::html::HtmlRender
                .render(&tree, &page, &settings)
                .body
        };
        let cases = [
            (
                "i415-min-01-scored-anchor-heading",
                "[[a_ href=\"https://example.com/1\"]]\n+ Heading inside a_\n[[/a]]",
                "<h1 id=\"toc0\"><a href=\"https://example.com/1\"><span>Heading inside a_</span></a></h1>",
            ),
            (
                "i415-min-02-scored-anchor-horiz",
                "[[a_ href=\"https://example.com/4\"]]\n----\n[[/a]]",
                "<a href=\"https://example.com/4\"></a><hr>",
            ),
            (
                "i415-min-03-mid-doc-heading",
                "before\n\n[[a_ href=\"https://example.com/1\"]]\n++ Subheading\n[[/a]]\n\nafter",
                "before <a href=\"https://example.com/1\"></a><h2 id=\"toc0\"><a href=\"https://example.com/1\"><span>Subheading</span></a></h2>\nafter",
            ),
            (
                "i415-min-04-mid-doc-horiz",
                "before\n\n[[a_ href=\"https://example.com/4\"]]\n----\n[[/a]]\n\nafter",
                "before<a href=\"https://example.com/4\"></a><hr>after",
            ),
            (
                "i415-min-05-clearfloat-and-toc",
                "[[a_ href=\"https://example.com/5\"]]\n~~~~\n[[/a]]\n\n+ Top\n\n[[a_ href=\"https://example.com/6\"]]\n[[toc]]\n[[/a]]",
                "<a href=\"https://example.com/5\"></a><div style=\"clear:both; height: 0px; font-size: 1px\"></div><h1 id=\"toc0\"><span>Top</span></h1><a href=\"https://example.com/6\"></a><table style=\"margin:0; padding:0\"><tr><td style=\"margin:0; padding:0\"><div id=\"toc\"><div id=\"toc-action-bar\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.foldToc(event)\">Fold</a><a style=\"display: none\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.unfoldToc(event)\">Unfold</a></div><div class=\"title\">Table of Contents</div><div id=\"toc-list\"><div style=\"margin-left: 1em;\"><a href=\"#toc0\">Top</a></div></div></div></td></tr></table>",
            ),
            (
                "i415-var-01-mid-doc-clearfloat",
                "before\n\n[[a_ href=\"https://example.com/5\"]]\n~~~~<\n[[/a]]\n\nafter",
                "before<a href=\"https://example.com/5\"></a><div style=\"clear:left; height: 0px; font-size: 1px\"></div>after",
            ),
            (
                "i415-var-02-mid-doc-toc",
                "+ Top\n\nbefore\n\n[[a_ href=\"https://example.com/6\"]]\n[[f>toc]]\n[[/a]]\n\nafter",
                "<h1 id=\"toc0\"><span>Top</span></h1>\nbefore<a href=\"https://example.com/6\"></a><div id=\"toc\" class=\"floatright\"><div id=\"toc-action-bar\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.foldToc(event)\">Fold</a><a style=\"display: none\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.unfoldToc(event)\">Unfold</a></div><div class=\"title\">Table of Contents</div><div id=\"toc-list\"><div style=\"margin-left: 1em;\"><a href=\"#toc0\">Top</a></div></div></div>after",
            ),
            (
                "i415-var-03-heading-notoc-and-order",
                "+ First\n\n[[a_ href=\"https://example.com/1\"]]\n+* NoToc\n++ Second\n[[/a]]\n\n[[toc]]",
                "<h1 id=\"toc0\"><span>First</span></h1><h1><a href=\"https://example.com/1\"><span>NoToc</span></a></h1><h2 id=\"toc1\"><a href=\"https://example.com/1\"><span>Second</span></a></h2><table style=\"margin:0; padding:0\"><tr><td style=\"margin:0; padding:0\"><div id=\"toc\"><div id=\"toc-action-bar\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.foldToc(event)\">Fold</a><a style=\"display: none\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.unfoldToc(event)\">Unfold</a></div><div class=\"title\">Table of Contents</div><div id=\"toc-list\"><div style=\"margin-left: 1em;\"><a href=\"#toc0\">First</a></div><div style=\"margin-left: 2em;\"><a href=\"#toc1\">Second</a></div></div></div></td></tr></table>",
            ),
            (
                "i415-var-04-scored-anchor-lead-text-and-heading",
                "[[a_ href=\"https://example.com/1\"]]\nlead\n+ Heading after lead\n[[/a]]",
                "<p><a href=\"https://example.com/1\">lead</a></p><h1 id=\"toc0\"><a href=\"https://example.com/1\"><span>Heading after lead</span></a></h1>",
            ),
            (
                "i415-var-05-scored-anchor-heading-and-tail",
                "[[a_ href=\"https://example.com/1\"]]\n+ Heading before tail\ntail\n[[/a]]",
                "<h1 id=\"toc0\"><a href=\"https://example.com/1\"><span>Heading before tail</span></a></h1><a href=\"https://example.com/1\">tail</a>",
            ),
            (
                "i415-ctrl-01-scored-anchor-pipe-table-and-deflist",
                "[[a_ href=\"https://example.com/2\"]]\n|| cell1 || cell2 ||\n[[/a]]\n\n[[a_ href=\"https://example.com/3\"]]\n: term : def\n[[/a]]",
                "<a href=\"https://example.com/2\">|| cell1 || cell2 ||</a><a href=\"https://example.com/3\">: term : def</a>",
            ),
            (
                "i415-ctrl-02-scored-anchor-same-line-heading-horiz",
                "[[a_ href=\"https://example.com/1\"]]+ Not a heading[[/a]]\n\n[[a_ href=\"https://example.com/4\"]]----[[/a]]",
                "<a href=\"https://example.com/1\">+ Not a heading</a><a href=\"https://example.com/4\">&#8212;&#8212;</a>",
            ),
        ];
        let mut failures = Vec::new();
        for (name, source, expected) in cases {
            let actual = render(source);
            if actual != expected {
                failures.push(format!(
                    "{name}:\n  actual:   {actual:?}\n  expected: {expected:?}"
                ));
            }
        }
        assert!(failures.is_empty(), "failures:\n{}", failures.join("\n"));
    }

    #[test]
    fn wikidot_refcorr61_opaque_module_close_unknown() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut input = String::from(
            "L-MC1-UNKNOWN-CONTROL\n\n[[module NoSuchModule]]\n\n----\n\n\
             L-MC2-PROPER-WRAP-CONTROL\n\n[[a href=\"/target\"]]before\n\
             [[module NoSuchModule]]\nafter[[/a]]\n\n----\n\n\
             L-MC3-TEXT-CONTROL\n\nplain before\n[[module NoSuchModule]]\n\
             plain after\n\n----\n\nL-MC4-UNKNOWN-CLOSE-INSIDE\n\n\
             [[a href=\"/target\"]]before\n[[module NoSuchModule]]\n\
             inside-before [[/a]] inside-after\n[[/module]]\ntrailing text",
        );
        crate::preprocess(&mut input);
        let tokens = crate::tokenize(&input);
        let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        let err = "<div class=\"error-block\">[[module <em>NoSuchModule</em>]] No such module, please <a href=\"https://www.wikidot.com/doc:modules\" target=\"_blank\">check available modules</a> and fix this page.</div>";
        let wrapped_err = "<div class=\"error-block\"><a href=\"/target\">[[module <em>NoSuchModule</em>]] No such module, please</a><a href=\"/target\"></a> <a href=\"https://www.wikidot.com/doc:modules\" target=\"_blank\">check available modules</a> and fix this page.</div>";
        assert_eq!(
            html,
            format!(
                "<p>L-MC1-UNKNOWN-CONTROL</p>{err}<hr>\
                 <p>L-MC2-PROPER-WRAP-CONTROL</p><p><a href=\"/target\">before</a></p>\n\
                 {wrapped_err}<p>after</p><hr>\
                 <p>L-MC3-TEXT-CONTROL</p><p>plain before</p>{err}<p>plain after</p><hr>\
                 <p>L-MC4-UNKNOWN-CLOSE-INSIDE</p><p>[[a href=&quot;/target&quot;]]before</p>{err}<p>trailing text</p>"
            )
        );
    }

    #[test]
    fn wikidot_refcorr188_nested_scored_anchor_trailing_ws() {
        const A1: &str = r#"[[a href="http://example.com/1"]]"#;
        const A1S: &str = r#"[[a_ href="http://example.com/1"]]"#;
        const A2: &str = r#"[[a href="http://example.com/2"]]"#;
        const A2S: &str = r#"[[a_ href="http://example.com/2"]]"#;
        const H12: &str = r#"<a href="http://example.com/1">outer</a> <a href="http://example.com/2">inner</a>"#;
        let cases = [
            (
                "i422-min-03-single-line-trail-space",
                format!("{A1}outer {A2S}inner[[/a]] between [[/a]]after"),
                format!("<p>{H12} betweenafter</p>"),
            ),
            (
                "i422-min-02-newline-after-outer-close",
                format!("{A1}outer {A2S}inner[[/a]] between [[/a]]\nafter"),
                format!("<p>{H12} betweenafter</p>"),
            ),
            (
                "i422-min-01-size-after-newline",
                format!(
                    "{A1}outer {A2S}inner[[/a]] between [[/a]]\n[[size 80%]]s[[/size]]"
                ),
                format!(r#"<p>{H12} between<span style="font-size:80%;">s</span></p>"#),
            ),
            (
                "i422-var-01-tabs-spaces-before-close",
                format!("{A1}outer {A2S}inner[[/a]] between \t [[/a]]after"),
                format!("<p>{H12} betweenafter</p>"),
            ),
            (
                "i422-var-02-only-horiz-ws-between-closes",
                format!("{A1}outer {A2S}inner[[/a]]   [[/a]]after"),
                format!("<p>{H12}after</p>"),
            ),
            (
                "i422-var-03-newline-then-spaces-before-close",
                format!("{A1}outer {A2S}inner[[/a]] between\n  [[/a]]after"),
                format!("<p>{H12} betweenafter</p>"),
            ),
            (
                "i422-var-04-both-outer-inner-scored",
                format!("{A1S}outer {A2S}inner[[/a]] between [[/a]]after"),
                format!("<p>{H12} betweenafter</p>"),
            ),
            (
                "i422-ctrl-01-space-after-outer-close",
                format!("{A1}outer {A2S}inner[[/a]] between [[/a]] after"),
                format!("<p>{H12} between after</p>"),
            ),
            (
                "i422-ctrl-02-trail-space-at-eof",
                format!("{A1}outer {A2S}inner[[/a]] between [[/a]]"),
                format!("{H12} between"),
            ),
            (
                "i422-ctrl-03-both-unscored-nested",
                format!("{A1}outer {A2}inner[[/a]] between [[/a]]after"),
                format!("<p>{H12} between after</p>"),
            ),
            (
                "i422-ctrl-04-outer-scored-inner-unscored",
                format!("{A1S}outer {A2}inner[[/a]] between [[/a]]after"),
                format!("<p>{H12} between after</p>"),
            ),
        ];
        for (name, source, expected) in cases {
            assert_eq!(render(&source), expected, "{name}");
        }
    }

    #[test]
    fn wikidot_refcorr190_scored_anchor_trailing_ws_before_break() {
        const A: &str = r#"[[a href="http://example.com"]]"#;
        const AS: &str = r#"[[a_ href="http://example.com"]]"#;
        const HA: &str = r#"<a href="http://example.com">"#;
        let cases = [
            (
                "i425-min-02-scored-anchor-before-newline",
                format!(
                    "[[div_ class=\"a\"]]\nd\n[[/div]]\n{AS}  link inner  [[/a]]\nafter"
                ),
                format!("<div class=\"a\">d</div>{HA}link inner</a>after"),
            ),
            (
                "i425-var-02-scored-anchor-tabs-blank-line",
                format!("{AS}\tlink inner\t[[/a]]\n\nafter"),
                format!("<p>{HA}link inner</a>after</p>"),
            ),
            (
                "i425-var-05-scored-anchor-newline-strong",
                format!("{AS}inner [[/a]]\n**after**"),
                format!("<p>{HA}inner</a><strong>after</strong></p>"),
            ),
            (
                "i425-ctrl-02-unscored-anchor-before-newline",
                format!(
                    "[[div_ class=\"a\"]]\nd\n[[/div]]\n{A}  link inner  [[/a]]\nafter"
                ),
                format!(
                    "<div class=\"a\">d</div><br />\n{HA}link inner</a><br />\nafter"
                ),
            ),
            (
                "i425-ctrl-04-scored-anchor-outer-space-before-newline",
                format!(
                    "[[div_ class=\"a\"]]\nd\n[[/div]]\n{AS}  link inner  [[/a]] \nafter"
                ),
                format!("<div class=\"a\">d</div>{HA}link inner</a><br />\nafter"),
            ),
            (
                "i425-ctrl-05-scored-anchor-blank-line-math",
                format!(
                    "[[code]]\nx\n[[/code]]\n\n{AS}s [[/a]]\n\n[[math]]\ny = 1\n[[/math]]"
                ),
                format!(
                    "<div class=\"code\">\n<pre><code>x</code></pre></div>{HA}s</a><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{{equation}} y = 1 \\end{{equation}}</div>"
                ),
            ),
        ];
        for (name, source, expected) in cases {
            assert_eq!(render(&source), expected, "{name}");
        }
    }

    #[test]
    fn wikidot_refcorr192_anchor_div_tabview_and_lead_ws() {
        const A: &str = "[[a href=\"https://example.com\"]]";
        const AS: &str = "[[a_ href=\"https://example.com\"]]";
        const HA: &str = "<a href=\"https://example.com\">";
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        for (name, source, expected) in [
            (
                "i436-min-01-scored-anchor-oneline-div-scored",
                format!("{AS}c[[/a]]\n[[div_]]d[[/div]]"),
                format!("<p>{HA}c</a>[[div_]]d[[/div]]</p>"),
            ),
            (
                "i436-var-01-scored-anchor-oneline-div-plain",
                format!("{AS}c[[/a]]\n[[div]]d[[/div]]"),
                format!("<p>{HA}c</a>[[div]]d[[/div]]</p>"),
            ),
            (
                "i436-var-02-scored-anchor-blank-oneline-div",
                format!("{AS}c[[/a]]\n\n[[div_]]d[[/div]]"),
                format!("<p>{HA}c</a>[[div_]]d[[/div]]</p>"),
            ),
            (
                "i436-ctrl-01-scored-anchor-multiline-div",
                format!("{AS}c[[/a]]\n[[div_]]\nd\n[[/div]]"),
                format!("{HA}c</a><div>d</div>"),
            ),
            (
                "i438-min-01-span-nl-scored-anchor-lead-ws",
                format!("[[span_]]a[[/span]]\n{AS}  x  [[/a]]"),
                format!("<span>a</span>{HA}x</a>"),
            ),
            (
                "i438-var-01-text-nl-scored-anchor-lead-ws",
                format!("a\n{AS}  x  [[/a]]"),
                format!("a{HA}x</a>"),
            ),
            (
                "i438-ctrl-01-unscored-anchor-lead-ws",
                format!("a{A}  x  [[/a]]"),
                format!("<p>a {HA}x</a></p>"),
            ),
            (
                "i439-min-01-scored-anchor-blank-tabview",
                format!(
                    "{AS}\nLink\n[[/a]]\n\n[[tabview]]\n[[tab T1]]\nBody\n[[/tab]]\n[[/tabview]]"
                ),
                format!(
                    "<p>{HA}Link</a>[[tabview]]<br />\n[[tab T1]]<br />\nBody<br />\n[[/tab]]<br />\n[[/tabview]]</p>"
                ),
            ),
        ] {
            assert_eq!(render(&source), expected, "{name}");
        }

        let ctrl_tabview = render(&format!(
            "{A}Link[[/a]]\n\n[[tabview]]\n[[tab T1]]\nBody\n[[/tab]]\n[[/tabview]]"
        ));
        assert!(
            ctrl_tabview
                .starts_with(&format!("<p>{HA}Link</a></p><div id=\"wiki-tabview-")),
            "i439-ctrl-01-plain-anchor-blank-tabview: {ctrl_tabview:?}"
        );
        assert!(
            ctrl_tabview.contains("class=\"yui-navset\""),
            "i439-ctrl-01-plain-anchor-blank-tabview: {ctrl_tabview:?}"
        );
    }

    #[test]
    fn wikidot_refcorr200_scored_anchor_eof_spaces_parity() {
        let render = |source: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut preprocessed = source.to_owned();
            crate::preprocess_for_layout(&mut preprocessed, settings.layout);
            let tokens = crate::tokenize(&preprocessed);
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        const COLLAPSIBLE_EXPECTED: &str = concat!(
            "<div class=\"collapsible-block\">",
            "<div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">s</a></div>",
            "<div class=\"collapsible-block-unfolded\" style=\"display:none\">",
            "<div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">h</a></div>",
            "<div class=\"collapsible-block-content\"><p><a href=\"#e\">body</a></p></div>",
            "</div>",
            "</div>",
        );

        let cases: [(&str, &str, &str); 12] = [
            (
                "i462-witness-eof-spaces",
                "[[a_ href=\"#e\"]]\nbody\n\n[[/a]]   ",
                "<a href=\"#e\">body</a>",
            ),
            (
                "i462-witness-lead-line",
                "Lead\n[[a_ href=\"#e\"]]\nbody\n\n[[/a]]   ",
                "Lead<a href=\"#e\">body</a>",
            ),
            (
                "i462-var-single-line-eof-spaces",
                "[[a_ href=\"#e\"]]body[[/a]]   ",
                "<a href=\"#e\">body</a>",
            ),
            (
                "i462-var-eof-tabs",
                "[[a_ href=\"#e\"]]\nbody\n\n[[/a]]\t\t",
                "<a href=\"#e\">body</a>",
            ),
            (
                "i462-var-eof-spaces-and-nl",
                "[[a_ href=\"#e\"]]\nbody\n\n[[/a]]   \n\n",
                "<a href=\"#e\">body</a>",
            ),
            (
                "i462-var-lead-single-line-eof-space",
                "Lead\n[[a_ href=\"#e\"]]body[[/a]] ",
                "Lead<a href=\"#e\">body</a>",
            ),
            (
                "i462-var-multiline-no-blank-eof-spaces",
                "[[a_ href=\"#e\"]]\nbody\n[[/a]]   ",
                "<a href=\"#e\">body</a>",
            ),
            (
                "i462-var-bq-eof-spaces",
                "> [[a_ href=\"#e\"]]body[[/a]]   ",
                "<blockquote><a href=\"#e\">body</a></blockquote>",
            ),
            (
                "i462-ctrl-spaces-before-single-nl-text",
                "[[a_ href=\"#e\"]]\nbody\n\n[[/a]]   \nAfter",
                "<p><a href=\"#e\">body</a><br />\nAfter</p>",
            ),
            (
                "i462-ctrl-spaces-before-blank-line-text",
                "[[a_ href=\"#e\"]]\nbody\n\n[[/a]]   \n\nAfter",
                "<p><a href=\"#e\">body</a></p><p>After</p>",
            ),
            (
                "i462-ctrl-unscored-eof-spaces",
                "[[a href=\"#e\"]]\nbody\n\n[[/a]]   ",
                "<p><a href=\"#e\"><br />\nbody</a></p><p><a href=\"#e\"></a></p>",
            ),
            (
                "i462-ctrl-collapsible-eof-spaces",
                "[[collapsible show=\"s\" hide=\"h\"]]\n[[a_ href=\"#e\"]]body[[/a]]   \n[[/collapsible]]",
                COLLAPSIBLE_EXPECTED,
            ),
        ];

        let mut failures = Vec::new();
        for (id, source, expected) in cases {
            let actual = render(source);
            if actual != expected {
                failures.push(format!(
                    "{id}:\n  actual:   {actual:?}\n  expected: {expected:?}"
                ));
            }
        }
        assert!(
            failures.is_empty(),
            "refcorr200 mismatches:\n{}",
            failures.join("\n")
        );
    }

    #[test]
    fn wikidot_refcorr203_clearfloat_scored_anchor_parity() {
        let render = |source: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut preprocessed = source.to_owned();
            crate::preprocess_for_layout(&mut preprocessed, settings.layout);
            let tokens = crate::tokenize(&preprocessed);
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        const CF_BOTH: &str =
            "<div style=\"clear:both; height: 0px; font-size: 1px\"></div>";
        const CF_LEFT: &str =
            "<div style=\"clear:left; height: 0px; font-size: 1px\"></div>";
        const CF_RIGHT: &str =
            "<div style=\"clear:right; height: 0px; font-size: 1px\"></div>";

        let cases: [(&str, &str, String); 12] = [
            (
                "i472-witness",
                "[[span_]]s[[/span]]\n~~~~\n[[a_ href=\"#f\"]]f[[/a]]",
                format!("<span>s</span>{CF_BOTH}<a href=\"#f\">f</a>"),
            ),
            (
                "i472-var-clearfloat-before-anchor",
                "~~~~\n[[a_ href=\"#f\"]]f[[/a]]",
                format!("{CF_BOTH}<a href=\"#f\">f</a>"),
            ),
            (
                "i472-var-clearfloat-left-before-anchor",
                "~~~~<\n[[a_ href=\"#f\"]]f[[/a]]",
                format!("{CF_LEFT}<a href=\"#f\">f</a>"),
            ),
            (
                "i472-var-clearfloat-right-before-anchor",
                "~~~~>\n[[a_ href=\"#f\"]]f[[/a]]",
                format!("{CF_RIGHT}<a href=\"#f\">f</a>"),
            ),
            (
                "i472-var-clearfloat-blank-before-anchor",
                "~~~~\n\n[[a_ href=\"#f\"]]f[[/a]]",
                format!("{CF_BOTH}<a href=\"#f\">f</a>"),
            ),
            (
                "i472-var-between-two-anchors",
                "[[a_ href=\"#a\"]]a[[/a]]\n~~~~\n[[a_ href=\"#b\"]]b[[/a]]",
                format!("<a href=\"#a\">a</a>{CF_BOTH}<a href=\"#b\">b</a>"),
            ),
            (
                "i472-var-span-clearfloat-left-anchor",
                "[[span_]]s[[/span]]\n~~~~<\n[[a_ href=\"#f\"]]f[[/a]]",
                format!("<span>s</span>{CF_LEFT}<a href=\"#f\">f</a>"),
            ),
            (
                "i472-var-nested-anchor-after-clearfloat",
                "~~~~\n[[a_ href=\"#outer\"]]o[[a_ href=\"#inner\"]]i[[/a]][[/a]]",
                format!("{CF_BOTH}<a href=\"#outer\">o</a><a href=\"#inner\">i</a>"),
            ),
            (
                "i472-var-nested-anchor-before-clearfloat",
                "[[a_ href=\"#outer\"]]o[[a_ href=\"#inner\"]]i[[/a]][[/a]]\n~~~~\nAfter",
                format!(
                    "<a href=\"#outer\">o</a><a href=\"#inner\">i</a>{CF_BOTH}<p>After</p>"
                ),
            ),
            (
                "i472-ctrl-between-two-spans",
                "[[span_]]s[[/span]]\n~~~~\n[[span_]]t[[/span]]",
                format!("<span>s</span>{CF_BOTH}<span>t</span>"),
            ),
            (
                "i472-ctrl-three-tildes",
                "[[span_]]s[[/span]]\n~~~\n[[a_ href=\"#f\"]]f[[/a]]",
                "<span>s</span>~~~<a href=\"#f\">f</a>".to_owned(),
            ),
            (
                "i472-ctrl-clearfloat-before-unscored-anchor",
                "~~~~\n[[a href=\"#f\"]]f[[/a]]",
                format!("{CF_BOTH}<p><a href=\"#f\">f</a></p>"),
            ),
        ];

        let mut failures = Vec::new();
        for (id, source, expected) in cases {
            let actual = render(source);
            if actual != expected {
                failures.push(format!(
                    "{id}:\n  actual:   {actual:?}\n  expected: {expected:?}"
                ));
            }
        }
        assert!(
            failures.is_empty(),
            "refcorr203 mismatches:\n{}",
            failures.join("\n")
        );
    }

    #[test]
    fn wikidot_refcorr207_scored_anchor_after_hr_clearfloat_parity() {
        const CF_BOTH: &str =
            "<div style=\"clear:both; height: 0px; font-size: 1px\"></div>";
        let render = |source: &str| {
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let page_info = PageInfo::dummy();
            let tokens = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let cases: &[(&str, &str, String)] = &[
            (
                "rc207-480-witness",
                "----\n[[a_ href=\"#y\"]]y[[/a]]\n[[/div]]",
                "<hr><a href=\"#y\">y</a>[[/div]]".to_owned(),
            ),
            (
                "rc207-480-var-plain-tail",
                "----\n[[a_ href=\"#y\"]]y[[/a]]\nTail",
                "<hr><a href=\"#y\">y</a>Tail".to_owned(),
            ),
            (
                "rc207-480-var-non-eof",
                "----\n[[a_ href=\"#y\"]]y[[/a]]\nTail\n\nAfter",
                "<hr><a href=\"#y\">y</a>Tail<p>After</p>".to_owned(),
            ),
            (
                "rc207-480-var-same-line-tail",
                "----\n[[a_ href=\"#y\"]]y[[/a]]Tail",
                "<hr><a href=\"#y\">y</a>Tail".to_owned(),
            ),
            (
                "rc207-480-var-clearfloat",
                "~~~~\n[[a_ href=\"#y\"]]y[[/a]]\nTail",
                format!("{CF_BOTH}<a href=\"#y\">y</a>Tail"),
            ),
            (
                "rc207-480-ctrl-bof-tail",
                "[[a_ href=\"#y\"]]y[[/a]]\nTail",
                "<p><a href=\"#y\">y</a>Tail</p>".to_owned(),
            ),
            (
                "rc207-480-ctrl-bof-divclose",
                "[[a_ href=\"#y\"]]y[[/a]]\n[[/div]]",
                "<p><a href=\"#y\">y</a>[[/div]]</p>".to_owned(),
            ),
            (
                "rc207-480-ctrl-after-para",
                "Before\n\n[[a_ href=\"#y\"]]y[[/a]]\nTail",
                "<p>Before<a href=\"#y\">y</a>Tail</p>".to_owned(),
            ),
            (
                "rc207-480-ctrl-unscored",
                "----\n[[a href=\"#y\"]]y[[/a]]\n[[/div]]",
                "<hr><p><a href=\"#y\">y</a><br />\n[[/div]]</p>".to_owned(),
            ),
        ];

        let mut failures = Vec::new();
        for (id, source, expected) in cases {
            let actual = render(source);
            if actual != *expected {
                failures.push(format!(
                    "{id}:\n  actual:   {actual:?}\n  expected: {expected:?}"
                ));
            }
        }
        assert!(
            failures.is_empty(),
            "refcorr207 mismatches:\n{}",
            failures.join("\n")
        );
    }

    #[test]
    fn wikidot_refcorr209_anchor_bibliography_explicit_list_parity() {
        const BIB: &str = concat!(
            "<div class=\"bibitems\">",
            "<div class=\"title\">Bibliography</div>",
            "<div class=\"bibitem\" id=\"bibitem-1\">1. Item</div>",
            "</div>"
        );
        const FN_REF: &str = concat!(
            "<sup class=\"footnoteref\">",
            "<a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" ",
            "onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a>",
            "</sup>"
        );
        const FN_BLK: &str = concat!(
            "<div class=\"footnotes-footer\">",
            "<div class=\"title\">Footnotes</div>",
            "<div class=\"footnote-footer\" id=\"footnote-1\">",
            "<a href=\"javascript:;\" ",
            "onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. fn",
            "</div></div>"
        );
        let render = |source: &str| {
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let page_info = PageInfo::dummy();
            let tokens = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let cases: &[(&str, &str, String)] = &[
            (
                "i487-witness",
                "Ref\n[[a_ href=\"#b1\"]]B1[[/a]]\n[[bibliography]]\n: k : Item\n[[/bibliography]]\n[[a_ href=\"#b2\"]]B2[[/a]]\nAfter",
                format!("Ref<a href=\"#b1\">B1</a>{BIB}<a href=\"#b2\">B2</a>After"),
            ),
            (
                "i487-no-after-anchor",
                "Ref\n[[a_ href=\"#b1\"]]B1[[/a]]\n[[bibliography]]\n: k : Item\n[[/bibliography]]\nAfter",
                format!("Ref<a href=\"#b1\">B1</a>{BIB}<p>After</p>"),
            ),
            (
                "i487-no-before-anchor",
                "Ref\n[[bibliography]]\n: k : Item\n[[/bibliography]]\n[[a_ href=\"#b2\"]]B2[[/a]]\nAfter",
                format!("<p>Ref</p>{BIB}<a href=\"#b2\">B2</a>After"),
            ),
            (
                "i487-blank-lines-around-bib",
                "Ref\n[[a_ href=\"#b1\"]]B1[[/a]]\n\n[[bibliography]]\n: k : Item\n[[/bibliography]]\n\n[[a_ href=\"#b2\"]]B2[[/a]]\nAfter",
                format!("Ref<a href=\"#b1\">B1</a>{BIB}<a href=\"#b2\">B2</a>After"),
            ),
            (
                "i487-footnoteblock-variant",
                "Ref[[footnote]]fn[[/footnote]]\n[[a_ href=\"#b1\"]]B1[[/a]]\n[[footnoteblock]]\n[[a_ href=\"#b2\"]]B2[[/a]]\nAfter",
                format!("Ref{FN_REF}<a href=\"#b1\">B1</a>{FN_BLK}<a href=\"#b2\">B2</a>After"),
            ),
            (
                "i487-div-control",
                "Ref\n[[a_ href=\"#b1\"]]B1[[/a]]\n[[div]]\nBody\n[[/div]]\n[[a_ href=\"#b2\"]]B2[[/a]]\nAfter",
                "Ref<a href=\"#b1\">B1</a><div><p>Body</p></div><a href=\"#b2\">B2</a>After"
                    .to_owned(),
            ),
            (
                "i487-plain-anchor-control",
                "Ref\n[[a href=\"#b1\"]]B1[[/a]]\n[[bibliography]]\n: k : Item\n[[/bibliography]]\n[[a href=\"#b2\"]]B2[[/a]]\nAfter",
                format!(
                    "<p>Ref<br />\n<a href=\"#b1\">B1</a></p>{BIB}<p><a href=\"#b2\">B2</a><br />\nAfter</p>"
                ),
            ),
            (
                "i493-witness",
                "[[a_ href=\"#1\"]]a1[[/a]]\n[[ol_]]\n[[li]]x[[/li]]\n[[/ol]]\n[[a_ href=\"#2\"]]a2[[/a]]\n: dt : dd",
                "<p><a href=\"#1\">a1</a></p><ol>\n<li>x</li>\n</ol><a href=\"#2\">a2</a>: dt : dd"
                    .to_owned(),
            ),
            (
                "i493-ul-plain-text",
                "[[a_ href=\"#1\"]]a1[[/a]]\n[[ul_]]\n[[li]]x[[/li]]\n[[/ul]]\n[[a_ href=\"#2\"]]a2[[/a]]\nAfter",
                "<p><a href=\"#1\">a1</a></p><ul>\n<li>x</li>\n</ul><a href=\"#2\">a2</a>After"
                    .to_owned(),
            ),
            (
                "i493-prose-before-ol",
                "Before\n[[ol_]]\n[[li]]x[[/li]]\n[[/ol]]\n[[a_ href=\"#2\"]]a2[[/a]]\nAfter",
                "<p>Before</p><ol>\n<li>x</li>\n</ol><a href=\"#2\">a2</a>After"
                    .to_owned(),
            ),
            (
                "i493-no-after-text",
                "[[a_ href=\"#1\"]]a1[[/a]]\n[[ol_]]\n[[li]]x[[/li]]\n[[/ol]]\n[[a_ href=\"#2\"]]a2[[/a]]",
                "<a href=\"#1\">a1</a><ol>\n<li>x</li>\n</ol><a href=\"#2\">a2</a>"
                    .to_owned(),
            ),
            (
                "i493-unscored-ol-control",
                "[[a_ href=\"#1\"]]a1[[/a]]\n[[ol]]\n[[li]]x[[/li]]\n[[/ol]]\n[[a_ href=\"#2\"]]a2[[/a]]\n: dt : dd",
                "<p><a href=\"#1\">a1</a></p><ol>\n<li>x</li>\n</ol><a href=\"#2\">a2</a>: dt : dd"
                    .to_owned(),
            ),
            (
                "i493-inside-note-control",
                "[[note]]\n[[a_ href=\"#1\"]]a1[[/a]]\n[[ol_]]\n[[li]]x[[/li]]\n[[/ol]]\n[[a_ href=\"#2\"]]a2[[/a]]\nAfter\n[[/note]]",
                "<p>[[note]]<a href=\"#1\">a1</a></p><ol>\n<li>x</li>\n</ol><a href=\"#2\">a2</a>After<br />\n[[/note]]"
                    .to_owned(),
            ),
            (
                "i493-blank-line-after-ol",
                "[[a_ href=\"#1\"]]a1[[/a]]\n[[ol_]]\n[[li]]x[[/li]]\n[[/ol]]\n\n[[a_ href=\"#2\"]]a2[[/a]]\nAfter",
                "<p><a href=\"#1\">a1</a></p><ol>\n<li>x</li>\n</ol><a href=\"#2\">a2</a>After"
                    .to_owned(),
            ),
        ];

        let mut failures = Vec::new();
        for (id, source, expected) in cases {
            let actual = render(source);
            if actual != *expected {
                failures.push(format!(
                    "{id}:\n  actual:   {actual:?}\n  expected: {expected:?}"
                ));
            }
        }
        assert!(
            failures.is_empty(),
            "refcorr209 mismatches:\n{}",
            failures.join("\n")
        );
    }

    #[test]
    fn wikidot_refcorr216_div_anchor_raw_note_parity() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let cases = [
            (
                "517-witness-trail-comment",
                "[[div_ class=\"a\"]]\nline\n   [!-- end --]\n[[/div]]",
                "<div class=\"a\">line</div>",
            ),
            (
                "517-var-lead-trail-spaces",
                "[[div_ class=\"b\"]]\n   [!-- trail --]   \nline2\n[[/div]]",
                "<div class=\"b\">line2</div>",
            ),
            (
                "517-var-two-comments-line",
                "[[div_ class=\"c\"]]\n   [!-- c1 --]   [!-- c2 --]\nline3\n[[/div]]",
                "<div class=\"c\">line3</div>",
            ),
            (
                "517-var-both-ends",
                "[[div_ class=\"d\"]]\n   [!-- s --]\nmid\n   [!-- e --]\n[[/div]]",
                "<div class=\"d\">mid</div>",
            ),
            (
                "517-ctrl-unscored-two-comments",
                "[[div class=\"u\"]]\n   [!-- c1 --]   [!-- c2 --]\nline\n[[/div]]",
                "<div class=\"u\"><p><br />\nline</p></div>",
            ),
            (
                "517-ctrl-mid-body-comment",
                "[[div_ class=\"m\"]]\nline1\n   [!-- mid --]\nline2\n[[/div]]",
                "<div class=\"m\">line1<br />\n<br />\nline2</div>",
            ),
            (
                "518-witness-a-lead",
                "[[a_ href=\"#x\"]]\n   [!-- in a --]\na\n[[/a]]",
                "<a href=\"#x\">a</a>",
            ),
            (
                "518-var-a-trail",
                "[[a_ href=\"#x\"]]\na\n   [!-- end a --]\n[[/a]]",
                "<a href=\"#x\">a</a>",
            ),
            (
                "518-var-a-both",
                "[[a_ href=\"#x\"]]\n   [!-- s --]\na\n   [!-- e --]\n[[/a]]",
                "<a href=\"#x\">a</a>",
            ),
            (
                "518-ctrl-unscored-a",
                "[[a href=\"#x\"]]\n   [!-- in a --]\na\n[[/a]]",
                "<p><a href=\"#x\"><br />\n<br />\na<br /></a></p>",
            ),
            (
                "519-witness-note-empty-raw",
                "[[note]]\nx\n[[/note]]\n[[a_ href=\"#r\"]]\n@@@@ @@a@@\n[[/a]]",
                "<div class=\"wiki-note\"><p>x</p></div><a href=\"#r\"> <span style=\"white-space: pre-wrap;\">a</span></a>",
            ),
            (
                "519-var-div-empty-raw",
                "[[div class=\"d\"]]\nx\n[[/div]]\n[[a_ href=\"#r\"]]\n@@@@ @@a@@\n[[/a]]",
                "<div class=\"d\"><p>x</p></div><a href=\"#r\"> <span style=\"white-space: pre-wrap;\">a</span></a>",
            ),
            (
                "519-ctrl-bof-empty-raw",
                "[[a_ href=\"#r\"]]\n@@@@ @@a@@\n[[/a]]",
                "<a href=\"#r\"><span style=\"white-space: pre-wrap;\">a</span></a>",
            ),
            (
                "520-witness-invalid-note-a",
                "[[a_ href=\"#1\"]]\n[[note]]\nin\n[[/note]]\n[[/a]]\n[[note]]\n[[a_ href=\"#2\"]]b[[/a]]\n[[/note]]",
                "<a href=\"#1\"></a><div class=\"wiki-note\"><p>in</p></div>\n[[note]]<a href=\"#2\">b</a>[[/note]]",
            ),
            (
                "520-var-invalid-note-unclosed",
                "[[a_ href=\"#1\"]]\n[[note]]\nin\n[[/note]]\n[[/a]]\n[[note]]\nno close",
                "<a href=\"#1\"></a><div class=\"wiki-note\"><p>in</p></div>\n[[note]]<br />\nno close",
            ),
            (
                "520-ctrl-valid-second-note",
                "[[a_ href=\"#1\"]]\n[[note]]\nin\n[[/note]]\n[[/a]]\n[[note]]\nvalid\n[[/note]]",
                "<a href=\"#1\"></a><div class=\"wiki-note\"><p>in</p></div><div class=\"wiki-note\"><p>valid</p></div>",
            ),
        ];

        let mut failures = Vec::new();
        for (id, source, expected) in cases {
            let actual = render(source);
            if actual != expected {
                failures.push(format!(
                    "{id}:\n  actual:   {actual:?}\n  expected: {expected:?}"
                ));
            }
        }
        assert!(
            failures.is_empty(),
            "refcorr216 mismatches:\n{}",
            failures.join("\n")
        );
    }

    #[test]
    fn wikidot_refcorr219_anchor_div_parity() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let cases: &[(&str, &str, &str)] = &[
            (
                "i533-live-witness-scored-nested-a-tail-next-scored",
                "[[a_ href=\"http://example.com/1\"]]\nouter [[a href=\"http://example.com/2\"]]in[[/a]] tail\n[[/a]]\n[[a_ href=\"http://example.com/3\"]]\nnext\n[[/a]]",
                "<a href=\"http://example.com/1\">outer</a> <a href=\"http://example.com/2\">in</a> tail<br />\n<a href=\"http://example.com/3\">next</a>",
            ),
            (
                "i533-live-witness-scored-nested-a-tail-plain",
                "[[a_ href=\"http://example.com/1\"]]\nouter [[a href=\"http://example.com/2\"]]in[[/a]] tail\n[[/a]]\nplain",
                "<p><a href=\"http://example.com/1\">outer</a> <a href=\"http://example.com/2\">in</a> tail<br />\n<br />\nplain</p>",
            ),
            (
                "i533-var-scored-nested-a-tail-blank-plain",
                "[[a_ href=\"http://example.com/1\"]]\nouter [[a href=\"http://example.com/2\"]]in[[/a]] tail\n[[/a]]\n\nplain",
                "<p><a href=\"http://example.com/1\">outer</a> <a href=\"http://example.com/2\">in</a> tail<br />\n</p><p>plain</p>",
            ),
            (
                "i533-var-scored-nested-a-tail-eof",
                "[[a_ href=\"http://example.com/1\"]]\nouter [[a href=\"http://example.com/2\"]]in[[/a]] tail\n[[/a]]",
                "<p><a href=\"http://example.com/1\">outer</a> <a href=\"http://example.com/2\">in</a> tail<br />\n</p>",
            ),
            (
                "i533-var-scored-nested-a-tail-inside-div",
                "[[div class=\"w\"]]\n[[a_ href=\"http://example.com/1\"]]\nouter [[a href=\"http://example.com/2\"]]in[[/a]] tail\n[[/a]]\n[[/div]]",
                "<p>[[div class=&quot;w&quot;]]<a href=\"http://example.com/1\">outer</a> <a href=\"http://example.com/2\">in</a> tail<br />\n<br />\n[[/div]]</p>",
            ),
            (
                "i533-var-scored-nested-a-multiline-opener-next",
                "[[a_ href=\"http://example.com/1\"]]\nouter [[a href=\"http://example.com/2\"]]in[[/a]] tail\n[[/a]]\n[[a_ href=\"http://example.com/3\"\nclass=\"ml\"]]\nnext\n[[/a]]",
                "<a href=\"http://example.com/1\">outer</a> <a href=\"http://example.com/2\">in</a> tail<br />\n<a class=\"ml\" href=\"http://example.com/3\">next</a>",
            ),
            (
                "i533-var-scored-nested-a-no-tail-next-scored",
                "[[a_ href=\"http://example.com/1\"]]\nouter [[a href=\"http://example.com/2\"]]in[[/a]]\n[[/a]]\n[[a_ href=\"http://example.com/3\"]]\nnext\n[[/a]]",
                "<a href=\"http://example.com/1\">outer</a> <a href=\"http://example.com/2\">in</a><a href=\"http://example.com/3\">next</a>",
            ),
            (
                "ctrl-i533-scored-nested-a-inner-scored-tail",
                "[[a_ href=\"http://example.com/1\"]]\nouter [[a_ href=\"http://example.com/2\"]]in[[/a]] tail\n[[/a]]\nplain",
                "<p><a href=\"http://example.com/1\">outer</a> <a href=\"http://example.com/2\">in</a> tailplain</p>",
            ),
            (
                "i534-live-witness-div-swallows-scored-a-note",
                "[[div class=\"l2\"]]\n[[a_ href=\"http://example.com/d\"]]\n@@@@ pre\n[[note]]\nbody\n[[/note]]\npost @@@@\n[[/a]]\n[[/div]]",
                "<div class=\"l2\"><p>body<br />\n[[/note]]<br />\npost</p></div>",
            ),
            (
                "i534-var-nested-scored-div-outer-unscored-swallows-a",
                "[[div_ class=\"l1\"]]\n[[div class=\"l2\"]]\n[[a_ href=\"http://example.com/d\"]]\n@@@@ pre\n[[note]]\nbody\n[[/note]]\npost @@@@\n[[/a]]\n[[/div]]\n[[/div]]",
                "<div class=\"l1\"><div class=\"l2\"><p>body<br />\n[[/note]]<br />\npost</p></div></div>",
            ),
            (
                "i534-var-div-swallows-scored-a-with-comment",
                "[[div class=\"l2\"]]\n[[a_ href=\"http://example.com/d\"]]\n  [!-- c --]\n@@@@ pre\n[[note]]\nbody\n[[/note]]\npost @@@@\n[[/a]]\n[[/div]]",
                "<div class=\"l2\"><p>body<br />\n[[/note]]<br />\npost</p></div>",
            ),
            (
                "i534-var-div-swallows-scored-a-multi-para",
                "[[div class=\"l2\"]]\n[[a_ href=\"http://example.com/d\"]]\n@@@@ pre\n[[note]]\npara1\n\npara2\n[[/note]]\npost @@@@\n[[/a]]\n[[/div]]",
                "<div class=\"l2\"><p>para1</p><p>para2<br />\n[[/note]]<br />\npost</p></div>",
            ),
            (
                "ctrl-i534-scored-div-swallows-scored-a",
                "[[div_ class=\"l2\"]]\n[[a_ href=\"http://example.com/d\"]]\n@@@@ pre\n[[note]]\nbody\n[[/note]]\npost @@@@\n[[/a]]\n[[/div]]",
                "<div class=\"l2\">body<br />\n[[/note]]<br />\npost</div>",
            ),
            (
                "ctrl-i534-unscored-div-normal-scored-a",
                "[[div class=\"l2\"]]\n[[a_ href=\"http://example.com/d\"]]\nbody\n[[/a]]\n[[/div]]",
                "<p>[[div class=&quot;l2&quot;]]<a href=\"http://example.com/d\">body</a>[[/div]]</p>",
            ),
        ];

        for (id, source, expected) in cases {
            assert_eq!(render(source), *expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_refcorr222_anchor_div_parity() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let cases: &[(&str, &str, &str)] = &[
            (
                "548-witness",
                "[[a_ href=\"http://example.com/1\"]]\nL1 [[a_ href=\"http://example.com/2\"]]\nL2 [[a href=\"http://example.com/3\"]]L3[[/a]] tail2\n[[/a]] tail1\n[[/a]]\n[[a_ href=\"http://example.com/4\"]]\nafter\n[[/a]]",
                "<a href=\"http://example.com/1\">L1</a> <a href=\"http://example.com/2\">L2</a> <a href=\"http://example.com/3\">L3</a> tail2 tail1<br />\n<a href=\"http://example.com/4\">after</a>",
            ),
            (
                "548-var-plain-after",
                "[[a_ href=\"http://example.com/1\"]]\nL1 [[a_ href=\"http://example.com/2\"]]\nL2 [[a href=\"http://example.com/3\"]]L3[[/a]] tail2\n[[/a]] tail1\n[[/a]]\nplain",
                "<p><a href=\"http://example.com/1\">L1</a> <a href=\"http://example.com/2\">L2</a> <a href=\"http://example.com/3\">L3</a> tail2 tail1<br />\n<br />\nplain</p>",
            ),
            (
                "548-ctrl-unscored-mid",
                "[[a_ href=\"http://example.com/1\"]]\nL1 [[a href=\"http://example.com/2\"]]\nL2 [[a href=\"http://example.com/3\"]]L3[[/a]] tail2\n[[/a]] tail1\n[[/a]]\nplain",
                "<p><a href=\"http://example.com/1\">L1</a> <a href=\"http://example.com/2\"><br />\nL2</a> <a href=\"http://example.com/3\">L3</a> tail2<br />\ntail1<br />\n<br />\nplain</p>",
            ),
            (
                "549-witness",
                "[[a_ href=\"http://example.com/1\"]]\nouter [[a href=\"http://example.com/2\"]]in[[/a]] tail\n\n[[/a]]\nplain",
                "<p><a href=\"http://example.com/1\">outer</a> <a href=\"http://example.com/2\">in</a> tail</p><p><br />\nplain</p>",
            ),
            (
                "549-var-next-scored",
                "[[a_ href=\"http://example.com/1\"]]\nouter [[a href=\"http://example.com/2\"]]in[[/a]] tail\n\n[[/a]]\n[[a_ href=\"http://example.com/3\"]]\nnext\n[[/a]]",
                "<p><a href=\"http://example.com/1\">outer</a> <a href=\"http://example.com/2\">in</a> tail</p><a href=\"http://example.com/3\">next</a>",
            ),
            (
                "549-ctrl-single-nl",
                "[[a_ href=\"http://example.com/1\"]]\nouter [[a href=\"http://example.com/2\"]]in[[/a]] tail\n[[/a]]\nplain",
                "<p><a href=\"http://example.com/1\">outer</a> <a href=\"http://example.com/2\">in</a> tail<br />\n<br />\nplain</p>",
            ),
            (
                "550-witness",
                "[[a href=\"http://example.com/1\"]]\nouter [[a_ href=\"http://example.com/2\"]]\ninner\n[[/a]] tail\n[[/a]]",
                "<a href=\"http://example.com/1\"><br />\nouter</a> <a href=\"http://example.com/2\">inner<br /></a> tail",
            ),
            (
                "550-var-no-tail",
                "[[a href=\"http://example.com/1\"]]\nouter [[a_ href=\"http://example.com/2\"]]\ninner\n[[/a]]\n[[/a]]",
                "<a href=\"http://example.com/1\"><br />\nouter</a> <a href=\"http://example.com/2\">inner<br /></a>",
            ),
            (
                "550-ctrl-both-scored",
                "[[a_ href=\"http://example.com/1\"]]\nouter [[a_ href=\"http://example.com/2\"]]\ninner\n[[/a]] tail\n[[/a]]",
                "<a href=\"http://example.com/1\">outer</a> <a href=\"http://example.com/2\">inner</a> tail",
            ),
            (
                "551-witness",
                "[[div_ class=\"ic\"]]\n    [!-- lead --]\n[[div_ class=\"ic1\"]]one[[/div]]\n  [!-- mid --]\n[[div_ class=\"ic2\"]]two[[/div]]\n[[/div]]",
                "<div class=\"ic\">[[div_ class=&quot;ic1&quot;]]one</div><div class=\"ic2\"></div>",
            ),
            (
                "551-var-unscored-outer",
                "[[div class=\"ic\"]]\n    [!-- lead --]\n[[div_ class=\"ic1\"]]one[[/div]]\n  [!-- mid --]\n[[div_ class=\"ic2\"]]two[[/div]]\n[[/div]]",
                "<div class=\"ic\"><p><br />\n[[div_ class=&quot;ic1&quot;]]one</p></div><div class=\"ic2\"></div>",
            ),
            (
                "551-ctrl-normal-nested",
                "[[div_ class=\"ic\"]]\n    [!-- lead --]\n[[div_ class=\"ic1\"]]\none\n[[/div]]\n  [!-- mid --]\n[[div_ class=\"ic2\"]]\ntwo\n[[/div]]\n[[/div]]",
                "<div class=\"ic\"><div class=\"ic1\">one</div><div class=\"ic2\">two</div></div>",
            ),
            (
                "552-witness",
                "[[a_ href=\"http://example.com/adj\"]]\nline2\n  [!-- f --][[/a]]",
                "<a href=\"http://example.com/adj\">line2</a>",
            ),
            (
                "552-var-multi-comment",
                "[[a_ href=\"http://example.com/adj\"]]\nline1\n  [!-- c1 --]\n  [!-- c2 --][[/a]]",
                "<a href=\"http://example.com/adj\">line1</a>",
            ),
            (
                "552-ctrl-text-before-comment",
                "[[a_ href=\"http://example.com/adj\"]]\nline1\nkeep [!-- f --][[/a]]",
                "<a href=\"http://example.com/adj\">line1<br />\nkeep</a>",
            ),
            (
                "554-witness",
                "[[div class=\"o2\"]]\n[[div_ class=\"i2\"]]\n[[a_ href=\"http://example.com/p2\"]]\npara3\n\npara4\n[[/a]]\n[[/div]]\n[[/div]]",
                "<div class=\"o2\"><p>[[div_ class=&quot;i2&quot;]]<a href=\"http://example.com/p2\">para3</a></p><p><a href=\"http://example.com/p2\">para4</a></p></div><br />\n[[/div]]",
            ),
            (
                "554-var-direct-unscored-div",
                "[[div class=\"o2\"]]\n[[a_ href=\"http://example.com/p2\"]]\npara3\n\npara4\n[[/a]]\n[[/div]]",
                "<p>[[div class=&quot;o2&quot;]]<a href=\"http://example.com/p2\">para3</a></p><p><a href=\"http://example.com/p2\">para4</a>[[/div]]</p>",
            ),
            (
                "554-ctrl-scored-div",
                "[[div_ class=\"o2\"]]\n[[a_ href=\"http://example.com/p2\"]]\npara3\n\npara4\n[[/a]]\n[[/div]]",
                "<p>[[div_ class=&quot;o2&quot;]]<a href=\"http://example.com/p2\">para3</a></p><p><a href=\"http://example.com/p2\">para4</a>[[/div]]</p>",
            ),
            (
                "555-witness",
                "[[DIV_ class=\"u1\"]]\n  [!-- uc --]\n[[A_ href=\"http://example.com/u1\"]]\nupper1 [[A href=\"http://example.com/u2\"]]in[[/a]] tail\n[[/a]]\n[[NoTe]]\nmixed note\n[[/note]]\n[[CoDe]]\nmixed code\n[[/code]]\n[[MaTh]]\nx+1\n[[/math]]\n[[/div]]",
                "<div class=\"u1\">mixed note<br />\n[[/note]]\n<div class=\"code\">\n<pre><code>mixed code</code></pre></div>\n<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x+1 \\end{equation}</div></div>",
            ),
            (
                "555-var-single-anchor",
                "[[div_ class=\"u1\"]]\n  [!-- uc --]\n[[a_ href=\"http://example.com/u1\"]]\nsingle\n[[/a]]\n[[note]]\nnote body\n[[/note]]\n[[/div]]",
                "<div class=\"u1\">note body<br />\n[[/note]]</div>",
            ),
            (
                "555-ctrl-no-comment",
                "[[div_ class=\"u1\"]]\n[[a_ href=\"http://example.com/u1\"]]\nupper1 [[a href=\"http://example.com/u2\"]]in[[/a]] tail\n[[/a]]\n[[note]]\nnote body\n[[/note]]\n[[/div]]",
                "<div class=\"u1\">note body<br />\n[[/note]]</div>",
            ),
        ];

        for &(name, input, expected) in cases {
            assert_eq!(render(input), expected, "case: {name}");
        }
    }

    #[test]
    fn wikidot_refcorr225_parity() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let cases: &[(&str, &str, &str)] = &[
            (
                "561-witness",
                "[[a_ href=\"https://example.com/a1\"]]\nouter1\n[[a_ href=\"https://example.com/a2\"]]\ninner2\n[[/a]]\nouter-tail\n[[/a]]",
                "<a href=\"https://example.com/a1\">outer1</a><a href=\"https://example.com/a2\">inner2</a>outer-tail",
            ),
            (
                "561-var-blank-tail",
                "[[a_ href=\"https://example.com/a1\"]]\nouter1\n[[a_ href=\"https://example.com/a2\"]]\ninner2\n[[/a]]\n\nouter-tail\n[[/a]]",
                "<a href=\"https://example.com/a1\">outer1</a><a href=\"https://example.com/a2\">inner2</a>outer-tail",
            ),
            (
                "561-var-block-tail",
                "[[a_ href=\"https://example.com/a1\"]]\nouter1\n[[a_ href=\"https://example.com/a2\"]]\ninner2\n[[/a]]\n----\nouter-tail\n[[/a]]",
                "<a href=\"https://example.com/a1\">outer1</a><a href=\"https://example.com/a2\">inner2</a><hr>outer-tail",
            ),
            (
                "561-ctrl-unscored-inner",
                "[[a_ href=\"https://example.com/a1\"]]\nouter1\n[[a href=\"https://example.com/a2\"]]\ninner2\n[[/a]]\nouter-tail\n[[/a]]",
                "<p><a href=\"https://example.com/a1\">outer1<br /></a> <a href=\"https://example.com/a2\"><br />\ninner2</a>outer-tail<br />\n</p>",
            ),
            (
                "562-witness",
                "[[a_ href=\"https://example.com/a3\"]]\n+ Heading inside a_\n[[a href=\"https://example.com/a4\"]]nested unscored[[/a]]\n[[/a]]",
                "<h1 id=\"toc0\"><a href=\"https://example.com/a3\"><span>Heading inside a_</span></a></h1><p><a href=\"https://example.com/a3\"></a><a href=\"https://example.com/a4\">nested unscored</a></p>",
            ),
            (
                "562-var-h2-star",
                "[[a_ href=\"https://example.com/a3\"]]\n++* Sub Heading\n[[a href=\"https://example.com/a4\"]]nested unscored[[/a]]\n[[/a]]",
                "<h2><a href=\"https://example.com/a3\"><span>Sub Heading</span></a></h2><p><a href=\"https://example.com/a3\"></a><a href=\"https://example.com/a4\">nested unscored</a></p>",
            ),
            (
                "562-var-bq-nested-a",
                "[[a_ href=\"https://example.com/a3\"]]\n> Quoted line\n[[a href=\"https://example.com/a4\"]]nested unscored[[/a]]\n[[/a]]",
                "<a href=\"https://example.com/a3\"></a><blockquote><p>Quoted line</p></blockquote><p><a href=\"https://example.com/a4\">nested unscored</a></p>",
            ),
            (
                "562-ctrl-heading-only",
                "[[a_ href=\"https://example.com/a3\"]]\n+ Heading inside a_\n[[/a]]",
                "<h1 id=\"toc0\"><a href=\"https://example.com/a3\"><span>Heading inside a_</span></a></h1>",
            ),
            (
                "563-witness",
                "[[a_ href=\"#e2\"]][[/a]]\n[[a_ href=\"#e3\"]]   [[/a]]",
                "<a href=\"#e2\"></a><a href=\"#e3\"></a>",
            ),
            (
                "563-var-nonempty-lead-space",
                "[[a_ href=\"#e2\"]]foo[[/a]]\n[[a_ href=\"#e3\"]] bar[[/a]]",
                "<a href=\"#e2\">foo</a><a href=\"#e3\">bar</a>",
            ),
            (
                "563-var-three-chained",
                "[[a_ href=\"#e1\"]][[/a]]\n[[a_ href=\"#e2\"]]   [[/a]]\n[[a_ href=\"#e3\"]] tail[[/a]]",
                "<a href=\"#e1\"></a><a href=\"#e2\"></a><a href=\"#e3\">tail</a>",
            ),
            (
                "563-ctrl-same-line-space",
                "[[a_ href=\"#e2\"]]foo[[/a]][[a_ href=\"#e3\"]] bar[[/a]]",
                "<a href=\"#e2\">foo</a><a href=\"#e3\">bar</a>",
            ),
            (
                "564-witness",
                "[[div class=\"inner\"]]\n[[a_ href=\"https://example.com/ks3\"]]\n[[image https://example.com/ks2.png]]\n@@[[/a]] ---- ~~~~@@\n[[/a]]\n----\n[[/div]]",
                "<div class=\"inner\"><span style=\"white-space: pre-wrap;\">[[/a]]&#32;----&#32;~~~~</span><hr></div>",
            ),
            (
                "564-var-plain-text-hr",
                "[[div class=\"inner\"]]\n[[a_ href=\"https://example.com/ks3\"]]\n[[image https://example.com/ks2.png]]\nhello\n[[/a]]\n----\n[[/div]]",
                "<div class=\"inner\">hello<hr></div>",
            ),
            (
                "564-var-raw-no-hr",
                "[[div class=\"inner\"]]\n[[a_ href=\"https://example.com/ks3\"]]\n[[image https://example.com/ks2.png]]\n@@[[/a]] ---- ~~~~@@\n[[/a]]\n[[/div]]",
                "<div class=\"inner\"><p><span style=\"white-space: pre-wrap;\">[[/a]]&#32;----&#32;~~~~</span></p></div>",
            ),
            (
                "564-ctrl-no-swallow-hr",
                "[[div class=\"inner\"]]\n@@[[/a]] ---- ~~~~@@\n----\n[[/div]]",
                "<div class=\"inner\"><p><span style=\"white-space: pre-wrap;\">[[/a]]&#32;----&#32;~~~~</span></p><hr></div>",
            ),
        ];

        for &(name, input, expected) in cases {
            assert_eq!(render(input), expected, "case: {name}");
        }
    }

    #[test]
    fn wikidot_refcorr228_parity() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let cases: &[(&str, &str, &str)] = &[
            (
                "569-witness-all-scored",
                "[[a_ href=\"#1\"]]\nL1\n[[a_ href=\"#2\"]]\nL2\n[[a_ href=\"#3\"]]\nL3\n[[/a]]\ntail2\n[[/a]]\ntail1\n[[/a]]",
                "<a href=\"#1\">L1</a><a href=\"#2\">L2</a><a href=\"#3\">L3</a>tail2tail1",
            ),
            (
                "569-witness-mixed-mid-scored",
                "[[a href=\"#1\"]]\nu-outer\n[[a_ href=\"#2\"]]\ns-mid\n[[a href=\"#3\"]]\nu-inner\n[[/a]]\ns-tail\n[[/a]]\nu-tail\n[[/a]]",
                "<p><a href=\"#1\"><br />\nu-outer</a><a href=\"#2\">s-mid<br /></a> <a href=\"#3\"><br />\nu-inner<br /></a><br />\ns-tailu-tail<br /></p>",
            ),
            (
                "569-var-4deep-all-scored",
                "[[a_ href=\"#1\"]]\nA\n[[a_ href=\"#2\"]]\nB\n[[a_ href=\"#3\"]]\nC\n[[a_ href=\"#4\"]]\nD\n[[/a]]\nt3\n[[/a]]\nt2\n[[/a]]\nt1\n[[/a]]",
                "<a href=\"#1\">A</a><a href=\"#2\">B</a><a href=\"#3\">C</a><a href=\"#4\">D</a>t3t2t1",
            ),
            (
                "570-witness",
                "[[a_ href=\"#1\"]]\nouter\n[[a href=\"#2\"]]\nmid\n[[a_ href=\"#3\"]]\ninner\n[[/a]]\nmid-tail\n[[/a]]\nouter-tail\n[[/a]]",
                "<a href=\"#1\">outer<br /></a> <a href=\"#2\"><br />\nmid</a><a href=\"#3\">inner</a>mid-tail<br />\n<br />\nouter-tail",
            ),
            (
                "570-var-with-following-line",
                "[[a_ href=\"#1\"]]\nouter\n[[a href=\"#2\"]]\nmid\n[[a_ href=\"#3\"]]\ninner\n[[/a]]\nmid-tail\n[[/a]]\nouter-tail\n[[/a]]\nnext",
                "<p><a href=\"#1\">outer<br /></a> <a href=\"#2\"><br />\nmid</a><a href=\"#3\">inner</a>mid-tail<br />\n<br />\nouter-tailnext</p>",
            ),
            (
                "572-witness",
                "[[a_ href=\"#h1\"]]\n+ Heading Before Scored Inner\n[[a_ href=\"#h2\"]]\ninner scored\n[[/a]]\ntail after inner\n[[/a]]",
                "<h1 id=\"toc0\"><a href=\"#h1\"><span>Heading Before Scored Inner</span></a></h1><a href=\"#h1\"></a><a href=\"#h2\">inner scored</a>tail after inner",
            ),
            (
                "572-var-h2-star",
                "[[a_ href=\"#h1\"]]\n++* Starred Before Scored Inner\n[[a_ href=\"#h2\"]]\ninner scored\n[[/a]]\n[[/a]]",
                "<h2><a href=\"#h1\"><span>Starred Before Scored Inner</span></a></h2><a href=\"#h1\"></a><a href=\"#h2\">inner scored</a>",
            ),
            (
                "572-ctrl-unscored-inner",
                "[[a_ href=\"#h1\"]]\n+ Heading Before Unscored\n[[a href=\"#h2\"]]inner unscored[[/a]]\n[[/a]]",
                "<h1 id=\"toc0\"><a href=\"#h1\"><span>Heading Before Unscored</span></a></h1><p><a href=\"#h1\"></a><a href=\"#h2\">inner unscored</a></p>",
            ),
            (
                "574-witness",
                "[[a_ href=\"#r1\"]]\n----\n[[a href=\"#r2\"]]after hr[[/a]]\n[[/a]]\n[[a_ href=\"#r3\"]]\n~~~~\n[[a_ href=\"#r4\"]]after clear[[/a]]\n[[/a]]",
                "<a href=\"#r1\"></a><hr><a href=\"#r2\">after hr</a><a href=\"#r3\"></a><div style=\"clear:both; height: 0px; font-size: 1px\"></div><a href=\"#r4\">after clear</a>",
            ),
            (
                "574-var-hr-before-scored",
                "[[a_ href=\"#r1\"]]\n----\n[[a_ href=\"#r2\"]]after hr scored[[/a]]\n[[/a]]",
                "<a href=\"#r1\"></a><hr><a href=\"#r2\">after hr scored</a>",
            ),
            (
                "574-var-clear-before-unscored",
                "[[a_ href=\"#r3\"]]\n~~~~\n[[a href=\"#r4\"]]after clear unscored[[/a]]\n[[/a]]",
                "<a href=\"#r3\"></a><div style=\"clear:both; height: 0px; font-size: 1px\"></div><p><a href=\"#r4\">after clear unscored</a></p>",
            ),
            (
                "575-witness-clear-heading",
                "[[div class=\"sw1\"]]\n[[a_ href=\"#s1\"]]\n[[image https://example.com/a.png]]\ntext before clear\n[[/a]]\n~~~~\n[[/div]]\n[[div class=\"sw2\"]]\n[[a_ href=\"#s2\"]]\n[[image https://example.com/b.png]]\ntext before heading\n[[/a]]\n+ Heading After\n[[/div]]",
                "<div class=\"sw1\">text before clear<div style=\"clear:both; height: 0px; font-size: 1px\"></div></div>\n\n<div class=\"sw2\">text before heading<h1 id=\"toc0\"><span>Heading After</span></h1></div>",
            ),
            (
                "575-witness-code-math",
                "[[div class=\"sw3\"]]\n[[a_ href=\"#s3\"]]\n[[image https://example.com/c.png]]\n@@raw@@\n[[/a]]\n[[code]]\nx = 1\n[[/code]]\n[[/div]]\n[[div class=\"sw4\"]]\n[[a_ href=\"#s4\"]]\n[[image https://example.com/d.png]]\n@@raw2@@\n[[/a]]\n[[math]]\ny = 2\n[[/math]]\n[[/div]]",
                "<div class=\"sw3\"><span style=\"white-space: pre-wrap;\">raw</span><div class=\"code\">\n<pre><code>x = 1</code></pre></div></div>\n\n<div class=\"sw4\"><span style=\"white-space: pre-wrap;\">raw2</span><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} y = 2 \\end{equation}</div></div>",
            ),
            (
                "575-var-raw-before-clear-hr",
                "[[div class=\"ks-in\"]]\n[[a_ href=\"#k3\"]]\n[[=image https://example.com/k.png]]\n@@[[/a]]@@\n[[/a]]\n~~~~\n----\n[[/div]]",
                "<div class=\"ks-in\"><span style=\"white-space: pre-wrap;\">[[/a]]</span><div style=\"clear:both; height: 0px; font-size: 1px\"></div><hr></div>",
            ),
            (
                "575-ctrl-no-block-after",
                "[[div class=\"sw5\"]]\n[[a_ href=\"#s5\"]]\n[[image https://example.com/e.png]]\nplain inside div\n[[/a]]\n[[/div]]",
                "<div class=\"sw5\"><p>plain inside div</p></div>",
            ),
            (
                "578-witness",
                "[[a_ href=\"#mp1\"]]\npara1\n\n[[a_ href=\"#mp2\"]]\npara2\n[[/a]]\n\n+ Heading In Tail\n[[/a]]\nafter all",
                "<a href=\"#mp1\">para1</a><a href=\"#mp2\">para2</a><h1 id=\"toc0\"><span>Heading In Tail</span></h1>\nafter all",
            ),
            (
                "578-var-hr-in-tail",
                "[[a_ href=\"#mp1\"]]\npara1\n\n[[a_ href=\"#mp2\"]]\npara2\n[[/a]]\n\n----\n[[/a]]\nafter hr",
                "<a href=\"#mp1\">para1</a><a href=\"#mp2\">para2</a><hr>after hr",
            ),
            (
                "578-var-clear-in-tail",
                "[[a_ href=\"#mp1\"]]\npara1\n\n[[a_ href=\"#mp2\"]]\npara2\n[[/a]]\n\n~~~~\n[[/a]]\nafter clear",
                "<a href=\"#mp1\">para1</a><a href=\"#mp2\">para2</a><div style=\"clear:both; height: 0px; font-size: 1px\"></div>after clear",
            ),
            (
                "580-witness",
                "[[note]]\n[[a_ href=\"#k1\"]]\nouter\n[[a_ href=\"#k2\"]]\ninner\n[[/a]]\ntail\n[[/a]]\n[[/note]]",
                "<p>[[note]]<a href=\"#k1\">outer</a><a href=\"#k2\">inner</a>tail[[/note]]</p>",
            ),
            (
                "580-ctrl-valid-note",
                "[[note]]\nintro\n[[a_ href=\"#k1\"]]\nouter\n[[a_ href=\"#k2\"]]\ninner\n[[/a]]\ntail\n[[/a]]\n[[/note]]",
                "<div class=\"wiki-note\"><p>intro<a href=\"#k1\">outer</a><a href=\"#k2\">inner</a>tail</p></div>",
            ),
        ];

        for &(name, input, expected) in cases {
            assert_eq!(render(input), expected, "case: {name}");
        }
    }

    #[test]
    fn wikidot_refcorr231_parity() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "594-witness-heading",
                "[[a_ href=\"#outer\"]]\nOuter\n[[a href=\"#mid\"]]\nMid\n[[/a]]\n+ Heading\n[[/a]]",
                "<a href=\"#outer\">Outer<br /></a> <a href=\"#mid\"><br />\nMid</a><h1 id=\"toc0\"><span>Heading</span></h1>",
            ),
            (
                "594-witness-horiz",
                "[[a_ href=\"#outer\"]]\nOuter\n[[a href=\"#mid\"]]\nMid\n[[/a]]\n----\nTail\n[[/a]]",
                "<a href=\"#outer\">Outer<br /></a> <a href=\"#mid\"><br />\nMid</a><hr><p>Tail<br />\n</p>",
            ),
            (
                "594-var-clearfloat",
                "[[a_ href=\"#outer\"]]\nOuter\n[[a href=\"#mid\"]]\nMid\n[[/a]]\n~~~~\nTail\n[[/a]]",
                "<a href=\"#outer\">Outer<br /></a> <a href=\"#mid\"><br />\nMid</a><div style=\"clear:both; height: 0px; font-size: 1px\"></div><p>Tail<br />\n</p>",
            ),
            (
                "594-var-heading-after-line",
                "[[a_ href=\"#outer\"]]\nOuter\n[[a href=\"#mid\"]]\nMid\n[[/a]]\n+ Heading\n[[/a]]\nAfter",
                "<a href=\"#outer\">Outer<br /></a> <a href=\"#mid\"><br />\nMid</a><h1 id=\"toc0\"><span>Heading</span></h1><p><br />\nAfter</p>",
            ),
            (
                "594-var-blockquote",
                "[[a_ href=\"#outer\"]]\nOuter\n[[a href=\"#mid\"]]\nMid\n[[/a]]\n> Quote\n[[/a]]",
                "<a href=\"#outer\">Outer<br /></a> <a href=\"#mid\"><br />\nMid</a><blockquote><p>Quote</p></blockquote>",
            ),
            (
                "594-var-h2-notoc",
                "[[a_ href=\"#outer\"]]\nOuter\n[[a href=\"#mid\"]]\nMid\n[[/a]]\n++* NoToc\n[[/a]]",
                "<a href=\"#outer\">Outer<br /></a> <a href=\"#mid\"><br />\nMid</a><h2><span>NoToc</span></h2>",
            ),
            (
                "594-ctrl-plain-tail",
                "[[a_ href=\"#outer\"]]\nOuter\n[[a href=\"#mid\"]]\nMid\n[[/a]]\nPlain tail\n[[/a]]",
                "<p><a href=\"#outer\">Outer<br /></a> <a href=\"#mid\"><br />\nMid</a>Plain tail<br />\n</p>",
            ),
            (
                "595-witness-clearfloat",
                "[[div]]\nBefore\n[[a_ href=\"#x\"]]\nLink\n[[/a]]\n~~~~\n[[/div]]",
                "<div>Before<a href=\"#x\">Link</a><div style=\"clear:both; height: 0px; font-size: 1px\"></div></div>",
            ),
            (
                "595-witness-heading",
                "[[div]]\nBefore\n[[a_ href=\"#x\"]]\nLink\n[[/a]]\n+ H\n[[/div]]",
                "<div>Before<a href=\"#x\">Link</a><h1 id=\"toc0\"><span>H</span></h1></div>",
            ),
            (
                "595-witness-horiz",
                "[[div]]\nBefore\n[[a_ href=\"#x\"]]\nLink\n[[/a]]\n----\n[[/div]]",
                "<div>Before<a href=\"#x\">Link</a><hr></div>",
            ),
            (
                "595-var-heading-notoc",
                "[[div]]\nBefore\n[[a_ href=\"#x\"]]\nLink\n[[/a]]\n+* H\n[[/div]]",
                "<div>Before<a href=\"#x\">Link</a><h1><span>H</span></h1></div>",
            ),
            (
                "595-var-code",
                "[[div]]\nBefore\n[[a_ href=\"#x\"]]\nLink\n[[/a]]\n[[code]]\nx = 1\n[[/code]]\n[[/div]]",
                "<div>Before<a href=\"#x\">Link</a><div class=\"code\">\n<pre><code>x = 1</code></pre></div></div>",
            ),
            (
                "595-var-math",
                "[[div]]\nBefore\n[[a_ href=\"#x\"]]\nLink\n[[/a]]\n[[math]]\ny = 2\n[[/math]]\n[[/div]]",
                "<div>Before<a href=\"#x\">Link</a><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} y = 2 \\end{equation}</div></div>",
            ),
            (
                "595-ctrl-unscored-a",
                "[[div]]\nBefore\n[[a href=\"#x\"]]\nLink\n[[/a]]\n~~~~\n[[/div]]",
                "<div><p>Before<br />\n<a href=\"#x\"><br />\nLink<br /></a></p><div style=\"clear:both; height: 0px; font-size: 1px\"></div></div>",
            ),
        ];

        for &(name, input, expected) in cases {
            assert_eq!(render(input), expected, "case: {name}");
        }
    }

    #[test]
    fn wikidot_refcorr233_parity() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "589-var-lower",
                "[[ul_]]**a[[/ul]]\n* b**\n[[ol_]]^^c[[/ol]]\n# d^^",
                "<ul>\n<li style=\"list-style: none\"><strong>a</strong></li>\n</ul><ul>\n<li><strong>b</strong></li>\n</ul><ol>\n<li style=\"list-style: none\"><sup>c</sup></li>\n</ol><ol>\n<li><sup>d</sup></li>\n</ol>",
            ),
            (
                "600-witness-note",
                "[[div]]\nBefore\n[[a_ href=\"#x\"]]\nLink\n[[/a]]\n[[note]]\nN\n[[/note]]\n[[/div]]",
                "<div>Before<a href=\"#x\">Link</a><div class=\"wiki-note\"><p>N</p></div></div>",
            ),
            (
                "600-witness-div-scored",
                "[[div]]\nBefore\n[[a_ href=\"#x\"]]\nLink\n[[/a]]\n[[div_]]\nD\n[[/div]]\n[[/div]]",
                "<div>Before<a href=\"#x\">Link</a><div>D</div></div>",
            ),
            (
                "600-witness-toc",
                "[[div]]\nBefore\n[[a_ href=\"#x\"]]\nLink\n[[/a]]\n[[toc]]\n[[/div]]\n+ H1",
                "<div>Before<a href=\"#x\">Link</a><table style=\"margin:0; padding:0\"><tr><td style=\"margin:0; padding:0\"><div id=\"toc\"><div id=\"toc-action-bar\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.foldToc(event)\">Fold</a><a style=\"display: none\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.unfoldToc(event)\">Unfold</a></div><div class=\"title\">Table of Contents</div><div id=\"toc-list\"><div style=\"margin-left: 1em;\"><a href=\"#toc0\">H1</a></div></div></div></td></tr></table></div><h1 id=\"toc0\"><span>H1</span></h1>",
            ),
            (
                "600-ctrl-html",
                "[[div]]\nBefore\n[[a_ href=\"#x\"]]\nLink\n[[/a]]\n[[html]]\n<p>hi</p>\n[[/html]]\n[[/div]]",
                "<div><p>Before<a href=\"#x\">Link</a><iframe src=\"/some-page/html/99942e96c7967d45f878e4a00f0b1a5f8598e85a-745138217514769860\" allowtransparency=\"true\" frameborder=\"0\" class=\"html-block-iframe\"></iframe></p></div>",
            ),
            (
                "601-witness",
                "[[a_ href=\"#1\"]]\nL1\n[[a href=\"#2\"]]\nL2\n[[a_ href=\"#3\"]]\nL3\n[[/a]]\n+ Heading after 3-deep\n[[/a]]\n----\nTail\n[[/a]]",
                "<a href=\"#1\">L1<br /></a> <a href=\"#2\"><br />\nL2</a><a href=\"#3\">L3</a><h1 id=\"toc0\"><span>Heading after 3-deep</span></h1><hr>Tail",
            ),
            (
                "601-var-horiz-inter",
                "[[a_ href=\"#1\"]]\nL1\n[[a href=\"#2\"]]\nL2\n[[a_ href=\"#3\"]]\nL3\n[[/a]]\n----\n[[/a]]\nTail\n[[/a]]",
                "<a href=\"#1\">L1<br /></a> <a href=\"#2\"><br />\nL2</a><a href=\"#3\">L3</a><hr><br />\nTail",
            ),
            (
                "602-witness",
                "[[a href=\"#1\"]]\nUnscored outer\n[[a_ href=\"#2\"]]\nScored inner\n[[/a]]\n+ Heading after scored inner\n[[/a]]\nAfter all",
                "<p><a href=\"#1\"><br />\nUnscored outer</a><a href=\"#2\">Scored inner<br /></a></p><h1 id=\"toc0\"><span>Heading after scored inner</span></h1>\nAfter all",
            ),
            (
                "602-var-horiz",
                "[[a href=\"#1\"]]\nUnscored outer\n[[a_ href=\"#2\"]]\nScored inner\n[[/a]]\n----\n[[/a]]\nAfter all",
                "<p><a href=\"#1\"><br />\nUnscored outer</a><a href=\"#2\">Scored inner<br /></a></p><hr>After all",
            ),
            (
                "603-witness",
                "[[a href=\"#1\"]]\nUnscored outer\n[[a href=\"#2\"]]\nUnscored inner\n[[/a]]\n+ Heading after unscored inner\n----\n[[/a]]\nAfter all",
                "<p><a href=\"#1\"><br />\nUnscored outer<br /></a> <a href=\"#2\"><br />\nUnscored inner<br /></a></p><h1 id=\"toc0\"><span>Heading after unscored inner</span></h1><hr><p><br />\nAfter all</p>",
            ),
            (
                "603-var-clearfloat",
                "[[a href=\"#1\"]]\nUnscored outer\n[[a href=\"#2\"]]\nUnscored inner\n[[/a]]\n~~~~\n[[/a]]\nAfter all",
                "<p><a href=\"#1\"><br />\nUnscored outer<br /></a> <a href=\"#2\"><br />\nUnscored inner<br /></a></p><div style=\"clear:both; height: 0px; font-size: 1px\"></div><p><br />\nAfter all</p>",
            ),
            (
                "604-witness",
                "[[a_ href=\"#outer\"]]\n+ H\n[[a href=\"#inner\"]]\nIn\n[[/a]]\n----\n[[/a]]",
                "<h1 id=\"toc0\"><a href=\"#outer\"><span>H</span></a></h1><a href=\"#outer\"></a><a href=\"#inner\"><br />\nIn</a><hr>",
            ),
            (
                "605-witness-horiz",
                "[[a_ href=\"#1\"]]\nOuter\n[[a href=\"#2\"]]\nInner\n[[/a]]\n+ H\n[[/a]]\n----",
                "<a href=\"#1\">Outer<br /></a> <a href=\"#2\"><br />\nInner</a><h1 id=\"toc0\"><span>H</span></h1><hr>",
            ),
            (
                "605-witness-heading",
                "[[a_ href=\"#1\"]]\nOuter\n[[a href=\"#2\"]]\nInner\n[[/a]]\n+ H\n[[/a]]\n+ H2",
                "<a href=\"#1\">Outer<br /></a> <a href=\"#2\"><br />\nInner</a><h1 id=\"toc0\"><span>H</span></h1><h1 id=\"toc1\"><span>H2</span></h1>",
            ),
            (
                "606-witness-code-math",
                "[[a_ href=\"#outer\"]]\nOuter\n[[a href=\"#mid\"]]\nMid\n[[/a]]\n[[code]]\nx = 1\n[[/code]]\n[[/a]]\nAfter code\n\n[[a_ href=\"#outer2\"]]\nOuter2\n[[a href=\"#mid2\"]]\nMid2\n[[/a]]\n[[math]]\nx + 1\n[[/math]]\n[[/a]]\nAfter math",
                "<a href=\"#outer\">Outer<br /></a> <a href=\"#mid\"><br />\nMid</a><div class=\"code\">\n<pre><code>x = 1</code></pre></div><br />\n<br />\nAfter code<a href=\"#outer2\">Outer2<br /></a> <a href=\"#mid2\"><br />\nMid2</a><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x + 1 \\end{equation}</div><p><br />\nAfter math</p>",
            ),
            (
                "606-witness-html",
                "[[a_ href=\"#outer\"]]\nOuter\n[[a href=\"#mid\"]]\nMid\n[[/a]]\n[[html]]\n<em>hi</em>\n[[/html]]\n[[/a]]\nAfter html",
                "<p><a href=\"#outer\">Outer<br /></a> <a href=\"#mid\"><br />\nMid</a><iframe src=\"/some-page/html/08d17fbbfdaf45eaba029df564bbff8fa41f9eb9-1140561923066980029\" allowtransparency=\"true\" frameborder=\"0\" class=\"html-block-iframe\"></iframe><br />\n<br />\nAfter html</p>",
            ),
        ];

        for &(name, input, expected) in cases {
            assert_eq!(render(input), expected, "case: {name}");
        }
    }

    #[test]
    fn wikidot_refcorr236_parity() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "rc236_01_612_3deep_unscored_h1_hr",
                "[[a href=\"#1\"]]\nL1\n[[a_ href=\"#2\"]]\nL2\n[[a href=\"#3\"]]\nL3\n[[/a]]\n+ H1\n[[/a]]\n----\nTail\n[[/a]]",
                "<p><a href=\"#1\"><br />\nL1</a><a href=\"#2\">L2<br /></a> <a href=\"#3\"><br />\nL3<br /></a></p><h1 id=\"toc0\"><span>H1</span></h1><hr><p>Tail<br />\n</p>",
            ),
            (
                "rc236_02_612_3deep_scored_h1_hr",
                "[[a_ href=\"#1\"]]\nL1\n[[a_ href=\"#2\"]]\nL2\n[[a href=\"#3\"]]\nL3\n[[/a]]\n+ H1\n[[/a]]\n----\nTail\n[[/a]]",
                "<a href=\"#1\">L1</a><a href=\"#2\">L2<br /></a> <a href=\"#3\"><br />\nL3</a><h1 id=\"toc0\"><span>H1</span></h1><hr><p>Tail<br />\n</p>",
            ),
            (
                "rc236_03_612_3deep_h2_quote",
                "[[a href=\"#1\"]]\nL1\n[[a_ href=\"#2\"]]\nL2\n[[a href=\"#3\"]]\nL3\n[[/a]]\n++ H2\n[[/a]]\n> Quote\nTail\n[[/a]]",
                "<p><a href=\"#1\"><br />\nL1</a><a href=\"#2\">L2<br /></a> <a href=\"#3\"><br />\nL3<br /></a></p><h2 id=\"toc0\"><span>H2</span></h2><blockquote><p>Quote</p></blockquote><p>Tail<br />\n</p>",
            ),
            (
                "rc236_04_613_unscored_scored_code",
                "[[a href=\"#1\"]]\nOuter\n[[a_ href=\"#2\"]]\nInner\n[[/a]]\n[[code]]\nx = 1\n[[/code]]\n[[/a]]\nAfter code",
                "<p><a href=\"#1\"><br />\nOuter</a><a href=\"#2\">Inner<br /></a></p><div class=\"code\">\n<pre><code>x = 1</code></pre></div>\nAfter code",
            ),
            (
                "rc236_05_613_unscored_scored_math",
                "[[a href=\"#1\"]]\nOuter\n[[a_ href=\"#2\"]]\nInner\n[[/a]]\n[[math]]\nx + 1\n[[/math]]\n[[/a]]\nAfter math",
                "<p><a href=\"#1\"><br />\nOuter</a><a href=\"#2\">Inner<br /></a></p><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x + 1 \\end{equation}</div>After math",
            ),
            (
                "rc236_06_613_unscored_scored_html",
                "[[a href=\"#1\"]]\nOuter\n[[a_ href=\"#2\"]]\nInner\n[[/a]]\n[[html]]\n<b>h</b>\n[[/html]]\n[[/a]]\nAfter html",
                "<p><a href=\"#1\"><br />\nOuter</a><a href=\"#2\">Inner<br /></a></p><p><iframe src=\"/some-page/html/8d4b6f861ffd996b8cdb0f623f7c4f9aeff25190-560131560476368607\" allowtransparency=\"true\" frameborder=\"0\" class=\"html-block-iframe\"></iframe>After html</p>",
            ),
            (
                "rc236_07_613_unscored_scored_note",
                "[[a href=\"#1\"]]\nOuter\n[[a_ href=\"#2\"]]\nInner\n[[/a]]\n[[note]]\nNote body\n[[/note]]\n[[/a]]\nAfter note",
                "<p><a href=\"#1\"><br />\nOuter</a><a href=\"#2\">Inner<br /></a></p><div class=\"wiki-note\"><p>Note body</p></div>\nAfter note",
            ),
            (
                "rc236_08_613_unscored_scored_div_",
                "[[a href=\"#1\"]]\nOuter\n[[a_ href=\"#2\"]]\nInner\n[[/a]]\n[[div_]]\nDiv body\n[[/div]]\n[[/a]]\nAfter div",
                "<p><a href=\"#1\"><br />\nOuter</a><a href=\"#2\">Inner<br /></a></p><div>Div body</div>\nAfter div",
            ),
            (
                "rc236_09_614_unscored_unscored_math_tail",
                "[[a href=\"#1\"]]\nOuter\n[[a href=\"#2\"]]\nInner\n[[/a]]\n[[math]]\nx + 1\n[[/math]]\n[[/a]]\nAfter math",
                "<p><a href=\"#1\"><br />\nOuter<br /></a> <a href=\"#2\"><br />\nInner<br /></a></p><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x + 1 \\end{equation}</div><p><br />\nAfter math</p>",
            ),
            (
                "rc236_10_614_unscored_unscored_math_blank",
                "[[a href=\"#1\"]]\nOuter\n[[a href=\"#2\"]]\nInner\n[[/a]]\n[[math]]\nx + 1\n[[/math]]\n[[/a]]\n\nAfter blank",
                "<p><a href=\"#1\"><br />\nOuter<br /></a> <a href=\"#2\"><br />\nInner<br /></a></p><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x + 1 \\end{equation}</div><p>After blank</p>",
            ),
            (
                "rc236_11_615_scored_unscored_toc",
                "[[a_ href=\"#1\"]]\nOuter\n[[a href=\"#2\"]]\nInner\n[[/a]]\n[[toc]]\n[[/a]]\n+ Real H",
                "<a href=\"#1\">Outer<br /></a> <a href=\"#2\"><br />\nInner</a><table style=\"margin:0; padding:0\"><tr><td style=\"margin:0; padding:0\"><div id=\"toc\"><div id=\"toc-action-bar\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.foldToc(event)\">Fold</a><a style=\"display: none\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.unfoldToc(event)\">Unfold</a></div><div class=\"title\">Table of Contents</div><div id=\"toc-list\"><div style=\"margin-left: 1em;\"><a href=\"#toc0\">Real H</a></div></div></div></td></tr></table><h1 id=\"toc0\"><span>Real H</span></h1>",
            ),
            (
                "rc236_12_615_scored_unscored_fltoc",
                "[[a_ href=\"#1\"]]\nOuter\n[[a href=\"#2\"]]\nInner\n[[/a]]\n[[f<toc]]\n[[/a]]\n+ Real H",
                "<a href=\"#1\">Outer<br /></a> <a href=\"#2\"><br />\nInner</a><div id=\"toc\" class=\"floatleft\"><div id=\"toc-action-bar\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.foldToc(event)\">Fold</a><a style=\"display: none\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.unfoldToc(event)\">Unfold</a></div><div class=\"title\">Table of Contents</div><div id=\"toc-list\"><div style=\"margin-left: 1em;\"><a href=\"#toc0\">Real H</a></div></div></div><h1 id=\"toc0\"><span>Real H</span></h1>",
            ),
            (
                "rc236_13_619_scored_h1_unscored_code",
                "[[a_ href=\"#outer\"]]\n+ H\n[[a href=\"#inner\"]]\nIn\n[[/a]]\n[[code]]\nx = 1\n[[/code]]\n[[/a]]\nAfter",
                "<h1 id=\"toc0\"><a href=\"#outer\"><span>H</span></a></h1><a href=\"#outer\"></a><a href=\"#inner\"><br />\nIn</a><div class=\"code\">\n<pre><code>x = 1</code></pre></div><br />\n<br />\nAfter",
            ),
            (
                "rc236_14_619_scored_h1_unscored_math",
                "[[a_ href=\"#outer\"]]\n+ H\n[[a href=\"#inner\"]]\nIn\n[[/a]]\n[[math]]\nx = 1\n[[/math]]\n[[/a]]\nAfter",
                "<h1 id=\"toc0\"><a href=\"#outer\"><span>H</span></a></h1><a href=\"#outer\"></a><a href=\"#inner\"><br />\nIn</a><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x = 1 \\end{equation}</div><p><br />\nAfter</p>",
            ),
            (
                "rc236_15_620_div_scored_anchor_inner_div",
                "[[div]]\nBefore\n[[a_ href=\"#x\"]]\nLink\n[[/a]]\n[[div class=\"inner\"]]\nInner unscored\n[[/div]]\n[[/div]]",
                "<div>Before<a href=\"#x\">Link</a><div class=\"inner\"><p>Inner unscored</p></div></div>",
            ),
            (
                "rc236_16_620_div_scored_anchor_blockquote",
                "[[div]]\nBefore\n[[a_ href=\"#x\"]]\nLink\n[[/a]]\n> Quote inside div\n[[/div]]",
                "<div>Before<a href=\"#x\">Link</a><blockquote><p>Quote inside div</p></blockquote></div>",
            ),
            (
                "rc236_17_621_unscored_h1_before_hr",
                "[[a href=\"#1\"]]\nOuter\n[[a href=\"#2\"]]\nInner\n[[/a]]\n+ H\n[[/a]]\n----",
                "<p><a href=\"#1\"><br />\nOuter<br /></a> <a href=\"#2\"><br />\nInner<br /></a></p><h1 id=\"toc0\"><span>H</span></h1><hr>",
            ),
            (
                "rc236_18_621_unscored_h1_before_text",
                "[[a href=\"#1\"]]\nOuter\n[[a href=\"#2\"]]\nInner\n[[/a]]\n+ H\n[[/a]]\nPlain text",
                "<p><a href=\"#1\"><br />\nOuter<br /></a> <a href=\"#2\"><br />\nInner<br /></a></p><h1 id=\"toc0\"><span>H</span></h1><p><br />\nPlain text</p>",
            ),
        ];

        for &(name, input, expected) in cases {
            assert_eq!(render(input), expected, "case: {name}");
        }
    }

    #[test]
    fn utf8_multibyte_anchor_helpers_do_not_panic() {
        assert!(!super::wikidot_span_contains_named_block_opener(
            "[[ああああああ]]",
            &["div", "note"]
        ));
        assert!(!super::wikidot_scored_anchor_followed_by_bare_block(
            "[[a_ href=\"#x\"]]link[[/a]]\nあいうえお",
            16
        ));
        assert!(!super::wikidot_line_starts_block("[[ああああああ]]"));
        assert!(!super::is_wikidot_single_note_block_body(
            "[[note]]\nあいうえx"
        ));

        let inputs = [
            "あいうx[[a_ href=\"#x\"]]リンク[[/a]]\nあいうえお",
            "[[a_ href=\"#x\"]]\n[[note]]\nあいうえx\n[[/a]]",
            "[[a_ href=\"#x\"]]リンク[[/a]]\n[[ああああああ]]",
            "😀😀x[[a_ href=\"#x\"]]😀😀[[/a]]\n😀😀😀",
        ];
        for input in inputs {
            let html = render(input);
            assert!(
                !html.is_empty(),
                "expected non-empty HTML for UTF-8 input: {input}"
            );
        }
    }

    #[test]
    fn nested_anchor_unclosed_and_sibling_scored_parity() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "rc268_13_scored_outer_sibling_scored_wraps_p",
                "[[a_ href=\"#1\"]]Out [[a href=\"#2\"]]In1[[/a]] [[a_ href=\"#3\"]]In2[[/a]]\n[[/a]]",
                "<p><a href=\"#1\">Out</a> <a href=\"#2\">In1</a> <a href=\"#3\">In2</a></p>",
            ),
            (
                "rc268_15_unscored_outer_sibling_scored_wraps_p",
                "[[a href=\"#1\"]]One[[a href=\"#2\"]]Two[[/a]][[a_ href=\"#3\"]]Three[[/a]][[/a]]",
                "<p><a href=\"#1\">One</a><a href=\"#2\">Two</a><a href=\"#3\">Three</a></p>",
            ),
            (
                "rc268_18_scored_outer_scored_inner_unscored_sibling_bare",
                "[[a_ href=\"#1\"]]Out [[a_ href=\"#2\"]]In1[[/a]] Mid [[a href=\"#3\"]]In2[[/a]]\n[[/a]]",
                "<a href=\"#1\">Out</a> <a href=\"#2\">In1</a> Mid <a href=\"#3\">In2</a>",
            ),
            (
                "rc270_01_unclosed_inners_keep_sibling_closed",
                "[[a href=\"https://x.test/1\"]]Out [[a href=\"https://x.test/2\"]]U1 [[a href=\"https://x.test/3\"]]U2 [[a href=\"https://x.test/4\"]]C1[[/a]] Mid [[a href=\"https://x.test/5\"]]C2[[/a]] End[[/a]]",
                "<p><a href=\"https://x.test/1\">Out</a> <a href=\"https://x.test/2\">U1 [[a href=&quot;</a><a href=\"https://x.test/3\">https://x.test/3</a>&quot;]]U2 [[a href=&quot;<a href=\"https://x.test/4\">https://x.test/4</a>&quot;]]C1 Mid <a href=\"https://x.test/5\">C2</a> End</p>",
            ),
            (
                "rc270_11_list_sibling_scored_keeps_next_item",
                "# [[a_ href=\"#1\"]]Out [[a href=\"#2\"]]In1[[/a]] [[a_ href=\"#3\"]]In2[[/a]][[/a]]\n# Next",
                "<ol>\n<li><a href=\"#1\">Out</a> <a href=\"#2\">In1</a> <a href=\"#3\">In2</a></li>\n<li>Next</li>\n</ol>",
            ),
            (
                "rc271_01_consecutive_outer_unclosed_no_steal",
                "[[a href=\"https://x.test/1\"]]A [[a href=\"https://x.test/2\"]]U1 [[a href=\"https://x.test/3\"]]C1[[/a]] E1[[/a]] [[a href=\"https://x.test/4\"]]B [[a href=\"https://x.test/5\"]]U2 [[a href=\"https://x.test/6\"]]C2[[/a]] E2[[/a]]",
                "<p><a href=\"https://x.test/1\">A</a> <a href=\"https://x.test/2\">U1 [[a href=&quot;</a><a href=\"https://x.test/3\">https://x.test/3</a>&quot;]]C1 E1 <a href=\"https://x.test/4\">B</a> <a href=\"https://x.test/5\">U2 [[a href=&quot;</a><a href=\"https://x.test/6\">https://x.test/6</a>&quot;]]C2 E2</p>",
            ),
            (
                "rc271_16_sibling_scored_preserves_underscore_break",
                "[[a_ href=\"#1\"]]Out [[a href=\"#2\"]]In1[[/a]] [[a_ href=\"#3\"]]In2[[/a]] _\n[[/a]]\nNext",
                "<p><a href=\"#1\">Out</a> <a href=\"#2\">In1</a> <a href=\"#3\">In2</a><br />\n<br />\nNext</p>",
            ),
            (
                "rc302_05_list_split_scored_anchor_post_br",
                "# x\n[[a_ href=\"#1\"]]\n[[a href=\"#2\"]]lnk[[/a]]\nbar\n[[/a]]\nafter",
                "<ol>\n<li>x<a href=\"#1\"></a><a href=\"#2\">lnk</a>bar</li>\n</ol><p><br />\nafter</p>",
            ),
            (
                "rc302_09_unscored_outer_unsplit_scored_inner_eof",
                "[[a href=\"https://x.test\"]]u\n[[a_ href=\"https://x.test\"]]\n[[a href=\"https://x.test\"]]lnk[[/a]]\na\n[[/a]]",
                "<a href=\"https://x.test\">u</a><a href=\"https://x.test\">[[a href=&quot;</a><a href=\"https://x.test\">https://x.test</a>&quot;]]lnk<br />\na",
            ),
            (
                "rc302_12_unscored_outer_scored_inner_multiline_tail",
                "[[a href=\"#1\"]]u\n[[a_ href=\"#2\"]]\nlnk[[/a]]\na\n[[/a]]",
                "<a href=\"#1\">u</a><a href=\"#2\">lnk</a><br />\na",
            ),
            (
                "rc303_05_scored_outer_bq_inner_anchor",
                "[[a_ href=\"#1\"]]\n> [[a href=\"#2\"]]lnk[[/a]]\n[[/a]]",
                "<a href=\"#1\"></a><blockquote><a href=\"#2\">lnk</a></blockquote>",
            ),
            (
                "rc303_11_unscored_outer_scored_inner_distant_close",
                "[[a href=\"#1\"]]u [[a_ href=\"#2\"]]s[[/a]]\n\npara\n\n[[/a]]",
                "<p><a href=\"#1\">u</a> <a href=\"#2\">s</a></p>\npara",
            ),
            (
                "rc303_14_unscored_outer_scored_inner_missing_close",
                "[[a href=\"https://x.test\"]]u [[a_ href=\"https://x.test\"]]s[[/a]]\n\npara",
                "<p><a href=\"https://x.test\">u [[a_ href=&quot;</a><a href=\"https://x.test\">https://x.test</a>&quot;]]s</p><p>para</p>",
            ),
            (
                "rc252_07_nested_anchor_inline_tail_before_align",
                "[[a_ href=\"#o\"]]outer [[a href=\"#i\"]]inner[[/a]] tail[[/a]]\n[[=]]\ncentered\n[[/=]]",
                "<p><a href=\"#o\">outer</a> <a href=\"#i\">inner</a> tail<br />\n</p><div style=\"text-align: center;\"><p>centered</p></div>",
            ),
            (
                "rc259_05_demoted_div_scored_anchor_before_explicit_list",
                "[[div]]\n[[a_ href=\"#x\"]]x[[/a]]\n\n[[ul]][[li]]item[[/li]][[/ul]]\n[[/div]]",
                "<p>[[div]]<a href=\"#x\">x</a></p><ul>\n<li>item</li>\n</ul>\n[[/div]]",
            ),
            (
                "rc259_08_invalid_table_cell_before_scored_ul",
                "[[table]][[row]][[cell]]\n[[ul_]][[li]]A[[/li]][[/ul]]\n[[/cell]][[/row]]",
                "<p>[[table]][[row]][[cell]]</p><ul>\n<li>A</li>\n</ul>\n[[/cell]][[/row]]",
            ),
            (
                "rc270_07_sibling_scored_anchor_native_list",
                "[[a_ href=\"#1\"]]Out [[a href=\"#2\"]]In1[[/a]] [[a_ href=\"#3\"]]In2[[/a]]\n* Item1\n* Item2\n[[/a]]",
                "<p><a href=\"#1\">Out</a> <a href=\"#2\">In1</a> <a href=\"#3\">In2</a>* Item1</p><ul>\n<li>Item2</li>\n</ul>",
            ),
            (
                "rc274_08_scored_anchor_wrapping_scored_ul_blank",
                "[[a_ href=\"#1\"]]\n[[ul_]][[li]]a[[/li]]\n\ntail[[/ul]]\n[[/a]]",
                "<a href=\"#1\"></a><ul>\n<li>atail</li>\n</ul>",
            ),
            (
                "rc278_13_unscored_anchor_wrapping_scored_ol",
                "[[a href=\"#1\"]]\n[[ol_]][[li]]a[[/li]]\ntail[[/ol]]\n[[/a]]",
                "<p><a href=\"#1\"></a></p><ol>\n<li>atail</li>\n</ol>",
            ),
            (
                "rc302_02_scored_anchor_before_demoted_div",
                "[[a_ href=\"#1\"]]\nfoo\n[[/a]]\n[[div]]\n[[a_ href=\"#1\"]]\nbar\n[[a_ href=\"#1\"]]baz[[/a]]\n[[/a]]\n[[/div]]",
                "<p><a href=\"#1\">foo</a>[[div]]<a href=\"#1\">bar</a><a href=\"#1\">baz</a>[[/div]]</p>",
            ),
            (
                "rc307_10_scored_anchor_blank_comment_lead_space",
                "foo\n\n[[a_ href=\"#1\"]]\n[!-- c --] x\n[[/a]]",
                "foo<a href=\"#1\">x</a>",
            ),
            (
                "rc303_06_continued_demoted_div_with_scored_anchor",
                "foo\\\n[[div]]\n[[a_ href=\"#1\"]]bar[[/a]]\n[[/div]]",
                "<p>foo[[div]]<a href=\"#1\">bar</a>[[/div]]</p>",
            ),
            (
                "rc303_07_outer_div_continued_demoted_div_with_scored_anchor",
                "[[div]]\nfoo\\\n[[div]]\n[[a_ href=\"#1\"]]bar[[/a]]\n[[/div]]",
                "<div><p>foo[[div]]<a href=\"#1\">bar</a></p></div>",
            ),
            (
                "rc308_03_scored_anchor_nested_unscored_leading_space",
                "foo[[a_ href=\"#1\"]] [[a href=\"#2\"]]lk[[/a]][[/a]]",
                "<p>foo<a href=\"#1\"></a><a href=\"#2\">lk</a></p>",
            ),
            (
                "rc308_12_scored_anchor_same_line_leading_space",
                "foo[[a_ href=\"#1\"]] x[[/a]]",
                "foo<a href=\"#1\">x</a>",
            ),
            (
                "rc308_14_scored_anchor_same_line_leading_tab",
                "foo[[a_ href=\"#1\"]]\tx[[/a]]",
                "foo<a href=\"#1\">x</a>",
            ),
            (
                "rc309_11_unscored_anchor_nested_scored_inline_tail_before_blank",
                "[[a href=\"#1\"]]\n[[a_ href=\"#2\"]]in[[/a]]\ntail\n[[/a]]\n\nbar",
                "<p><a href=\"#1\"></a><a href=\"#2\">in</a><br />\ntailbar</p>",
            ),
            (
                "rc312_11_scored_anchor_hr_mid_clearfloat_after",
                "before\n[[a_ href=\"https://example.com\"]]\n----\nmid\n~~~~\n[[/a]]\n\nafter",
                "before<a href=\"https://example.com\"></a><hr><p>mid</p><div style=\"clear:both; height: 0px; font-size: 1px\"></div>after",
            ),
            (
                "rc312_12_scored_anchor_hr_mid_joins_after",
                "before\n[[a_ href=\"https://example.com\"]]\n----\nmid\n[[/a]]\n\nafter",
                "before<a href=\"https://example.com\"></a><hr><p>midafter</p>",
            ),
            (
                "rc312_13_scored_anchor_clearfloat_mid_hr_after",
                "before\n[[a_ href=\"https://example.com\"]]\n~~~~\nmid\n----\n[[/a]]\n\nafter",
                "before<a href=\"https://example.com\"></a><div style=\"clear:both; height: 0px; font-size: 1px\"></div><p>mid</p><hr>after",
            ),
            (
                "rc312_14_scored_anchor_start_hr_mid_clearfloat_after",
                "[[a_ href=\"https://example.com\"]]\n----\nmid\n~~~~\n[[/a]]\n\nafter",
                "<a href=\"https://example.com\"></a><hr><p>mid</p><div style=\"clear:both; height: 0px; font-size: 1px\"></div>after",
            ),
            (
                "rc312_15_scored_anchor_line_start_blockquote_after",
                "before\n[[a_ href=\"https://example.com\"]]\n> quoted\n[[/a]]\n\nafter",
                "before<a href=\"https://example.com\"></a><blockquote><p>quoted</p></blockquote>\nafter",
            ),
        ];
        for &(name, input, expected) in cases {
            assert_eq!(render(input), expected, "case: {name}");
        }
    }

    #[test]
    fn deferred_outer_anchor_list_blockquote_and_sibling_scored_parity() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "rc325_11_unscored_outer_list_scored_inner_bare",
                "[[a href=\"#a1\"]]\n* item1\n* [[a_ href=\"#k\"]]sa[[/a]] tail\n[[/a]]",
                "<a href=\"#a1\"><br />\n* item1<br />\n*</a> <a href=\"#k\">sa</a> tail",
            ),
            (
                "rc325_12_unscored_outer_list_unscored_inner_dup_prefix",
                "[[a href=\"#a1\"]]\n# item1\n# [[a href=\"#k\"]]ua[[/a]] tail\n[[/a]]",
                "<p><a href=\"#a1\"></a></p><ol>\n<li><a href=\"#a1\">item1</a></li>\n<li><a href=\"#a1\"></a><a href=\"#a1\"></a><a href=\"#k\">ua</a> tail</li>\n</ol>",
            ),
            (
                "rc326_01_unscored_outer_list_deep_scored_inner_bare",
                "[[a href=\"#a1\"]]\n# item1\n# [[a href=\"#k1\"]]k1 [[a_ href=\"#k2\"]]k2[[/a]][[/a]] tail\n[[/a]]",
                "<a href=\"#a1\"><br />\n# item1<br />\n#</a> <a href=\"#k1\">k1</a> <a href=\"#k2\">k2</a> tail",
            ),
            (
                "rc326_14_unscored_outer_single_bq_scored_inner_dup_prefix",
                "[[a href=\"#a0\"]]\n> [[a_ href=\"#k\"]]sa[[/a]]\n[[/a]]",
                "<p><a href=\"#a0\"></a></p><blockquote><a href=\"#a0\"></a><a href=\"#a0\"></a><a href=\"#k\">sa</a></blockquote>",
            ),
            (
                "rc327_01_deferred_outer_list_sibling_scored_collapses_next_item",
                "[[a href=\"#a0\"]]\n* [[a href=\"#u\"]]ua[[/a]] [[a_ href=\"#k\"]]sa[[/a]]\n* a _\nb\n[[/a]]",
                "<p><a href=\"#a0\"></a></p><ul>\n<li><a href=\"#a0\"></a><a href=\"#a0\"></a><a href=\"#u\">ua</a> <a href=\"#k\">sa</a>* a<br />\nb</li>\n</ul>",
            ),
            (
                "rc327_04_deferred_outer_deflist_sibling_scored_collapses_next_item",
                "[[a href=\"#a0\"]]\n: t1 : [[a href=\"#u\"]]ua[[/a]] [[a_ href=\"#k\"]]sa[[/a]]\n: t2 : d2\n[[/a]]",
                "<a href=\"#a0\"><br /></a><dl>\n<dt>t1</dt>\n<dd><a href=\"#u\">ua</a> <a href=\"#k\">sa</a>: t2 : d2</dd>\n</dl>\n",
            ),
            (
                "rc327_08_scored_outer_list_sibling_scored_collapses_nl",
                "[[a_ href=\"#a0\"]]\n* [[a href=\"#u\"]]ua[[/a]] [[a_ href=\"#k\"]]sa[[/a]]\n* item2\n[[/a]]",
                "<p><a href=\"#a0\">*</a> <a href=\"#u\">ua</a> <a href=\"#k\">sa</a>* item2<br /></p>",
            ),
            (
                "rc327_10_unscored_outer_list_two_scored_siblings_bare",
                "[[a href=\"#a0\"]]\n* [[a_ href=\"#u\"]]s1[[/a]] [[a_ href=\"#k\"]]s2[[/a]]\n* item2\n[[/a]]",
                "<a href=\"#a0\"><br />\n*</a> <a href=\"#u\">s1</a> <a href=\"#k\">s2</a>* item2",
            ),
            (
                "rc327_14_deferred_outer_list_sibling_scored_preserves_third_item",
                "[[a href=\"#a0\"]]\n* [[a href=\"#u\"]]ua[[/a]] [[a_ href=\"#k\"]]sa[[/a]]\n* item2\n* item3\n[[/a]]",
                "<p><a href=\"#a0\"></a></p><ul>\n<li><a href=\"#a0\"></a><a href=\"#a0\"></a><a href=\"#u\">ua</a> <a href=\"#k\">sa</a>* item2</li>\n<li>item3</li>\n</ul>",
            ),
        ];
        for &(name, input, expected) in cases {
            assert_eq!(render(input), expected, "case: {name}");
        }
    }

    #[test]
    fn nested_anchor_table_blockquote_list_deflist_parity() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "rc328_16_unscored_outer_bq_scored_inner_nested_bq",
                "[[a]]p1\n\n> [[a_ href=\"#y\"]]lk_[[/a]]\n>> ^^sup^^[[/a]]",
                "<p><a href=\"\">p1</a></p><blockquote><a href=\"\"></a><a href=\"\"></a><a href=\"#y\">lk_</a><blockquote><sup>sup</sup></blockquote></blockquote>",
            ),
            (
                "rc328_18_unscored_outer_bq_scored_inner_cont_line",
                "[[a]]p1\n\n> [[a_]]x[[/a]]\n> q2[[/a]]",
                "<p><a href=\"\">p1</a></p><blockquote><a href=\"\"></a><a href=\"\"></a><a href=\"\">x</a><br />\nq2</blockquote>",
            ),
            (
                "rc330_08_scored_outer_dissolved_tabview_inner_anchor_no_br",
                "[[a_]][[tabview]]\n[[tab A]]\n[[a href=\"#a\"]]lk[[/a]]\n[[/tab]]\n[[/tabview]]\n\ntrail[[/a]]",
                "<p><a href=\"\">[[tabview]]<br />\n[[tab A]]<br /></a> <a href=\"#a\">lk</a>[[/tab]]<br />\n[[/tabview]]</p><p>trail</p>",
            ),
            (
                "rc330_10_scored_outer_table_inner_anchor_trail_para",
                "[[a_]][[table]][[row]][[cell]][[a href=\"#a\"]]lk[[/a]][[/cell]][[/row]][[/table]]\n\ntrail[[/a]]",
                "<p><a href=\"\"></a></p><table>\n<tr>\n<td><a href=\"#a\">lk</a></td>\n</tr>\n</table><p>trail</p>",
            ),
            (
                "rc330_13_unscored_outer_table_inner_anchor_bare_before_dl",
                "[[a]][[table]][[row]][[cell]]c[[/cell]][[/row]][[/table]]\n\n[[a]]x\n: k : v\n[[/a]]\npost[[/a]]",
                "<p><a href=\"\"></a></p><table>\n<tr>\n<td>c</td>\n</tr>\n</table><a href=\"\"></a><a href=\"\">x<br /></a><dl>\n<dt>k</dt>\n<dd>v</dd>\n</dl>\n<p><br />\npost</p>",
            ),
            (
                "rc332_09_scored_outer_deflist_sibling_glued_in_dd",
                "[[a_]][[a]]pre\n: k : v\n[[/a]]\n\n[[a_]]sib[[/a]][[/a]]",
                "<a href=\"\"></a><a href=\"\">pre<br /></a><dl>\n<dt>k</dt>\n<dd>v<a href=\"\">sib</a></dd>\n</dl>\n",
            ),
            (
                "rc332_12_scored_outer_nested_unscored_blank_native_list",
                "[[a_]][[a]]x[[/a]]\n\n* a\n# [[span_]]sp_[[/span]][[/a]]",
                "<p><a href=\"\"></a><a href=\"\">x</a>* a</p><ol>\n<li><span>sp_</span></li>\n</ol>",
            ),
        ];
        for &(name, input, expected) in cases {
            assert_eq!(render(input), expected, "case: {name}");
        }
    }

    #[test]
    fn wikidot_scored_anchor_heading_void_block_and_footnoteblock() {
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokens = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };
        let cases = &[
            (
                "scored_anchor_heading_hr_in_div",
                "[[div]]\nline1 _\n[[a_ href=\"https://example.com\"]]\n++ Head\n----\n[[/a]]\n[[/div]]\n\nend",
                "<div>line1<br />\n<a href=\"https://example.com\"></a><h2 id=\"toc0\"><a href=\"https://example.com\"><span>Head</span></a></h2><hr></div><p>end</p>",
            ),
            (
                "scored_anchor_hr_before_heading_in_align",
                "[[>]]\nline1 _\n[[a_ href=\"https://example.com\"]]\n----\n++ Head\n[[/a]]\n[[/>]]\n\nend",
                "<div style=\"text-align: right;\">line1<br />\n<a href=\"https://example.com\"></a><hr><h2 id=\"toc0\"><span>Head</span></h2></div><p>end</p>",
            ),
            (
                "scored_anchor_heading_hr_trail_in_align",
                "[[>]]\nline1 _\n[[a_ href=\"https://example.com\"]]\n++ Head\n----\ntrail\n[[/a]]\n[[/>]]\n\nend",
                "<div style=\"text-align: right;\">line1<br />\n<a href=\"https://example.com\"></a><h2 id=\"toc0\"><a href=\"https://example.com\"><span>Head</span></a></h2><hr><p><a href=\"https://example.com\">trail</a></p></div><p>end</p>",
            ),
            (
                "scored_anchor_footnoteblock_bare_follower",
                "> q1[[footnote]]f1[[/footnote]]\n[[a_ href=\"https://example.com\"]]\n[[footnoteblock]]\n[[/a]]\n\nend",
                "<blockquote><p>q1<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p></blockquote><a href=\"https://example.com\"></a><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. f1</div></div>end",
            ),
        ];
        for &(name, input, expected) in cases {
            assert_eq!(render(input), expected, "case: {name}");
        }
    }

    #[test]
    fn wikidot_post_block_scored_anchor_and_nested_deflist_multi_sibling() {
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokens = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };
        let cases = &[
            (
                "rc315_18_heading_scored_anchor_deflist_blank_tail",
                "+ Head\n[[a_ href=\"https://example.com\"]]\n: t : d\n[[/a]]\n\nend",
                "<h1 id=\"toc0\"><span>Head</span></h1><a href=\"https://example.com\">: t : d</a>end",
            ),
            (
                "heading_scored_anchor_deflist_blank_tail_followed_by_para",
                "+ Head\n[[a_ href=\"https://example.com\"]]\n: t : d\n[[/a]]\n\nend\n\nmore",
                "<h1 id=\"toc0\"><span>Head</span></h1><a href=\"https://example.com\">: t : d</a>end<p>more</p>",
            ),
            (
                "heading_scored_anchor_deflist_followed_by_heading",
                "+ Head\n[[a_ href=\"https://example.com\"]]\n: t : d\n[[/a]]\n\n++ Sub",
                "<h1 id=\"toc0\"><span>Head</span></h1><a href=\"https://example.com\">: t : d</a><h2 id=\"toc1\"><span>Sub</span></h2>",
            ),
            (
                "rc332_08_scored_outer_deflist_multi_sibling_and_trailing_lists",
                "[[a_]][[a]],,sub,,\n: k : v\n[[/a]]\n\n[[a_]]{{mono}}\n* a\n[[/a]]\n\n[[a_]][[a href=\"#a\"]]lk[[/a]]\n* a\n[[/a]]\n\n* @@**lit**@@\n# [[span_]]sp_[[/span]][[/a]]",
                "<a href=\"\"></a><a href=\"\"><sub>sub</sub><br /></a><dl>\n<dt>k</dt>\n<dd>v<a href=\"\"><tt>mono</tt></a></dd>\n</dl>\n<ul>\n<li><a href=\"\">a</a><a href=\"\"></a><a href=\"#a\">lk</a>* a</li>\n</ul><ul>\n<li><span style=\"white-space: pre-wrap;\">**lit**</span></li>\n</ul><ol>\n<li><span>sp_</span></li>\n</ol>",
            ),
            (
                "rc336_05_three_deep_midline_nested_anchor_with_text_between_closers",
                "pre [[a href=\"#1\"]]a[[a href=\"#2\"]]b[[a href=\"#3\"]]c[[/a]]d[[/a]]e[[/a]] post",
                "<p>pre <a href=\"#1\">a</a><a href=\"#2\">b</a><a href=\"#3\">c</a>de post</p>",
            ),
            (
                "rc307_14_scored_anchor_blank_lead_comment_space",
                "foo\n\n[[a_ href=\"https://example.com\"]][!-- c --] x[[/a]]",
                "foo<a href=\"https://example.com\">x</a>",
            ),
            (
                "rc326_15_unscored_outer_code_before_list_scored_inner_no_dup",
                "[[a href=\"#a0\"]]\n[[code]]\nx = 1\n[[/code]]\n# [[a_ href=\"#k\"]]sa[[/a]]\n[[/a]]",
                "<p><a href=\"#a0\"></a></p><div class=\"code\">\n<a href=\"#a0\"></a><pre><code>x = 1</code></pre></div><br />\n# <a href=\"#k\">sa</a>",
            ),
        ];
        for &(name, input, expected) in cases {
            assert_eq!(render(input), expected, "case: {name}");
        }
    }
}
