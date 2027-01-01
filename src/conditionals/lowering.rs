/*
 * conditionals/lowering.rs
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

use super::source::ComposedSource;
use crate::layout::Layout;
use crate::wikidot_raw_escape::{
    LEFT_GUILLEMET_SENTINEL_STR, RIGHT_GUILLEMET_SENTINEL_STR, RawSpan, RawSpanKind,
    raw_spans,
};
use std::fmt::Write;
use std::ops::Range;

#[cfg(test)]
thread_local! {
    static SCAN_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) fn reset_scan_steps() {
    SCAN_STEPS.with(|steps| steps.set(0));
}

#[cfg(test)]
pub(super) fn scan_steps() -> usize {
    SCAN_STEPS.with(std::cell::Cell::get)
}

#[allow(unused_variables)]
#[inline]
fn note_scan_step(count: usize) {
    #[cfg(test)]
    SCAN_STEPS.with(|steps| steps.set(steps.get() + count));
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum OpaqueKind {
    Code,
    Html,
    Math,
    Embed,
    Form,
    Comment,
    KeptComment,
}

#[derive(Clone)]
struct OpaqueBlock {
    full: Range<usize>,
    body: Range<usize>,
    kind: OpaqueKind,
}

#[derive(Default)]
struct SyntaxClosers {
    html: Vec<(usize, usize)>,
    math: Vec<(usize, usize)>,
    textual_math: Vec<(usize, usize)>,
    last_own_line_math: Option<usize>,
    embed: Vec<(usize, usize)>,
    form: Vec<(usize, usize)>,
    bold: Vec<(usize, usize)>,
    code: Vec<(usize, usize)>,
    raw: Vec<(usize, usize)>,
    comment: Vec<usize>,
}

struct NextBytesCursor<'a> {
    bytes: &'a [u8],
    needle: &'static [u8],
    scanned_from: usize,
    found: Option<usize>,
}

impl<'a> NextBytesCursor<'a> {
    fn new(bytes: &'a [u8], needle: &'static [u8]) -> Self {
        Self {
            bytes,
            needle,
            scanned_from: usize::MAX,
            found: None,
        }
    }

    fn next_at(&mut self, from: usize) -> Option<usize> {
        if self.scanned_from <= from {
            match self.found {
                None => return None,
                Some(pos) if pos >= from => return Some(pos),
                Some(_) => {}
            }
        }
        let tail = self.bytes.get(from..)?;
        let rel = if self.needle.len() == 1 {
            memchr::memchr(self.needle[0], tail)
        } else {
            memchr::memmem::find(tail, self.needle)
        };
        let found = rel.map(|offset| from + offset);
        note_scan_step(rel.unwrap_or(tail.len()) + 1);
        self.scanned_from = from;
        self.found = found;
        found
    }
}

struct NextLineBreakCursor<'a> {
    bytes: &'a [u8],
    scanned_from: usize,
    found: Option<usize>,
}

impl<'a> NextLineBreakCursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            scanned_from: usize::MAX,
            found: None,
        }
    }

    fn next_at(&mut self, from: usize) -> Option<usize> {
        if self.scanned_from <= from {
            match self.found {
                None => return None,
                Some(pos) if pos >= from => return Some(pos),
                Some(_) => {}
            }
        }
        let tail = self.bytes.get(from..)?;
        let rel = memchr::memchr2(b'\n', b'\r', tail);
        let found = rel.map(|offset| from + offset);
        note_scan_step(rel.unwrap_or(tail.len()) + 1);
        self.scanned_from = from;
        self.found = found;
        found
    }
}

pub(super) fn lower_for_parse(
    source: &ComposedSource,
    syntax: &str,
    layout: Layout,
) -> String {
    let text = source.text();
    let encoded = build_encode_mask(source, syntax);
    let mut closers = index_closers(syntax, layout);
    let blocks = find_opaque_blocks(text, syntax, layout, &mut closers);
    debug_assert!(
        blocks
            .windows(2)
            .all(|pair| pair[0].full.end <= pair[1].full.start)
    );
    debug_assert!(blocks.iter().all(|block| {
        block.full.start <= block.body.start
            && block.body.start <= block.body.end
            && block.body.end <= block.full.end
    }));
    let opaque_full: Vec<Range<usize>> =
        blocks.iter().map(|block| block.full.clone()).collect();
    let raw_spans = raw_spans(syntax, &opaque_full);
    let raw_block_bodies =
        find_raw_block_bodies(syntax, &opaque_full, &raw_spans, &closers.raw);
    let comment_raw_spans = if blocks
        .iter()
        .any(|block| block.kind == OpaqueKind::KeptComment)
    {
        crate::wikidot_raw_escape::raw_spans(syntax, &[])
    } else {
        Vec::new()
    };
    let hazards = build_hazards(
        text,
        &blocks,
        &raw_block_bodies,
        &comment_raw_spans,
        &encoded,
    );

    let mut output = String::with_capacity(text.len());
    let mut cursor = 0usize;
    let mut block_index = 0usize;
    let mut raw_index = 0usize;

    while cursor < text.len() {
        while blocks
            .get(block_index)
            .is_some_and(|block| block.full.end <= cursor)
        {
            block_index += 1;
        }
        while raw_spans
            .get(raw_index)
            .is_some_and(|span| span.end <= cursor)
        {
            raw_index += 1;
        }

        if let Some(block) = blocks
            .get(block_index)
            .filter(|block| block.full.start == cursor)
        {
            emit_opaque_block(&mut output, text, block, &hazards);
            cursor = block.full.end;
            continue;
        }

        if let Some(span) = raw_spans.get(raw_index).filter(|span| span.start == cursor) {
            let next_raw_start = raw_spans.get(raw_index + 1).map(|next| next.start);
            emit_raw_span(
                &mut output,
                text,
                syntax,
                *span,
                next_raw_start,
                &encoded,
                &hazards,
            );
            cursor = span.end;
            continue;
        }

        let next_block = blocks
            .get(block_index)
            .map_or(text.len(), |block| block.full.start);
        let next_raw = raw_spans
            .get(raw_index)
            .map_or(text.len(), |span| span.start);
        let limit = next_block.min(next_raw);
        emit_prose_segment(&mut output, text, cursor..limit, &encoded);
        cursor = limit;
    }

    output
}

fn build_encode_mask(source: &ComposedSource, syntax: &str) -> Vec<bool> {
    let text = source.text().as_bytes();
    let syntax_bytes = syntax.as_bytes();
    let mut encoded = vec![false; text.len()];
    for span in source.origins() {
        for offset in span.range.clone() {
            encoded[offset] = span.is_literal() || syntax_bytes[offset] != text[offset];
        }
    }
    encoded
}

fn emit_opaque_block(
    output: &mut String,
    text: &str,
    block: &OpaqueBlock,
    hazards: &[bool],
) {
    output.push_str(&text[block.full.start..block.body.start]);
    let mut literal = false;
    for (offset, character) in text[block.body.clone()].char_indices() {
        let pos = block.body.start + offset;
        let encode = hazards[pos];
        if encode != literal {
            output.push_str(if encode { "@<" } else { ">@" });
            literal = encode;
        }
        if encode {
            write!(output, "&#{};", u32::from(character)).expect("write to String");
        } else {
            output.push(character);
        }
    }
    if literal {
        output.push_str(">@");
    }
    output.push_str(&text[block.body.end..block.full.end]);
}

fn emit_raw_span(
    output: &mut String,
    text: &str,
    syntax: &str,
    span: RawSpan,
    next_raw_start: Option<usize>,
    encoded: &[bool],
    hazards: &[bool],
) {
    match span.kind {
        RawSpanKind::Angle => {
            let opener_len = if syntax[span.start..].starts_with("@<") {
                2
            } else {
                1 + LEFT_GUILLEMET_SENTINEL_STR.len()
            };
            let closer_len = if syntax[..span.end].ends_with(">@") {
                2
            } else {
                1 + RIGHT_GUILLEMET_SENTINEL_STR.len()
            };
            let opener = &text[span.start..span.start + opener_len];
            let closer = &text[span.end - closer_len..span.end];
            emit_angle_body(
                output,
                text,
                span.start + opener_len..span.end - closer_len,
                opener,
                closer,
                false,
                encoded,
                hazards,
            );
        }
        RawSpanKind::DoubledAt { .. } => {
            let crosses_line = span.end >= span.start + 5
                && text.as_bytes()[span.end - 3] == b'\n'
                && !encoded[span.end - 3];
            let body_start = span.start + 2;
            let body_end = if crosses_line {
                span.end - 3
            } else {
                span.end - 2
            };
            let lift =
                text[body_start..body_end]
                    .char_indices()
                    .any(|(offset, character)| {
                        let pos = body_start + offset;
                        encoded[pos]
                            && (is_double_at_raw_breaker(character) || hazards[pos])
                    });
            if !lift {
                output.push_str(&text[span.start..span.end]);
                return;
            }
            emit_angle_body(
                output,
                text,
                body_start..body_end,
                "@<",
                ">@",
                true,
                encoded,
                hazards,
            );
            if crosses_line {
                output.push_str("@@\n@@");
            } else if next_raw_start.is_none_or(|next| next > span.end)
                && syntax.as_bytes().get(span.end) == Some(&b'@')
            {
                output.push_str("@@@@");
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_angle_body(
    output: &mut String,
    text: &str,
    body: Range<usize>,
    opener: &str,
    closer: &str,
    encode_all: bool,
    encoded: &[bool],
    hazards: &[bool],
) {
    output.push_str(opener);
    let mut chars = text[body.clone()].char_indices().peekable();
    while let Some((offset, character)) = chars.next() {
        let pos = body.start + offset;
        let encode = encode_all || encoded[pos];
        if encode && character == '\r' {
            if let Some(&(next_offset, '\n')) = chars.peek()
                && (encode_all || encoded[body.start + next_offset])
            {
                chars.next();
            }
            output.push_str("&#10;");
        } else if encode && character == '\n' {
            output.push_str("&#10;");
        } else if encode && (needs_angle_raw_entity(character) || hazards[pos]) {
            write!(output, "&#{};", u32::from(character)).expect("write to String");
        } else {
            output.push(character);
        }
    }
    output.push_str(closer);
}

fn emit_prose_segment(
    output: &mut String,
    text: &str,
    range: Range<usize>,
    encoded: &[bool],
) {
    let mut literal = false;
    let mut chars = text[range.clone()].char_indices().peekable();
    while let Some((offset, character)) = chars.next() {
        let pos = range.start + offset;
        let encode = encoded[pos];
        if !encode {
            if literal {
                output.push_str(">@");
                literal = false;
                if character == '@' {
                    output.push('\0');
                }
            }
            output.push(character);
            continue;
        }

        if !literal {
            if output.ends_with('@') {
                output.push('\0');
            }
            output.push_str("@<");
            literal = true;
        }
        if character == '\r' {
            if let Some(&(next_offset, '\n')) = chars.peek()
                && encoded[range.start + next_offset]
            {
                chars.next();
            }
            output.push_str("&#10;");
        } else if character == '\n' {
            output.push_str("&#10;");
        } else if is_prose_literal_passthrough(character) {
            output.push(character);
        } else {
            write!(output, "&#{};", u32::from(character)).expect("write to String");
        }
    }
    if literal {
        output.push_str(">@");
    }
}

fn index_closers(syntax: &str, layout: Layout) -> SyntaxClosers {
    let bytes = syntax.as_bytes();
    let legacy = layout.legacy();
    let mut closers = SyntaxClosers::default();

    for start in memchr::memmem::find_iter(bytes, b"[[/") {
        note_scan_step(1);
        if legacy && let Some(end) = bold_closer_end(syntax, start) {
            closers.bold.push((start, end));
        }
        let mut pos = start + 3;
        if !legacy {
            while bytes.get(pos).is_some_and(|b| matches!(b, b' ' | b'\t')) {
                pos += 1;
            }
        }
        let word_start = pos;
        while bytes.get(pos).is_some_and(u8::is_ascii_alphabetic) {
            pos += 1;
        }
        let word = &syntax[word_start..pos];
        if !legacy {
            while bytes.get(pos).is_some_and(|b| matches!(b, b' ' | b'\t')) {
                pos += 1;
            }
        }
        if !syntax[pos..].starts_with("]]") {
            continue;
        }
        let end = pos + 2;
        if word.eq_ignore_ascii_case("html") {
            if !legacy || bytes.get(end).is_none_or(u8::is_ascii_whitespace) {
                closers.html.push((start, end));
            }
        } else if word.eq_ignore_ascii_case("math") {
            if legacy {
                closers.textual_math.push((start, end));
                if start > 0 && bytes[start - 1] == b'\n' {
                    let tail = syntax[end..].trim_start_matches([' ', '\t']);
                    if tail.is_empty() || tail.starts_with(['\n', '\r']) {
                        closers.last_own_line_math = Some(start);
                    }
                }
            }
            if !legacy
                || (start > 0
                    && bytes[start - 1] == b'\n'
                    && bytes.get(end).is_none_or(|b| {
                        matches!(b, b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c)
                    }))
            {
                closers.math.push((start, end));
            }
        } else if legacy
            && (word.eq_ignore_ascii_case("embed")
                || word.eq_ignore_ascii_case("embedvideo")
                || word.eq_ignore_ascii_case("embedaudio"))
        {
            closers.embed.push((start, end));
        } else if word.eq_ignore_ascii_case("form") {
            if !legacy
                || (start > 0
                    && bytes[start - 1] == b'\n'
                    && bytes.get(end).is_none_or(|b| matches!(b, b'\n' | b'\r')))
            {
                closers.form.push((start, end));
            }
        } else if !legacy && word.eq_ignore_ascii_case("code") {
            closers.code.push((start, end));
        } else if word.eq_ignore_ascii_case("raw") {
            closers.raw.push((start, end));
        }
    }

    if memchr::memmem::find(bytes, b"[!--").is_some() {
        for pos in memchr::memmem::find_iter(bytes, b"--]") {
            note_scan_step(1);
            closers.comment.push(pos);
        }
    }

    closers
}

fn bold_closer_end(syntax: &str, start: usize) -> Option<usize> {
    let mut pos = start + 3;
    while let Some(character) = syntax[pos..].chars().next()
        && character.is_whitespace()
    {
        note_scan_step(character.len_utf8());
        pos += character.len_utf8();
    }
    let word_start = pos;
    while syntax
        .as_bytes()
        .get(pos)
        .is_some_and(u8::is_ascii_alphabetic)
    {
        note_scan_step(1);
        pos += 1;
    }
    if !syntax[word_start..pos].eq_ignore_ascii_case("bold") {
        return None;
    }
    while let Some(character) = syntax[pos..].chars().next()
        && character.is_whitespace()
    {
        note_scan_step(character.len_utf8());
        pos += character.len_utf8();
    }
    syntax[pos..].starts_with("]]").then_some(pos + 2)
}

fn filter_closers_outside(closers: &mut Vec<(usize, usize)>, excluded: &[Range<usize>]) {
    if excluded.is_empty() {
        return;
    }
    let mut ex_idx = 0usize;
    closers.retain(|&(start, _)| {
        while excluded.get(ex_idx).is_some_and(|range| range.end <= start) {
            ex_idx += 1;
        }
        !excluded
            .get(ex_idx)
            .is_some_and(|range| range.start <= start)
    });
}

fn filter_offsets_outside(offsets: &mut Vec<usize>, excluded: &[Range<usize>]) {
    if excluded.is_empty() {
        return;
    }
    let mut ex_idx = 0usize;
    offsets.retain(|&pos| {
        while excluded.get(ex_idx).is_some_and(|range| range.end <= pos) {
            ex_idx += 1;
        }
        !excluded.get(ex_idx).is_some_and(|range| range.start <= pos)
    });
}

fn merge_sorted_ranges(a: &[Range<usize>], b: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(a.len() + b.len());
    let (mut i, mut j) = (0usize, 0usize);
    while i < a.len() || j < b.len() {
        let next = if j == b.len() || (i < a.len() && a[i].start <= b[j].start) {
            i += 1;
            a[i - 1].clone()
        } else {
            j += 1;
            b[j - 1].clone()
        };
        if let Some(last) = merged.last_mut()
            && next.start <= last.end
        {
            last.end = last.end.max(next.end);
        } else {
            merged.push(next);
        }
    }
    merged
}

fn next_closer(
    closers: &[(usize, usize)],
    index: &mut usize,
    from: usize,
) -> Option<(usize, usize)> {
    while closers.get(*index).is_some_and(|&(start, _)| start < from) {
        note_scan_step(1);
        *index += 1;
    }
    closers.get(*index).copied()
}

fn next_offset(offsets: &[usize], index: &mut usize, from: usize) -> Option<usize> {
    while offsets.get(*index).is_some_and(|&pos| pos < from) {
        note_scan_step(1);
        *index += 1;
    }
    offsets.get(*index).copied()
}

fn collect_wikidot_form_ranges(
    syntax: &str,
    code_ranges: &[Range<usize>],
    form_closers: &[(usize, usize)],
) -> Vec<Range<usize>> {
    let bytes = syntax.as_bytes();
    let mut ranges = Vec::new();
    let mut cursor = 0usize;
    let mut code_idx = 0usize;
    let mut form_ci = 0usize;

    while cursor < bytes.len() {
        note_scan_step(1);
        while code_ranges
            .get(code_idx)
            .is_some_and(|range| range.end <= cursor)
        {
            code_idx += 1;
        }
        if let Some(range) = code_ranges
            .get(code_idx)
            .filter(|range| range.start <= cursor)
        {
            cursor = range.end;
            continue;
        }
        let at_line_start = cursor == 0 || bytes[cursor - 1] == b'\n';
        if at_line_start
            && let Some(body_start) = wikidot_form_opener_body_start(syntax, cursor)
            && let Some((_, close_end)) =
                next_closer(form_closers, &mut form_ci, body_start)
        {
            ranges.push(cursor..close_end);
            cursor = close_end;
            continue;
        }
        cursor = memchr::memchr(b'\n', &bytes[cursor..])
            .map_or(bytes.len(), |rel| cursor + rel + 1);
    }

    ranges
}

fn collect_wikidot_html_ranges(
    syntax: &str,
    excluded: &[Range<usize>],
    comments: &[Range<usize>],
    html_closers: &[(usize, usize)],
) -> Vec<Range<usize>> {
    let bytes = syntax.as_bytes();
    let mut ranges = Vec::new();
    let mut cursor = 0usize;
    let mut ex_idx = 0usize;
    let mut comment_idx = 0usize;
    let mut html_ci = 0usize;
    let mut bibliography_depth = 0usize;
    let mut after_footnote_close = false;
    let mut rbrackets = NextBytesCursor::new(bytes, b"]");
    let mut open_brackets = NextBytesCursor::new(bytes, b"[[");
    let mut close_brackets = NextBytesCursor::new(bytes, b"]]");

    while cursor < bytes.len() {
        note_scan_step(1);
        while excluded
            .get(ex_idx)
            .is_some_and(|range| range.end <= cursor)
        {
            ex_idx += 1;
        }
        while comments
            .get(comment_idx)
            .is_some_and(|range| range.end <= cursor)
        {
            comment_idx += 1;
        }
        if let Some(range) = comments
            .get(comment_idx)
            .filter(|range| range.start <= cursor)
        {
            cursor = range.end;
            after_footnote_close = false;
            continue;
        }
        if let Some(range) = excluded.get(ex_idx).filter(|range| range.start <= cursor) {
            cursor = range.end;
            after_footnote_close = false;
            continue;
        }
        match bytes[cursor] {
            b'[' if bytes[cursor..].starts_with(b"[[") => {
                let at_line_start = cursor == 0 || bytes[cursor - 1] == b'\n';
                if bibliography_depth == 0
                    && (at_line_start || after_footnote_close)
                    && let Some(opener_end) =
                        bracket_head_end(syntax, cursor, "html", &mut rbrackets)
                    && let Some((_, close_end)) =
                        next_closer(html_closers, &mut html_ci, opener_end)
                {
                    ranges.push(cursor..close_end);
                    cursor = close_end;
                    after_footnote_close = false;
                    continue;
                }

                if at_line_start && exact_marker_at(syntax, cursor, "[[bibliography]]") {
                    bibliography_depth += 1;
                    cursor += "[[bibliography]]".len();
                    after_footnote_close = false;
                    continue;
                }
                if at_line_start
                    && bibliography_depth > 0
                    && exact_marker_at(syntax, cursor, "[[/bibliography]]")
                {
                    bibliography_depth -= 1;
                    cursor += "[[/bibliography]]".len();
                    after_footnote_close = false;
                    continue;
                }
                if bytes[cursor..].starts_with(b"[[/footnote")
                    && let Some(end) = footnote_close_end(
                        cursor,
                        &mut open_brackets,
                        &mut close_brackets,
                    )
                {
                    cursor = end;
                    after_footnote_close = true;
                    continue;
                }
                after_footnote_close = false;
                cursor += 1;
            }
            b' ' | b'\t' => cursor += 1,
            _ => {
                after_footnote_close = false;
                cursor += 1;
            }
        }
    }

    ranges
}

fn wikidot_comment_ranges(
    syntax: &str,
    closers: &[usize],
    excluded: &[Range<usize>],
) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut cursor = 0;
    let mut closer_idx = 0;
    let mut excluded_idx = 0;
    while let Some(rel) = syntax[cursor..].find("[!--") {
        let start = cursor + rel;
        note_scan_step(1);
        while excluded
            .get(excluded_idx)
            .is_some_and(|range| range.end <= start)
        {
            excluded_idx += 1;
        }
        if let Some(range) = excluded
            .get(excluded_idx)
            .filter(|range| range.start <= start)
        {
            cursor = range.end;
            continue;
        }
        let Some(close) = next_offset(closers, &mut closer_idx, start + 4) else {
            break;
        };
        cursor = close + 3;
        ranges.push(start..cursor);
    }
    ranges
}

fn find_opaque_blocks(
    text: &str,
    syntax: &str,
    layout: Layout,
    closers: &mut SyntaxClosers,
) -> Vec<OpaqueBlock> {
    let bytes = syntax.as_bytes();
    let legacy = layout.legacy();
    let mut comments = Vec::new();
    let code_candidates = if legacy {
        let candidates = crate::wikidot_code::candidates(syntax);
        let code_ranges =
            crate::wikidot_code::active_ranges_from_candidates(syntax, &candidates);
        filter_closers_outside(&mut closers.form, &code_ranges);
        let code_and_form = if !closers.form.is_empty()
            && (!closers.html.is_empty()
                || !closers.math.is_empty()
                || !closers.comment.is_empty())
        {
            let form_ranges =
                collect_wikidot_form_ranges(syntax, &code_ranges, &closers.form);
            merge_sorted_ranges(&code_ranges, &form_ranges)
        } else {
            code_ranges
        };
        let raw_ranges: Vec<Range<usize>> = raw_spans(syntax, &code_and_form)
            .into_iter()
            .map(|span| span.start..span.end)
            .collect();
        let pre_html_excluded = merge_sorted_ranges(&code_and_form, &raw_ranges);
        filter_closers_outside(&mut closers.html, &code_and_form);
        filter_offsets_outside(&mut closers.comment, &pre_html_excluded);
        comments = wikidot_comment_ranges(syntax, &closers.comment, &pre_html_excluded);
        let code_form_html = if !closers.html.is_empty()
            && (!closers.math.is_empty() || !closers.comment.is_empty())
        {
            let html_ranges = collect_wikidot_html_ranges(
                syntax,
                &pre_html_excluded,
                &comments,
                &closers.html,
            );
            merge_sorted_ranges(&code_and_form, &html_ranges)
        } else {
            code_and_form
        };
        filter_closers_outside(&mut closers.math, &code_form_html);
        candidates
    } else {
        std::collections::BTreeMap::new()
    };

    let mut blocks = Vec::new();
    let mut cursor = 0usize;
    let mut after_at = false;
    let mut after_footnote_close = false;
    let mut in_footnote = false;
    let mut only_line_indent = true;
    let mut line_starts_with_quote = false;
    let mut bibliography_depth = 0usize;
    let mut unclosed_angle_limit = 0usize;
    let mut rbrackets = NextBytesCursor::new(bytes, b"]");
    let mut open_brackets = NextBytesCursor::new(bytes, b"[[");
    let mut close_brackets = NextBytesCursor::new(bytes, b"]]");
    let lowercase = legacy.then(|| syntax.to_ascii_lowercase());
    let mut footnote_closers = NextBytesCursor::new(
        lowercase.as_deref().unwrap_or(syntax).as_bytes(),
        b"[[/footnote]]",
    );
    let mut textual_math_ci = 0;
    let mut math_head_end = 0;
    let mut trimmed_math_head_end = 0;
    let mut linebreaks = NextLineBreakCursor::new(bytes);
    let mut html_ci = 0usize;
    let mut math_ci = 0usize;
    let mut embed_ci = 0usize;
    let mut form_ci = 0usize;
    let mut bold_ci = 0usize;
    let mut math_suffix_cache = None;
    let mut code_ci = 0usize;
    let mut comment_ci = 0usize;

    while cursor < bytes.len() {
        note_scan_step(1);
        match bytes[cursor] {
            b'@' => {
                if let Some(len) = angle_opener_len(&bytes[cursor..]) {
                    if let Some(close_end) = scan_angle_end(
                        bytes,
                        cursor + len,
                        bytes.len(),
                        &mut unclosed_angle_limit,
                    ) {
                        cursor = close_end;
                        after_at = false;
                        after_footnote_close = false;
                        only_line_indent = false;
                        continue;
                    }
                } else if !after_at
                    && bytes[cursor..].starts_with(b"@@")
                    && let Some(close_end) = scan_double_at_end(
                        bytes,
                        cursor + 2,
                        bytes.len(),
                        &mut unclosed_angle_limit,
                    )
                {
                    cursor = close_end;
                    after_at = true;
                    after_footnote_close = false;
                    only_line_indent = false;
                    continue;
                }
                after_at = true;
                after_footnote_close = false;
                only_line_indent = false;
                cursor += 1;
            }
            b'[' if bytes[cursor..].starts_with(b"[!--") => {
                let close = if legacy {
                    while comments
                        .get(comment_ci)
                        .is_some_and(|range| range.start < cursor)
                    {
                        comment_ci += 1;
                    }
                    comments
                        .get(comment_ci)
                        .filter(|range| range.start == cursor)
                        .map(|range| range.end - 3)
                } else {
                    next_offset(&closers.comment, &mut comment_ci, cursor + 4)
                };
                if let Some(close) = close {
                    let end = close + 3;
                    let kind =
                        if crate::preproc::comment_has_raw_escape(&text[cursor..end]) {
                            OpaqueKind::KeptComment
                        } else {
                            OpaqueKind::Comment
                        };
                    blocks.push(OpaqueBlock {
                        full: cursor..end,
                        body: cursor + 4..close,
                        kind,
                    });
                    cursor = end;
                    after_at = false;
                    after_footnote_close = false;
                    only_line_indent = false;
                    continue;
                }
                after_at = false;
                after_footnote_close = false;
                only_line_indent = false;
                cursor += 1;
            }
            b'[' if bytes[cursor..].starts_with(b"[[") => {
                let at_line_start = cursor == 0 || bytes[cursor - 1] == b'\n';
                let code_block = if legacy {
                    code_candidates
                        .get(&cursor)
                        .map(|candidate| (candidate.body.clone(), candidate.owner_end))
                } else {
                    bracket_head_end(syntax, cursor, "code", &mut rbrackets).and_then(
                        |opener_end| {
                            next_closer(&closers.code, &mut code_ci, opener_end).map(
                                |(close_start, close_end)| {
                                    (opener_end..close_start, close_end)
                                },
                            )
                        },
                    )
                };
                if let Some((body, owner_end)) = code_block {
                    blocks.push(OpaqueBlock {
                        full: cursor..owner_end,
                        body,
                        kind: OpaqueKind::Code,
                    });
                    cursor = owner_end;
                    after_at = false;
                    after_footnote_close = false;
                    only_line_indent = false;
                    continue;
                }

                if bibliography_depth == 0
                    && (!legacy || at_line_start || after_footnote_close)
                    && let Some(opener_end) =
                        bracket_head_end(syntax, cursor, "html", &mut rbrackets)
                    && let Some((close_start, close_end)) =
                        next_closer(&closers.html, &mut html_ci, opener_end)
                {
                    blocks.push(OpaqueBlock {
                        full: cursor..close_end,
                        body: opener_end..close_start,
                        kind: OpaqueKind::Html,
                    });
                    cursor = close_end;
                    after_at = false;
                    after_footnote_close = false;
                    only_line_indent = false;
                    continue;
                }

                if (!legacy || !line_starts_with_quote)
                    && let Some(opener_end) =
                        bracket_head_end(syntax, cursor, "math", &mut rbrackets)
                    && let Some((close_start, close_end)) =
                        next_closer(&closers.math, &mut math_ci, opener_end)
                {
                    let head_valid = if legacy {
                        let start = cursor + "[[math".len();
                        let end = opener_end - 2;
                        if math_head_end != end {
                            math_head_end = end;
                            let trimmed = syntax[start..end].trim_end();
                            trimmed_math_head_end = start + trimmed.len();
                            note_scan_step(end - trimmed_math_head_end);
                        }
                        is_valid_wikidot_math_head(
                            &syntax[start..trimmed_math_head_end.max(start)],
                        )
                    } else {
                        linebreaks
                            .next_at(cursor + 6)
                            .is_none_or(|lb| lb >= opener_end - 2)
                    };
                    let rejected_footnote_math = legacy
                        && in_footnote
                        && next_closer(
                            &closers.textual_math,
                            &mut textual_math_ci,
                            cursor + "[[math".len(),
                        )
                        .is_some_and(
                            |(first_start, first_end)| {
                                let adjacent = syntax[first_end..]
                                    .get(.."[[/footnote]]".len())
                                    .is_some_and(|tail| {
                                        tail.eq_ignore_ascii_case("[[/footnote]]")
                                    });
                                if at_line_start {
                                    adjacent
                                        && closers
                                            .last_own_line_math
                                            .is_none_or(|last| last <= first_start)
                                } else {
                                    adjacent
                                        || footnote_closers
                                            .next_at(cursor + "[[math".len())
                                            .is_some_and(|footnote_close| {
                                                first_start > footnote_close
                                            })
                                }
                            },
                        );
                    let rejected_math = legacy
                        && rejected_wikidot_math(
                            text,
                            syntax,
                            opener_end..close_start,
                            close_end,
                            &closers.bold,
                            &mut bold_ci,
                            &mut math_suffix_cache,
                        );
                    if head_valid && !rejected_footnote_math && !rejected_math {
                        blocks.push(OpaqueBlock {
                            full: cursor..close_end,
                            body: opener_end..close_start,
                            kind: OpaqueKind::Math,
                        });
                        cursor = close_end;
                        after_at = false;
                        after_footnote_close = false;
                        only_line_indent = false;
                        continue;
                    }
                }

                if legacy
                    && let Some(opener_end) = wikidot_embed_opener_end(syntax, cursor)
                    && let Some((close_start, close_end)) =
                        next_closer(&closers.embed, &mut embed_ci, opener_end)
                {
                    blocks.push(OpaqueBlock {
                        full: cursor..close_end,
                        body: opener_end..close_start,
                        kind: OpaqueKind::Embed,
                    });
                    cursor = close_end;
                    after_at = false;
                    after_footnote_close = false;
                    only_line_indent = false;
                    continue;
                }

                let form_body_start = if legacy {
                    at_line_start
                        .then(|| wikidot_form_opener_body_start(syntax, cursor))
                        .flatten()
                } else {
                    only_line_indent
                        .then(|| wikijump_form_opener_body_start(syntax, cursor))
                        .flatten()
                };
                if let Some(body_start) = form_body_start
                    && let Some((close_start, close_end)) =
                        next_closer(&closers.form, &mut form_ci, body_start)
                {
                    blocks.push(OpaqueBlock {
                        full: cursor..close_end,
                        body: body_start..close_start,
                        kind: OpaqueKind::Form,
                    });
                    cursor = close_end;
                    after_at = false;
                    after_footnote_close = false;
                    only_line_indent = false;
                    continue;
                }

                if legacy
                    && let Some(footnote_end) =
                        bracket_head_end(syntax, cursor, "footnote", &mut rbrackets)
                {
                    in_footnote = true;
                    cursor = footnote_end;
                    after_at = false;
                    after_footnote_close = false;
                    only_line_indent = false;
                    continue;
                }

                if at_line_start && exact_marker_at(syntax, cursor, "[[bibliography]]") {
                    bibliography_depth += 1;
                    cursor += "[[bibliography]]".len();
                    after_at = false;
                    after_footnote_close = false;
                    only_line_indent = false;
                    continue;
                }
                if at_line_start
                    && bibliography_depth > 0
                    && exact_marker_at(syntax, cursor, "[[/bibliography]]")
                {
                    bibliography_depth -= 1;
                    cursor += "[[/bibliography]]".len();
                    after_at = false;
                    after_footnote_close = false;
                    only_line_indent = false;
                    continue;
                }
                if legacy
                    && bytes[cursor..].starts_with(b"[[/footnote")
                    && let Some(end) = footnote_close_end(
                        cursor,
                        &mut open_brackets,
                        &mut close_brackets,
                    )
                {
                    cursor = end;
                    in_footnote = false;
                    after_at = false;
                    after_footnote_close = true;
                    only_line_indent = false;
                    continue;
                }
                after_at = false;
                after_footnote_close = false;
                only_line_indent = false;
                cursor += 1;
            }
            b'\n' => {
                after_at = false;
                after_footnote_close = false;
                only_line_indent = true;
                line_starts_with_quote = false;
                cursor += 1;
            }
            b' ' | b'\t' => {
                after_at = false;
                cursor += 1;
            }
            byte => {
                if only_line_indent && byte == b'>' {
                    line_starts_with_quote = true;
                }
                after_at = false;
                after_footnote_close = false;
                only_line_indent = false;
                cursor += 1;
            }
        }
    }

    blocks
}

fn bracket_head_end(
    syntax: &str,
    start: usize,
    tag: &str,
    rbrackets: &mut NextBytesCursor<'_>,
) -> Option<usize> {
    let bytes = syntax.as_bytes();
    let name_end = start + 2 + tag.len();
    if !syntax
        .get(start + 2..name_end)
        .is_some_and(|name| name.eq_ignore_ascii_case(tag))
    {
        return None;
    }
    if syntax[name_end..].starts_with("]]") {
        return Some(name_end + 2);
    }
    if !bytes.get(name_end).is_some_and(u8::is_ascii_whitespace) {
        return None;
    }
    let close = rbrackets.next_at(name_end)?;
    (bytes.get(close + 1) == Some(&b']')).then_some(close + 2)
}

fn wikidot_embed_opener_end(syntax: &str, start: usize) -> Option<usize> {
    for tag in ["[[embed]]", "[[embedvideo]]", "[[embedaudio]]"] {
        let end = start + tag.len();
        if syntax
            .get(start..end)
            .is_some_and(|head| head.eq_ignore_ascii_case(tag))
        {
            return Some(end);
        }
    }
    None
}

fn is_valid_wikidot_math_head(text: &str) -> bool {
    let mut rest = text.trim_start();
    note_scan_step(text.len() - rest.len() + 1);
    if rest.is_empty() {
        return true;
    }

    if rest
        .bytes()
        .next()
        .is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        let length = rest
            .bytes()
            .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
            .count();
        note_scan_step(length);
        let after = &rest[length..];
        if after.is_empty() {
            return true;
        }
        if after.starts_with(is_math_head_whitespace) {
            rest = after;
        }
    }

    loop {
        let trimmed = rest.trim_start_matches(is_math_head_whitespace);
        note_scan_step(rest.len() - trimmed.len());
        rest = trimmed;
        if rest.is_empty() {
            return true;
        }
        let key_length = rest.bytes().take_while(u8::is_ascii_alphanumeric).count();
        note_scan_step(key_length + 1);
        if key_length == 0 {
            return false;
        }
        rest = &rest[key_length..];
        let Some(after_eq) = rest.strip_prefix("=\"") else {
            return false;
        };
        let close = after_eq.find('"');
        note_scan_step(close.map_or(after_eq.len(), |end| end + 1));
        let Some(end) = close else {
            return false;
        };
        rest = &after_eq[end + 1..];
        if !rest.is_empty() && !rest.starts_with(is_math_head_whitespace) {
            return false;
        }
    }
}

fn is_math_head_whitespace(character: char) -> bool {
    matches!(character, ' ' | '\t' | '\n' | '\r')
}

fn wikidot_form_opener_body_start(syntax: &str, start: usize) -> Option<usize> {
    let end = start + "[[form]]".len();
    if !syntax
        .get(start..end)
        .is_some_and(|head| head.eq_ignore_ascii_case("[[form]]"))
    {
        return None;
    }
    let bytes = syntax.as_bytes();
    let mut pos = end;
    while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
        if bytes[pos] == b'\n' {
            return Some(pos + 1);
        }
        pos += 1;
    }
    None
}

fn wikijump_form_opener_body_start(syntax: &str, start: usize) -> Option<usize> {
    let opener = "[[form]]";
    if !syntax[start..].starts_with(opener) {
        return None;
    }
    let bytes = syntax.as_bytes();
    let mut pos = start + opener.len();
    while bytes.get(pos).is_some_and(|b| matches!(b, b' ' | b'\t')) {
        pos += 1;
    }
    match bytes.get(pos) {
        Some(b'\n') => Some(pos + 1),
        Some(b'\r') => Some(pos + 1 + usize::from(bytes.get(pos + 1) == Some(&b'\n'))),
        _ => None,
    }
}

pub(super) fn rejected_wikidot_math(
    text: &str,
    syntax: &str,
    body: Range<usize>,
    close_end: usize,
    bold_closers: &[(usize, usize)],
    bold_ci: &mut usize,
    suffix_cache: &mut Option<(usize, usize)>,
) -> bool {
    let body_text = text[body].trim();
    note_scan_step(body_text.len().saturating_mul(2));
    if crate::parsing::wikidot_math_has_forbidden_latex(body_text) {
        return true;
    }

    let bytes = syntax.as_bytes();
    let suffix_start = match suffix_cache {
        Some((cached_close_end, suffix_start)) if *cached_close_end == close_end => {
            *suffix_start
        }
        _ => {
            let mut suffix_start = close_end;
            while bytes
                .get(suffix_start)
                .is_some_and(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n' | 0))
            {
                note_scan_step(1);
                suffix_start += 1;
            }
            *suffix_cache = Some((close_end, suffix_start));
            suffix_start
        }
    };
    if !bytes
        .get(suffix_start..)
        .is_some_and(|suffix| suffix.starts_with(b"[[/"))
    {
        return false;
    }
    let Some((bold_start, bold_end)) = next_closer(bold_closers, bold_ci, suffix_start)
    else {
        return false;
    };
    if bold_start != suffix_start {
        return false;
    }
    note_scan_step(bold_end - bold_start);
    crate::parsing::wikidot_math_crosses_bold_owner_parts(
        body_text,
        &syntax[bold_start..bold_end],
    )
}

fn footnote_close_end(
    cursor: usize,
    open_brackets: &mut NextBytesCursor<'_>,
    close_brackets: &mut NextBytesCursor<'_>,
) -> Option<usize> {
    let close = close_brackets.next_at(cursor + "[[/footnote".len())?;
    if open_brackets
        .next_at(cursor + 2)
        .is_some_and(|open| open < close)
    {
        return None;
    }
    Some(close + 2)
}

fn exact_marker_at(syntax: &str, start: usize, marker: &str) -> bool {
    let rest = &syntax[start..];
    let Some(after) = rest.get(marker.len()..) else {
        return false;
    };
    rest[..marker.len()].eq_ignore_ascii_case(marker)
        && (after.is_empty() || after.as_bytes()[0].is_ascii_whitespace())
}

fn angle_opener_len(rest: &[u8]) -> Option<usize> {
    let rest = rest.strip_prefix(b"@")?;
    if rest.starts_with(b"<") {
        Some(2)
    } else if rest.starts_with(LEFT_GUILLEMET_SENTINEL_STR.as_bytes()) {
        Some(1 + LEFT_GUILLEMET_SENTINEL_STR.len())
    } else {
        None
    }
}

fn angle_closer_len(rest: &[u8]) -> Option<usize> {
    let bracket = if rest.starts_with(b">") {
        1
    } else if rest.starts_with(RIGHT_GUILLEMET_SENTINEL_STR.as_bytes()) {
        RIGHT_GUILLEMET_SENTINEL_STR.len()
    } else {
        return None;
    };
    (rest.get(bracket) == Some(&b'@')).then_some(bracket + 1)
}

fn scan_angle_end(
    bytes: &[u8],
    from: usize,
    limit: usize,
    unclosed_limit: &mut usize,
) -> Option<usize> {
    if from < *unclosed_limit {
        return None;
    }
    let mut index = from;
    while index < limit {
        note_scan_step(1);
        if matches!(bytes[index], b'\n' | b'\r' | 0x1f) {
            *unclosed_limit = index;
            return None;
        }
        if let Some(len) = angle_closer_len(&bytes[index..limit]) {
            return Some(index + len);
        }
        index += 1;
    }
    *unclosed_limit = limit;
    None
}

fn scan_double_at_end(
    bytes: &[u8],
    from: usize,
    limit: usize,
    unclosed_angle_limit: &mut usize,
) -> Option<usize> {
    let mut index = from;
    while index < limit {
        note_scan_step(1);
        if let Some(len) = angle_opener_len(&bytes[index..limit])
            && let Some(close_end) =
                scan_angle_end(bytes, index + len, limit, unclosed_angle_limit)
        {
            index = close_end;
            continue;
        }
        if index + 2 <= limit && &bytes[index..index + 2] == b"@@" {
            return Some(index + 2);
        }
        if bytes[index] == b'\n'
            && index + 3 <= limit
            && &bytes[index + 1..index + 3] == b"@@"
        {
            return Some(index + 3);
        }
        if matches!(bytes[index], b'\n' | b'\r' | 0x1f) {
            return None;
        }
        index += 1;
    }
    None
}

fn find_raw_block_bodies(
    syntax: &str,
    opaque: &[Range<usize>],
    raw_spans: &[RawSpan],
    raw_closers: &[(usize, usize)],
) -> Vec<Range<usize>> {
    if raw_closers.is_empty() {
        return Vec::new();
    }
    let bytes = syntax.as_bytes();
    let mut bodies = Vec::new();
    let mut cursor = 0usize;
    let mut opaque_idx = 0usize;
    let mut raw_idx = 0usize;
    let mut closer_idx = 0usize;

    while let Some(rel) = memchr::memmem::find(&bytes[cursor..], b"[[") {
        note_scan_step(1);
        let start = cursor + rel;
        while opaque
            .get(opaque_idx)
            .is_some_and(|range| range.end <= start)
        {
            opaque_idx += 1;
        }
        while raw_spans.get(raw_idx).is_some_and(|span| span.end <= start) {
            raw_idx += 1;
        }
        if opaque
            .get(opaque_idx)
            .is_some_and(|range| range.start <= start)
            || raw_spans
                .get(raw_idx)
                .is_some_and(|span| span.start <= start)
        {
            cursor = start + 2;
            continue;
        }
        let Some(opener_end) = raw_block_opener_end(syntax, start) else {
            cursor = start + 2;
            continue;
        };
        if let Some((closer_start, closer_end)) =
            next_closer(raw_closers, &mut closer_idx, opener_end)
        {
            bodies.push(opener_end..closer_start);
            cursor = closer_end;
        } else {
            break;
        }
    }
    bodies
}

fn raw_block_opener_end(syntax: &str, start: usize) -> Option<usize> {
    let rest = syntax.get(start..)?;
    if !rest
        .get(..5)
        .is_some_and(|head| head.eq_ignore_ascii_case("[[raw"))
    {
        return None;
    }
    let mut pos = 5usize;
    let bytes = rest.as_bytes();
    while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t') {
        pos += 1;
    }
    rest[pos..].starts_with("]]").then_some(start + pos + 2)
}

fn build_hazards(
    text: &str,
    blocks: &[OpaqueBlock],
    raw_block_bodies: &[Range<usize>],
    raw_spans: &[RawSpan],
    encoded: &[bool],
) -> Vec<bool> {
    let mut hazards = vec![false; text.len()];
    let mut raw_idx = 0usize;
    for block in blocks {
        match block.kind {
            OpaqueKind::Code => {
                mark_tag_hazards(
                    text,
                    block.body.clone(),
                    encoded,
                    &mut hazards,
                    &["code", "/code"],
                );
            }
            OpaqueKind::Html => {
                mark_tag_hazards(
                    text,
                    block.body.clone(),
                    encoded,
                    &mut hazards,
                    &["/html", "code", "/code", "gallery", "module"],
                );
            }
            OpaqueKind::Math => {
                mark_tag_hazards(
                    text,
                    block.body.clone(),
                    encoded,
                    &mut hazards,
                    &["/math", "code", "/code"],
                );
            }
            OpaqueKind::Embed => {
                mark_tag_hazards(
                    text,
                    block.body.clone(),
                    encoded,
                    &mut hazards,
                    &["/embed", "/embedvideo", "/embedaudio"],
                );
            }
            OpaqueKind::Form => {
                mark_tag_hazards(
                    text,
                    block.body.clone(),
                    encoded,
                    &mut hazards,
                    &["/form", "code", "/code"],
                );
            }
            OpaqueKind::Comment | OpaqueKind::KeptComment => {
                if block.kind == OpaqueKind::KeptComment {
                    for (offset, _) in text[block.body.clone()].char_indices() {
                        note_scan_step(1);
                        let pos = block.body.start + offset;
                        while raw_spans.get(raw_idx).is_some_and(|span| span.end <= pos) {
                            note_scan_step(1);
                            raw_idx += 1;
                        }
                        let in_raw =
                            raw_spans.get(raw_idx).is_some_and(|span| span.start <= pos);
                        if encoded[pos] && !in_raw {
                            hazards[pos] = true;
                        }
                    }
                }
                mark_literal_hazards(
                    text,
                    block.body.clone(),
                    encoded,
                    &mut hazards,
                    &["--]", "@<", "@@"],
                );
                mark_tag_hazards(
                    text,
                    block.body.clone(),
                    encoded,
                    &mut hazards,
                    &["code", "/code"],
                );
            }
        }
    }
    for body in raw_block_bodies {
        mark_tag_hazards(text, body.clone(), encoded, &mut hazards, &["/raw"]);
    }
    hazards
}

fn mark_tag_hazards(
    text: &str,
    body: Range<usize>,
    encoded: &[bool],
    hazards: &mut [bool],
    tags: &[&str],
) {
    let bytes = text.as_bytes();
    let mut cursor = body.start;
    while let Some(rel) = memchr::memmem::find(&bytes[cursor..body.end], b"[[") {
        let start = cursor + rel;
        let mut pos = start + 2;
        while pos < body.end && matches!(bytes[pos], b' ' | b'\t' | 0x0b | 0x0c) {
            pos += 1;
        }
        let has_slash = pos < body.end && bytes[pos] == b'/';
        if has_slash {
            pos += 1;
            while pos < body.end && matches!(bytes[pos], b' ' | b'\t' | 0x0b | 0x0c) {
                pos += 1;
            }
        }
        let word_start = pos;
        while pos < body.end && bytes[pos].is_ascii_alphabetic() {
            pos += 1;
        }
        let matched = tags.iter().any(|tag| {
            let (want_slash, want_word) = match tag.strip_prefix('/') {
                Some(word) => (true, word),
                None => (false, *tag),
            };
            has_slash == want_slash
                && text[word_start..pos].eq_ignore_ascii_case(want_word)
        });
        let end = if bytes.get(pos..pos + 2) == Some(&b"]]"[..]) {
            pos + 2
        } else {
            pos
        };
        if matched && encoded[start..end].iter().any(|&flag| flag) {
            for index in start..end {
                if encoded[index] {
                    hazards[index] = true;
                }
            }
        }
        cursor = start + 2;
    }
}

fn mark_literal_hazards(
    text: &str,
    body: Range<usize>,
    encoded: &[bool],
    hazards: &mut [bool],
    markers: &[&str],
) {
    let bytes = text.as_bytes();
    for marker in markers {
        let needle = marker.as_bytes();
        let mut cursor = body.start;
        while let Some(rel) = memchr::memmem::find(&bytes[cursor..body.end], needle) {
            let start = cursor + rel;
            let end = start + needle.len();
            if encoded[start..end].iter().any(|&flag| flag) {
                for index in start..end {
                    if encoded[index] {
                        hazards[index] = true;
                    }
                }
            }
            cursor = start + 1;
        }
    }
}

fn is_double_at_raw_breaker(character: char) -> bool {
    matches!(
        character,
        '@' | '<' | '>' | '\n' | '\r' | '\u{fdd0}'..='\u{fdef}' | '\u{fffd}'
    )
}

fn needs_angle_raw_entity(character: char) -> bool {
    matches!(
        character,
        '<' | '>' | '@' | '&' | '\u{fdd0}'..='\u{fdef}' | '\u{fffd}'
    )
}

fn is_prose_literal_passthrough(character: char) -> bool {
    matches!(
        character,
        '\x00'..='\x09' | '\x0b'..='\x0c' | '\x0e'..='\x1f' | '\x7f'..='\u{9f}'
    )
}
