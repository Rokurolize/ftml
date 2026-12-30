/*
 * parsing/rule/impls/block/blocks/anchor/lookahead.rs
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

use super::super::prelude::*;
use super::void_body::{
    WikidotNestedBlockLeadKind, WikidotNestedBlockLeadSplit,
    WikidotScoredAnchorBlockKind, is_wikidot_heading_line,
    wikidot_starts_with_scored_anchor_or_span,
};
use crate::parsing::parser::AnchorShields;
use crate::parsing::wikidot_scan::SourceCursor;
use crate::parsing::wikidot_scored::ScoredConstruct;
use crate::parsing::wikidot_visibility::is_wikidot_void_block_line;
use crate::tree::AttributeMap;
use std::borrow::Cow;
use std::rc::Rc;

pub(crate) fn wikidot_preceded_by_underscore_break(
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
        && bytes.last().copied() == Some(b'_')
        && matches!(bytes.iter().rev().nth(1).copied(), Some(b' ' | b'\t'))
}

pub(super) fn wikidot_matching_anchor_close_start(
    source: &str,
    body_start: usize,
) -> Option<usize> {
    let tail = source.get(body_start..)?;
    let mut depth = 1usize;
    let mut pos = 0usize;
    while let Some(rel) = tail[pos..].find("[[") {
        let idx = pos + rel;
        let rest = &tail[idx..];
        if ScoredConstruct::Anchor.match_closer_at(rest, 0).is_some() {
            depth -= 1;
            if depth == 0 {
                return Some(body_start + idx);
            }
            pos = idx + 6;
        } else if SourceCursor::from_start(rest).starts_with_ci("[[a")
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

pub(super) fn wikidot_scored_anchor_leads_explicit_list_with_scored_tail(
    source: &str,
    body_source_start: usize,
) -> bool {
    let Some(rest) = source.get(body_source_start..) else {
        return false;
    };
    let line_end = rest.find('\n').unwrap_or(rest.len());
    let line = &rest[..line_end];
    let Some(close_rel) = SourceCursor::from_start(line).find_ci("[[/a]]") else {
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
    let Some(inner) = tag_rest.strip_suffix("]]") else {
        unreachable!("tag_rest ends_with ]] was checked above");
    };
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
pub(super) fn wikidot_scored_anchor_in_demoted_div_before_explicit_list(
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
    let Some(close_rel) = SourceCursor::from_start(&rest[..line_end]).find_ci("[[/a]]")
    else {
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
        .is_some_and(|head| ScoredConstruct::Div.match_closer_at(head, 0).is_some())
}

pub(super) fn wikidot_immediately_after_explicit_list(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> bool {
    let source = parser.full_text().inner();
    let ends = parser.wikidot_explicit_list_ends_between(0, opener_start);
    let Some(&last_end) = ends.last() else {
        return false;
    };
    let Some(gap) = source.get(last_end..opener_start) else {
        unreachable!("last_end <= opener_start <= source.len() on valid token spans");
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

pub(super) fn wikidot_classify_scored_anchor_nested_unscored_split(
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
    let mut deferred_tail = false;
    for ci in 0..openers.len() {
        let tail_start = closers[ci].1;
        let tail_end = closers[ci + 1].0;
        let tail = &source[tail_start..tail_end];
        let after = &source[closers[ci + 1].1..];
        let before_list = after.starts_with("\n* ") || after.starts_with("\n# ");
        let joined_tail = tail.trim_start_matches('\n');
        if openers.len() == 1
            && !(tail == "\n" && after.trim().is_empty())
            && (before_list
                || tail.starts_with('\n')
                || tail.trim().is_empty() && tail.ends_with('\n'))
        {
            if lead.trim() == ">"
                || joined_tail.split_once('\n').is_some_and(|(line, rest)| {
                    [line, rest]
                        .iter()
                        .all(|s| s.starts_with("* ") || s.starts_with("# "))
                })
            {
                return None;
            }
            has_tail = !joined_tail.is_empty();
            trailing_blank_before_scored = has_tail && tail.ends_with("\n\n");
            deferred_tail = true;
            continue;
        }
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
                    deferred_tail = true;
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
    if !has_tail && !next_is_scored_anchor && !deferred_tail {
        return None;
    }
    Some(WikidotScoredAnchorBlockKind::NestedUnscoredSplit {
        openers,
        closers,
        has_tail,
        trailing_blank_before_scored,
    })
}

pub(super) fn wikidot_after_nl_starts_divalign(after_outer: &str) -> bool {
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
    let mut needs_split = openers
        .split_last()
        .is_some_and(|(_, init)| init.iter().any(|&(_, _, is_scored)| !is_scored));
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

pub(super) type WikidotAnchorOpenersAndClosers =
    (Vec<(usize, usize, bool)>, Vec<(usize, usize)>);

pub(super) fn wikidot_classify_unscored_anchor_nested_scored_split(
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
    let inner_close_end = closers.get(openers.len().saturating_sub(1))?.1;
    let outer_close_start = closers.get(openers.len())?.0;
    let last_tail = &source[inner_close_end..outer_close_start];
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

pub(super) fn wikidot_starts_with_scored_anchor_opener(text: &str) -> bool {
    let cursor = SourceCursor::from_start(text);
    cursor.starts_with_ci("[[a_")
        && matches!(
            cursor.rest().as_bytes().get(4),
            Some(b' ' | b'\t' | b'\r' | b'\n' | b']')
        )
}

pub(super) fn wikidot_newlines_after_anchor_close(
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
        .is_some_and(|tail| ScoredConstruct::Anchor.match_closer_at(tail, 0).is_some());
    if !ends_with_anchor_close {
        return None;
    }
    if newlines == 1 {
        let before_close = trimmed.get(..trimmed.len() - 6)?;
        if before_close.ends_with('\n') {
            let prev_trimmed = before_close.trim_end_matches([' ', '\t', '\r', '\n']);
            if prev_trimmed
                .get(prev_trimmed.len().saturating_sub(6)..)
                .is_some_and(|tail| {
                    ScoredConstruct::Anchor.match_closer_at(tail, 0).is_some()
                })
            {
                return None;
            }
        }
    }
    Some(newlines)
}

fn wikidot_accurate_anchor_shielded(
    parser: &Parser<'_, '_>,
) -> Option<Rc<AnchorShields>> {
    parser.wikidot_anchor_shields(|| build_anchor_shields(parser))
}

fn build_anchor_shields(parser: &Parser<'_, '_>) -> Option<AnchorShields> {
    let source = parser.full_text().inner();
    if !parser.full_text_lowered().contains("[[module") {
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
    accurate: &Option<Rc<AnchorShields>>,
    offset: usize,
) -> bool {
    if !parser.wikidot_anchor_shielded_region_contains(offset) {
        return false;
    }
    match accurate.as_deref() {
        None => true,
        Some((base, mod_ranges)) => {
            base.contains(offset)
                || mod_ranges.iter().any(|range| range.contains(&offset))
        }
    }
}

pub(super) fn wikidot_unshielded_anchor_has_closer(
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
            unreachable!("find matched ASCII [[/ at marker_start");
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
                unreachable!("ASCII / byte exists at idx + 2");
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
            unreachable!("find matched ASCII [[ at idx");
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

pub(super) fn anchor_closers_eaten_by_code_token(
    parser: &Parser<'_, '_>,
    from: usize,
) -> bool {
    let source = parser.full_text().inner();
    let mut accurate = None;
    let mut accurate_loaded = false;
    let mut saw_closer = false;
    let mut pos = from.min(source.len());
    while let Some(rel) = source.get(pos..).and_then(|suffix| suffix.find("[[/")) {
        let start = pos + rel;
        let Some(rest) = source.get(start + 3..) else {
            unreachable!("find matched ASCII [[/ at start");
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

pub(super) fn wikidot_anchor_opener_end(source: &str, pos: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    // A position immediately after another `[` is inside a `[[[`
    // triple link (or a longer bracket run), which the reference
    // tokenizes as a link first; it is never an anchor opener.
    if pos > 0 && bytes[pos - 1] == b'[' {
        return None;
    }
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

pub(super) fn wikidot_anchor_closer_end(source: &str, pos: usize) -> Option<usize> {
    ScoredConstruct::Anchor.match_closer_at(source, pos)
}

pub(super) fn wikidot_span_contains_block_opener(span: &str) -> bool {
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

pub(super) fn wikidot_span_contains_named_block_opener(
    span: &str,
    names: &[&str],
) -> bool {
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

pub(super) fn wikidot_anchor_body_single_line(source: &str, from: usize) -> bool {
    let Some(rest) = source.get(from..) else {
        return false;
    };
    let Some(pos) = SourceCursor::from_start(rest).find_ci("[[/a]]") else {
        return false;
    };
    !rest[..pos].contains('\n')
}

pub(super) fn wikidot_anchor_close_followed_by_horiz_ws_break(
    source: &str,
    from: usize,
) -> bool {
    let Some(rest) = source.get(from..) else {
        return false;
    };
    let Some(pos) = SourceCursor::from_start(rest).find_ci("[[/a]]") else {
        return false;
    };
    let after = &rest[pos + 6..];
    let trimmed = after.trim_start_matches([' ', '\t']);
    trimmed.len() != after.len() && trimmed.starts_with(['\n', '\r'])
}

pub(super) fn wikidot_nested_scored_inner_anchor_ends_at_eof(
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

pub(super) fn wikidot_anchor_at_block_start(prefix: &str) -> bool {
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

pub(super) fn wikidot_nested_anchor_stays_literal(
    source: &str,
    opener_start: usize,
) -> bool {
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
pub(super) enum WikidotAnchorOpenerSim {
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

pub(super) fn wikidot_after_sibling_scored_registers_score(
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

pub(super) fn wikidot_simulate_anchor_opener(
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
        let Some(found) = memchr::memchr(b'[', &bytes[pos..]) else {
            break;
        };
        pos += found;
        if pos + 5 > source.len() {
            break;
        }
        if bytes.get(pos + 1) == Some(&b'[')
            && !wikidot_anchor_pos_is_shielded(parser, &accurate, pos)
        {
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
                unreachable!("later pass cannot straddle claimed tag");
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
                    unreachable!("idx >= close_count implies close_count < num_inner");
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
        TagState::Free => None,
    }
}

pub(super) fn wikidot_prefix_has_unclosed_span_or_size(prefix: &str) -> bool {
    let lower = prefix.to_ascii_lowercase();
    let span_opens = lower.matches("[[span").count();
    let span_closes = lower.matches("[[/span]]").count();
    let size_opens = lower.matches("[[size").count();
    let size_closes = lower.matches("[[/size]]").count();
    span_opens > span_closes || size_opens > size_closes
}

/// Whether the last tag of `before` can be an anchor opener that ends its line.
fn last_anchor_opener_ends_its_line(before: &str) -> bool {
    let Some(last) = before.rfind("[[") else {
        return false;
    };
    let Some(close) = before[last..].find(']').map(|offset| last + offset) else {
        return false;
    };
    let head_start = before[..last].rfind(']').map_or(0, |bracket| bracket + 1);
    let head = &before[head_start..close];
    before[close..].starts_with("]]\n") && (head.contains("[[a") || head.contains("[[A"))
}

pub(super) fn wikidot_deferred_outer_anchor_duplicate_prefix<'t>(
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
    if !last_anchor_opener_ends_its_line(&source[..opener_start]) {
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

pub(super) fn wikidot_prefix_has_unclosed_tab_or_collapsible(prefix: &str) -> bool {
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

pub(super) fn wikidot_scored_anchor_followed_by_bare_block(
    source: &str,
    body_start: usize,
) -> bool {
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
    if source[body_start..close_end].trim_start().contains("\n\n") {
        return false;
    }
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
pub(super) fn wikidot_skip_scored_anchor_blank_leading_ws<'r, 't>(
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

pub(super) fn wikidot_line_starts_block(after_nl: &str) -> bool {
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

pub(super) fn wikidot_preceded_by_native_list_or_deflist_line(before: &str) -> bool {
    let trimmed = before.trim_end_matches([' ', '\t', '\r', '\n']);
    let line = trimmed.rsplit('\n').next().unwrap_or(trimmed);
    let line = line.trim_start_matches([' ', '\t']);
    line.starts_with("* ") || line.starts_with("# ") || line.starts_with(": ")
}

pub(super) fn wikidot_next_line_is_scored_anchor_inline_cont(
    parser: &Parser<'_, '_>,
) -> bool {
    let source = parser.full_text().inner();
    let after_nl_start = parser.current().span.end;
    let Some(rest) = source.get(after_nl_start..) else {
        unreachable!("token span end is within source");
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
    ScoredConstruct::Anchor
        .match_closer_at(next_trimmed, 0)
        .is_some()
}

pub(super) fn wikidot_next_line_starts_native_list(parser: &Parser<'_, '_>) -> bool {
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

pub(super) fn wikidot_next_line_starts_pipe_table_or_deflist(
    parser: &Parser<'_, '_>,
) -> bool {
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

#[cfg(test)]
mod targeted_lookahead_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::Parser;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn anchor_lookahead_string_helpers_cover_short_and_missing_inputs() {
        assert!(!wikidot_preceded_by_underscore_break("abc", 10, 2));
        assert!(!wikidot_preceded_by_underscore_break("x_\n", 3, 2));
        assert!(wikidot_preceded_by_underscore_break(" _\n", 3, 2));

        assert!(!wikidot_scored_anchor_leads_explicit_list_with_scored_tail(
            "x", 10
        ));
        assert!(!wikidot_scored_anchor_leads_explicit_list_with_scored_tail(
            "x[[/a]]\n[[ul]]\n[[ul]]\n[[/ul]]",
            0
        ));
        assert!(!wikidot_scored_anchor_leads_explicit_list_with_scored_tail(
            "x[[/a]]\n[[ul]]\n[[/ul]]\n\n",
            0
        ));
        assert!(wikidot_scored_anchor_leads_explicit_list_with_scored_tail(
            "x[[/a]]\n[[ul]]\n[[/ul]]\n\n[[a_]]x[[/a]]tail",
            0
        ));

        assert!(!wikidot_scored_anchor_in_demoted_div_before_explicit_list(
            "abc", 10, 0
        ));
        assert!(!wikidot_scored_anchor_in_demoted_div_before_explicit_list(
            "[[div]]\n",
            8,
            50
        ));
        assert!(wikidot_scored_anchor_in_demoted_div_before_explicit_list(
            "[[div]]\n[[a_ href=\"x\"]]body[[/a]]\n\n[[ol]]x[[/ol]]\n[[/div]]",
            8,
            23
        ));
        assert!(!wikidot_scored_anchor_in_demoted_div_before_explicit_list(
            "[[div]]\n[[a_ href=\"x\"]]body[[/a]]\n\n[[xx]]x[[/xx]]\n[[/div]]",
            8,
            23
        ));

        assert!(!wikidot_anchor_body_single_line("abc", 10));
        assert!(!wikidot_anchor_body_single_line("abc", 0));
        assert!(wikidot_anchor_body_single_line("x[[/a]]", 0));
        assert!(!wikidot_anchor_close_followed_by_horiz_ws_break("abc", 10));
        assert!(!wikidot_anchor_close_followed_by_horiz_ws_break("abc", 0));
        assert!(wikidot_anchor_close_followed_by_horiz_ws_break(
            "[[/a]] \nx",
            0
        ));
        assert!(!wikidot_after_sibling_scored_registers_score(
            "> [[a]]", 2, 6
        ));
        assert!(!wikidot_after_sibling_scored_registers_score("abc", 0, 10));
        assert!(wikidot_after_sibling_scored_registers_score(
            "[[a]]\n+ heading",
            0,
            5
        ));
        assert!(wikidot_after_sibling_scored_registers_score(
            "[[a]]\n\n> quote",
            0,
            5
        ));
        assert!(wikidot_after_sibling_scored_registers_score(
            "[[a]]\n[[note]]",
            0,
            5
        ));
        assert!(!wikidot_after_sibling_scored_registers_score(
            "[[a]]\nplain",
            0,
            5
        ));
        assert!(!wikidot_scored_anchor_followed_by_bare_block("body", 0));
        assert!(!wikidot_scored_anchor_followed_by_bare_block(
            "x[[/a]]plain",
            0
        ));
    }

    #[test]
    fn nested_anchor_string_helpers_cover_missing_and_nested_closers() {
        assert!(!wikidot_nested_anchor_stays_literal("abc", 10));
        assert!(!wikidot_nested_anchor_stays_literal("x[[a]]", 6));
        assert!(!wikidot_nested_anchor_stays_literal(
            "x[[a]] [[a]] [[/a]] tail",
            13
        ));
        let nested = "x[[a]] [[a]] [[a]] [[/a]] tail [[/a]]";
        let opener_start = nested.find("[[a]] [[/a]]").expect("inner opener");
        assert!(wikidot_nested_anchor_stays_literal(nested, opener_start));
        assert!(!wikidot_nested_anchor_stays_literal(
            "x[[a]] [[a]] [[a]] [[/a]][[/a]][[/a]]",
            13
        ));

        assert_eq!(
            wikidot_classify_scored_anchor_nested_unscored_split(
                "[[a href=\"#y\"]]body[[/a]]x\n\ny\n\n[[/a]]",
                0,
                0,
                19
            ),
            None
        );
        let two = "[[a href=\"#y\"]]x[[a href=\"#z\"]]y[[/a]]z\n\nw[[/a]][[/a]]";
        let second_open = two.find("[[a href=\"#z\"]]").expect("second opener");
        assert_eq!(
            wikidot_classify_scored_anchor_nested_unscored_split(two, 0, 0, 19),
            None
        );
        assert!(
            wikidot_classify_scored_anchor_nested_unscored_split(two, 0, 0, 19).is_none()
        );
        assert_eq!(
            wikidot_classify_scored_anchor_nested_unscored_split(
                two,
                0,
                second_open,
                second_open + 16
            ),
            None
        );
    }

    #[test]
    fn unscored_nested_scored_split_returns_none_for_trailing_text() {
        let source = "[[a_ href=\"#x\"]]\nx\n[[/a]][[/a]]tail";
        assert!(
            wikidot_classify_unscored_anchor_nested_scored_split(source, 0).is_none()
        );
        let source = "[[a_ href=\"#x\"]]\nx\n[[/a]][[/a]]";
        assert!(
            wikidot_classify_unscored_anchor_nested_scored_split(source, 0).is_some()
        );
    }

    #[test]
    fn deferred_outer_anchor_duplicate_prefix_covers_quote_and_marker_edges() {
        assert!(
            wikidot_deferred_outer_anchor_duplicate_prefix(
                "[[a href=\"x\"]]\n> body\n> [[a href=\"y\"]]",
                "[[a href=\"x\"]]\n> body\n> ".len()
            )
            .is_none()
        );
        assert!(
            wikidot_deferred_outer_anchor_duplicate_prefix(
                "[[a href=\"x\"]]\n> [[a href=\"y\"]]\n> next",
                "[[a href=\"x\"]]\n> ".len()
            )
            .is_none()
        );
        assert!(
            wikidot_deferred_outer_anchor_duplicate_prefix(
                "[[A href=\"x\"]]\n* [[a href=\"y\"]]",
                "[[A href=\"x\"]]\n* ".len()
            )
            .is_some()
        );
        assert!(
            wikidot_deferred_outer_anchor_duplicate_prefix(
                "[[a href=\"unterminated]]\n* [[a href=\"y\"]]",
                "[[a href=\"unterminated]]\n* ".len()
            )
            .is_some()
        );
        assert!(
            wikidot_deferred_outer_anchor_duplicate_prefix(
                "[[a href='x']]\n* [[a href=\"y\"]]",
                "[[a href='x']]\n* ".len()
            )
            .is_some()
        );
        assert!(
            wikidot_deferred_outer_anchor_duplicate_prefix(
                "[[a href='unterminated]]\n* [[a href=\"y\"]]",
                "[[a href='unterminated]]\n* ".len()
            )
            .is_some()
        );
        assert!(
            wikidot_deferred_outer_anchor_duplicate_prefix(
                "[[a =\"x\"]]\n* [[a href=\"y\"]]",
                "[[a =\"x\"]]\n* ".len()
            )
            .is_some()
        );
    }

    #[test]
    fn unshielded_anchor_and_shielded_module_helpers_cover_breaks() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[module x]]\n[[/",
            "[[module x]]\n[[",
            "[[module x]]\n[[abc",
            "[[module x]]\n[[a href=\"#x\"]]x[[/a]]",
        ] {
            let tokenization = crate::tokenize(source);
            let parser = Parser::new(&tokenization, &page_info, &settings);
            let _ = wikidot_unshielded_anchor_has_closer(&parser, source.len());
            let _ = anchor_closers_eaten_by_code_token(&parser, 0);
        }
        assert!(!anchor_closers_eaten_by_code_token(
            &Parser::new(&crate::tokenize("[[/a"), &page_info, &settings),
            0
        ));
        assert!(!wikidot_unshielded_anchor_has_closer(
            &Parser::new(&crate::tokenize("plain"), &page_info, &settings),
            0
        ));
    }

    #[test]
    fn simulate_anchor_opener_covers_size_and_nested_states() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let huge = "a".repeat(65_537);
        let tokenization = crate::tokenize(&huge);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(wikidot_simulate_anchor_opener(&parser, 0).is_none());

        for source in [
            "[[a href=\"#x\"]]x[[/a]]",
            "[[a href=\"#x\"]][[a href=\"#y\"]]x[[/a]][[/a]]",
            "[[a href=\"#x\"]][[a href=\"#y\"]]x[[/a]]tail[[/a]]",
            "[[a href=\"#x\"]][[a href=\"#y\"]]x[[/a]]\n\n[[a href=\"#z\"]]y[[/a]][[/a]]",
            "[[a href=\"#x\"]][[a href=\"#y\"]]x[[/a]][[a href=\"#z\"]]y[[/a]]",
            "[[a href=\"#x\"]][[a href=\"#y\"]]x[[/a]]tail",
        ] {
            let tokenization = crate::tokenize(source);
            let parser = Parser::new(&tokenization, &page_info, &settings);
            let _ = wikidot_simulate_anchor_opener(&parser, 0);
        }
    }

    #[test]
    fn skip_scored_anchor_blank_leading_ws_covers_comment_break_and_update() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\n\n[!-- unclosed";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftComment
            && parser.current().token != Token::InputEnd
        {
            parser.step().expect("advance to comment");
        }
        wikidot_skip_scored_anchor_blank_leading_ws(&mut parser, 2);

        let source = "\n\n x\n[[/a]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span.start < 2 {
            parser.step().expect("advance to whitespace");
        }
        let before = parser.current().span.start;
        wikidot_skip_scored_anchor_blank_leading_ws(&mut parser, 2);
        assert!(parser.current().span.start >= before);
    }

    #[test]
    fn native_list_and_pipe_lookaheads_cover_input_end() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::InputEnd {
            parser.step().expect("advance to input end");
        }
        assert!(!wikidot_next_line_starts_native_list(&parser));
        assert!(!wikidot_next_line_starts_pipe_table_or_deflist(&parser));
        assert!(!wikidot_next_line_is_scored_anchor_inline_cont(&parser));
    }

    #[test]
    fn anchor_lookahead_helpers_cover_module_ranges_and_nested_scans() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[module x]]\nbody\n[[/module]]\n[[a href=\"#x\"]]x[[/a]]",
            "[[module x]]\nbody\n[[/module]]\n[[/a",
            "[[module x]]\nbody\n[[/module]]\n[[/",
            "[[module x]]\n[[/a]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token == Token::InputStart {
                parser.step().expect("advance past start");
            }
            let _ = wikidot_unshielded_anchor_has_closer(&parser, 0);
            let _ = anchor_closers_eaten_by_code_token(&parser, 0);
        }

        let nested = "[[a]] [[a]] [[a]] [[/a]] [[a]] [[/a]]";
        let opener = nested.find("[[a]] [[a]]").expect("nested opener");
        let _ = wikidot_nested_anchor_stays_literal(nested, opener);
        let _ = wikidot_nested_anchor_stays_literal(nested, nested.len());

        let source =
            "[[a href=\"#x\"]][[a href=\"#y\"]][[a href=\"#z\"]]x[[/a]][[/a]][[/a]]";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let _ = wikidot_simulate_anchor_opener(&parser, 0);
        for source in [
            "[[a href=\"#x\"]][[a href=\"#y\"]]x[[/a]][[a href=\"#z\"]]y[[/a]][[/a]]",
            "[[a href=\"#x\"]][[a href=\"#y\"]][[a href=\"#z\"]]x[[/a]][[/a]][[/a]]tail",
            "[[a href=\"#x\"]][[a href=\"#y\"]]x[[/a]][[/a]]tail",
        ] {
            let tokenization = crate::tokenize(source);
            let parser = Parser::new(&tokenization, &page_info, &settings);
            let _ = wikidot_simulate_anchor_opener(&parser, 0);
        }

        for source in [
            "[[a href=\"#y\"]]body[[/a]]x\n\ny[[/a]]",
            "[[a href=\"#y\"]]body[[/a]]x\n\ny\n\n[[/a]]",
        ] {
            let _ =
                wikidot_classify_scored_anchor_nested_unscored_split(source, 0, 0, 19);
        }
    }

    #[test]
    fn skip_blank_ws_helpers_cover_unclosed_comment_and_non_whitespace() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\n\n[!-- unclosed";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftComment
            && parser.current().token != Token::InputEnd
        {
            parser.step().expect("advance to comment");
        }
        wikidot_skip_scored_anchor_blank_leading_ws(&mut parser, 2);

        let source = "\n\nx";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span.start < 2 {
            parser.step().expect("advance to text");
        }
        wikidot_skip_scored_anchor_blank_leading_ws(&mut parser, 2);
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        wikidot_skip_scored_anchor_blank_leading_ws(&mut parser, 2);
    }
    #[test]
    fn lookahead_covers_nested_split_blank_tail_nested_opener_and_module_guard() {
        let source = "\u{5b}\u{5b}a]]\u{5b}\u{5b}a]]x\u{5b}\u{5b}/a]]\n\ny\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]";
        let first_end = "\u{5b}\u{5b}a]]".len();
        assert!(
            wikidot_classify_scored_anchor_nested_unscored_split(source, 0, 0, first_end)
                .is_none()
        );

        let nested = "x\u{5b}\u{5b}a]] \u{5b}\u{5b}a]] \u{5b}\u{5b}a]]\u{5b}\u{5b}/a]]\u{5b}\u{5b}a]]\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]";
        let outer_prefix = "x\u{5b}\u{5b}a]] ";
        let inner = outer_prefix.len();
        assert!(!wikidot_nested_anchor_stays_literal(nested, inner));

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for (source, expect_ranges) in [
            (
                "\u{5b}\u{5b}module x]]\n \n\u{5b}\u{5b}/module]]\n\u{5b}\u{5b}a href=\"#x\"]]x\u{5b}\u{5b}/a]]",
                false,
            ),
            (
                "\u{5b}\u{5b}module x]]\nbody\n\u{5b}\u{5b}/module]]\n\u{5b}\u{5b}a href=\"#x\"]]x\u{5b}\u{5b}/a]]",
                true,
            ),
        ] {
            let tokenization = crate::tokenize(source);
            let parser = Parser::new(&tokenization, &page_info, &settings);
            let shields = wikidot_accurate_anchor_shielded(&parser)
                .expect("module source shielded");
            assert_eq!(!shields.1.is_empty(), expect_ranges, "{source:?}");
        }
    }

    #[test]
    fn skip_blank_ws_covers_whitespace_without_closer_and_absent_closer() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in ["\n\n x", "\n\n x\n\u{5b}\u{5b}/a]]"] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().span.start < 2 {
                parser.step().expect("advance to whitespace");
            }
            wikidot_skip_scored_anchor_blank_leading_ws(&mut parser, 2);
            assert!(parser.current().span.start >= 2);
        }
    }

    #[test]
    fn lookahead_ws_list_end_of_input_guard() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\n ";
        let tokenization = crate::tokenize(source).with_tokens(vec![
            crate::parsing::ExtractedToken {
                token: Token::LineBreak,
                slice: "\n",
                span: 0..1,
            },
            crate::parsing::ExtractedToken {
                token: Token::Whitespace,
                slice: " ",
                span: 1..2,
            },
        ]);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!wikidot_next_line_starts_native_list(&parser));
        let _ = parser.step();
    }

    #[test]
    fn wikidot_skip_scored_anchor_blank_leading_ws_breaks_on_unclosed_comment() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "a\n\n[[a_]][!--";
        let tokenization = crate::tokenize(source).with_tokens(vec![
            crate::parsing::ExtractedToken {
                token: Token::LeftComment,
                slice: "[!--",
                span: 9..13,
            },
            crate::parsing::ExtractedToken {
                token: Token::InputEnd,
                slice: "",
                span: 13..13,
            },
        ]);
        let mut parser = Parser::new_with_recursion_limit_and_user_info(
            &tokenization,
            &page_info,
            &settings,
            0,
            &crate::render::SHARED_HANDLE,
        );
        let before = parser.current().span.start;
        wikidot_skip_scored_anchor_blank_leading_ws(&mut parser, 3);
        assert_eq!(parser.current().span.start, before);
    }
}
