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
use crate::wikidot_raw_escape::{
    LEFT_GUILLEMET_SENTINEL_STR, RIGHT_GUILLEMET_SENTINEL_STR, RawSpan, RawSpanKind,
    raw_spans,
};
use std::fmt::Write;
use std::ops::Range;

#[derive(Clone, Copy, Eq, PartialEq)]
enum OpaqueKind {
    Code,
    Html,
    Form,
    Comment,
}

#[derive(Clone)]
struct OpaqueBlock {
    full: Range<usize>,
    body: Range<usize>,
    kind: OpaqueKind,
}

pub(super) fn lower_for_parse(source: &ComposedSource, syntax: &str) -> String {
    let text = source.text();
    let encoded = build_encode_mask(source, syntax);
    let blocks = find_opaque_blocks(syntax);
    let opaque_full: Vec<Range<usize>> =
        blocks.iter().map(|block| block.full.clone()).collect();
    let raw_spans = raw_spans(syntax, &opaque_full);
    let raw_block_bodies = find_raw_block_bodies(syntax, &opaque_full, &raw_spans);
    let hazards = build_hazards(text, &blocks, &raw_block_bodies, &encoded);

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

fn find_opaque_blocks(syntax: &str) -> Vec<OpaqueBlock> {
    let mut blocks = Vec::new();
    let code_candidates = crate::wikidot_code::candidates(syntax);
    let mut code_ranges = Vec::new();
    let bytes = syntax.as_bytes();
    let mut cursor = 0usize;
    while let Some(rel) = memchr::memmem::find(&bytes[cursor..], b"[[") {
        let opener = cursor + rel;
        if let Some(candidate) = code_candidates.get(&opener) {
            let full = opener..candidate.owner_end;
            code_ranges.push(full.clone());
            blocks.push(OpaqueBlock {
                full,
                body: candidate.body.clone(),
                kind: OpaqueKind::Code,
            });
            cursor = candidate.owner_end;
        } else {
            cursor = opener + 2;
        }
    }

    collect_html_opaque_blocks(syntax, &code_ranges, &mut blocks);
    blocks.sort_unstable_by_key(|block| block.full.start);

    let blocked_after_html: Vec<Range<usize>> =
        blocks.iter().map(|block| block.full.clone()).collect();
    collect_form_opaque_blocks(syntax, &blocked_after_html, &mut blocks);
    blocks.sort_unstable_by_key(|block| block.full.start);

    let blocked_before_comments: Vec<Range<usize>> =
        blocks.iter().map(|block| block.full.clone()).collect();
    collect_comment_opaque_blocks(syntax, &blocked_before_comments, &mut blocks);
    blocks.sort_unstable_by_key(|block| block.full.start);
    blocks
}

fn range_list_contains(ranges: &[Range<usize>], pos: usize) -> bool {
    let index = ranges.partition_point(|range| range.end <= pos);
    ranges.get(index).is_some_and(|range| range.start <= pos)
}

fn collect_html_opaque_blocks(
    syntax: &str,
    code_ranges: &[Range<usize>],
    blocks: &mut Vec<OpaqueBlock>,
) {
    if !contains_ascii_ci(syntax, b"[[html") || !contains_ascii_ci(syntax, b"[[/html]]") {
        return;
    }
    let bytes = syntax.as_bytes();
    let mut bibliography_depth = 0usize;
    let mut index = 0usize;
    while index < syntax.len() {
        let line_start = index == 0 || bytes[index - 1] == b'\n';
        if line_start && !range_list_contains(code_ranges, index) {
            if bibliography_depth == 0
                && let Some(opener_end) = html_opener_end(syntax, index)
                && let Some(closer_start) =
                    find_ascii_ci(syntax, opener_end, b"[[/html]]")
            {
                let closer_end = closer_start + "[[/html]]".len();
                blocks.push(OpaqueBlock {
                    full: index..closer_end,
                    body: opener_end..closer_start,
                    kind: OpaqueKind::Html,
                });
                index = closer_end;
                continue;
            }
            if exact_marker_at(syntax, index, "[[bibliography]]") {
                bibliography_depth += 1;
                index += "[[bibliography]]".len();
                continue;
            }
            if bibliography_depth > 0
                && exact_marker_at(syntax, index, "[[/bibliography]]")
            {
                bibliography_depth -= 1;
                index += "[[/bibliography]]".len();
                continue;
            }
        }
        index = syntax[index..]
            .find('\n')
            .map_or(syntax.len(), |rel| index + rel + 1);
    }
}

fn html_opener_end(syntax: &str, start: usize) -> Option<usize> {
    let rest = syntax.get(start..)?;
    if !rest
        .get(..6)
        .is_some_and(|head| head.eq_ignore_ascii_case("[[html"))
    {
        return None;
    }
    let after = rest.as_bytes().get(6).copied()?;
    if rest[6..].starts_with("]]") {
        return Some(start + 8);
    }
    if !after.is_ascii_whitespace() {
        return None;
    }
    let close = rest[6..].find("]]")?;
    let head = &rest[6..6 + close];
    (!head.contains(']')).then_some(start + 6 + close + 2)
}

fn exact_marker_at(syntax: &str, start: usize, marker: &str) -> bool {
    let rest = &syntax[start..];
    let Some(after) = rest.get(marker.len()..) else {
        return false;
    };
    rest[..marker.len()].eq_ignore_ascii_case(marker)
        && (after.is_empty() || after.as_bytes()[0].is_ascii_whitespace())
}

fn collect_form_opaque_blocks(
    syntax: &str,
    blocked: &[Range<usize>],
    blocks: &mut Vec<OpaqueBlock>,
) {
    if !syntax.contains("[[form]]") || !contains_ascii_ci(syntax, b"\n[[/form]]") {
        return;
    }
    let bytes = syntax.as_bytes();
    let mut cursor = 0usize;
    while cursor < syntax.len() {
        let line_end = syntax[cursor..]
            .find('\n')
            .map_or(syntax.len(), |rel| cursor + rel);
        if syntax[cursor..].starts_with("[[form]]")
            && !range_list_contains(blocked, cursor)
        {
            let mut pos = cursor + "[[form]]".len();
            while pos < line_end && bytes[pos].is_ascii_whitespace() {
                pos += 1;
            }
            if pos == line_end && line_end < syntax.len() {
                let body_start = line_end + 1;
                if let Some(closer_start) = find_form_closer(syntax, body_start, blocked)
                {
                    let closer_end = closer_start + "[[/form]]".len();
                    blocks.push(OpaqueBlock {
                        full: cursor..closer_end,
                        body: body_start..closer_start,
                        kind: OpaqueKind::Form,
                    });
                    cursor = closer_end;
                    continue;
                }
            }
        }
        cursor = if line_end < syntax.len() {
            line_end + 1
        } else {
            syntax.len()
        };
    }
}

fn find_form_closer(
    syntax: &str,
    from: usize,
    blocked: &[Range<usize>],
) -> Option<usize> {
    let bytes = syntax.as_bytes();
    let mut search = from;
    while let Some(rel) = syntax[search..].find("\n[[/") {
        let close_start = search + rel + 1;
        let close_end = close_start + "[[/form]]".len();
        if syntax
            .get(close_start..close_end)
            .is_some_and(|head| head.eq_ignore_ascii_case("[[/form]]"))
        {
            let at_eol = bytes
                .get(close_end)
                .is_none_or(|byte| matches!(byte, b'\n' | b'\r'));
            if at_eol && !range_list_contains(blocked, close_start) {
                return Some(close_start);
            }
            search = close_end;
        } else {
            search = close_start + 3;
        }
    }
    None
}

fn collect_comment_opaque_blocks(
    syntax: &str,
    blocked: &[Range<usize>],
    blocks: &mut Vec<OpaqueBlock>,
) {
    if !syntax.contains("[!--") || !syntax.contains("--]") {
        return;
    }
    let bytes = syntax.as_bytes();
    let mut index = 0usize;
    let mut block_idx = 0usize;
    let mut after_at = false;
    while index < bytes.len() {
        while blocked
            .get(block_idx)
            .is_some_and(|range| range.end <= index)
        {
            block_idx += 1;
        }
        if let Some(range) = blocked.get(block_idx).filter(|range| range.start <= index) {
            index = range.end;
            after_at = false;
            continue;
        }
        let next_blocked = blocked
            .get(block_idx)
            .map_or(bytes.len(), |range| range.start);
        if index + 2 <= next_blocked && &bytes[index..index + 2] == b"@<" {
            if let Some(close_end) = scan_angle_end(bytes, index + 2, next_blocked) {
                index = close_end;
                after_at = false;
                continue;
            }
        } else if !after_at
            && index + 2 <= next_blocked
            && &bytes[index..index + 2] == b"@@"
        {
            if let Some(close_end) = scan_double_at_end(bytes, index + 2, next_blocked) {
                index = close_end;
                after_at = true;
                continue;
            }
        } else if index + 4 <= next_blocked && &bytes[index..index + 4] == b"[!--" {
            let mut search = index + 4;
            let mut found = None;
            while let Some(rel) = memchr::memmem::find(&bytes[search..], b"--]") {
                let close = search + rel;
                if !range_list_contains(blocked, close) {
                    found = Some(close);
                    break;
                }
                search = close + 3;
            }
            if let Some(close) = found {
                let end = close + 3;
                blocks.push(OpaqueBlock {
                    full: index..end,
                    body: index + 4..close,
                    kind: OpaqueKind::Comment,
                });
                index = end;
                after_at = false;
                continue;
            }
            break;
        }
        after_at = bytes[index] == b'@';
        index += 1;
    }
}

fn scan_angle_end(bytes: &[u8], from: usize, limit: usize) -> Option<usize> {
    let mut index = from;
    while index < limit {
        if matches!(bytes[index], b'\n' | b'\r' | 0x1f) {
            return None;
        }
        if index + 2 <= limit && &bytes[index..index + 2] == b">@" {
            return Some(index + 2);
        }
        index += 1;
    }
    None
}

fn scan_double_at_end(bytes: &[u8], from: usize, limit: usize) -> Option<usize> {
    let mut index = from;
    while index < limit {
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
) -> Vec<Range<usize>> {
    if !contains_ascii_ci(syntax, b"[[raw") || !contains_ascii_ci(syntax, b"[[/raw]]") {
        return Vec::new();
    }
    let raw_ranges: Vec<Range<usize>> =
        raw_spans.iter().map(|span| span.start..span.end).collect();
    let bytes = syntax.as_bytes();
    let mut bodies = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel) = memchr::memmem::find(&bytes[cursor..], b"[[") {
        let start = cursor + rel;
        if range_list_contains(opaque, start) || range_list_contains(&raw_ranges, start) {
            cursor = start + 2;
            continue;
        }
        let Some(opener_end) = raw_block_opener_end(syntax, start) else {
            cursor = start + 2;
            continue;
        };
        if let Some(closer_start) = find_ascii_ci(syntax, opener_end, b"[[/raw]]") {
            bodies.push(opener_end..closer_start);
            cursor = closer_start + "[[/raw]]".len();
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
    encoded: &[bool],
) -> Vec<bool> {
    let mut hazards = vec![false; text.len()];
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
                    &["/html", "code", "/code", "gallery"],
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
            OpaqueKind::Comment => {
                mark_literal_hazards(
                    text,
                    block.body.clone(),
                    encoded,
                    &mut hazards,
                    &["--]", "@<", "@@"],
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
        if matched && encoded[start..pos].iter().any(|&flag| flag) {
            for index in start..pos {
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

fn contains_ascii_ci(haystack: &str, needle: &[u8]) -> bool {
    find_ascii_ci(haystack, 0, needle).is_some()
}

fn find_ascii_ci(haystack: &str, from: usize, needle: &[u8]) -> Option<usize> {
    haystack
        .as_bytes()
        .get(from..)?
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle))
        .map(|rel| from + rel)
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
