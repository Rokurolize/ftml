/*
 * parsing/rule/impls/block/blocks/module/plan.rs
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

use super::rule::{
    hidden_at, hidden_precedence_ranges, simple_html_ranges, simple_inline_raw_ranges,
};
use crate::parsing::Parser;
use crate::parsing::rule::impls::block::blocks::form::wikidot_form_ranges;
use crate::wikidot_code::active_ranges_from_candidates;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

const MODULE_OPEN: &[u8] = b"[[module";
const MODULE654_OPEN: &[u8] = b"[[module654";
const MODULE_CLOSE: &[u8] = b"[[/module]]";

#[derive(Clone, Debug)]
enum Chunk {
    Raw {
        start: usize,
        end: usize,
    },
    Module654Tag {
        opener_start: usize,
    },
    Newline,
    Token {
        opener_start: usize,
        consumed_closer: Option<usize>,
    },
}

struct OpenerMatch {
    opener_start: usize,
    head_end_offset: usize,
    body_chunk: usize,
    body_offset: usize,
    keyword_exact_lower: bool,
}

struct CloserMatch {
    chunk_idx: usize,
    offset: usize,
}

struct SpanPos {
    chunk_idx: usize,
    offset: usize,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct ModulePlanEntry {
    pub(super) consumed_closer: Option<usize>,
    pub(super) synthetic_newline: bool,
}

#[derive(Debug)]
pub(crate) struct WikidotModulePlan {
    pub(super) entries: BTreeMap<usize, ModulePlanEntry>,
    pub(super) literal_upper: BTreeSet<usize>,
}

pub(super) fn build_wikidot_module_empty_plan(
    parser: &Parser<'_, '_>,
) -> WikidotModulePlan {
    let source = parser.full_text().inner();
    let hidden_ranges = hidden_precedence_ranges(parser);
    let candidates = parser.wikidot_code_candidates();
    let code_all = crate::preproc::merge_sorted_ranges(active_ranges_from_candidates(
        source,
        &candidates,
    ));
    let form_ranges = wikidot_form_ranges(source, &code_all);
    let raw_ranges = simple_inline_raw_ranges(source, 0, source.len());

    let code_ranges: Vec<Range<usize>> = code_all
        .iter()
        .filter(|range| {
            !range_contains_offset(&form_ranges, range.start)
                && !range_contains_offset(&raw_ranges, range.start)
        })
        .cloned()
        .collect();
    let html_ranges: Vec<Range<usize>> = simple_html_ranges(source)
        .into_iter()
        .filter(|range| {
            !range_contains_offset(&code_all, range.start)
                && !range_contains_offset(&form_ranges, range.start)
                && !range_contains_offset(&raw_ranges, range.start)
        })
        .collect();

    let mut chunks = vec![Chunk::Raw {
        start: 0,
        end: source.len(),
    }];
    let bytes = source.as_bytes();

    let mut skipped_upper = BTreeSet::new();
    let mut synthetic_openers = BTreeSet::new();
    for _ in 0..64 {
        crate::work::record_work(chunks.len());
        let (next, changed) = run_module_pass(
            bytes,
            &hidden_ranges,
            &code_ranges,
            &html_ranges,
            &chunks,
            &mut skipped_upper,
            &mut synthetic_openers,
        );
        chunks = next;
        if !changed {
            break;
        }
    }

    let final_chunks = run_module654_pass(bytes, &hidden_ranges, &chunks);

    let mut entries = BTreeMap::new();
    for chunk in final_chunks {
        if let Chunk::Token {
            opener_start,
            consumed_closer,
        } = chunk
        {
            entries.insert(
                opener_start,
                ModulePlanEntry {
                    consumed_closer,
                    synthetic_newline: synthetic_openers.contains(&opener_start),
                },
            );
        }
    }
    WikidotModulePlan {
        entries,
        literal_upper: skipped_upper,
    }
}

fn range_contains_offset(ranges: &[Range<usize>], offset: usize) -> bool {
    let idx = ranges.partition_point(|range| range.start <= offset);
    idx > 0 && offset < ranges[idx - 1].end
}

fn range_overlaps(ranges: &[Range<usize>], start: usize, end: usize) -> bool {
    let idx = ranges.partition_point(|range| range.end <= start);
    idx < ranges.len() && ranges[idx].start < end
}

fn is_module_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'/')
}

fn is_php_trim_byte(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | b'\0' | 0x0b)
}

fn chunk_ends_with_newline(chunk: &Chunk) -> bool {
    matches!(chunk, Chunk::Newline | Chunk::Token { .. })
}

fn parse_module_head_tail(
    bytes: &[u8],
    mut cursor: usize,
    end: usize,
    require_newline: bool,
    tabs_allowed_before_nl: bool,
) -> Option<(usize, usize)> {
    let sep_start = cursor;
    while cursor < end && bytes[cursor].is_ascii_whitespace() {
        cursor += 1;
    }
    if cursor == sep_start {
        return None;
    }

    let name_start = cursor;
    while cursor < end && is_module_name_byte(bytes[cursor]) {
        cursor += 1;
    }
    if cursor == name_start {
        return None;
    }

    if cursor < end && bytes[cursor].is_ascii_whitespace() {
        // The reference head regex backtracks its lazy attribute group, so
        // a "]]" inside a quoted attribute value does not end the head;
        // the head ends at the first "]]" that satisfies the end-of-line
        // requirement below.
        // Cap the backtracking scan at a generous line count so a page
        // full of unterminated module heads stays linear; real attribute
        // values span a handful of lines at most.
        let mut lines_left = 128_usize;
        while cursor + 1 < end {
            if require_newline && bytes[cursor] == b'\n' {
                lines_left = lines_left.saturating_sub(1);
                if lines_left == 0 {
                    return None;
                }
            }
            if bytes[cursor] == b']' && bytes[cursor + 1] == b']' {
                if !require_newline {
                    break;
                }
                let mut eol = cursor + 2;
                while eol < end
                    && (bytes[eol] == b' '
                        || (tabs_allowed_before_nl && bytes[eol] == b'\t'))
                {
                    eol += 1;
                }
                if eol < end && bytes[eol] == b'\r' {
                    eol += 1;
                }
                if eol < end && bytes[eol] == b'\n' {
                    return Some((cursor + 2, eol + 1));
                }
            }
            cursor += 1;
        }
    }
    if cursor + 1 >= end || bytes[cursor] != b']' || bytes[cursor + 1] != b']' {
        return None;
    }
    let after_brackets = cursor + 2;
    if !require_newline {
        return Some((after_brackets, after_brackets));
    }

    let mut eol = after_brackets;
    while eol < end
        && (bytes[eol] == b' ' || (tabs_allowed_before_nl && bytes[eol] == b'\t'))
    {
        eol += 1;
    }
    if eol < end && bytes[eol] == b'\r' {
        eol += 1;
    }
    (eol < end && bytes[eol] == b'\n').then_some((after_brackets, eol + 1))
}

fn parse_module_head_end(
    bytes: &[u8],
    start: usize,
    end: usize,
    is_654: bool,
    require_newline: bool,
    tabs_allowed_before_nl: bool,
) -> Option<(usize, usize)> {
    let keyword = if is_654 { MODULE654_OPEN } else { MODULE_OPEN };
    let slice = bytes.get(start..end)?;
    if slice.len() < keyword.len() + 4
        || !slice[..keyword.len()].eq_ignore_ascii_case(keyword)
    {
        return None;
    }
    parse_module_head_tail(
        bytes,
        start + keyword.len(),
        end,
        require_newline,
        tabs_allowed_before_nl,
    )
}

fn match_opener(
    bytes: &[u8],
    hidden_ranges: &[Range<usize>],
    chunks: &[Chunk],
    idx: usize,
    offset: usize,
    is_654: bool,
) -> Option<OpenerMatch> {
    match chunks[idx] {
        Chunk::Raw { start, end } => {
            if offset < start || offset >= end || hidden_at(hidden_ranges, offset) {
                return None;
            }
            if let Some((_, body_offset)) =
                parse_module_head_end(bytes, offset, end, is_654, true, is_654)
            {
                let keyword = if is_654 { MODULE654_OPEN } else { MODULE_OPEN };
                let keyword_exact_lower = bytes
                    .get(offset..offset + keyword.len())
                    .is_some_and(|slice| slice == keyword);
                return Some(OpenerMatch {
                    opener_start: offset,
                    head_end_offset: body_offset,
                    body_chunk: idx,
                    body_offset,
                    keyword_exact_lower,
                });
            }
            let (after_brackets, _) =
                parse_module_head_end(bytes, offset, end, is_654, false, is_654)?;
            if after_brackets == end
                && matches!(chunks.get(idx + 1), Some(Chunk::Newline))
            {
                let keyword = if is_654 { MODULE654_OPEN } else { MODULE_OPEN };
                let keyword_exact_lower = bytes
                    .get(offset..offset + keyword.len())
                    .is_some_and(|slice| slice == keyword);
                Some(OpenerMatch {
                    opener_start: offset,
                    head_end_offset: end,
                    body_chunk: idx + 2,
                    body_offset: 0,
                    keyword_exact_lower,
                })
            } else {
                None
            }
        }
        Chunk::Module654Tag { opener_start }
            if is_654 && let Some(&Chunk::Raw { start, end }) = chunks.get(idx + 1) =>
        {
            let (_, body_offset) = parse_module_head_tail(bytes, start, end, true, true)?;
            Some(OpenerMatch {
                opener_start,
                head_end_offset: body_offset,
                body_chunk: idx + 1,
                body_offset,
                keyword_exact_lower: true,
            })
        }
        _ => None,
    }
}

fn find_nonempty_closer(
    bytes: &[u8],
    hidden_ranges: &[Range<usize>],
    chunks: &[Chunk],
    start: SpanPos,
) -> Option<CloserMatch> {
    let mut has_body_byte = false;
    let mut at_line_start = true;
    let mut chunk_idx = start.chunk_idx;
    let mut offset = start.offset;

    while chunk_idx < chunks.len() {
        match chunks[chunk_idx] {
            Chunk::Raw {
                start: raw_start,
                end: raw_end,
            } => {
                let mut pos = if chunk_idx == start.chunk_idx {
                    offset.max(raw_start)
                } else {
                    raw_start
                };
                while pos < raw_end {
                    if at_line_start
                        && has_body_byte
                        && raw_end - pos >= MODULE_CLOSE.len()
                        && bytes[pos..pos + MODULE_CLOSE.len()]
                            .eq_ignore_ascii_case(MODULE_CLOSE)
                        && !hidden_at(hidden_ranges, pos)
                    {
                        return Some(CloserMatch {
                            chunk_idx,
                            offset: pos,
                        });
                    }
                    let nl = bytes[pos..raw_end].iter().position(|&b| b == b'\n');
                    match nl {
                        Some(rel) => {
                            crate::work::record_work(rel + 1);
                            pos += rel + 1;
                            has_body_byte = true;
                            at_line_start = true;
                        }
                        None => {
                            crate::work::record_work(raw_end - pos);
                            has_body_byte = true;
                            at_line_start = false;
                            pos = raw_end;
                        }
                    }
                }
            }
            Chunk::Token { .. } | Chunk::Newline => {
                crate::work::record_work(1);
                has_body_byte = true;
                at_line_start = true;
            }
            Chunk::Module654Tag { .. } => {
                crate::work::record_work(1);
                has_body_byte = true;
                at_line_start = false;
            }
        }
        chunk_idx += 1;
        offset = 0;
    }
    None
}

fn for_each_body_chunk(
    chunks: &[Chunk],
    start: &SpanPos,
    end: &CloserMatch,
    mut f: impl FnMut(&Chunk, usize, usize),
) {
    for (idx, chunk) in chunks
        .iter()
        .enumerate()
        .take(end.chunk_idx + 1)
        .skip(start.chunk_idx)
    {
        match *chunk {
            Chunk::Raw {
                start: raw_start,
                end: raw_end,
            } => {
                let lo = if idx == start.chunk_idx {
                    start.offset.max(raw_start)
                } else {
                    raw_start
                };
                let hi = if idx == end.chunk_idx {
                    end.offset.min(raw_end)
                } else {
                    raw_end
                };
                if lo < hi {
                    f(chunk, lo, hi);
                }
            }
            _ => f(chunk, 0, 0),
        }
    }
}

fn push_raw_slice(out: &mut Vec<Chunk>, start: usize, end: usize) {
    if start < end {
        if let Some(Chunk::Raw { end: prev_end, .. }) = out.last_mut()
            && *prev_end == start
        {
            *prev_end = end;
            return;
        }
        out.push(Chunk::Raw { start, end });
    }
}

fn push_body_with_inline_newlines(
    bytes: &[u8],
    hidden_ranges: &[Range<usize>],
    chunks: &[Chunk],
    start: &SpanPos,
    end: &CloserMatch,
    out: &mut Vec<Chunk>,
    synthetic_openers: &mut BTreeSet<usize>,
) {
    let mut at_line_start = true;
    for_each_body_chunk(chunks, start, end, |chunk, lo, hi| match *chunk {
        Chunk::Raw { .. } => {
            let mut copied = lo;
            let mut pos = lo;
            while pos < hi {
                if at_line_start
                    && !hidden_at(hidden_ranges, pos)
                    && let Some((after_brackets, _)) =
                        parse_module_head_end(bytes, pos, hi, false, false, false)
                {
                    let mut look = after_brackets;
                    while look < hi && bytes[look] == b' ' {
                        look += 1;
                    }
                    let has_nl = look < hi
                        && (bytes[look] == b'\n'
                            || (bytes[look] == b'\r'
                                && bytes.get(look + 1) == Some(&b'\n')));
                    if !has_nl {
                        synthetic_openers.insert(pos);
                        push_raw_slice(out, copied, after_brackets);
                        out.push(Chunk::Newline);
                        copied = after_brackets;
                        pos = after_brackets;
                        at_line_start = true;
                        continue;
                    }
                }
                let next = bytes[pos..hi]
                    .iter()
                    .position(|&b| b == b'\n')
                    .map(|rel| pos + rel + 1);
                at_line_start = next.is_some();
                pos = next.unwrap_or(hi);
            }
            push_raw_slice(out, copied, hi);
        }
        Chunk::Token { .. } | Chunk::Newline => {
            out.push(chunk.clone());
            at_line_start = true;
        }
        Chunk::Module654Tag { .. } => {
            out.push(chunk.clone());
            at_line_start = false;
        }
    });
}

fn body_has_inner_module_opener(
    bytes: &[u8],
    hidden_ranges: &[Range<usize>],
    chunks: &[Chunk],
    start: &SpanPos,
    end: &CloserMatch,
) -> bool {
    let mut found = false;
    visit_inner_module_openers(bytes, hidden_ranges, chunks, start, end, |_| {
        found = true;
    });
    found
}

fn record_inner_module_openers(
    bytes: &[u8],
    hidden_ranges: &[Range<usize>],
    chunks: &[Chunk],
    start: &SpanPos,
    end: &CloserMatch,
    out: &mut BTreeSet<usize>,
) {
    visit_inner_module_openers(bytes, hidden_ranges, chunks, start, end, |pos| {
        out.insert(pos);
    });
}

fn visit_inner_module_openers(
    bytes: &[u8],
    hidden_ranges: &[Range<usize>],
    chunks: &[Chunk],
    start: &SpanPos,
    end: &CloserMatch,
    mut on_opener: impl FnMut(usize),
) {
    let end_with_closer = CloserMatch {
        chunk_idx: end.chunk_idx,
        offset: end.offset + MODULE_CLOSE.len(),
    };
    let mut at_line_start = true;
    for_each_body_chunk(
        chunks,
        start,
        &end_with_closer,
        |chunk, lo, hi| match *chunk {
            Chunk::Raw { .. } => {
                let mut pos = lo;
                while pos < hi {
                    if at_line_start
                        && !hidden_at(hidden_ranges, pos)
                        && parse_module_head_end(bytes, pos, hi, false, false, false)
                            .is_some()
                    {
                        on_opener(pos);
                    }
                    match bytes[pos..hi].iter().position(|&b| b == b'\n') {
                        Some(rel) => {
                            pos += rel + 1;
                            at_line_start = true;
                        }
                        None => {
                            at_line_start = false;
                            break;
                        }
                    }
                }
            }
            Chunk::Token { .. } | Chunk::Newline => at_line_start = true,
            Chunk::Module654Tag { .. } => at_line_start = false,
        },
    );
}

fn push_range(
    chunks: &[Chunk],
    start: &SpanPos,
    end_chunk: usize,
    end_offset: usize,
    out: &mut Vec<Chunk>,
) {
    for (idx, chunk) in chunks
        .iter()
        .enumerate()
        .take(end_chunk + 1)
        .skip(start.chunk_idx)
    {
        match *chunk {
            Chunk::Raw {
                start: raw_start,
                end: raw_end,
            } => {
                let lo = if idx == start.chunk_idx {
                    start.offset.max(raw_start)
                } else {
                    raw_start
                };
                let hi = if idx == end_chunk {
                    end_offset.min(raw_end)
                } else {
                    raw_end
                };
                push_raw_slice(out, lo, hi);
            }
            _ => out.push(chunk.clone()),
        }
    }
}

fn run_module_pass(
    bytes: &[u8],
    hidden_ranges: &[Range<usize>],
    code_ranges: &[Range<usize>],
    html_ranges: &[Range<usize>],
    chunks: &[Chunk],
    skipped_upper: &mut BTreeSet<usize>,
    synthetic_openers: &mut BTreeSet<usize>,
) -> (Vec<Chunk>, bool) {
    let mut out = Vec::with_capacity(chunks.len());
    let mut changed = false;
    let mut idx = 0usize;
    let mut offset = 0usize;
    let mut at_line_start = true;

    while idx < chunks.len() {
        crate::work::record_work(1);
        match chunks[idx] {
            Chunk::Raw {
                start: raw_start,
                end: raw_end,
            } => {
                let pos = offset.max(raw_start);
                if pos >= raw_end {
                    idx += 1;
                    offset = 0;
                    continue;
                }
                if at_line_start
                    && !skipped_upper.contains(&pos)
                    && let Some(opener) =
                        match_opener(bytes, hidden_ranges, chunks, idx, pos, false)
                {
                    let body_start = SpanPos {
                        chunk_idx: opener.body_chunk,
                        offset: opener.body_offset,
                    };
                    let closer = find_nonempty_closer(
                        bytes,
                        hidden_ranges,
                        chunks,
                        SpanPos {
                            chunk_idx: body_start.chunk_idx,
                            offset: body_start.offset,
                        },
                    );
                    match closer {
                        Some(closer) => {
                            let mut has_module_token = false;
                            let mut has_html = false;
                            let mut has_code = false;
                            let mut ws_only = true;
                            for_each_body_chunk(
                                chunks,
                                &body_start,
                                &closer,
                                |chunk, lo, hi| match *chunk {
                                    Chunk::Raw { .. } => {
                                        if ws_only
                                            && !bytes[lo..hi]
                                                .iter()
                                                .all(|&b| is_php_trim_byte(b))
                                        {
                                            ws_only = false;
                                        }
                                        if !has_html
                                            && range_overlaps(html_ranges, lo, hi)
                                        {
                                            has_html = true;
                                        }
                                        if !has_code
                                            && range_overlaps(code_ranges, lo, hi)
                                        {
                                            has_code = true;
                                        }
                                    }
                                    Chunk::Token { .. } => {
                                        has_module_token = true;
                                        ws_only = false;
                                    }
                                    Chunk::Module654Tag { .. } => {
                                        ws_only = false;
                                    }
                                    Chunk::Newline => {}
                                },
                            );

                            let closer_end = closer.offset + MODULE_CLOSE.len();
                            if ws_only || has_html || has_module_token {
                                out.push(Chunk::Token {
                                    opener_start: opener.opener_start,
                                    consumed_closer: None,
                                });
                                push_range(
                                    chunks,
                                    &body_start,
                                    closer.chunk_idx,
                                    closer_end,
                                    &mut out,
                                );
                                changed = true;
                            } else if body_has_inner_module_opener(
                                bytes,
                                hidden_ranges,
                                chunks,
                                &body_start,
                                &closer,
                            ) {
                                if opener.keyword_exact_lower {
                                    out.push(Chunk::Module654Tag {
                                        opener_start: opener.opener_start,
                                    });
                                    let head_tail_start =
                                        opener.opener_start + MODULE_OPEN.len();
                                    push_raw_slice(
                                        &mut out,
                                        head_tail_start,
                                        opener.head_end_offset,
                                    );
                                    if opener.body_chunk != idx {
                                        out.push(Chunk::Newline);
                                    }
                                    push_body_with_inline_newlines(
                                        bytes,
                                        hidden_ranges,
                                        chunks,
                                        &body_start,
                                        &closer,
                                        &mut out,
                                        synthetic_openers,
                                    );
                                    push_raw_slice(&mut out, closer.offset, closer_end);
                                    changed = true;
                                } else {
                                    skipped_upper.insert(opener.opener_start);
                                    record_inner_module_openers(
                                        bytes,
                                        hidden_ranges,
                                        chunks,
                                        &body_start,
                                        &closer,
                                        skipped_upper,
                                    );
                                    push_range(
                                        chunks,
                                        &SpanPos {
                                            chunk_idx: idx,
                                            offset: pos,
                                        },
                                        closer.chunk_idx,
                                        closer_end,
                                        &mut out,
                                    );
                                }
                            } else if has_code {
                                out.push(Chunk::Token {
                                    opener_start: opener.opener_start,
                                    consumed_closer: None,
                                });
                                push_range(
                                    chunks,
                                    &body_start,
                                    closer.chunk_idx,
                                    closer_end,
                                    &mut out,
                                );
                                changed = true;
                            } else {
                                out.push(Chunk::Token {
                                    opener_start: opener.opener_start,
                                    consumed_closer: Some(closer.offset),
                                });
                                changed = true;
                            }
                            idx = closer.chunk_idx;
                            offset = closer_end;
                            at_line_start = false;
                            continue;
                        }
                        None => {
                            out.push(Chunk::Token {
                                opener_start: opener.opener_start,
                                consumed_closer: None,
                            });
                            changed = true;
                            idx = opener.body_chunk;
                            offset = opener.body_offset;
                            at_line_start = true;
                            continue;
                        }
                    }
                }

                match bytes[pos..raw_end].iter().position(|&b| b == b'\n') {
                    Some(rel) => {
                        let next_pos = pos + rel + 1;
                        push_raw_slice(&mut out, pos, next_pos);
                        offset = next_pos;
                        at_line_start = true;
                    }
                    None => {
                        push_raw_slice(&mut out, pos, raw_end);
                        at_line_start = false;
                        idx += 1;
                        offset = 0;
                    }
                }
            }
            _ => {
                at_line_start = chunk_ends_with_newline(&chunks[idx]);
                out.push(chunks[idx].clone());
                idx += 1;
                offset = 0;
            }
        }
    }

    (out, changed)
}

fn run_module654_pass(
    bytes: &[u8],
    hidden_ranges: &[Range<usize>],
    chunks: &[Chunk],
) -> Vec<Chunk> {
    let mut out = Vec::with_capacity(chunks.len());
    let mut idx = 0usize;
    let mut offset = 0usize;
    let mut at_line_start = true;

    while idx < chunks.len() {
        crate::work::record_work(1);
        let pos = match chunks[idx] {
            Chunk::Raw { start, end } => {
                let p = offset.max(start);
                if p >= end {
                    idx += 1;
                    offset = 0;
                    continue;
                }
                p
            }
            _ => 0,
        };

        if at_line_start
            && let Some(opener) =
                match_opener(bytes, hidden_ranges, chunks, idx, pos, true)
        {
            let body_start = SpanPos {
                chunk_idx: opener.body_chunk,
                offset: opener.body_offset,
            };
            let closer = find_nonempty_closer(
                bytes,
                hidden_ranges,
                chunks,
                SpanPos {
                    chunk_idx: body_start.chunk_idx,
                    offset: body_start.offset,
                },
            );
            match closer {
                Some(closer) => {
                    let closer_end = closer.offset + MODULE_CLOSE.len();
                    out.push(Chunk::Token {
                        opener_start: opener.opener_start,
                        consumed_closer: Some(closer.offset),
                    });
                    idx = closer.chunk_idx;
                    offset = closer_end;
                    at_line_start = false;
                    continue;
                }
                None => {
                    out.push(Chunk::Token {
                        opener_start: opener.opener_start,
                        consumed_closer: None,
                    });
                    idx = opener.body_chunk;
                    offset = opener.body_offset;
                    at_line_start = true;
                    continue;
                }
            }
        }

        match chunks[idx] {
            Chunk::Raw { end: raw_end, .. } => {
                match bytes[pos..raw_end].iter().position(|&b| b == b'\n') {
                    Some(rel) => {
                        let next_pos = pos + rel + 1;
                        push_raw_slice(&mut out, pos, next_pos);
                        offset = next_pos;
                        at_line_start = true;
                    }
                    None => {
                        push_raw_slice(&mut out, pos, raw_end);
                        at_line_start = false;
                        idx += 1;
                        offset = 0;
                    }
                }
            }
            _ => {
                at_line_start = chunk_ends_with_newline(&chunks[idx]);
                out.push(chunks[idx].clone());
                idx += 1;
                offset = 0;
            }
        }
    }

    out
}

pub(super) fn has_later_line_start_module_closer_outside_hidden(
    bytes: &[u8],
    hidden_ranges: &[Range<usize>],
    from: usize,
) -> bool {
    let mut pos = from;
    while pos < bytes.len() {
        let at_line_start = pos == 0 || bytes[pos - 1] == b'\n';
        if at_line_start
            && bytes.len() - pos >= MODULE_CLOSE.len()
            && bytes[pos..pos + MODULE_CLOSE.len()].eq_ignore_ascii_case(MODULE_CLOSE)
            && !hidden_at(hidden_ranges, pos)
        {
            return true;
        }
        match bytes[pos..].iter().position(|&b| b == b'\n') {
            Some(rel) => pos += rel + 1,
            None => break,
        }
    }
    false
}
