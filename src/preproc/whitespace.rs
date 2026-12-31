/*
 * preproc/whitespace.rs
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

use super::parser_functions::LiteralRegionIndex;
use super::{Replacer, index_in_ranges};
use regex::{Regex, RegexBuilder};
use std::cell::Cell;
use std::collections::BTreeSet;
use std::mem;
use std::ops::Range;
use std::sync::LazyLock;

static LEADING_NONSTANDARD_WHITESPACE: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new("^[\u{00a0}\u{2007}]+")
        .multi_line(true)
        .build()
        .unwrap()
});
static WHITESPACE_ONLY_LINE: LazyLock<Replacer> =
    LazyLock::new(|| Replacer::RegexReplace {
        regex: RegexBuilder::new(r"^\s+$")
            .multi_line(true)
            .build()
            .unwrap(),
        replacement: "",
    });
// Wikidot treats a line containing a non-breaking space as authored content:
// it remains in the surrounding paragraph and renders as line breaks around
// the space. Strip only ordinary indentation lines in the legacy layout;
// the leading-space pass below preserves an NBSP-only line so the parser can
// emit that authored content instead of manufacturing a paragraph break.
static WIKIDOT_WHITESPACE_ONLY_LINE: LazyLock<Replacer> =
    LazyLock::new(|| Replacer::RegexReplace {
        regex: RegexBuilder::new(r"^[ \t\r\n\x0B\x0C]+$")
            .multi_line(true)
            .build()
            .unwrap(),
        replacement: "",
    });
static LEADING_DOCUMENT_WHITESPACE: LazyLock<Replacer> =
    LazyLock::new(|| Replacer::RegexReplace {
        regex: Regex::new(r"^[ \t\n]+").unwrap(),
        replacement: "",
    });

thread_local! {
    static STRIP_DOCUMENT_LEADING_WHITESPACE: Cell<bool> = const { Cell::new(true) };
}

pub(super) fn note_document_leading_whitespace_trim_from_source(text: &str) {
    STRIP_DOCUMENT_LEADING_WHITESPACE.set(!leading_comment_elision_exposes_indent(text));
}

fn leading_comment_elision_exposes_indent(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut pos = 0usize;
    let mut elided = false;
    while matches!(bytes.get(pos), Some(b'\r' | b'\n')) {
        pos += 1;
    }
    loop {
        if !text[pos..].starts_with("[!--") {
            break;
        }
        let Some(close) = text[pos + 4..].find("--]") else {
            break;
        };
        let end = pos + 4 + close + 3;
        if matches!(bytes.get(end), Some(b'\r' | b'\n')) {
            while matches!(bytes.get(pos), Some(b'\r' | b'\n')) || pos < end {
                if pos < end {
                    pos = end;
                } else {
                    pos += 1;
                }
            }
            elided = true;
        } else {
            break;
        }
    }
    elided && matches!(bytes.get(pos), Some(b' ' | b'\t'))
}

fn strip_document_leading_whitespace(
    text: &mut String,
    buffer: &mut String,
    gated: bool,
) {
    if !gated || STRIP_DOCUMENT_LEADING_WHITESPACE.get() {
        LEADING_DOCUMENT_WHITESPACE.replace(text, buffer);
    }
}
static TRAILING_NEWLINES: LazyLock<Replacer> = LazyLock::new(|| Replacer::RegexReplace {
    regex: Regex::new(r"\n+$").unwrap(),
    replacement: "",
});
static DOS_MAC_NEWLINES: LazyLock<Replacer> = LazyLock::new(|| Replacer::RegexReplace {
    regex: Regex::new(r"\r\n?").unwrap(),
    replacement: "\n",
});
static WIKIDOT_CONTINUED_DIV_OPENER: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(r"^\[\[div_?(?:[ \t].*)?\]\]$")
        .case_insensitive(true)
        .build()
        .unwrap()
});

pub(super) fn expose_wikidot_replacement_markers(text: &mut String) {
    if !text.contains('\u{fffd}') {
        return;
    }

    let characters = text.chars().collect::<Vec<_>>();
    let byte_offsets = text
        .char_indices()
        .map(|(offset, _)| offset)
        .chain([text.len()])
        .collect::<Vec<_>>();
    let code_ranges = crate::wikidot_code::active_body_ranges(text);
    let mut raw_escapes = crate::wikidot_raw_escape::numbered_escapes(text);
    raw_escapes.sort_by_key(|escape| escape.start);
    let mut shielded_ranges =
        wikidot_replacement_shielded_ranges(text, &code_ranges, &raw_escapes);
    shielded_ranges.extend(wikidot_replacement_bib_ranges(text));
    let shielded_ranges = super::merge_sorted_ranges(shielded_ranges);
    let mut code_index = 0usize;
    let mut shielded_index = 0usize;
    let mut swallowed_raw_end = None;
    let mut output = String::with_capacity(text.len());
    let mut index = 0;
    let mut line_has_content = false;
    let mut paragraph_line = 1;
    let mut document_has_content = false;
    let mut block_token = raw_escapes
        .iter()
        .map(|escape| escape.ordinal)
        .max()
        .unwrap_or(0)
        + 1;
    let paired_tag_tokens = wikidot_paired_tag_tokens(text, &code_ranges, &raw_escapes);
    let mut item_start =
        wikidot_list_line_marker(&characters, 0).map(|marker| (block_token + 1, marker));

    while index < characters.len() {
        crate::work::record_work(1);
        if characters[index] != '\u{fffd}' {
            let character = characters[index];
            if character == '\r' || character == '\n' {
                let newline_in_code = replacement_marker_in_ranges(
                    &code_ranges,
                    &mut code_index,
                    byte_offsets[index],
                );
                let mut newline_end = logical_newline_end(&characters, index);
                let mut newline_count = 1;
                while matches!(characters.get(newline_end), Some('\r' | '\n')) {
                    crate::work::record_work(1);
                    newline_end = logical_newline_end(&characters, newline_end);
                    newline_count += 1;
                }
                output.extend(characters[index..newline_end].iter().copied());
                if newline_count >= 2 {
                    if document_has_content {
                        paragraph_line = 1;
                        block_token += 2;
                    }
                    if !newline_in_code {
                        item_start = wikidot_list_line_marker(&characters, newline_end)
                            .map(|marker| (block_token + 1, marker));
                    }
                } else {
                    if document_has_content {
                        paragraph_line += 1;
                    }
                    if !newline_in_code {
                        item_start = match item_start {
                            Some((start, _)) => {
                                wikidot_list_line_marker(&characters, newline_end)
                                    .map(|marker| (start + 2, marker))
                            }
                            None => {
                                if line_has_content
                                    && wikidot_list_line_marker(&characters, newline_end)
                                        .is_some()
                                {
                                    block_token += 2;
                                }
                                wikidot_list_line_marker(&characters, newline_end)
                                    .map(|marker| (block_token + 1, marker))
                            }
                        };
                    }
                }
                line_has_content = false;
                index = newline_end;
            } else {
                output.push(character);
                line_has_content = true;
                if !character.is_ascii_whitespace() {
                    document_has_content = true;
                }
                index += 1;
            }
            continue;
        }

        let run_start = index;
        while characters.get(index) == Some(&'\u{fffd}') {
            crate::work::record_work(1);
            index += 1;
        }
        if replacement_marker_in_ranges(
            &shielded_ranges,
            &mut shielded_index,
            byte_offsets[run_start],
        ) {
            output.extend(characters[run_start..index].iter().copied());
            line_has_content = true;
            document_has_content = true;
            continue;
        }
        if index - run_start != 1 {
            if wikidot_replacement_needs_syntax_barrier(
                text,
                byte_offsets[run_start],
                line_has_content,
                characters.get(index).copied(),
            ) {
                output.push(super::typography::WIKIDOT_STRIPPED_FFFD_SENTINEL);
                line_has_content = true;
                document_has_content = true;
            }
            continue;
        }

        let mut digit_end = index;
        while characters.get(digit_end).is_some_and(char::is_ascii_digit) {
            crate::work::record_work(1);
            digit_end += 1;
        }
        if digit_end > index
            && characters.get(digit_end) == Some(&'\u{fffd}')
            && let Ok(ordinal) =
                text[byte_offsets[index]..byte_offsets[digit_end]].parse::<usize>()
            && let Some(escape) =
                raw_escapes.iter().find(|escape| escape.ordinal == ordinal)
        {
            output.push_str(&text[escape.start..escape.end]);
            index = digit_end + 1;
            line_has_content = true;
            document_has_content = true;
            continue;
        }

        let bold_close = if characters.get(index) == Some(&'*')
            && characters.get(index + 1) == Some(&'*')
        {
            wikidot_bold_close(&characters, index + 2)
        } else {
            None
        };
        if let Some(close) = bold_close {
            let enclosing = item_start.map_or(block_token, |(start, _)| start);
            output.push_str(&(enclosing + 2).to_string());
            output.extend(characters[index + 2..close].iter().copied());
            index = close + 2;
            line_has_content = true;
            document_has_content = true;
            continue;
        }

        match characters.get(index).copied() {
            None => {
                output.push_str(&(block_token + 1).to_string());
                line_has_content = true;
            }
            Some('\\') if index + 1 == characters.len() => {
                output.push_str(&paragraph_line.to_string());
                output.push('\u{fffd}');
                line_has_content = true;
            }
            Some('\r' | '\n') => {
                let first_end = logical_newline_end(&characters, index);
                if first_end == characters.len() {
                    output.push_str(&(block_token + 1).to_string());
                    index = first_end;
                } else if matches!(characters.get(first_end), Some('\r' | '\n')) {
                    output.push_str(&(block_token + 1).to_string());
                    output.push_str(&(block_token + 2).to_string());
                    let second_end = logical_newline_end(&characters, first_end);
                    if wikidot_heading_line_before(&characters, run_start) {
                        output.push('\u{0001}');
                        output.extend(characters[index..second_end].iter().copied());
                    }
                    index = second_end;
                    block_token += 2;
                    item_start = wikidot_list_line_marker(&characters, index)
                        .map(|marker| (block_token + 1, marker));
                } else {
                    let merged_item = match item_start {
                        Some((start, marker))
                            if wikidot_list_line_marker(&characters, first_end)
                                == Some(marker) =>
                        {
                            Some((start, marker))
                        }
                        _ => None,
                    };
                    if let Some((start, marker)) = merged_item {
                        output.push_str(&(start + 1).to_string());
                        output.push_str(&(start + 2).to_string());
                        let mut consume = first_end;
                        while matches!(characters.get(consume), Some(' ' | '\t')) {
                            crate::work::record_work(1);
                            consume += 1;
                        }
                        while characters.get(consume) == Some(&marker.0) {
                            crate::work::record_work(1);
                            consume += 1;
                        }
                        if matches!(characters.get(consume), Some(' ' | '\t')) {
                            consume += 1;
                        }
                        item_start = Some((start + 2, marker));
                        index = consume;
                    } else {
                        output.push(if line_has_content { '1' } else { '2' });
                        index = first_end;
                        item_start = match item_start {
                            Some((start, _)) => {
                                wikidot_list_line_marker(&characters, first_end)
                                    .map(|marker| (start + 2, marker))
                            }
                            None => {
                                if line_has_content
                                    && wikidot_list_line_marker(&characters, first_end)
                                        .is_some()
                                {
                                    block_token += 2;
                                }
                                wikidot_list_line_marker(&characters, first_end)
                                    .map(|marker| (block_token + 1, marker))
                            }
                        };
                    }
                }
                line_has_content = true;
            }
            Some(_) => {
                let escape_start = byte_offsets[index];
                if Some(byte_offsets[run_start]) != swallowed_raw_end
                    && let Ok(escape_index) = raw_escapes
                        .binary_search_by_key(&escape_start, |escape| escape.start)
                {
                    let escape = raw_escapes[escape_index];
                    output.push(super::typography::WIKIDOT_STRIPPED_FFFD_SENTINEL);
                    output.push_str(&escape.ordinal.to_string());
                    output.push(super::typography::WIKIDOT_STRIPPED_FFFD_SENTINEL);
                    index = byte_offsets
                        .binary_search(&escape.end)
                        .expect("raw escape end must be a character boundary");
                    swallowed_raw_end = Some(escape.end);
                    line_has_content = true;
                    document_has_content = true;
                } else if paired_tag_tokens
                    .binary_search_by_key(&escape_start, |tag| tag.start)
                    .ok()
                    .is_some_and(|idx| {
                        let paired = &paired_tag_tokens[idx];
                        let body = &text[paired.body_start..paired.body_end];
                        let sentinel = super::typography::WIKIDOT_STRIPPED_FFFD_SENTINEL;
                        match paired.kind {
                            WikidotPairedTagKind::Span | WikidotPairedTagKind::Size
                                if body.bytes().all(|b| matches!(b, b' ' | b'\t'))
                                    || (!body.starts_with(['\r', '\n'])
                                        && !body.contains('\u{fffd}')
                                        && !body.contains("@@")
                                        && !body.contains("@<")
                                        && !body.contains("``")
                                        && !wikidot_body_has_known_inline_tag(body)) =>
                            {
                                emit_wikidot_inline_tag(
                                    &mut output,
                                    text,
                                    &paired_tag_tokens,
                                    idx,
                                    sentinel,
                                );
                            }
                            WikidotPairedTagKind::Div
                                if body.bytes().all(|b| {
                                    matches!(b, b' ' | b'\t' | b'\r' | b'\n')
                                }) && body.bytes().filter(|&b| b == b'\n').count()
                                    >= 2 =>
                            {
                                output.push(sentinel);
                                output.push_str(&paired.open_id.to_string());
                                output.push_str(&paired.close_id.to_string());
                                output.push(sentinel);
                                output.push_str(&text[paired.start..paired.end]);
                            }
                            WikidotPairedTagKind::Div
                                if let Some(para_id) = paired.first_para_id
                                    && !body.contains("[[")
                                    && !body.contains('\u{fffd}') =>
                            {
                                let trimmed = body.trim_matches(['\r', '\n']);
                                output.push(sentinel);
                                output.push_str(&paired.open_id.to_string());
                                output.push_str(&para_id.to_string());
                                output.push(sentinel);
                                if let Some((first, rest)) =
                                    split_first_blank_line(trimmed)
                                {
                                    output.push_str(first);
                                    output.push_str("[[div]]\n\n[[/div]]\n\n");
                                    output.push_str(rest);
                                    output.push('\n');
                                } else {
                                    output.push_str(trimmed.trim_end());
                                }
                                output.push_str("[[div]]\n\n[[/div]]");
                            }
                            _ => return false,
                        }
                        index = byte_offsets
                            .binary_search(&paired.end)
                            .expect("paired tag end must be a char boundary");
                        line_has_content = true;
                        document_has_content = true;
                        true
                    })
                {
                } else if wikidot_replacement_needs_syntax_barrier(
                    text,
                    byte_offsets[run_start],
                    line_has_content,
                    characters.get(index).copied(),
                ) {
                    output.push(super::typography::WIKIDOT_STRIPPED_FFFD_SENTINEL);
                    line_has_content = true;
                    document_has_content = true;
                }
            }
        }
    }

    *text = output;
}

fn wikidot_paired_tag_tokens(
    text: &str,
    code_ranges: &[Range<usize>],
    raw_escapes: &[crate::wikidot_raw_escape::NumberedEscape],
) -> Vec<WikidotPairedTagToken> {
    let bytes = text.as_bytes();
    if !bytes.contains(&b'[') {
        return Vec::new();
    }
    let mut blocked = Vec::with_capacity(code_ranges.len() + raw_escapes.len());
    blocked.extend(code_ranges.iter().cloned());
    blocked.extend(raw_escapes.iter().map(|escape| escape.start..escape.end));
    let blocked = super::merge_sorted_ranges(blocked);
    let active_code_count = crate::wikidot_code::active_ranges(text).len();
    let raw_html_count = raw_escapes
        .iter()
        .filter(|escape| text[escape.start..].starts_with("@<"))
        .count();
    let max_raw = raw_escapes
        .iter()
        .map(|escape| escape.ordinal)
        .max()
        .unwrap_or(0);
    let mut next_id = max_raw.max(raw_html_count + active_code_count) + 1;
    let mut tags = Vec::new();
    for pass in [
        WikidotPairedTagKind::Span,
        WikidotPairedTagKind::Size,
        WikidotPairedTagKind::Div,
    ] {
        let mut blocked_idx = 0usize;
        let mut pos = 0usize;
        let mut stack: Vec<(WikidotPairedTagKind, &'static str, usize, usize)> =
            Vec::new();
        while pos < bytes.len() {
            crate::work::record_work(1);
            if replacement_marker_in_ranges(&blocked, &mut blocked_idx, pos) {
                pos += 1;
                continue;
            }
            if bytes[pos] != b'[' || bytes.get(pos + 1) != Some(&b'[') {
                pos += 1;
                continue;
            }
            if bytes.get(pos + 2) == Some(&b'/') {
                if let Some((close_name, close_end)) = match_paired_tag_close(text, pos)
                    && let Some(stack_pos) = stack
                        .iter()
                        .rposition(|(_, name, _, _)| *name == close_name)
                {
                    let (kind, _, start, body_start) = stack.remove(stack_pos);
                    let body = &text[body_start..pos];
                    if kind != WikidotPairedTagKind::Div || body.contains('\n') {
                        tags.push(WikidotPairedTagToken {
                            kind,
                            start,
                            body_start,
                            body_end: pos,
                            end: close_end,
                            open_id: next_id,
                            close_id: next_id + 1,
                            first_para_id: None,
                        });
                        next_id += 2;
                    }
                    pos = close_end;
                    continue;
                }
                pos += 2;
                continue;
            }
            if let Some((kind, name, open_end)) = match_paired_tag_open(text, pos, pass) {
                stack.push((kind, name, pos, open_end));
                pos = open_end;
                continue;
            }
            pos += 2;
        }
    }
    tags.sort_unstable_by_key(|tag| tag.start);
    for tag in &mut tags {
        if tag.kind == WikidotPairedTagKind::Div {
            let trimmed = text[tag.body_start..tag.body_end].trim_matches(['\r', '\n']);
            if !trimmed
                .bytes()
                .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
            {
                tag.first_para_id = Some(next_id);
                next_id += count_blank_line_paragraphs(trimmed) * 2;
            }
        }
    }
    tags
}

fn split_first_blank_line(text: &str) -> Option<(&str, &str)> {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            let mut j = i + 1;
            while j < bytes.len() && matches!(bytes[j], b' ' | b'\t' | b'\r') {
                j += 1;
            }
            if j >= bytes.len() || bytes[j] != b'\n' {
                i += 1;
                continue;
            }
            let mut k = j + 1;
            while k < bytes.len() && matches!(bytes[k], b'\r' | b'\n') {
                k += 1;
            }
            return Some((&text[..i], &text[k..]));
        }
        i += 1;
    }
    None
}

fn count_blank_line_paragraphs(trimmed: &str) -> usize {
    let mut count = 1usize;
    let mut rest = trimmed;
    while let Some((_, tail)) = split_first_blank_line(rest) {
        count += 1;
        rest = tail;
    }
    count
}

fn emit_wikidot_inline_tag(
    output: &mut String,
    text: &str,
    tags: &[WikidotPairedTagToken],
    idx: usize,
    sentinel: char,
) {
    let paired = &tags[idx];
    let mut emit_pos = paired.body_start;
    let mut cursor = idx + 1;
    let mut skip_closes: Vec<(Range<usize>, usize)> =
        vec![(paired.body_end..paired.end, paired.close_id)];
    output.push(sentinel);
    output.push_str(&paired.open_id.to_string());
    loop {
        while let Some(pos) = skip_closes.iter().position(|(r, _)| emit_pos == r.start) {
            let (close_range, close_id) = skip_closes.swap_remove(pos);
            output.push_str(&close_id.to_string());
            emit_pos = close_range.end;
        }
        let Some(child) = tags.get(cursor).filter(|child| {
            child.kind != WikidotPairedTagKind::Div
                && child.end <= paired.body_end
                && child.start == emit_pos
        }) else {
            break;
        };
        output.push_str(&child.open_id.to_string());
        emit_pos = child.body_start;
        skip_closes.push((child.body_end..child.end, child.close_id));
        cursor += 1;
    }
    output.push(sentinel);
    skip_closes.sort_unstable_by_key(|(range, _)| range.start);
    for (close_range, _) in skip_closes {
        let end = close_range.start.min(paired.body_end);
        if emit_pos < end {
            output.push_str(&text[emit_pos..end]);
        }
        emit_pos = emit_pos.max(close_range.end.min(paired.body_end));
    }
}

fn wikidot_body_has_known_inline_tag(body: &str) -> bool {
    let lower = body.to_ascii_lowercase();
    let mut rest = lower.as_str();
    while let Some(pos) = rest.find("[[") {
        let after = &rest[pos + 2..];
        let tag = after.strip_prefix('/').unwrap_or(after);
        if [
            "a ", "a_", "a]", "raw", "code", "html", "math", "footnote", "bibcite",
            "module", "image",
        ]
        .iter()
        .any(|prefix| tag.starts_with(prefix))
        {
            return true;
        }
        rest = after;
    }
    false
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WikidotPairedTagKind {
    Span,
    Size,
    Div,
}

struct WikidotPairedTagToken {
    kind: WikidotPairedTagKind,
    start: usize,
    body_start: usize,
    body_end: usize,
    end: usize,
    open_id: usize,
    close_id: usize,
    first_para_id: Option<usize>,
}

fn match_paired_tag_open(
    text: &str,
    start: usize,
    pass: WikidotPairedTagKind,
) -> Option<(WikidotPairedTagKind, &'static str, usize)> {
    let rest = &text[start + 2..];
    let candidates: &[(&str, WikidotPairedTagKind)] = match pass {
        WikidotPairedTagKind::Span => &[("span", WikidotPairedTagKind::Span)],
        WikidotPairedTagKind::Size => &[("size", WikidotPairedTagKind::Size)],
        WikidotPairedTagKind::Div => &[("div", WikidotPairedTagKind::Div)],
    };
    for &(name, kind) in candidates {
        let len = name.len();
        if rest
            .get(..len)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(name))
        {
            let mut after = len;
            if rest.as_bytes().get(after) == Some(&b'_') {
                after += 1;
            }
            let Some(&delim) = rest.as_bytes().get(after) else {
                continue;
            };
            if !matches!(delim, b']' | b' ' | b'\t') {
                continue;
            }
            let close_rel = rest[after..].find("]]")?;
            return Some((kind, name, start + 2 + after + close_rel + 2));
        }
    }
    None
}

fn match_paired_tag_close(text: &str, start: usize) -> Option<(&'static str, usize)> {
    let rest = &text[start + 3..];
    for name in ["span", "size", "div"] {
        let len = name.len();
        if rest
            .get(..len)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(name))
            && rest.get(len..len + 2) == Some("]]")
        {
            return Some((name, start + 3 + len + 2));
        }
    }
    None
}

fn wikidot_replacement_needs_syntax_barrier(
    text: &str,
    byte_offset: usize,
    line_has_content: bool,
    next_char: Option<char>,
) -> bool {
    if !line_has_content
        && next_char.is_some_and(|ch| {
            matches!(
                ch,
                '+' | '*' | '#' | '>' | '=' | ':' | '|' | '[' | '-' | '_' | ' ' | '\t'
            )
        })
    {
        return true;
    }

    if let (Some(before @ ('[' | ']')), Some(after)) =
        (text[..byte_offset].chars().next_back(), next_char)
        && before == after
    {
        return true;
    }

    let line_start = text[..byte_offset]
        .rfind(['\n', '\r'])
        .map_or(0, |index| index + 1);
    let line_end = text[byte_offset..]
        .find(['\n', '\r'])
        .map_or(text.len(), |rel| byte_offset + rel);
    let before = &text[line_start..byte_offset];
    let after = &text[byte_offset..line_end];
    if let Some(open_rel) = before.rfind("[[") {
        let open_slice = &before[open_rel..];
        if !open_slice.starts_with("[[[")
            && !open_slice.starts_with("[[/")
            && !open_slice[2..].contains("]]")
            && after.contains("]]")
        {
            return true;
        }
    }
    false
}

fn wikidot_heading_line_before(characters: &[char], end: usize) -> bool {
    let line_start = characters[..end]
        .iter()
        .rposition(|character| matches!(character, '\r' | '\n'))
        .map_or(0, |index| index + 1);
    let mut index = line_start;
    let mut plus_count = 0usize;
    while characters.get(index) == Some(&'+') {
        crate::work::record_work(1);
        plus_count += 1;
        index += 1;
    }
    (1..=6).contains(&plus_count) && matches!(characters.get(index), Some(' ' | '\t'))
}

fn wikidot_replacement_shielded_ranges(
    text: &str,
    code_ranges: &[Range<usize>],
    raw_escapes: &[crate::wikidot_raw_escape::NumberedEscape],
) -> Vec<Range<usize>> {
    let mut ranges = Vec::with_capacity(code_ranges.len() + raw_escapes.len());
    ranges.extend(code_ranges.iter().cloned());
    ranges.extend(raw_escapes.iter().map(|escape| escape.start..escape.end));
    wikidot_replacement_construct_shielded_ranges(text, &mut ranges);
    super::merge_sorted_ranges(ranges)
}

fn wikidot_replacement_construct_shielded_ranges(
    text: &str,
    ranges: &mut Vec<Range<usize>>,
) {
    for token in crate::tokenize(text).tokens() {
        if matches!(
            token.token,
            crate::parsing::Token::Url | crate::parsing::Token::UrlStar
        ) {
            ranges.push(token.span_start()..token.span_end());
        }
    }

    let bytes = text.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        if bytes[pos] != b'[' {
            pos += 1;
            continue;
        }
        let line_end = text[pos..]
            .find(['\n', '\r'])
            .map_or(bytes.len(), |rel| pos + rel);
        let line = &text[pos..line_end];
        if let Some(after) = line.strip_prefix("[[[") {
            if let Some(rel_close) = after.find("]]]") {
                let end = pos + 3 + rel_close + 3;
                ranges.push(pos..end);
                pos = end;
                continue;
            }
        } else if line.starts_with("[[#")
            && line
                .as_bytes()
                .get(3)
                .is_some_and(|b| matches!(b, b' ' | b'\t'))
        {
            if let Some(rel_close) = line[3..].find("]]") {
                let end = pos + 3 + rel_close + 2;
                ranges.push(pos..end);
                pos = end;
                continue;
            }
        } else if let Some(after) = line.strip_prefix("[[") {
            let is_image_or_anchor = after
                .get(..5)
                .is_some_and(|p| p.eq_ignore_ascii_case("image"))
                || after.get(..6).is_some_and(|p| {
                    matches!(p.as_bytes()[0], b'=' | b'<' | b'>')
                        && p[1..].eq_ignore_ascii_case("image")
                })
                || after.get(..7).is_some_and(|p| {
                    p.as_bytes()[0].eq_ignore_ascii_case(&b'f')
                        && matches!(p.as_bytes()[1], b'<' | b'>' | b'=')
                        && p[2..].eq_ignore_ascii_case("image")
                })
                || (after
                    .as_bytes()
                    .first()
                    .is_some_and(|b| b.eq_ignore_ascii_case(&b'a'))
                    && matches!(after.as_bytes().get(1), Some(b' ' | b'\t' | b'_')));
            if is_image_or_anchor && let Some(rel_close) = after.find("]]") {
                let end = pos + 2 + rel_close + 2;
                ranges.push(pos..end);
                pos = end;
                continue;
            } else if !after.starts_with('/')
                && let Some(rel_close) = after.find("]]")
            {
                let head_start = pos + 2;
                let head = &after[..rel_close];
                let delimiters = head
                    .match_indices("=\"")
                    .map(|(index, _)| index)
                    .collect::<Vec<_>>();
                for (index, delimiter) in delimiters.iter().copied().enumerate() {
                    crate::work::record_work(1);
                    let value_start = delimiter + 2;
                    let segment_end =
                        delimiters.get(index + 1).copied().unwrap_or(head.len());
                    if let Some(value_end) = head[value_start..segment_end].rfind('"') {
                        ranges.push(
                            head_start + value_start
                                ..head_start + value_start + value_end,
                        );
                    }
                }
                pos = head_start + rel_close + 2;
                continue;
            }
        } else {
            let rest = line[1..].strip_prefix('*').unwrap_or(&line[1..]);
            let looks_like_url = rest.starts_with('/')
                || rest
                    .get(..7)
                    .is_some_and(|p| p.eq_ignore_ascii_case("http://"))
                || rest
                    .get(..8)
                    .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
                || rest
                    .get(..6)
                    .is_some_and(|p| p.eq_ignore_ascii_case("ftp://"))
                || rest
                    .get(..7)
                    .is_some_and(|p| p.eq_ignore_ascii_case("mailto:"));
            if looks_like_url && let Some(rel_close) = line[1..].find(']') {
                let end = pos + 1 + rel_close + 1;
                ranges.push(pos..end);
                pos = end;
                continue;
            }
        }
        pos += 1;
    }
}

fn wikidot_replacement_bib_ranges(text: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let bytes = text.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        if bytes[pos] == b'('
            && text[pos..]
                .get(..9)
                .is_some_and(|p| p.eq_ignore_ascii_case("((bibcite"))
            && bytes
                .get(pos + 9)
                .is_some_and(|b| matches!(b, b' ' | b'\t'))
        {
            let line_end = text[pos..]
                .find(['\n', '\r'])
                .map_or(bytes.len(), |rel| pos + rel);
            if let Some(rel_close) = text[pos + 9..line_end].find("))") {
                let end = pos + 9 + rel_close + 2;
                ranges.push(pos..end);
                pos = end;
                continue;
            }
        }
        pos += 1;
    }

    let lower = text.to_ascii_lowercase();
    let mut search = 0usize;
    while let Some(rel_open) = lower[search..].find("[[bibliography") {
        let open_start = search + rel_open;
        let Some(rel_head_end) = lower[open_start..].find("]]") else {
            break;
        };
        let body_start = open_start + rel_head_end + 2;
        let Some(rel_close) = lower[body_start..].find("[[/bibliography]]") else {
            break;
        };
        let body_end = body_start + rel_close;
        let mut line_start = body_start;
        while line_start < body_end {
            let line_end = text[line_start..body_end]
                .find(['\n', '\r'])
                .map_or(body_end, |rel| line_start + rel);
            let line = &text[line_start..line_end];
            let trimmed = line.trim_start_matches([' ', '\t']);
            if let Some(after_colon) = trimmed.strip_prefix(':') {
                let lead = line.len() - trimmed.len();
                if let Some(second_colon) = after_colon.find(':') {
                    ranges.push(
                        line_start + lead..line_start + lead + 1 + second_colon + 1,
                    );
                }
            }
            line_start = line_end + 1;
        }
        search = body_end + "[[/bibliography]]".len();
    }

    super::merge_sorted_ranges(ranges)
}

fn replacement_marker_in_ranges(
    ranges: &[Range<usize>],
    cursor: &mut usize,
    offset: usize,
) -> bool {
    while ranges.get(*cursor).is_some_and(|range| range.end <= offset) {
        crate::work::record_work(1);
        *cursor += 1;
    }
    ranges
        .get(*cursor)
        .is_some_and(|range| range.start <= offset && offset < range.end)
}

fn wikidot_list_line_marker(
    characters: &[char],
    line_start: usize,
) -> Option<(char, usize)> {
    let mut index = line_start;
    while matches!(characters.get(index), Some(' ' | '\t')) {
        crate::work::record_work(1);
        index += 1;
    }
    let marker = characters.get(index).copied()?;
    if !matches!(marker, '*' | '#') {
        return None;
    }
    let mut depth = 0usize;
    while characters.get(index) == Some(&marker) {
        crate::work::record_work(1);
        index += 1;
        depth += 1;
    }
    match characters.get(index) {
        Some(' ' | '\t') | None => Some((marker, depth)),
        _ => None,
    }
}

fn wikidot_bold_close(characters: &[char], start: usize) -> Option<usize> {
    let mut index = start;
    let mut has_content = false;
    while let Some(&character) = characters.get(index) {
        crate::work::record_work(1);
        if character == '\r' || character == '\n' {
            return None;
        }
        if character == '*' && characters.get(index + 1) == Some(&'*') {
            return if has_content { Some(index) } else { None };
        }
        if !character.is_ascii_whitespace() {
            has_content = true;
        }
        index += 1;
    }
    None
}

pub(super) fn preserve_wikidot_document_indentation_barrier(text: &mut String) {
    let leading_len = text
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t' | b'\n' | b'\r'))
        .count();
    if wikidot_spaced_inner_include_example(text, leading_len) {
        return;
    }
    let structural = text.as_bytes().get(leading_len).copied();
    let own_line_indented = text[..leading_len]
        .rsplit(['\n', '\r'])
        .next()
        .is_some_and(|line| line.bytes().any(|byte| matches!(byte, b' ' | b'\t')));
    if own_line_indented
        && matches!(
            structural,
            Some(
                b'>' | b'='
                    | b'+'
                    | b'|'
                    | b'['
                    | b'_'
                    | b'\\'
                    | b'*'
                    | b'#'
                    | b'~'
                    | b':'
                    | b'-',
            )
        )
    {
        let replacement = if matches!(structural, Some(b'_' | b'\\'))
            || text[leading_len..].starts_with("[!--")
        {
            "\0 "
        } else {
            "\0"
        };
        text.replace_range(..leading_len, replacement);
    }
}

/// Live Wikidot drops the ASCII whitespace that directly precedes a
/// `[[footnote]]` reference before line-oriented block parsing, so a block
/// head written on the previous line no longer owns its line and falls back to
/// literal text.
pub(super) fn remove_wikidot_space_before_footnote(text: &mut String) {
    const FOOTNOTE: &str = "[[footnote]]";
    const FOOTNOTE_CLOSE: &str = "[[/footnote]]";

    if !text.contains(FOOTNOTE) {
        return;
    }

    let literal = LiteralRegionIndex::new(text);
    let math_ranges = collect_wikidot_math_ranges(text, &literal);
    let in_opaque =
        |pos: usize| literal.contains(pos) || position_in_ranges(&math_ranges, pos);
    let mut removals: Vec<Range<usize>> = Vec::new();
    let mut cursor = 0usize;
    let mut open_references = 0usize;
    while cursor < text.len() {
        crate::work::record_work(1);
        let rest = &text[cursor..];
        let next_open = rest.find(FOOTNOTE).map(|index| cursor + index);
        let next_close = rest.find(FOOTNOTE_CLOSE).map(|index| cursor + index);
        let (at, is_open) = match (next_open, next_close) {
            (Some(open_at), Some(close_at)) if close_at < open_at => (close_at, false),
            (Some(open_at), _) => (open_at, true),
            (None, Some(close_at)) => (close_at, false),
            (None, None) => break,
        };
        if !is_open {
            cursor = at + FOOTNOTE_CLOSE.len();
            if !in_opaque(at) && open_references > 0 {
                open_references -= 1;
            }
            continue;
        }

        cursor = at + FOOTNOTE.len();
        let inside_footnote_reference = open_references > 0;
        if in_opaque(at) || inside_footnote_reference {
            continue;
        }
        let close_ahead = {
            let mut close_cursor = cursor;
            loop {
                crate::work::record_work(1);
                let Some(relative) = text[close_cursor..].find(FOOTNOTE_CLOSE) else {
                    break None;
                };
                let close_at = close_cursor + relative;
                if !in_opaque(close_at) {
                    break Some(close_at);
                }
                close_cursor = close_at + FOOTNOTE_CLOSE.len();
            }
        };
        if close_ahead.is_none() {
            continue;
        };
        open_references += 1;

        let start = at;
        let mut space_start = start;
        loop {
            while space_start > 0
                && matches!(
                    text.as_bytes()[space_start - 1],
                    b' ' | b'\t' | b'\r' | b'\n'
                )
            {
                space_start -= 1;
            }
            let Some(comment_start) =
                wikidot_definition_term_comment(text, space_start, &literal)
            else {
                break;
            };
            space_start = comment_start;
        }
        if space_start == start
            || wikidot_space_before_footnote_in_link_label(text, space_start)
        {
            continue;
        }
        if wikidot_space_after_marked_backslash_head(text, space_start..start) {
            continue;
        }
        if text[..space_start].ends_with('\\')
            && text[space_start..start].starts_with('\n')
        {
            continue;
        }
        if (wikidot_line_end_required_closer(&text[..space_start])
            || (text[space_start..start].contains('\n')
                && wikidot_line_end_required_module_opener(&text[..space_start])))
            && !wikidot_definition_term_line(&text[..space_start])
        {
            if let Some(newline) = text[space_start..start].find('\n') {
                let removal_start = space_start + newline + 1;
                if removal_start < start {
                    removals.push(removal_start..start);
                }
            }
            continue;
        }
        debug_assert!(
            !removals
                .last()
                .is_some_and(|previous| previous.end >= space_start)
        );
        if let Some(newline) = text[space_start..start].find('\n') {
            let line_start = text[..space_start + newline]
                .rfind('\n')
                .map_or(0, |index| index + 1);
            let line = &text[line_start..space_start + newline];
            if line.matches("@@").count() % 2 == 1 {
                let removal_start = space_start + newline + 1;
                if removal_start < start {
                    removals.push(removal_start..start);
                }
                continue;
            }
        }
        removals.push(space_start..start);
    }

    if removals.is_empty() {
        return;
    }

    let mut output = String::with_capacity(text.len());
    let mut last_copied = 0;
    for removal in removals {
        crate::work::record_work(1);
        output.push_str(&text[last_copied..removal.start]);
        last_copied = removal.end;
    }
    output.push_str(&text[last_copied..]);
    *text = output;
}

fn collect_wikidot_math_ranges(
    text: &str,
    literal: &LiteralRegionIndex,
) -> Vec<Range<usize>> {
    const MATH_OPEN: &str = "[[math";
    const MATH_CLOSE: &str = "[[/math]]";

    if !contains_ignore_ascii_case(text, MATH_OPEN)
        || !contains_ignore_ascii_case(text, MATH_CLOSE)
    {
        return Vec::new();
    }

    let mut ranges = Vec::new();
    let mut offset = 0usize;
    while offset < text.len() {
        crate::work::record_work(1);
        let line_end = text[offset..]
            .find('\n')
            .map_or(text.len(), |rel| offset + rel + 1);
        if !literal.contains(offset)
            && text[offset..]
                .get(..MATH_OPEN.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(MATH_OPEN))
            && let Some(close_start) = crate::parsing::wikidot_math_designated_end(
                text,
                offset + MATH_OPEN.len(),
            )
        {
            let close_end = (close_start + MATH_CLOSE.len()).min(text.len());
            ranges.push(offset..close_end);
            offset = text[close_end..]
                .find('\n')
                .map_or(text.len(), |rel| close_end + rel + 1);
            continue;
        }
        offset = line_end;
    }
    ranges
}

fn position_in_ranges(ranges: &[Range<usize>], pos: usize) -> bool {
    ranges
        .binary_search_by(|range| {
            if pos < range.start {
                std::cmp::Ordering::Greater
            } else if pos >= range.end {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    crate::text::contains_ascii_case_insensitive(haystack, needle)
}

pub(crate) fn wikidot_marked_backslash_head(line: &str) -> bool {
    let Some(head) = line.strip_suffix('\\') else {
        return false;
    };
    let mut rest = head.trim_end_matches([' ', '\t']).as_bytes();
    let mut marker = None;
    let mut depth = 0usize;
    while let Some(&byte) = rest.first() {
        crate::work::record_work(1);
        if !matches!(byte, b'>' | b'*' | b'#')
            || marker.is_some_and(|value| value != byte)
        {
            return false;
        }
        marker = Some(byte);
        depth += 1;
        rest = &rest[1..];
        if matches!(rest.first(), Some(b' ' | b'\t')) {
            rest = &rest[1..];
        }
    }
    depth > 0 && rest.is_empty()
}

fn wikidot_space_after_marked_backslash_head(text: &str, range: Range<usize>) -> bool {
    let Some(offset) = text[range.clone()].rfind('\n') else {
        return false;
    };
    let newline = range.start + offset;
    let line_start = text[..newline].rfind('\n').map_or(0, |index| index + 1);
    let line = &text[line_start..newline];
    wikidot_marked_backslash_head(line.strip_suffix('\r').unwrap_or(line))
}

fn wikidot_space_before_footnote_in_link_label(text: &str, space_start: usize) -> bool {
    let line_start = text[..space_start]
        .rfind(['\n', '\r'])
        .map_or(0, |index| index + 1);
    let line_end = text[space_start..]
        .find(['\n', '\r'])
        .map_or(text.len(), |offset| space_start + offset);
    if text[space_start..line_end].contains("[[/footnote]]") {
        return false;
    }
    let bytes = text.as_bytes();
    let mut index = space_start;
    while index > line_start {
        crate::work::record_work(1);
        index -= 1;
        match bytes[index] {
            b']' => return false,
            b'[' if bytes.get(index.wrapping_sub(1)) != Some(&b'[')
                && bytes.get(index + 1) != Some(&b'[') =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

fn wikidot_definition_term_comment(
    text: &str,
    end: usize,
    literal: &LiteralRegionIndex,
) -> Option<usize> {
    let open = text[..end].rfind("[!--")?;
    let body = text[open + "[!--".len()..end].strip_suffix("--]")?;
    if literal.contains(open)
        || body.contains('[')
        || body.contains('@')
        || body.contains("--]")
    {
        return None;
    }
    let before = &text[..open];
    let line_start = before.rfind('\n').map_or(0, |index| index + 1);
    let term = before[line_start..].strip_prefix(':')?;
    (!term.is_empty() && term.bytes().all(|byte| matches!(byte, b' ' | b'\t')))
        .then_some(open)
}

fn wikidot_definition_term_line(prefix: &str) -> bool {
    let line_start = prefix.rfind('\n').map_or(0, |index| index + 1);
    let line = &prefix[line_start..];
    line.starts_with(": ") || line.starts_with(":\t")
}

fn wikidot_line_end_required_closer(text: &str) -> bool {
    let trimmed = text.trim_end_matches([' ', '\t', '\r', '\n']);
    let mut end = trimmed.len();
    while let Some(comment) = trimmed[..end].rfind("[!--") {
        crate::work::record_work(1);
        if !trimmed[comment..end].ends_with("--]") {
            break;
        }
        let line_start = trimmed[..comment].rfind('\n').map_or(0, |index| index + 1);
        if !trimmed[line_start..comment]
            .bytes()
            .all(|byte| matches!(byte, b' ' | b'\t'))
        {
            break;
        }
        end = trimmed[..comment]
            .trim_end_matches([' ', '\t', '\r', '\n'])
            .len();
    }
    let Some(close_start) = trimmed[..end].rfind("[[/") else {
        return false;
    };
    let Some(name) = trimmed[close_start + 3..end].strip_suffix("]]") else {
        return false;
    };
    let name = name.split_ascii_whitespace().next().unwrap_or_default();
    name.eq_ignore_ascii_case("code")
        || name.eq_ignore_ascii_case("math")
        || name.eq_ignore_ascii_case("html")
        || name.eq_ignore_ascii_case("module")
}

fn wikidot_line_end_required_module_opener(text: &str) -> bool {
    let trimmed = text.trim_end_matches([' ', '\t']);
    let line_start = trimmed.rfind('\n').map_or(0, |index| index + 1);
    let line = trimmed[line_start..]
        .strip_suffix('\r')
        .unwrap_or(&trimmed[line_start..]);
    let Some(after_open) = line.get("[[module".len()..) else {
        return false;
    };
    if !line.as_bytes()[.."[[module".len()].eq_ignore_ascii_case(b"[[module")
        || !after_open.starts_with([' ', '\t'])
    {
        return false;
    }
    let Some(inner) = after_open.strip_suffix("]]") else {
        return false;
    };
    let name = inner
        .trim_start_matches([' ', '\t'])
        .split([' ', '\t'])
        .next()
        .unwrap_or_default();
    !name.is_empty()
        && name.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'/')
        })
}

pub(super) fn preserve_wikidot_terminal_backslash_run(text: &mut String) {
    let trailing_newline_start = text.trim_end_matches(['\r', '\n']).len();
    if trailing_newline_start < text.len()
        && text[..trailing_newline_start].ends_with('\\')
    {
        text.truncate(trailing_newline_start);
    }
    if !text.ends_with('\\') {
        return;
    }
    drop_wikidot_lone_terminal_backslash(text);
    if text.ends_with("\\\\") {
        text.insert(text.len() - 1, '\u{0001}');
    }
}

/// Final lines that hold only `\` leave nothing behind, also when a parser
/// function that expanded to nothing stood before the backslash.
pub(super) fn drop_wikidot_lone_terminal_backslash(text: &mut String) {
    if text.ends_with("\n\\") || text.ends_with("\r\\") {
        text.pop();
        while text.ends_with("\n\\\n") {
            text.pop();
            text.pop();
        }
    }
}

fn logical_newline_end(characters: &[char], start: usize) -> usize {
    if characters[start] == '\r' && characters.get(start + 1) == Some(&'\n') {
        start + 2
    } else {
        start + 1
    }
}
pub fn substitute(text: &mut String) {
    substitute_for_layout(text, false);
}

fn rewrite_bibliography_first_dash_line(text: &mut String) {
    if !text.contains("[[bibliography") {
        return;
    }
    let mut output = String::with_capacity(text.len());
    let mut cursor = 0usize;
    let mut changed = false;
    while let Some(relative_open) = text[cursor..].find("[[bibliography") {
        crate::work::record_work(1);
        let open = cursor + relative_open;
        output.push_str(&text[cursor..open]);
        let Some(relative_close) = text[open..].find("]]") else {
            cursor = open;
            break;
        };
        let head_end = open + relative_close + 2;
        output.push_str(&text[open..head_end]);
        if text[head_end..].starts_with("\n--\n--") {
            output.push_str("\n\u{2014} \n");
            cursor = head_end + 4;
            changed = true;
        } else {
            cursor = head_end;
        }
    }
    output.push_str(&text[cursor..]);
    if changed {
        *text = output;
    }
}

fn mark_self_removing_first_line_occupancy(text: &mut String) {
    if !text.contains("{{") {
        return;
    }
    let mut output = String::with_capacity(text.len() + 8);
    let mut cursor = 0usize;
    let mut changed = false;
    for line in text.split_inclusive('\n') {
        crate::work::record_work(1);
        let content = line.strip_suffix('\n').unwrap_or(line);
        let whitespace_token = matches!(content, "{{ }}" | "{{  }}" | "{{\t}}");
        if whitespace_token && line.ends_with('\n') && cursor == 0 {
            output.push_str(content);
            output.push('\u{001f}');
            output.push('\n');
            changed = true;
        } else {
            output.push_str(line);
        }
        cursor += line.len();
    }
    if changed {
        *text = output;
    }
}

fn quote_marker_width(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut index = 0usize;
    while bytes.get(index) == Some(&b'>') {
        crate::work::record_work(1);
        index += 1;
        if bytes.get(index) == Some(&b' ') {
            index += 1;
        }
    }
    (index > 0).then_some(index)
}

fn rewrite_truly_empty_first_quote_token(text: &mut String) {
    if !text.contains("> {{}}") {
        return;
    }
    let lines = text.split_inclusive('\n').collect::<Vec<_>>();
    let mut output = String::with_capacity(text.len() + 1);
    let mut changed = false;
    for (index, line) in lines.iter().enumerate() {
        crate::work::record_work(1);
        let content = line.strip_suffix('\n').unwrap_or(line);
        let Some(marker_width) = quote_marker_width(content) else {
            output.push_str(line);
            continue;
        };
        let followed = lines.get(index + 1).is_some_and(|next| {
            let next_content = next.strip_suffix('\n').unwrap_or(next);
            quote_marker_width(next_content).is_some_and(|width| {
                !next_content[width..]
                    .trim_start_matches([' ', '\t'])
                    .is_empty()
            })
        });
        if followed && &content[marker_width..] == "{{}}" {
            output.push_str(&content[..marker_width]);
            output.push_str("{{ }}");
            output.push('\n');
            changed = true;
        } else {
            output.push_str(line);
        }
    }
    if changed {
        *text = output;
    }
}

pub(super) fn normalize_line_endings(text: &mut String) {
    if !text.contains('\r') {
        return;
    }
    let mut buffer = String::new();
    DOS_MAC_NEWLINES.replace(text, &mut buffer);
}

pub(super) fn collapse_wikidot_whitespace_only_lines(text: &mut String) {
    let mut buffer = String::new();
    WIKIDOT_WHITESPACE_ONLY_LINE.replace(text, &mut buffer);
}

pub(super) fn substitute_wikidot_after_parser_functions(text: &mut String) {
    if text.chars().any(|ch| {
        crate::preproc::typography::wikidot_literal_typography_to_sentinel(ch).is_some()
    }) {
        let mut protected = String::with_capacity(text.len());
        for ch in text.chars() {
            protected.push(
                crate::preproc::typography::wikidot_literal_typography_to_sentinel(ch)
                    .unwrap_or(ch),
            );
        }
        *text = protected;
    }
    substitute_for_layout(text, true);
}

#[cfg(test)]
pub(super) fn substitute_wikidot(text: &mut String) {
    normalize_line_endings(text);
    collapse_wikidot_whitespace_only_lines(text);
    substitute_wikidot_after_parser_functions(text);
}

pub(crate) fn join_continued_lines_wikidot(text: &mut String) {
    if !text.contains("\\\n") {
        return;
    }
    let mut buffer = String::new();
    let date_head_continuations = join_continued_lines(text, &mut buffer, true);
    invalidate_wikidot_continued_date_heads(text, &date_head_continuations);
}

/// Collapse physical lines containing only whitespace without applying the
/// rest of the document-level whitespace preprocessor.
///
/// Delayed List-mode callers already hold source ranges for runtime values,
/// so they cannot safely rerun all preprocessing after substitution. This
/// source-preserving boundary is the one Wikidot operation they need before
/// constructing those ranges.
pub fn normalize_wikidot_whitespace_only_lines(text: &mut String) {
    let mut buffer = String::new();
    WHITESPACE_ONLY_LINE.replace(text, &mut buffer);
}

fn substitute_for_layout(text: &mut String, wikidot_compatibility: bool) {
    crate::work::observe_input(text.len());
    let mut buffer = String::new();

    macro_rules! replace {
        ($replacer:expr) => {
            $replacer.replace(text, &mut buffer)
        };
    }

    replace!(DOS_MAC_NEWLINES);

    if wikidot_compatibility && STRIP_DOCUMENT_LEADING_WHITESPACE.get() {
        preserve_wikidot_document_indentation_barrier(text);
    }
    strip_document_leading_whitespace(text, &mut buffer, wikidot_compatibility);

    if !wikidot_compatibility {
        replace_leading_spaces(text);
        replace!(WHITESPACE_ONLY_LINE);
    }

    if wikidot_compatibility {
        wikidot_truncate_iframe_url_continuations(text);
        mark_self_removing_first_line_occupancy(text);
        rewrite_truly_empty_first_quote_token(text);
        rewrite_bibliography_first_dash_line(text);
        strip_wikidot_authored_raw_unit_separators(text);
    }

    let had_wikidot_continuation = wikidot_compatibility && text.contains("\\\n");
    let date_head_continuations =
        join_continued_lines(text, &mut buffer, wikidot_compatibility);

    if wikidot_compatibility {
        if had_wikidot_continuation && text.contains("[[footnote]]") {
            remove_wikidot_space_before_footnote(text);
        }
        invalidate_wikidot_continued_date_heads(text, &date_head_continuations);
        if STRIP_DOCUMENT_LEADING_WHITESPACE.get() {
            preserve_wikidot_document_indentation_barrier(text);
        }
        normalize_wikidot_code_body_bytes(text);
        expand_wikidot_list_indentation_tabs(text);
        preserve_adjacent_wikidot_tab_link_spacing(text);
        preserve_wikidot_tab_empty_label_link_spacing(text);
    }

    if wikidot_compatibility {
        preserve_wikidot_quote_tab_separator(text);
        preserve_wikidot_bibcite_tab_separator(text);
        preserve_wikidot_bibliography_tab_gap(text);
        preserve_wikidot_bibliography_tab_prefix(text);
        preserve_wikidot_definition_list_colon_tab(text);
    }

    if wikidot_compatibility {
        double_tabs_after_wikidot_math_closer_lines(text);
    }

    replace_tabs(text, &mut buffer, wikidot_compatibility);

    if !wikidot_compatibility && text.contains('\0') {
        *text = text.replace('\0', " ");
    }

    let keep_terminal_empty_center_newline =
        wikidot_compatibility && wikidot_ends_with_terminated_empty_center_line(text);
    replace!(TRAILING_NEWLINES);
    if keep_terminal_empty_center_newline {
        text.push('\n');
    }
}

fn wikidot_ends_with_terminated_empty_center_line(text: &str) -> bool {
    let trimmed = text.trim_end_matches('\n');
    if trimmed.len() == text.len() {
        return false;
    }
    let line_start = trimmed.rfind('\n').map_or(0, |index| index + 1);
    trimmed[line_start..]
        .strip_prefix("= ")
        .is_some_and(|rest| rest.bytes().all(|byte| matches!(byte, b' ' | b'\t')))
}

fn strip_wikidot_authored_raw_unit_separators(text: &mut String) {
    if !text.contains('\u{001f}') {
        return;
    }

    let mut shielded = crate::wikidot_code::active_body_ranges(text);
    shielded.extend(wikidot_html_body_ranges(text));
    let shielded = super::merge_sorted_ranges(shielded);

    let bytes = text.as_bytes();
    let mut raw_ranges = Vec::new();
    let mut index = 0usize;
    while index + 1 < bytes.len() {
        crate::work::record_work(1);
        if index_in_ranges(&shielded, index) {
            index += 1;
            continue;
        }
        if bytes[index] == b'@' && bytes[index + 1] == b'<' {
            let mut probe = index + 2;
            let mut close = None;
            while probe + 1 < bytes.len() {
                crate::work::record_work(1);
                if matches!(bytes[probe], b'\n' | b'\r')
                    || (bytes[probe] == b'\\' && bytes[probe + 1] == b'\n')
                {
                    break;
                }
                if bytes[probe] == b'>' && bytes[probe + 1] == b'@' {
                    close = Some(probe);
                    break;
                }
                probe += 1;
            }
            if let Some(close) = close {
                raw_ranges.push(index + 2..close);
                index = close + 2;
                continue;
            }
        } else if bytes[index] == b'@' && bytes[index + 1] == b'@' {
            let mut probe = index + 2;
            let mut close = None;
            while probe + 1 < bytes.len() {
                crate::work::record_work(1);
                if matches!(bytes[probe], b'\n' | b'\r')
                    || (bytes[probe] == b'\\' && bytes[probe + 1] == b'\n')
                {
                    break;
                }
                if bytes[probe] == b'@' && bytes[probe + 1] == b'@' {
                    close = Some(probe);
                    break;
                }
                probe += 1;
            }
            if let Some(close) = close {
                raw_ranges.push(index + 2..close);
                index = close + 2;
                continue;
            }
        }
        index += 1;
    }

    if raw_ranges.is_empty() {
        return;
    }

    let mut output = String::with_capacity(text.len());
    let mut range_index = 0usize;
    for (offset, character) in text.char_indices() {
        crate::work::record_work(1);
        while raw_ranges
            .get(range_index)
            .is_some_and(|range| range.end <= offset)
        {
            range_index += 1;
        }
        let in_raw = raw_ranges
            .get(range_index)
            .is_some_and(|range| range.contains(&offset));
        if in_raw && character == '\u{001f}' {
            continue;
        }
        output.push(character);
    }
    *text = output;
}

fn normalize_wikidot_code_body_bytes(text: &mut String) {
    let has_discarded_control = text.chars().any(is_wikidot_discarded_control);
    if !text.contains(['\t', '\u{00a0}']) && !has_discarded_control {
        return;
    }

    let code_ranges = crate::wikidot_code::active_body_ranges(text);
    let inline_raw_ranges = wikidot_inline_raw_body_ranges(text);
    let rawold_ranges = wikidot_rawold_body_ranges(text);
    let html_ranges = wikidot_html_body_ranges(text);
    if code_ranges.is_empty()
        && inline_raw_ranges.is_empty()
        && rawold_ranges.is_empty()
        && html_ranges.is_empty()
    {
        return;
    }

    let mut output = String::with_capacity(text.len());
    let mut code_index = 0usize;
    let mut inline_raw_index = 0usize;
    let mut rawold_index = 0usize;
    let mut html_index = 0usize;
    for (index, character) in text.char_indices() {
        crate::work::record_work(1);
        while code_ranges
            .get(code_index)
            .is_some_and(|range| range.end <= index)
        {
            code_index += 1;
        }
        while inline_raw_ranges
            .get(inline_raw_index)
            .is_some_and(|range| range.end <= index)
        {
            inline_raw_index += 1;
        }
        while rawold_ranges
            .get(rawold_index)
            .is_some_and(|range| range.end <= index)
        {
            rawold_index += 1;
        }
        while html_ranges
            .get(html_index)
            .is_some_and(|range| range.end <= index)
        {
            html_index += 1;
        }
        let in_code = code_ranges
            .get(code_index)
            .is_some_and(|range| range.contains(&index));
        let in_inline_raw = inline_raw_ranges
            .get(inline_raw_index)
            .is_some_and(|range| range.contains(&index));
        let in_rawold = rawold_ranges
            .get(rawold_index)
            .is_some_and(|range| range.contains(&index));
        let in_raw = in_inline_raw || in_rawold;
        let in_html = html_ranges
            .get(html_index)
            .is_some_and(|range| range.contains(&index));

        match character {
            '\t' if in_code || in_raw || in_html => output.push_str("    "),
            '\0' if in_inline_raw => output.push(' '),
            // NOTE: Non-breaking spaces in code bodies are intentionally NOT
            // converted here. Live serves them as regular spaces, but only
            // after trailing-whitespace trimming (which preserves NBSP while
            // stripping the spaces it would become); converting here would
            // let the later trim eat them (codews:19). Conversion happens in
            // `wikidot_trim_code_body`, after the trim.
            character
                if (in_code || in_raw)
                    && character != '\u{001f}'
                    && is_wikidot_discarded_control(character)
                    && !(in_code && character != '\0') => {}
            _ => output.push(character),
        }
    }
    *text = output;
}

fn wikidot_rawold_body_ranges(source: &str) -> Vec<Range<usize>> {
    let bytes = source.as_bytes();
    let mut ranges = Vec::new();
    let mut cursor = 0usize;
    while let Some(relative) = source[cursor..].find("``") {
        crate::work::record_work(1);
        let start = cursor + relative;
        if start > 0 && bytes[start - 1] == b'`' {
            cursor = start + 1;
            continue;
        }
        let body_start = start + 2;
        let mut close_cursor = body_start;
        let mut accepted = None;
        while let Some(relative_close) = source[close_cursor..].find("``") {
            crate::work::record_work(1);
            let body_end = close_cursor + relative_close;
            let body = &source[body_start..body_end];
            if !body.is_empty()
                && !body.chars().any(|c| {
                    matches!(
                        c,
                        '\'' | '\u{2018}'
                            | '\u{2019}'
                            | crate::preproc::typography::WIKIDOT_LITERAL_LSQUO_SENTINEL
                            | crate::preproc::typography::WIKIDOT_LITERAL_RSQUO_SENTINEL
                    )
                })
                && !body.ends_with('`')
            {
                accepted = Some(body_end);
                break;
            }
            close_cursor = body_end + 1;
        }
        if let Some(body_end) = accepted {
            ranges.push(body_start..body_end);
            cursor = body_end + 2;
        } else {
            cursor = start + 1;
        }
    }
    ranges
}

fn wikidot_continued_html_opener(tail: &str) -> bool {
    wikidot_html_opener_end(tail, 0)
        .and_then(|opener_end| wikidot_html_closer_at(tail, opener_end))
        .is_some()
}

fn wikidot_html_body_ranges(source: &str) -> Vec<Range<usize>> {
    let bytes = source.as_bytes();
    let mut ranges = Vec::new();
    let mut bibliography_depth = 0usize;
    let mut index = 0usize;
    while index < source.len() {
        crate::work::record_work(1);
        let line_start = index == 0 || bytes[index - 1] == b'\n';
        if line_start
            && bibliography_depth == 0
            && let Some(opener_end) = wikidot_html_opener_end(source, index)
            && let Some(closer_at) = wikidot_html_closer_at(source, opener_end)
        {
            ranges.push(opener_end..closer_at);
            index = closer_at + "[[/html]]".len();
            continue;
        }
        if line_start && wikidot_exact_marker(source, index, "[[bibliography]]") {
            bibliography_depth += 1;
            index += "[[bibliography]]".len();
            continue;
        }
        if line_start
            && bibliography_depth > 0
            && wikidot_exact_marker(source, index, "[[/bibliography]]")
        {
            bibliography_depth -= 1;
            index += "[[/bibliography]]".len();
            continue;
        }
        index += source[index..].chars().next().map_or(1, char::len_utf8);
    }
    ranges
}

fn wikidot_exact_marker(source: &str, index: usize, marker: &str) -> bool {
    let Some(rest) = source.get(index..) else {
        return false;
    };
    let Some(after) = rest.get(marker.len()..) else {
        return false;
    };
    rest.get(..marker.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(marker))
        && (after.is_empty() || after.as_bytes()[0].is_ascii_whitespace())
}

fn wikidot_html_opener_end(source: &str, index: usize) -> Option<usize> {
    let rest = source.get(index..)?;
    let head = rest.get(..6)?;
    if !head.eq_ignore_ascii_case("[[html") {
        return None;
    }
    let after = rest.as_bytes().get(6).copied()?;
    if rest[6..].starts_with("]]") {
        return Some(index + 8);
    }
    if !after.is_ascii_whitespace() {
        return None;
    }
    let close = rest[6..].find("]]")?;
    Some(index + 6 + close + 2)
}

fn wikidot_html_closer_at(source: &str, from: usize) -> Option<usize> {
    let mut cursor = from;
    while let Some(relative) = source[cursor..].find("[[/") {
        crate::work::record_work(1);
        let at = cursor + relative;
        let rest = &source[at..];
        if rest
            .get(..9)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[/html]]"))
        {
            let next = rest.as_bytes().get(9).copied();
            if next.is_none_or(|byte| byte.is_ascii_whitespace()) {
                return Some(at);
            }
        }
        cursor = at + 3;
    }
    None
}

fn wikidot_inline_raw_body_ranges(source: &str) -> Vec<Range<usize>> {
    crate::wikidot_raw_escape::raw_escapes(source)
        .into_iter()
        .map(|escape| escape.start + 2..escape.end - 2)
        .collect()
}

#[inline]
fn is_wikidot_discarded_control(character: char) -> bool {
    matches!(character as u32, 0x00..=0x08 | 0x0b..=0x0c | 0x0e..=0x1a | 0x1c..=0x1f)
}

fn expand_wikidot_list_indentation_tabs(text: &mut String) {
    if !text.contains('\t') {
        return;
    }

    let literal_regions = LiteralRegionIndex::new(text);
    let mut protected_ranges = literal_regions.ranges().to_vec();
    protected_ranges.extend(wikidot_comment_ranges(text));
    let protected_ranges = super::merge_sorted_ranges(protected_ranges);

    let source = std::mem::take(text);
    let mut output = String::with_capacity(source.len());
    let mut line_start = 0;
    while line_start < source.len() {
        crate::work::record_work(1);
        let line_end = source[line_start..]
            .find('\n')
            .map_or(source.len(), |offset| line_start + offset);
        let line = &source[line_start..line_end];
        let indent_len = line
            .bytes()
            .take_while(|byte| matches!(byte, b' ' | b'\t'))
            .count();
        let marker = line.as_bytes().get(indent_len).copied();
        let repeated_marker = line.as_bytes().get(indent_len + 1) == marker.as_ref();
        let list_marker = matches!(marker, Some(b'*' | b'#')) && !repeated_marker;
        let protected = index_in_ranges(&protected_ranges, line_start + indent_len);

        if list_marker && !protected && line[..indent_len].contains('\t') {
            for character in line[..indent_len].chars() {
                crate::work::record_work(1);
                if character == '\t' {
                    output.push_str("    ");
                } else {
                    output.push(character);
                }
            }
            output.push_str(&line[indent_len..]);
        } else {
            output.push_str(line);
        }
        if line_end < source.len() {
            output.push('\n');
            line_start = line_end + 1;
        } else {
            break;
        }
    }
    *text = output;
}

fn wikidot_triple_link_opener_bracket(text: &str, open: usize) -> bool {
    open >= 2
        && text
            .get(open.saturating_sub(2)..open + 1)
            .is_some_and(|probe| probe == "[[[")
}

fn preserve_adjacent_wikidot_tab_link_spacing(text: &mut String) {
    if !text.contains('\t') || !text.contains('[') {
        return;
    }

    let literal_regions = LiteralRegionIndex::new(text);
    let mut protected_ranges = literal_regions.ranges().to_vec();
    protected_ranges.extend(wikidot_comment_ranges(text));
    let merged_ranges = super::merge_sorted_ranges(protected_ranges);

    let mut insertions = BTreeSet::new();
    let mut cursor = 0;
    while let Some(relative_open) = text[cursor..].find('[') {
        crate::work::record_work(1);
        let open = cursor + relative_open;
        cursor = open + 1;
        if index_in_ranges(&merged_ranges, open) || text[open..].starts_with("[[") {
            continue;
        }
        if wikidot_triple_link_opener_bracket(text, open) {
            continue;
        }

        let target_start = if text[open..].starts_with("[*") {
            open + 2
        } else {
            open + 1
        };
        let mut target_end = target_start;
        let mut tab = None;
        while target_end < text.len() {
            crate::work::record_work(1);
            let character = text[target_end..]
                .chars()
                .next()
                .expect("target cursor remains on a character boundary");
            if character == '\t' {
                tab = Some(target_end);
                break;
            }
            if character.is_whitespace() {
                break;
            }
            target_end += character.len_utf8();
        }
        let Some(tab) = tab else {
            cursor = target_end.max(cursor);
            continue;
        };
        cursor = tab + 1;
        if index_in_ranges(&merged_ranges, tab) {
            continue;
        }

        let target = &text[target_start..target_end];
        if target.is_empty()
            || target.contains(']')
            || !(crate::url::is_url(target) || target.starts_with('/'))
        {
            continue;
        }

        if text[..open]
            .chars()
            .next_back()
            .is_some_and(|character| !character.is_whitespace())
        {
            insertions.insert(open);
        }
    }

    if insertions.is_empty() {
        return;
    }

    let mut output = String::with_capacity(text.len() + insertions.len());
    let mut copied = 0;
    for insertion in insertions {
        crate::work::record_work(1);
        output.push_str(&text[copied..insertion]);
        output.push(' ');
        copied = insertion;
    }
    output.push_str(&text[copied..]);
    *text = output;
}

fn preserve_wikidot_tab_empty_label_link_spacing(text: &mut String) {
    if !text.contains('\t') || !text.contains('[') {
        return;
    }

    let literal_regions = LiteralRegionIndex::new(text);
    let mut protected_ranges = literal_regions.ranges().to_vec();
    protected_ranges.extend(wikidot_comment_ranges(text));
    let merged_ranges = super::merge_sorted_ranges(protected_ranges);

    let bytes = text.as_bytes();
    let mut insertions = BTreeSet::new();
    let mut cursor = 0;
    while let Some(relative_open) = text[cursor..].find('[') {
        crate::work::record_work(1);
        let open = cursor + relative_open;
        cursor = open + 1;
        if index_in_ranges(&merged_ranges, open) || text[open..].starts_with("[[") {
            continue;
        }
        if wikidot_triple_link_opener_bracket(text, open) {
            continue;
        }
        let mut back = open;
        while back > 0 && bytes[back - 1] == b' ' {
            crate::work::record_work(1);
            back -= 1;
        }
        if back >= 2 && bytes[back - 2] == b'[' && bytes[back - 1] == b'[' {
            continue;
        }

        let target_start = if text[open..].starts_with("[*") {
            open + 2
        } else {
            open + 1
        };
        let mut target_end = target_start;
        while target_end < text.len() {
            crate::work::record_work(1);
            let character = text[target_end..]
                .chars()
                .next()
                .expect("target cursor remains on a character boundary");
            if matches!(character, ' ' | '\t' | ']' | '\n' | '\r') {
                break;
            }
            target_end += character.len_utf8();
        }

        let mut run_end = target_end;
        let mut has_tab = false;
        while run_end < text.len() && matches!(bytes[run_end], b' ' | b'\t') {
            crate::work::record_work(1);
            if bytes[run_end] == b'\t' {
                has_tab = true;
            }
            run_end += 1;
        }
        if !has_tab || run_end == target_end {
            continue;
        }
        if bytes.get(run_end) != Some(&b']') {
            continue;
        }
        if index_in_ranges(&merged_ranges, target_end) {
            continue;
        }

        let target = &text[target_start..target_end];
        if target.is_empty() || !(target.starts_with('/') || target.contains(':')) {
            continue;
        }

        insertions.insert(target_end);
    }

    if insertions.is_empty() {
        return;
    }

    let mut output = String::with_capacity(text.len() + insertions.len());
    let mut copied = 0;
    for insertion in insertions {
        crate::work::record_work(1);
        output.push_str(&text[copied..insertion]);
        output.push(' ');
        copied = insertion;
    }
    output.push_str(&text[copied..]);
    *text = output;
}

fn wikidot_comment_ranges(source: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut cursor = 0;
    while let Some(relative_start) = source[cursor..].find("[!--") {
        crate::work::record_work(1);
        let start = cursor + relative_start;
        let body_start = start + "[!--".len();
        let end = source[body_start..]
            .find("--]")
            .map_or(source.len(), |relative_end| {
                body_start + relative_end + "--]".len()
            });
        ranges.push(start..end);
        cursor = end;
        if cursor == source.len() {
            break;
        }
    }
    ranges
}

fn append_replaced_tabs(output: &mut String, input: &str, width: usize) {
    for ch in input.chars() {
        crate::work::record_work(1);
        if ch == '\t' {
            output.extend(std::iter::repeat_n(' ', width));
        } else {
            output.push(ch);
        }
    }
}

fn append_wikidot_prose_tabs(output: &mut String, input: &str) {
    let mut cursor = 0;
    while let Some(offset) = input[cursor..].find('[') {
        crate::work::record_work(1);
        let open = cursor + offset;
        output.push_str(&input[cursor..open]);
        let Some(close_offset) = input[open + 1..].find(']') else {
            append_wikidot_prose_text_tabs(output, &input[open..]);
            return;
        };
        let close = open + 1 + close_offset;
        output.push('[');
        let mut saw_separator = input[open + 1..close]
            .trim_start_matches(['[', '*'])
            .starts_with('#');
        for ch in input[open + 1..close].chars() {
            crate::work::record_work(1);
            if ch == '\t' {
                output
                    .extend(std::iter::repeat_n(' ', if saw_separator { 4 } else { 1 }));
                saw_separator = true;
            } else {
                saw_separator |= ch == ' ';
                output.push(ch);
            }
        }
        output.push(']');
        cursor = close + 1;
    }
    append_wikidot_prose_text_tabs(output, &input[cursor..]);
}

fn append_wikidot_prose_text_tabs(output: &mut String, input: &str) {
    for ch in input.chars() {
        crate::work::record_work(1);
        if ch == '\t' {
            let spaces = if output.as_bytes().last().is_some_and(u8::is_ascii_digit) {
                "  "
            } else {
                " "
            };
            output.push_str(spaces);
        } else {
            output.push(ch);
        }
    }
}

fn append_wikidot_block_head_tabs(output: &mut String, head: &str) {
    if head.trim_start_matches('[').starts_with('#') {
        append_replaced_tabs(output, head, 4);
        return;
    }

    if wikidot_lone_tab_argument_region(head) {
        append_replaced_tabs(output, head, 2);
        return;
    }

    if wikidot_user_block_head(head) {
        append_replaced_tabs(output, head, 1);
        return;
    }

    let delimiters = head
        .match_indices("=\"")
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    let mut value_ranges = Vec::with_capacity(delimiters.len());

    for (index, delimiter) in delimiters.iter().copied().enumerate() {
        crate::work::record_work(1);
        let value_start = delimiter + 2;
        let segment_end = delimiters.get(index + 1).copied().unwrap_or(head.len());
        let segment = &head[value_start..segment_end];
        if let Some(value_end) = segment.rfind('"') {
            value_ranges.push(value_start..value_start + value_end);
        }
    }

    let module_separator_tab = head.len() > "[[module".len()
        && head.as_bytes()[.."[[module".len()].eq_ignore_ascii_case(b"[[module")
        && head.as_bytes()["[[module".len()] == b'\t';
    let mut range_index = 0;
    for (index, ch) in head.char_indices() {
        crate::work::record_work(1);
        while value_ranges
            .get(range_index)
            .is_some_and(|range| range.end <= index)
        {
            range_index += 1;
        }
        let in_value = value_ranges
            .get(range_index)
            .is_some_and(|range| range.contains(&index));

        if ch == '\t' {
            if module_separator_tab && index == "[[module".len() {
                output.push('\t');
            } else if in_value {
                output.push_str("    ");
            } else if output.as_bytes().last().is_some_and(u8::is_ascii_digit)
                && head
                    .as_bytes()
                    .get(index + 1)
                    .is_some_and(|byte| *byte == b'%' || byte.is_ascii_alphanumeric())
                && !head[index + 1..].contains('=')
            {
                output.push(' ');
                output.push(super::typography::WIKIDOT_STRIPPED_FFFD_SENTINEL);
            } else {
                output.push(' ');
            }
        } else {
            output.push(ch);
        }
    }
}

fn wikidot_lone_tab_argument_region(head: &str) -> bool {
    let Some(field) = head
        .strip_prefix("[[")
        .and_then(|field| field.strip_suffix("]]"))
    else {
        return false;
    };
    let name_end = field
        .find(|character: char| character.is_ascii_whitespace() || character == ']')
        .unwrap_or(field.len());
    &field[name_end..] == "\t"
}

fn wikidot_user_block_head(head: &str) -> bool {
    let Some(field) = head.strip_prefix("[[") else {
        return false;
    };
    let name_end = field
        .find(|character: char| character.is_ascii_whitespace() || character == ']')
        .unwrap_or(field.len());
    field[..name_end].eq_ignore_ascii_case("user")
}

fn wikidot_math_closer_line_suffix_after_marker(content: &str) -> Option<&str> {
    let trimmed = content.trim_start_matches([' ', '\t']);
    const PAT: &[u8] = b"[[/math]]";
    let bytes = trimmed.as_bytes();
    if bytes.len() < PAT.len() {
        return None;
    }
    if !bytes[..PAT.len()]
        .iter()
        .zip(PAT.iter())
        .all(|(left, right)| left.eq_ignore_ascii_case(right))
    {
        return None;
    }
    trimmed.get(PAT.len()..)
}

fn wikidot_math_closer_whitespace_only_tail_needs_br_double_tab(suffix: &str) -> bool {
    if suffix.is_empty() {
        return false;
    }
    if !suffix
        .bytes()
        .all(|byte| matches!(byte, b' ' | b'\t' | b'\r'))
    {
        return false;
    }
    suffix != " "
}

fn double_tabs_after_wikidot_math_closer_lines(text: &mut String) {
    if !text.contains('\t') {
        return;
    }

    let literal_regions = LiteralRegionIndex::new(text);
    let source = mem::take(text);
    let mut output = String::with_capacity(source.len() + source.len() / 64);
    let mut offset = 0usize;

    for line in source.split_inclusive('\n') {
        crate::work::record_work(1);
        let trailing_nl = line.ends_with('\n');
        let content_len = line.len() - usize::from(trailing_nl);
        let content = &line[..content_len];

        let suffix = wikidot_math_closer_line_suffix_after_marker(content);
        let apply_ws_only = !literal_regions.contains(offset)
            && suffix.is_some_and(|suffix| {
                wikidot_math_closer_whitespace_only_tail_needs_br_double_tab(suffix)
                    && suffix.contains('\t')
            });
        let apply_leading_tab_block = !apply_ws_only
            && !literal_regions.contains(offset)
            && suffix.is_some_and(|suffix| {
                suffix.starts_with('\t')
                    && suffix.trim_start_matches([' ', '\t']).starts_with("[[")
            });

        if apply_ws_only {
            let Some(suffix) = suffix else {
                unreachable!();
            };
            let prefix_end = content.len() - suffix.len();
            output.push_str(&content[..prefix_end]);
            for ch in suffix.chars() {
                crate::work::record_work(1);
                if ch == '\t' {
                    output.push('\t');
                    output.push('\t');
                } else {
                    output.push(ch);
                }
            }
        } else if apply_leading_tab_block {
            let Some(suffix) = suffix else {
                unreachable!();
            };
            let prefix_end = content.len() - suffix.len();
            output.push_str(&content[..prefix_end]);
            output.push_str("\t\t");
            output.push_str(&suffix[1..]);
        } else {
            output.push_str(content);
        }

        if trailing_nl {
            output.push('\n');
        }
        offset += line.len();
    }

    *text = output;
}

fn replace_tabs(text: &mut String, buffer: &mut String, wikidot_compatibility: bool) {
    if !text.contains('\t') {
        return;
    }

    buffer.clear();
    buffer.reserve(text.len());
    if !wikidot_compatibility {
        append_replaced_tabs(buffer, text, 4);
        std::mem::swap(text, buffer);
        return;
    }

    let mut cursor = 0;
    while let Some(open_offset) = text[cursor..].find("[[") {
        crate::work::record_work(1);
        let open = cursor + open_offset;
        append_wikidot_prose_tabs(buffer, &text[cursor..open]);

        let end = if text[open..].starts_with("[[[") {
            text[open + 3..]
                .find("]]]")
                .map(|close_offset| open + 3 + close_offset + 3)
                .unwrap_or(text.len())
        } else {
            text[open + 2..]
                .find("]]")
                .map(|close_offset| open + 2 + close_offset + 2)
                .unwrap_or(text.len())
        };
        append_wikidot_block_head_tabs(buffer, &text[open..end]);
        cursor = end;
        if cursor == text.len() {
            break;
        }
    }
    append_wikidot_prose_tabs(buffer, &text[cursor..]);
    std::mem::swap(text, buffer);
}

fn preserve_wikidot_quote_tab_separator(text: &mut String) {
    if !text.contains('\t') {
        return;
    }

    let mut output = String::with_capacity(text.len() + 8);
    for line in text.split_inclusive('\n') {
        crate::work::record_work(1);
        let bytes = line.as_bytes();
        let mut markers = 0;
        while bytes.get(markers) == Some(&b'>') {
            crate::work::record_work(1);
            markers += 1;
        }
        if markers > 0 && bytes.get(markers) == Some(&b'\t') {
            output.push_str(&line[..markers]);
            output.push(' ');
            output.push_str(&line[markers..]);
        } else {
            output.push_str(line);
        }
    }
    *text = output;
}

fn preserve_wikidot_bibcite_tab_separator(text: &mut String) {
    if !text.contains('\t') {
        return;
    }

    let literal_regions = LiteralRegionIndex::new(text);
    let mut protected_ranges = literal_regions.ranges().to_vec();
    protected_ranges.extend(wikidot_comment_ranges(text));
    let protected_ranges = super::merge_sorted_ranges(protected_ranges);

    let bytes = text.as_bytes();
    let mut insertions = Vec::new();
    let mut index = 0usize;
    while index + 9 < bytes.len() {
        crate::work::record_work(1);
        if bytes[index] == b'('
            && bytes[index + 1] == b'('
            && bytes[index + 2..index + 9].eq_ignore_ascii_case(b"bibcite")
            && bytes[index + 9] == b'\t'
            && !index_in_ranges(&protected_ranges, index)
        {
            insertions.push(index + 9);
        }
        index += 1;
    }
    if insertions.is_empty() {
        return;
    }

    let mut output = String::with_capacity(text.len() + insertions.len());
    let mut cursor = 0usize;
    for insertion in insertions {
        crate::work::record_work(1);
        output.push_str(&text[cursor..insertion]);
        output.push(' ');
        cursor = insertion;
    }
    output.push_str(&text[cursor..]);
    *text = output;
}

fn preserve_wikidot_bibliography_tab_gap(text: &mut String) {
    if !text.contains('\t') {
        return;
    }

    let literal_regions = LiteralRegionIndex::new(text);
    let mut protected_ranges = literal_regions.ranges().to_vec();
    protected_ranges.extend(wikidot_comment_ranges(text));
    let protected_ranges = super::merge_sorted_ranges(protected_ranges);

    let mut insertions = Vec::new();
    let mut line_start = 0usize;
    let mut prev_line_was_bare_colon = false;
    for line in text.split_inclusive('\n') {
        crate::work::record_work(1);
        let bytes = line.as_bytes();
        let mut index = if prev_line_was_bare_colon {
            Some(0usize)
        } else if bytes.first() == Some(&b':') {
            let mut next = 1usize;
            if matches!(bytes.get(next), Some(b' ' | b'\x0b' | b'\x0c' | b'\r')) {
                next += 1;
            }
            Some(next)
        } else {
            None
        };
        if let Some(mut index) = index.take() {
            let label_start = index;
            while bytes.get(index).is_some_and(u8::is_ascii_alphanumeric) {
                crate::work::record_work(1);
                index += 1;
            }
            if index > label_start
                && bytes.get(index) == Some(&b'\t')
                && bytes.get(index + 1) == Some(&b':')
                && !index_in_ranges(&protected_ranges, line_start + index)
            {
                insertions.push(line_start + index);
            }
        }
        prev_line_was_bare_colon = line == ":\n";
        line_start += line.len();
    }
    if insertions.is_empty() {
        return;
    }

    let mut output = String::with_capacity(text.len() + insertions.len());
    let mut cursor = 0usize;
    for insertion in insertions {
        crate::work::record_work(1);
        output.push_str(&text[cursor..insertion]);
        output.push(' ');
        cursor = insertion;
    }
    output.push_str(&text[cursor..]);
    *text = output;
}

fn preserve_wikidot_bibliography_tab_prefix(text: &mut String) {
    if !text.contains('\t') {
        return;
    }

    let literal_regions = LiteralRegionIndex::new(text);
    let mut protected_ranges = literal_regions.ranges().to_vec();
    protected_ranges.extend(wikidot_comment_ranges(text));
    let protected_ranges = super::merge_sorted_ranges(protected_ranges);

    let Some((first_body_line, closer_line)) =
        wikidot_bibliography_region(text, &protected_ranges)
    else {
        return;
    };

    let bytes = text.as_bytes();
    let mut insertions = Vec::new();
    let mut line_start = 0usize;
    for line in text.split_inclusive('\n') {
        crate::work::record_work(1);
        if line_start >= first_body_line
            && line_start <= closer_line
            && bytes.get(line_start) == Some(&b':')
            && bytes.get(line_start + 1) == Some(&b'\t')
        {
            let mut index = line_start + 2;
            let label_start = index;
            while bytes.get(index).is_some_and(u8::is_ascii_alphanumeric) {
                crate::work::record_work(1);
                index += 1;
            }
            let after_separator = if index == label_start {
                None
            } else if bytes.get(index) == Some(&b':') {
                Some(index + 1)
            } else if matches!(
                bytes.get(index),
                Some(b' ' | b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r')
            ) && bytes.get(index + 1) == Some(&b':')
            {
                Some(index + 2)
            } else {
                None
            };
            let valid = after_separator.is_some_and(|after| {
                after == bytes.len()
                    || matches!(
                        bytes.get(after),
                        Some(b' ' | b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r')
                    )
            });
            if valid && !index_in_ranges(&protected_ranges, line_start + 1) {
                insertions.push(line_start + 1);
            }
        }
        line_start += line.len();
    }
    if insertions.is_empty() {
        return;
    }

    let mut output = String::with_capacity(text.len() + insertions.len());
    let mut cursor = 0usize;
    for insertion in insertions {
        crate::work::record_work(1);
        output.push_str(&text[cursor..insertion]);
        output.push(' ');
        cursor = insertion;
    }
    output.push_str(&text[cursor..]);
    *text = output;
}

fn preserve_wikidot_definition_list_colon_tab(text: &mut String) {
    if !text.contains('\t') {
        return;
    }

    let literal_regions = LiteralRegionIndex::new(text);
    let mut protected_ranges = literal_regions.ranges().to_vec();
    protected_ranges.extend(wikidot_comment_ranges(text));
    let protected_ranges = super::merge_sorted_ranges(protected_ranges);
    let bibliography_region = wikidot_bibliography_region(text, &protected_ranges);

    let mut insertions = Vec::new();
    let mut line_start = 0usize;
    for line in text.split_inclusive('\n') {
        crate::work::record_work(1);
        if let Some(offset) = colon_led_tab_offset(line.as_bytes())
            && !index_in_ranges(&protected_ranges, line_start + offset)
            && !bibliography_region.is_some_and(|(first_body_line, closer_line)| {
                line_start >= first_body_line && line_start <= closer_line
            })
        {
            insertions.push(line_start + offset);
        }
        line_start += line.len();
    }
    if insertions.is_empty() {
        return;
    }

    let mut output = String::with_capacity(text.len() + insertions.len());
    let mut cursor = 0usize;
    for insertion in insertions {
        crate::work::record_work(1);
        output.push_str(&text[cursor..insertion]);
        output.push(' ');
        cursor = insertion;
    }
    output.push_str(&text[cursor..]);
    *text = output;
}

fn colon_led_tab_offset(bytes: &[u8]) -> Option<usize> {
    let mut index = 0usize;
    if bytes.first() == Some(&b'>') {
        while bytes.get(index) == Some(&b'>') {
            crate::work::record_work(1);
            index += 1;
        }
        if bytes.get(index) != Some(&b' ') {
            return None;
        }
        index += 1;
    }
    if bytes.get(index) == Some(&b':')
        && bytes.get(index + 1) == Some(&b'\t')
        && bytes.get(index + 2) == Some(&b':')
        && matches!(
            bytes.get(index + 3),
            None | Some(&b' ') | Some(&b'\t') | Some(&b'\n')
        )
    {
        Some(index + 1)
    } else {
        None
    }
}

fn wikidot_bibliography_region(
    text: &str,
    protected_ranges: &[std::ops::Range<usize>],
) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut line_start = 0usize;
    while line_start < bytes.len() {
        crate::work::record_work(1);
        let line_end = text[line_start..]
            .find('\n')
            .map_or(bytes.len(), |offset| line_start + offset);
        if let Some(head_end) =
            wikidot_bibliography_opener_end(bytes, line_start, line_end)
            && !index_in_ranges(protected_ranges, line_start)
        {
            let mut search_from = head_end;
            while let Some(offset) = text[search_from..].find("[[/bibliography]]") {
                crate::work::record_work(1);
                let closer = search_from + offset;
                if !index_in_ranges(protected_ranges, closer) {
                    let closer_line =
                        text[..closer].rfind('\n').map_or(0, |newline| newline + 1);
                    let first_body_line = if line_end < bytes.len() {
                        line_end + 1
                    } else {
                        bytes.len()
                    };
                    return Some((first_body_line, closer_line));
                }
                search_from = closer + 1;
            }
        }
        if line_end == bytes.len() {
            break;
        }
        line_start = line_end + 1;
    }
    None
}

fn wikidot_bibliography_opener_end(
    bytes: &[u8],
    line_start: usize,
    line_end: usize,
) -> Option<usize> {
    let name_start = line_start + 2;
    if bytes.get(line_start) != Some(&b'[')
        || bytes.get(line_start + 1) != Some(&b'[')
        || !bytes
            .get(name_start..name_start + 12)
            .is_some_and(|name| name == b"bibliography")
    {
        return None;
    }
    let after_name = name_start + 12;
    if bytes.get(after_name) == Some(&b']') && bytes.get(after_name + 1) == Some(&b']') {
        return Some(after_name + 2);
    }
    if matches!(bytes.get(after_name), Some(&b' ') | Some(&b'\t')) {
        let head = &bytes[after_name..line_end];
        let close = head
            .windows(2)
            .position(|pair| pair == b"]]")
            .map(|offset| after_name + offset + 2);
        return close;
    }
    None
}

fn wikidot_spaced_inner_include_example(text: &str, leading_len: usize) -> bool {
    const PREFIX: &str = "> > [[include ";
    let line = text[leading_len..]
        .split_once(['\n', '\r'])
        .map_or(&text[leading_len..], |(line, _)| line);
    line.get(..PREFIX.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(PREFIX))
}

pub(super) fn filter_characters(text: &mut String, preserve_terminal_marker: bool) {
    let terminal_marker = preserve_terminal_marker && text.ends_with("\u{fffd}\\");
    if terminal_marker {
        text.truncate(text.len() - "\u{fffd}\\".len());
    }
    if text.contains('\u{fffd}') {
        let code_ranges = crate::wikidot_code::active_body_ranges(text);
        let raw_escapes = crate::wikidot_raw_escape::numbered_escapes(text);
        let shielded_ranges =
            wikidot_replacement_shielded_ranges(text, &code_ranges, &raw_escapes);
        let bib_ranges = wikidot_replacement_bib_ranges(text);
        if shielded_ranges.is_empty() && bib_ranges.is_empty() {
            text.retain(|character| character != '\u{fffd}');
        } else {
            let mut filtered = String::with_capacity(text.len());
            let mut shielded_index = 0usize;
            let mut bib_index = 0usize;
            for (offset, character) in text.char_indices() {
                crate::work::record_work(1);
                if character == '\u{fffd}'
                    && !replacement_marker_in_ranges(
                        &shielded_ranges,
                        &mut shielded_index,
                        offset,
                    )
                {
                    if replacement_marker_in_ranges(&bib_ranges, &mut bib_index, offset) {
                        filtered.push(
                            crate::preproc::typography::WIKIDOT_STRIPPED_FFFD_SENTINEL,
                        );
                    }
                    continue;
                }
                filtered.push(character);
            }
            *text = filtered;
        }
    }
    if terminal_marker {
        text.push_str("\u{fffd}\\");
    }
    let mut buffer = String::new();
    strip_document_leading_whitespace(text, &mut buffer, true);
}

fn is_wikidot_pre_concatlines_block(name: &str, is_closer: bool) -> bool {
    if is_closer {
        name.eq_ignore_ascii_case("code")
            || name.eq_ignore_ascii_case("html")
            || name.eq_ignore_ascii_case("math")
            || name.eq_ignore_ascii_case("form")
            || name.eq_ignore_ascii_case("iftags")
    } else {
        name.eq_ignore_ascii_case("code")
            || name.eq_ignore_ascii_case("html")
            || name.eq_ignore_ascii_case("math")
            || name.eq_ignore_ascii_case("form")
            || name.eq_ignore_ascii_case("iftags")
            || name.eq_ignore_ascii_case("iframe")
            || name.eq_ignore_ascii_case("date")
    }
}

/// Find `\\\n` continuation newlines that would stitch together a Wikidot
/// pre-`Concatlines` block opener or closer (`code`, `form`, `html`, `iftags`,
/// `iframe`, `date`, `math`). In PHP `Text/Wiki.php`, those rules run before
/// `Concatlines`, so a backslash-split tag never activates and renders as
/// literal text after `Concatlines` joins the lines.
fn wikidot_pre_concatlines_block_continuation_barriers(source: &str) -> Vec<usize> {
    let bytes = source.as_bytes();
    let mut barriers = Vec::new();
    let mut group_start = 0usize;
    let mut line_start = 0usize;

    while line_start < bytes.len() {
        let line_end = source[line_start..]
            .find('\n')
            .map_or(bytes.len(), |offset| line_start + offset);
        if line_end < bytes.len() && line_end > line_start && bytes[line_end - 1] == b'\\'
        {
            line_start = line_end + 1;
            continue;
        }

        let group_end = line_end;
        let mut normalized = String::with_capacity(group_end - group_start);
        let mut joins = Vec::new();
        let mut cursor = group_start;
        while cursor < group_end {
            crate::work::record_work(1);
            let Some(relative_newline) = source[cursor..group_end].find('\n') else {
                break;
            };
            let newline = cursor + relative_newline;
            normalized.push_str(&source[cursor..newline - 1]);
            joins.push((normalized.len(), newline));
            cursor = newline + 1;
        }
        normalized.push_str(&source[cursor..group_end]);

        if !joins.is_empty() {
            let mut scan = 0usize;
            while let Some(relative_open) = normalized[scan..].find("[[") {
                crate::work::record_work(1);
                let open = scan + relative_open;
                scan = open + 2;
                let is_closer = normalized.as_bytes().get(open + 2) == Some(&b'/');
                let name_start = open + 2 + usize::from(is_closer);
                let name_len = normalized[name_start..]
                    .bytes()
                    .take_while(u8::is_ascii_alphabetic)
                    .count();
                if name_len == 0 {
                    continue;
                }
                let name_end = name_start + name_len;
                let name = &normalized[name_start..name_end];
                if !is_wikidot_pre_concatlines_block(name, is_closer) {
                    continue;
                }
                let rest = &normalized[name_end..];
                let line_followed_by_newline = group_end < bytes.len();
                let closed_immediately = rest.starts_with("]]");
                let spaced_head = rest.starts_with([' ', '\t'])
                    || (rest.is_empty() && line_followed_by_newline);

                if is_closer || name.eq_ignore_ascii_case("form") {
                    if !closed_immediately {
                        continue;
                    }
                    let end = name_end + 2;
                    let first_join =
                        joins.partition_point(|(boundary, _)| *boundary <= open);
                    for (boundary, newline) in &joins[first_join..] {
                        crate::work::record_work(1);
                        if *boundary >= end {
                            break;
                        }
                        barriers.push(*newline);
                    }
                } else if name.eq_ignore_ascii_case("iframe")
                    || name.eq_ignore_ascii_case("date")
                {
                    if !spaced_head {
                        continue;
                    }
                    let head_limit = if name.eq_ignore_ascii_case("iframe") {
                        let ws = rest
                            .bytes()
                            .take_while(|b| matches!(b, b' ' | b'\t'))
                            .count();
                        name_end + ws
                    } else {
                        name_end
                    };
                    let first_join =
                        joins.partition_point(|(boundary, _)| *boundary <= open);
                    for (boundary, newline) in &joins[first_join..] {
                        crate::work::record_work(1);
                        if *boundary > head_limit {
                            break;
                        }
                        barriers.push(*newline);
                    }
                    if let Some(rel_close) = rest.find("]]") {
                        let split_close = name_end + rel_close + 1;
                        let idx = joins
                            .partition_point(|(boundary, _)| *boundary < split_close);
                        for (boundary, newline) in &joins[idx..] {
                            if *boundary > split_close {
                                break;
                            }
                            barriers.push(*newline);
                        }
                    }
                } else if closed_immediately {
                    let end = name_end + 2;
                    let first_join =
                        joins.partition_point(|(boundary, _)| *boundary <= open);
                    for (boundary, newline) in &joins[first_join..] {
                        crate::work::record_work(1);
                        if *boundary >= end {
                            break;
                        }
                        barriers.push(*newline);
                    }
                } else if spaced_head {
                    let first_join =
                        joins.partition_point(|(boundary, _)| *boundary <= open);
                    for (boundary, newline) in &joins[first_join..] {
                        crate::work::record_work(1);
                        if *boundary > name_end {
                            break;
                        }
                        barriers.push(*newline);
                    }
                    if let Some(rel_close) = rest.find("]]") {
                        let split_close = name_end + rel_close + 1;
                        let idx = joins
                            .partition_point(|(boundary, _)| *boundary < split_close);
                        for (boundary, newline) in &joins[idx..] {
                            if *boundary > split_close {
                                break;
                            }
                            barriers.push(*newline);
                        }
                    }
                }
            }
        }

        if line_end == bytes.len() {
            break;
        }
        line_start = line_end + 1;
        group_start = line_start;
    }

    barriers.sort_unstable();
    barriers.dedup();
    barriers
}

fn wikidot_continuation_before_double_at_close(source: &str, newline: usize) -> bool {
    wikidot_continuation_inside_double_at(source, newline)
        && source[newline + 1..].starts_with("@@")
}

fn wikidot_continuation_inside_double_at(source: &str, newline: usize) -> bool {
    let before = &source[..newline];
    let mut count = 0usize;
    let mut cursor = 0usize;
    while let Some(relative) = before[cursor..].find("@@") {
        crate::work::record_work(1);
        count += 1;
        cursor += relative + 2;
    }
    if count.is_multiple_of(2) {
        return false;
    }
    let after = &source[newline + 1..];
    let Some(close) = after.find("@@") else {
        return false;
    };
    !after[..close].contains(
        "

",
    )
}

fn comment_opener_split_across_join(buffer: &str, rest: &str) -> Option<usize> {
    const OPENER: &[u8] = b"[!--";
    let before = buffer.as_bytes();
    let after = rest.as_bytes();
    (1..OPENER.len()).find(|&split| {
        before.ends_with(&OPENER[..split]) && after.starts_with(&OPENER[split..])
    })
}

fn invalidate_wikidot_continued_date_heads(
    text: &mut String,
    date_head_continuations: &[usize],
) {
    if date_head_continuations.is_empty() {
        return;
    }
    let mut insertions = Vec::new();
    for range in crate::preproc::typography::wikidot_date_head_ranges(text) {
        let head = &text[range.clone()];
        if !date_head_continuations
            .iter()
            .any(|offset| range.contains(offset))
        {
            continue;
        }
        let bytes = head.as_bytes();
        let mut offset = 0usize;
        while bytes
            .get(offset)
            .is_some_and(|byte| byte.is_ascii_whitespace())
        {
            crate::work::record_work(1);
            offset += 1;
        }
        while bytes
            .get(offset)
            .is_some_and(|byte| !byte.is_ascii_whitespace())
        {
            crate::work::record_work(1);
            offset += 1;
        }
        insertions.push(range.start + offset);
    }
    for insertion in insertions.into_iter().rev() {
        text.insert(insertion, '\u{0001}');
    }
}

fn wikidot_angle_raw_continuation_barriers(source: &str) -> Vec<usize> {
    let bytes = source.as_bytes();
    let mut barriers = Vec::new();
    let mut group_start = 0usize;
    let mut line_start = 0usize;

    while line_start < bytes.len() {
        let line_end = source[line_start..]
            .find('\n')
            .map_or(bytes.len(), |offset| line_start + offset);
        if line_end < bytes.len() && line_end > line_start && bytes[line_end - 1] == b'\\'
        {
            line_start = line_end + 1;
            continue;
        }

        let group_end = line_end;
        let mut normalized = String::with_capacity(group_end - group_start);
        let mut joins = Vec::new();
        let mut cursor = group_start;
        while cursor < group_end {
            crate::work::record_work(1);
            let Some(relative_newline) = source[cursor..group_end].find('\n') else {
                break;
            };
            let newline = cursor + relative_newline;
            normalized.push_str(&source[cursor..newline - 1]);
            joins.push((normalized.len(), newline));
            cursor = newline + 1;
        }
        normalized.push_str(&source[cursor..group_end]);

        let mut scan = 0usize;
        while let Some(relative_open) = normalized[scan..].find("@<") {
            crate::work::record_work(1);
            let open = scan + relative_open;
            let Some(relative_close) = normalized[open + 2..].find(">@") else {
                break;
            };
            let close = open + 2 + relative_close;
            let end = close + 2;
            let first_join = joins.partition_point(|(boundary, _)| *boundary <= open);
            for (boundary, newline) in &joins[first_join..] {
                crate::work::record_work(1);
                if *boundary >= end {
                    break;
                }
                barriers.push(*newline);
            }
            scan = end;
        }

        if line_end == bytes.len() {
            break;
        }
        line_start = line_end + 1;
        group_start = line_start;
    }

    barriers.sort_unstable();
    barriers
}

fn buffer_current_line_is_wikidot_heading(buffer: &str) -> bool {
    let line_start = buffer.rfind('\n').map_or(0, |idx| idx + 1);
    let line = &buffer[line_start..];
    let pluses = line.bytes().take_while(|&b| b == b'+').count();
    if !(1..=6).contains(&pluses) {
        return false;
    }
    let rest = &line[pluses..];
    let rest = rest.strip_prefix('*').unwrap_or(rest);
    rest.starts_with([' ', '\t'])
}

fn buffer_current_line_is_wikidot_block_closer(buffer: &str, closer: &str) -> bool {
    let line_start = buffer.rfind('\n').map_or(0, |idx| idx + 1);
    buffer[line_start..]
        .trim_matches([' ', '\t'])
        .eq_ignore_ascii_case(closer)
}

fn join_continued_lines(
    text: &mut String,
    buffer: &mut String,
    wikidot_compatibility: bool,
) -> Vec<usize> {
    if !text.contains("\\\n") {
        return Vec::new();
    }
    let mut date_head_continuations = Vec::new();

    let angle_raw_continuation_barriers = if wikidot_compatibility {
        wikidot_angle_raw_continuation_barriers(text)
    } else {
        Vec::new()
    };
    let mut angle_raw_continuation_barrier_index = 0usize;

    let pre_concatlines_block_barriers = if wikidot_compatibility {
        wikidot_pre_concatlines_block_continuation_barriers(text)
    } else {
        Vec::new()
    };
    let mut pre_concatlines_block_barrier_index = 0usize;

    let mut raw_body_ranges = wikidot_math_body_ranges(text);
    if wikidot_compatibility {
        let ranges = &mut raw_body_ranges;
        ranges.extend(crate::wikidot_code::active_body_ranges(text));
        ranges.extend(wikidot_rawold_body_ranges(text));
        if text.contains("[[/") {
            let base = LiteralRegionIndex::new(text);
            crate::preproc::parser_functions::collect_wikidot_module_body_ranges(
                text, &base, ranges,
            );
        }
        ranges.sort_by_key(|range| range.start);
    }
    let mut raw_body_index = 0usize;

    let date_head_ranges = if wikidot_compatibility {
        crate::preproc::typography::wikidot_date_head_ranges(text)
    } else {
        Vec::new()
    };
    let mut date_head_index = 0usize;

    let html_body_ranges = if wikidot_compatibility {
        wikidot_html_body_ranges(text)
    } else {
        Vec::new()
    };
    let mut html_body_index = 0usize;

    let code_ranges = if wikidot_compatibility {
        crate::wikidot_code::active_ranges(text)
    } else {
        Vec::new()
    };
    let mut code_range_index = 0usize;

    buffer.clear();
    buffer.reserve(text.len());

    let mut previous: Option<char> = None;

    for (index, character) in text.char_indices() {
        crate::work::record_work(1);
        let paired = character == '\n'
            && if wikidot_compatibility {
                previous == Some('\\')
            } else {
                buffer.as_bytes().last() == Some(&b'\\')
            };
        if paired {
            while angle_raw_continuation_barriers
                .get(angle_raw_continuation_barrier_index)
                .is_some_and(|newline| *newline < index)
            {
                angle_raw_continuation_barrier_index += 1;
            }
            let crosses_angle_raw = angle_raw_continuation_barriers
                .get(angle_raw_continuation_barrier_index)
                .is_some_and(|newline| *newline == index);
            while pre_concatlines_block_barriers
                .get(pre_concatlines_block_barrier_index)
                .is_some_and(|newline| *newline < index)
            {
                pre_concatlines_block_barrier_index += 1;
            }
            let crosses_pre_concatlines_block = pre_concatlines_block_barriers
                .get(pre_concatlines_block_barrier_index)
                .is_some_and(|newline| *newline == index);
            while raw_body_ranges
                .get(raw_body_index)
                .is_some_and(|range| range.end <= index)
            {
                raw_body_index += 1;
            }
            let in_raw_body = raw_body_ranges
                .get(raw_body_index)
                .is_some_and(|range| range.contains(&index))
                && (wikidot_compatibility || ends_with_paired_backslashes(buffer));
            while date_head_ranges
                .get(date_head_index)
                .is_some_and(|range| range.end <= index)
            {
                date_head_index += 1;
            }
            let in_date_head = date_head_ranges
                .get(date_head_index)
                .is_some_and(|range| range.contains(&index));
            while html_body_ranges
                .get(html_body_index)
                .is_some_and(|range| range.end <= index)
            {
                html_body_index += 1;
            }
            let in_html_body = html_body_ranges
                .get(html_body_index)
                .is_some_and(|range| range.contains(&index));
            while code_ranges
                .get(code_range_index)
                .is_some_and(|range| range.start <= index)
            {
                code_range_index += 1;
            }
            let continued_code_opener = code_ranges
                .get(code_range_index)
                .is_some_and(|range| range.start == index + 1);
            let continued_div_opener = wikidot_compatibility
                && !buffer_current_line_is_wikidot_heading(buffer)
                && !buffer_current_line_joins_continued_div(buffer)
                && wikidot_continued_div_opener(&text[index + 1..]);
            if wikidot_compatibility
                && wikidot_continuation_before_double_at_close(text, index)
            {
                buffer.push('\u{001f}');
                buffer.push(character);
            } else if continued_div_opener
                && !wikidot_continued_div_has_close(&text[index + 1..])
            {
                let removed = buffer.pop();
                debug_assert_eq!(removed, Some('\\'));
                if !text[index + 1..].contains('\n') {
                    buffer.push(' ');
                }
            } else if in_raw_body
                || continued_div_opener
                || (wikidot_compatibility && index + 1 == text.len())
            {
                if !in_raw_body && continued_div_opener && buffer.ends_with("\\\\") {
                    buffer.insert(buffer.len() - 1, '\u{0001}');
                }
                buffer.push(character);
            } else if wikidot_compatibility
                && buffer.ends_with("\\\\")
                && wikidot_continued_block_at_column_zero(&text[index + 1..])
            {
                let removed = buffer.pop();
                debug_assert_eq!(removed, Some('\\'));
                buffer.push('\u{0001}');
                buffer.push(character);
            } else if wikidot_compatibility
                && wikidot_marked_backslash_head(buffer)
                && wikidot_continued_block_at_column_zero(&text[index + 1..])
                && wikidot_continued_literal_block_opener(&text[index + 1..])
            {
                let removed = buffer.pop();
                debug_assert_eq!(removed, Some('\\'));
            } else if wikidot_compatibility && in_date_head && !in_html_body {
                let removed = buffer.pop();
                debug_assert_eq!(removed, Some('\\'));
                date_head_continuations.push(buffer.len());
                buffer.push('\u{0001}');
            } else if wikidot_compatibility
                && wikidot_continued_html_opener(&text[index + 1..])
            {
                let removed = buffer.pop();
                debug_assert_eq!(removed, Some('\\'));
                if !buffer_current_line_is_wikidot_heading(buffer)
                    && !buffer_current_line_is_wikidot_horiz_or_table_row(buffer)
                {
                    buffer.push('\u{001f}');
                }
                buffer.push(character);
            } else if wikidot_compatibility
                && (wikidot_continued_literal_block_opener(&text[index + 1..])
                    || continued_code_opener
                    || (buffer.len() > 1
                        && buffer.as_bytes().iter().rev().nth(1) != Some(&b'\\')
                        && wikidot_continued_math_opener_with_body(&text[index + 1..])))
            {
                let removed = buffer.pop();
                debug_assert_eq!(removed, Some('\\'));
                if continued_code_opener
                    && buffer_current_line_is_wikidot_block_closer(buffer, "[[/math]]")
                {
                    buffer.push('\u{001f}');
                }
                buffer.push(character);
            } else {
                let removed = buffer.pop();
                debug_assert_eq!(removed, Some('\\'));
                let splits_double_at = wikidot_compatibility
                    && text[..index].ends_with("@\\")
                    && text[index + 1..].starts_with('@');
                let inside_double_at = wikidot_compatibility
                    && wikidot_continuation_inside_double_at(text, index);
                if splits_double_at
                    || inside_double_at
                    || crosses_angle_raw
                    || (crosses_pre_concatlines_block && !in_html_body)
                {
                    if crosses_pre_concatlines_block && !in_html_body {
                        let trim_end = buffer.trim_end_matches([' ', '\t']).len();
                        if trim_end < buffer.len() {
                            buffer.insert(trim_end, '\u{001f}');
                        } else {
                            buffer.push('\u{001f}');
                        }
                    } else {
                        buffer.push('\u{001f}');
                    }
                } else if wikidot_compatibility
                    && text[index + 1..].starts_with("[!--")
                    && text[index + 1 + "[!--".len()..].contains("--]")
                {
                    buffer.push(character);
                } else if wikidot_compatibility
                    && let Some(split) =
                        comment_opener_split_across_join(buffer, &text[index + 1..])
                {
                    buffer.insert(buffer.len() - split + 1, '\u{0001}');
                }
            }
        } else {
            if character == '\n'
                && wikidot_compatibility
                && buffer.as_bytes().last() == Some(&b'\\')
            {
                buffer.push('\u{0001}');
            }
            buffer.push(character);
        }
        previous = Some(character);
    }

    std::mem::swap(text, buffer);
    date_head_continuations
}

fn wikidot_continued_block_at_column_zero(text: &str) -> bool {
    let line = text.split_once('\n').map_or(text, |(line, _)| line);
    let Some(rest) = line.strip_prefix("[[") else {
        return false;
    };
    let Some(head_end) = rest.find("]]") else {
        return false;
    };
    let name = rest[..head_end].split_whitespace().next().unwrap_or("");
    name.eq_ignore_ascii_case("code") || name.eq_ignore_ascii_case("math")
}

fn buffer_current_line_joins_continued_div(buffer: &str) -> bool {
    let line_start = buffer.rfind('\n').map_or(0, |index| index + 1);
    let line = &buffer[line_start..];
    let item = line.trim_start_matches(' ');
    line.starts_with('>')
        || ((item.starts_with("* ") || item.starts_with("# "))
            && !line.to_ascii_lowercase().contains("[[iframe"))
}

fn buffer_current_line_is_wikidot_horiz_or_table_row(buffer: &str) -> bool {
    let line_start = buffer.rfind('\n').map_or(0, |index| index + 1);
    let line = &buffer[line_start..];
    if line.len() >= 4 && line.bytes().all(|byte| byte == b'-') {
        return true;
    }
    let trimmed_end = line.trim_end_matches([' ', '\t']);
    trimmed_end.len() >= 4 && trimmed_end.starts_with("||") && trimmed_end.ends_with("||")
}

fn wikidot_continued_literal_block_opener(text: &str) -> bool {
    let Some((line, after)) = text.split_once('\n') else {
        return false;
    };
    let marker = line.trim_matches([' ', '\t']);
    let Some(head) = marker
        .strip_prefix("[[")
        .and_then(|rest| rest.strip_suffix("]]"))
    else {
        return false;
    };
    if head.contains("[[") || head.contains("]]") {
        return false;
    }
    let mut parts = head.split_whitespace();
    let Some(name) = parts.next() else {
        return false;
    };
    if name.eq_ignore_ascii_case("code") {
        after.lines().any(|l| {
            let trimmed = l.trim_start_matches([' ', '\t']);
            trimmed
                .get(..9)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[/code]]"))
                && trimmed
                    .as_bytes()
                    .get(9)
                    .is_none_or(|byte| matches!(byte, b' ' | b'\t' | b'\r'))
        })
    } else if name.eq_ignore_ascii_case("math") {
        after.lines().any(wikidot_math_closer_line)
    } else {
        false
    }
}

fn wikidot_continued_math_opener_with_body(text: &str) -> bool {
    let Some((line, after)) = text.split_once('\n') else {
        return false;
    };
    let marker = line.trim_matches([' ', '\t']);
    let Some(rest) = marker
        .strip_prefix("[[")
        .and_then(|rest| rest.strip_prefix("math"))
    else {
        return false;
    };
    if !rest.starts_with("]]") && !rest.starts_with([' ', '\t']) {
        return false;
    }
    let Some(head_end) = marker.find("]]") else {
        return false;
    };
    if marker[head_end + 2..].trim().is_empty() {
        return false;
    }
    after.lines().any(wikidot_math_closer_line)
}

fn wikidot_math_closer_line(line: &str) -> bool {
    let trimmed = line.trim_start_matches([' ', '\t']);
    trimmed
        .get(..9)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[/math]]"))
        && trimmed
            .as_bytes()
            .get(9)
            .is_none_or(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
}

fn wikidot_truncate_iframe_url_continuations(text: &mut String) {
    if !text
        .as_bytes()
        .windows(8)
        .any(|window| window.eq_ignore_ascii_case(b"[[iframe"))
    {
        return;
    }

    let mut ranges = wikidot_literal_body_ranges(text);
    ranges.extend(wikidot_html_body_ranges(text));
    ranges.sort_by_key(|range| range.start);

    let bytes = text.as_bytes();
    let mut deletions: Vec<Range<usize>> = Vec::new();
    let mut cursor = 0usize;
    while cursor + 8 <= bytes.len() {
        crate::work::record_work(1);
        let Some(relative) = bytes[cursor..]
            .windows(8)
            .position(|window| window.eq_ignore_ascii_case(b"[[iframe"))
        else {
            break;
        };
        let open = cursor + relative;
        cursor = open + 2;
        if ranges.iter().any(|range| range.contains(&open)) {
            continue;
        }
        let name_end = open + 8;
        if !matches!(bytes.get(name_end), Some(b' ' | b'\t')) {
            continue;
        }
        let mut index = name_end;
        while matches!(bytes.get(index), Some(b' ' | b'\t')) {
            crate::work::record_work(1);
            index += 1;
        }
        if ![
            "http://",
            "https://",
            "ftp://",
            "gopher://",
            "news://",
            "mailto:",
            "mms://",
        ]
        .iter()
        .any(|scheme| text[index..].starts_with(scheme))
        {
            continue;
        }
        let mut first_continuation = None::<usize>;
        while index < bytes.len() {
            crate::work::record_work(1);
            if bytes[index] == b'\\' && bytes.get(index + 1) == Some(&b'\n') {
                if first_continuation.is_none() {
                    first_continuation = Some(index + 1);
                }
                index += 2;
                continue;
            }
            if matches!(bytes[index], b' ' | b'\t' | b'\n' | b'\r' | b']') {
                break;
            }
            index += 1;
        }
        if let Some(continuation) = first_continuation {
            deletions.push(continuation..index);
        }
        cursor = cursor.max(index);
    }

    if deletions.is_empty() {
        return;
    }
    let mut output = String::with_capacity(text.len());
    let mut copied = 0usize;
    for range in deletions {
        crate::work::record_work(1);
        output.push_str(&text[copied..range.start]);
        copied = range.end;
    }
    output.push_str(&text[copied..]);
    *text = output;
}

/// Body ranges of Wikidot's literal code-like and standalone math blocks, in
/// source order. Used by preprocessor passes that must not rewrite literal text.
pub(super) fn wikidot_literal_body_ranges(source: &str) -> Vec<Range<usize>> {
    let mut ranges = wikidot_math_body_ranges(source);
    ranges.extend(crate::wikidot_code::active_body_ranges(source));
    ranges.sort_by_key(|range| range.start);
    ranges
}

fn ends_with_paired_backslashes(text: &str) -> bool {
    (text.len() - text.trim_end_matches('\\').len()).is_multiple_of(2)
}

fn wikidot_math_body_ranges(source: &str) -> Vec<Range<usize>> {
    if !source.contains("[[") {
        return Vec::new();
    }
    let code_ranges = crate::wikidot_code::active_ranges(source);
    let mut code_index = 0usize;
    let mut ranges = Vec::new();
    let mut open: Option<usize> = None;
    let mut line_offset = 0usize;

    for line in source.split_inclusive('\n') {
        crate::work::record_work(1);
        let line_start = line_offset;
        line_offset += line.len();
        while code_ranges
            .get(code_index)
            .is_some_and(|range| range.end <= line_start)
        {
            code_index += 1;
        }
        if code_ranges
            .get(code_index)
            .is_some_and(|range| range.contains(&line_start))
        {
            continue;
        }

        let marker = line.trim();
        match open {
            None if wikidot_standalone_math_opener(marker) => {
                open = Some(line_offset);
            }
            Some(body_start) if wikidot_math_closer_line(line) => {
                ranges.push(body_start..line_start);
                open = None;
            }
            _ => {}
        }
    }

    ranges
}

fn wikidot_standalone_math_opener(marker: &str) -> bool {
    let Some(head) = marker
        .strip_prefix("[[")
        .and_then(|rest| rest.strip_suffix("]]"))
    else {
        return false;
    };
    if head.contains("[[") || head.contains("]]") {
        return false;
    }
    let mut parts = head.split_whitespace();
    parts
        .next()
        .is_some_and(|name| name.eq_ignore_ascii_case("math"))
}

fn wikidot_continued_div_opener(text: &str) -> bool {
    let line = text.split_once('\n').map_or(text, |(line, _)| line);
    let marker = line.trim_matches([' ', '\t']);
    WIKIDOT_CONTINUED_DIV_OPENER.is_match(marker)
        && marker
            .strip_prefix("[[")
            .and_then(|s| s.strip_suffix("]]"))
            .is_some_and(|inner| !inner.contains("]]"))
}

fn wikidot_continued_div_has_close(text: &str) -> bool {
    text.to_ascii_lowercase().contains("[[/div]]")
}

fn replace_leading_spaces(text: &mut String) {
    trace!("Replacing leading non-standard spaces with regular spaces");

    let mut captures = LEADING_NONSTANDARD_WHITESPACE.captures_iter(text);
    let Some(first_capture) = captures.next() else {
        return;
    };

    let mut buffer = String::with_capacity(text.len());
    let mut last_copied = 0;

    for capture in std::iter::once(first_capture).chain(captures) {
        crate::work::record_work(1);
        let mtch = capture
            .get(0)
            .expect("Regular expression lacks a full match");

        let count = mtch.as_str().chars().count();

        buffer.push_str(&text[last_copied..mtch.start()]);
        let line_suffix = text[mtch.end()..]
            .split_once('\n')
            .map_or(&text[mtch.end()..], |(line, _)| line);
        if line_suffix
            .chars()
            .all(|character| matches!(character, ' ' | '\t' | '\r'))
        {
            buffer.push_str(mtch.as_str());
        } else {
            buffer.extend(std::iter::repeat_n(' ', count));
        }
        last_copied = mtch.end();
    }

    buffer.push_str(&text[last_copied..]);
    *text = buffer;
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::*;
    const TEST_CASES: [(&str, &str); 10] = [
        ("\tapple\n\tbanana\tcherry\n", "apple\n banana cherry"),
        (
            "newlines:\r\n* apple\r* banana\r\ncherry\n\r* durian",
            "newlines:\n* apple\n* banana\ncherry\n\n* durian",
        ),
        (
            "apple\nbanana\n\ncherry\n\n\npineapple\n\n\n\nstrawberry\n\n\n\n\nblueberry\n\n\n\n\n\n",
            "apple\nbanana\n\ncherry\n\npineapple\n\nstrawberry\n\nblueberry",
        ),
        (
            "apple\rbanana\r\rcherry\r\r\rpineapple\r\r\r\rstrawberry\r\r\r\r\rblueberry\r\r\r\r\r\r",
            "apple\nbanana\n\ncherry\n\npineapple\n\nstrawberry\n\nblueberry",
        ),
        (
            "concat:\napple banana \\\nCherry\\\nPineapple \\ grape\nblueberry\n",
            "concat:\napple banana CherryPineapple \\ grape\nblueberry",
        ),
        ("<\n        \n      \n  \n      \n>", "<\n\n>"),
        (
            "\u{00a0}\u{00a0}\u{2007} apple",
            "\u{00a0}\u{00a0}\u{2007} apple",
        ),
        ("x\\\\\n\ny", "x\\\u{1}\ny"),
        ("\\\\\n\nX", "\\\u{1}\nX"),
        (
            "\u{00a0}apple\n\u{2007}\u{00a0}banana\ncherry\u{00a0}",
            "\u{00a0}apple\n\u{2007}\u{00a0}banana\ncherry\u{00a0}",
        ),
    ];

    #[test]
    fn test_substitute() {
        use crate::preproc::test::test_substitution;

        test_substitution("miscellaneous", substitute_wikidot, &TEST_CASES);
    }

    #[test]
    fn wikidot_preserves_nbsp_only_lines_inside_a_paragraph() {
        let mut text = "Alpha\n\u{00a0}\nBeta\n\nGamma".to_owned();

        substitute_wikidot(&mut text);

        assert_eq!(text, "Alpha\n\u{00a0}\nBeta\n\nGamma");
    }

    #[test]
    fn wikijump_substitution_keeps_native_tabs_and_null_handling() {
        let mut text = "a\tb\0c".to_owned();
        substitute(&mut text);
        assert_eq!(text, "a    b c");
    }

    #[test]
    fn wikidot_substitution_preserves_tab_width_inside_getattrs_values() {
        let mut text = concat!(
            "plain\ttext\n",
            "[[collapsible show=\"OPEN\tSECOND\" ",
            "bogus=bare id=\"alpha\tbeta\"]]",
        )
        .to_owned();

        substitute_wikidot(&mut text);

        assert_eq!(
            text,
            concat!(
                "plain text\n",
                "[[collapsible show=\"OPEN    SECOND\" ",
                "bogus=bare id=\"alpha    beta\"]]",
            ),
        );
    }

    #[test]
    fn wikidot_list_indentation_uses_four_columns_per_tab() {
        let mut text = concat!(
            "* A\n",
            "\t* B\n",
            "\t\t* C\n",
            " \t* D\n",
            "\t * E\n",
            "[[code]]\n",
            "\t* literal\n",
            "[[/code]]",
        )
        .to_owned();

        substitute_wikidot(&mut text);

        assert_eq!(
            text,
            concat!(
                "* A\n",
                "    * B\n",
                "        * C\n",
                "     * D\n",
                "     * E\n",
                "[[code]]\n",
                "    * literal\n",
                "[[/code]]",
            ),
        );
    }

    #[test]
    fn wikidot_list_indentation_keeps_nested_comment_literal_ranges_merged() {
        let mut text = concat!(
            "[[raw]]\n",
            "[!-- nested comment --]\n",
            "\t* literal\n",
            "[[/raw]]",
        )
        .to_owned();

        substitute_wikidot(&mut text);

        assert_eq!(
            text,
            concat!(
                "[[raw]]\n",
                "[!-- nested comment --]\n",
                " * literal\n",
                "[[/raw]]",
            ),
        );
    }

    #[test]
    fn wikidot_adjacent_tab_link_separator_keeps_its_visible_spacing() {
        let mut text = concat!(
            "BEGIN|[http://example.com/path\tEND]\n",
            "BEGIN|[*https://example.com/path\tEND]\n",
            "[http://example.com/path\tEND]\n",
            "BEGIN|[http://example.com/path END]\n",
            "[!--BEGIN|[http://example.com/path\tEND]--]\n",
            "[[code]]\nBEGIN|[http://example.com/path\tEND]\n[[/code]]\n",
            "@@BEGIN|[http://example.com/path\tEND]@@",
        )
        .to_owned();

        substitute_wikidot(&mut text);

        assert_eq!(
            text,
            concat!(
                "BEGIN| [http://example.com/path END]\n",
                "BEGIN| [*https://example.com/path END]\n",
                "[http://example.com/path END]\n",
                "BEGIN|[http://example.com/path END]\n",
                "[!--BEGIN|[http://example.com/path END]--]\n",
                "[[code]]\nBEGIN|[http://example.com/path    END]\n[[/code]]\n",
                "@@BEGIN|[http://example.com/path    END]@@",
            ),
        );
    }

    #[test]
    fn preserves_a_syntax_barrier_for_an_indented_leading_quote() {
        let mut text = "\n\t  > first\n  > second".to_owned();

        substitute_wikidot(&mut text);

        assert_eq!(text, "\0> first\n  > second");
    }

    #[test]
    fn trims_document_indentation_before_a_spaced_inner_include_example() {
        let mut text = "  > > [[include component:box |name=x]]".to_owned();

        preserve_wikidot_document_indentation_barrier(&mut text);
        substitute_wikidot(&mut text);

        assert_eq!(text, "> > [[include component:box |name=x]]");

        let mut source = "  > > [[include component:box |name=x]]".to_owned();
        let page_info = crate::data::PageInfo::dummy();
        let settings = crate::settings::WikitextSettings::from_mode(
            crate::settings::WikitextMode::Page,
            crate::layout::Layout::Wikidot,
        );
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokens = crate::tokenize(&source);
        let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
        let html = crate::render::Render::render(
            &crate::render::html::HtmlRender,
            &tree,
            &page_info,
            &settings,
        )
        .body;
        assert_eq!(
            html,
            "<blockquote><p>&gt; [[include component:box |name=x]]</p></blockquote>",
        );
    }

    #[test]
    fn preserves_a_syntax_barrier_for_indented_non_center_document_openers() {
        for (input, expected) in [
            ("\t== x", "\0== x"),
            (" + x", "\0+ x"),
            (" [[div]]x[[/div]]", "\0[[div]]x[[/div]]"),
            (" : A : 1", "\0: A : 1"),
            ("\n\n : A : 1", "\0: A : 1"),
            (" \n: A : 1", ": A : 1"),
            (" ----", "\0----"),
            ("\n\n ----", "\0----"),
            (" \n----", "----"),
            (" = centered", "\0= centered"),
            (" \n= centered", "= centered"),
            (" \n* item", "* item"),
            (" \n> quoted", "> quoted"),
            (" _", "\0 _"),
            (" \n_\nfoo", "_\nfoo"),
        ] {
            let mut text = input.to_owned();
            preserve_wikidot_document_indentation_barrier(&mut text);
            substitute_wikidot(&mut text);
            assert_eq!(text, expected);
        }
    }

    #[test]
    fn trims_document_indentation_before_a_centered_line_after_a_spaced_line() {
        let mut text = " \n= centered".to_owned();

        preserve_wikidot_document_indentation_barrier(&mut text);
        substitute_wikidot(&mut text);

        assert_eq!(text, "= centered");
    }

    #[test]
    fn preserves_document_indentation_before_list_openers() {
        for (input, expected) in [(" * x", "\0* x"), ("\t# x", "\0# x")] {
            let mut text = input.to_owned();
            preserve_wikidot_document_indentation_barrier(&mut text);
            substitute_wikidot(&mut text);
            assert_eq!(text, expected);
        }
    }

    #[test]
    fn trims_indentation_before_plain_document_text() {
        let mut text = "\t\rplain".to_owned();
        preserve_wikidot_document_indentation_barrier(&mut text);
        substitute_wikidot(&mut text);
        assert_eq!(text, "plain");
    }

    #[test]
    fn preserves_wikidot_terminal_backslash_runs() {
        for (input, expected) in [
            ("a\\", "a\\"),
            ("a\\\\", "a\\\u{0001}\\"),
            ("a\\\\\\", "a\\\\\u{0001}\\"),
            ("a\\\n\n", "a\\"),
            ("a\n\\", "a\n"),
            ("a\r\\", "a\r"),
        ] {
            let mut text = input.to_owned();
            preserve_wikidot_terminal_backslash_run(&mut text);
            assert_eq!(text, expected);
        }
    }

    #[test]
    fn preserves_indentation_after_non_whitespace_content() {
        let mut text = "[!-- comment --]\n  > literal".to_owned();

        substitute(&mut text);

        assert_eq!(text, "[!-- comment --]\n  > literal");
    }

    #[test]
    fn retains_control_barriers_and_removes_unsafe_replacement_marker() {
        let mut text = String::new();
        text.extend([
            'A', '\0', '\u{0001}', '\u{0008}', '\u{000b}', '\u{000c}', '\u{000e}',
            '\u{001a}', '\u{001b}', '\u{001c}', '\u{001f}', '\u{007f}', '\u{fffd}', 'B',
        ]);

        filter_characters(&mut text, false);

        assert_eq!(
            text,
            "A\0\u{0001}\u{0008}\u{000b}\u{000c}\u{000e}\u{001a}\u{001b}\u{001c}\u{001f}\u{007f}B"
        );
    }

    #[test]
    fn exposes_wikidot_replacement_markers_at_input_boundaries() {
        for (input, expected) in [
            ("\u{fffd}", "2"),
            ("a\u{fffd}", "a2"),
            ("\u{fffd}a", "a"),
            ("a\u{fffd}b", "ab"),
            ("\u{fffd}\u{fffd}", ""),
            ("a\u{fffd}\nb", "a1b"),
            ("a\u{fffd}\r\nb", "a1b"),
            ("a\u{fffd}\n\nb", "a23b"),
            ("a\n\u{fffd}\nb", "a\n2b"),
            ("a\u{fffd}\\", "a1\u{fffd}\\"),
            ("a\rb\u{fffd}\\", "a\rb2\u{fffd}\\"),
            ("a\rb\rc\u{fffd}\\", "a\rb\rc3\u{fffd}\\"),
            ("\n\nx\u{fffd}", "\n\nx2"),
            ("x\u{fffd}\n\n* y", "x23* y"),
            ("a\n\nb\u{fffd}\\", "a\n\nb1\u{fffd}\\"),
            ("\ra\u{fffd}\\", "\ra1\u{fffd}\\"),
            ("alpha \u{fffd}\n\nbravo \u{fffd}", "alpha 23bravo 4"),
            ("a\n\nb \u{fffd}", "a\n\nb 4"),
            ("* item one \u{fffd}\n* item two", "* item one 34item two"),
            ("alpha \u{fffd}**bold** omega", "alpha 3bold omega"),
            (
                "[[code]]\nx \u{fffd} y\n[[/code]]",
                "[[code]]\nx \u{fffd} y\n[[/code]]",
            ),
            ("@@raw \u{fffd} text@@", "@@raw \u{fffd} text@@"),
            ("@@a\u{fffd}\u{fffd}b@@", "@@a\u{fffd}\u{fffd}b@@"),
            ("@@\u{fffd}@@", "@@\u{fffd}@@"),
            ("@@raw @\u{fffd}@ text@@", "@@raw @\u{fffd}@ text@@"),
            ("@<raw \u{fffd} text>@", "@<raw \u{fffd} text>@"),
            ("``raw \u{fffd} text``", "``raw \u{fffd} text``"),
            ("@@raw \u{fffd} text", "@@raw  text"),
            (
                "a  **b**\n\n@@c  d@@\n\n@<e  f>@\n\n\u{fffd}1\u{fffd}",
                "a  **b**\n\n@@c  d@@\n\n@<e  f>@\n\n@<e  f>@",
            ),
            ("@@c  d@@\n\n\u{fffd}999\u{fffd}", "@@c  d@@\n\n9995"),
            (
                "C\u{fffd}@@a@@ \u{fffd}@@b@@R",
                "C\u{fdd4}1\u{fdd4} \u{fdd4}2\u{fdd4}R",
            ),
        ] {
            let mut text = input.to_owned();
            expose_wikidot_replacement_markers(&mut text);
            assert_eq!(text, expected, "{input:?}");
        }
    }

    #[cfg(feature = "html")]
    #[test]
    fn exposes_wikidot_replacement_markers_before_paired_span_size_and_div() {
        for (input, expected) in [
            (
                "a\u{fffd}[[span]][[/span]]b\n\na\u{fffd}[[div]]\n\n[[/div]]b",
                "<p>a12b</p>\na34b",
            ),
            ("a\u{fffd}[[span]] [[/span]]b", "<p>a1 b</p>"),
            ("a\u{fffd}[[span]]x[[/span]]b", "<p>a1xb</p>"),
            (
                "[[span]]z[[/span]]\n\na\u{fffd}[[span]][[/span]]b",
                "<p><span>z</span></p><p>a34b</p>",
            ),
            ("a\u{fffd}[[size 100%]][[/size]]b", "<p>a12b</p>"),
            ("a\u{fffd}[[div]][[/div]]b", "<p>a[[div]][[/div]]b</p>"),
            ("a\u{fffd}[[span_]][[/span]]b", "<p>a12b</p>"),
            ("a\u{fffd}[[div_]]\n\n[[/div]]b", "a12b"),
            (
                "[[code]]\n[[span]][[/span]]\n[[/code]]\n\na\u{fffd}[[span]][[/span]]b",
                "<div class=\"code\">\n<pre><code>[[span]][[/span]]</code></pre></div><p>a23b</p>",
            ),
            (
                "@<r>@\n\n[[code]]\nc\n[[/code]]\n\na\u{fffd}[[span]][[/span]]b",
                "<p><span style=\"white-space: pre-wrap;\">r</span></p><div class=\"code\">\n<pre><code>c</code></pre></div><p>a34b</p>",
            ),
            (
                "a\u{fffd}[[span]]x[[b]][[/b]][[/span]]b",
                "<p>a1x[[b]][[/b]]b</p>",
            ),
            ("a\u{fffd}[[div]]\nx\n[[/div]]b", "a13xb"),
            ("a\u{fffd}[[div]]\nx\n\ny\n[[/div]]b", "a13x<p>y</p>\nb"),
            ("a\u{fffd}[[div]]\nx\n \n\ny\n[[/div]]b", "a13x<p>y</p>\nb"),
            ("a\u{fffd}[[div]]\nx\n \n[[/div]]b", "a13xb"),
            (
                "a\u{fffd}[[div]]\nx\n[[/div]]\n\na\u{fffd}[[div]]\n\n[[/div]]b",
                "a15xa34b",
            ),
            ("a\u{fffd}[[div]]\nx\n[[/div]]", "a13x"),
            ("a\u{fffd}[[/span]]b", "<p>a[[/span]]b</p>"),
            (
                "a\u{fffd}[[spanx]][[/span]]b",
                "<p>a[[spanx]][[/span]]b</p>",
            ),
            (
                "a\u{fffd}[[span\n]][[/span]]b",
                "<p>a[[span<br />\n]][[/span]]b</p>",
            ),
            ("a\u{fffd}[[span x\n]][[/span]]b", "<p>a12b</p>"),
            (
                "a\u{fffd}[[span]]x[[span]][[/span]][[/span]]b",
                "<p>a3xb</p>",
            ),
            (
                "a\u{fffd}[[span]]x[[span]]y[[/span]][[/span]]b",
                "<p>a3x<span>y</span>b</p>",
            ),
            (
                "a\u{fffd}[[span]][[span]][[/span]]x[[/span]]b",
                "<p>a312xb</p>",
            ),
            (
                "a\u{fffd}[[span]][[span]][[/span]][[/span]]b",
                "<p>a3124b</p>",
            ),
            (
                "a\u{fffd}[[span]][[span]]y[[/span]][[/span]]b",
                "<p>a31yb</p>",
            ),
            (
                "a\u{fffd}[[span]][[span]][[span]][[/span]][[/span]][[/span]]b",
                "<p>a531246b</p>",
            ),
            (
                "a\u{fffd}[[span]]x[[size 100%]][[/size]][[/span]]b",
                "<p>a1xb</p>",
            ),
            (
                "a\u{fffd}[[size 100%]]x[[span]][[/span]][[/size]]b",
                "<p>a3xb</p>",
            ),
            (
                "[[size 100%]][[/size]]\n\na\u{fffd}[[span]][[/span]]b",
                "<p>a12b</p>",
            ),
            (
                "[[span]][[/span]]\n\na\u{fffd}[[size 100%]][[/size]]b",
                "<p>a34b</p>",
            ),
            (
                "a\u{fffd}[[span]]x[[span]][[/span]]\ny[[/span]]b",
                "<p>a3x<br />\nyb</p>",
            ),
            (
                "a\u{fffd}[[span]][[span]]x[[span]][[/span]][[/span]][[/span]]b",
                "<p>a53xb</p>",
            ),
            (
                "a\u{fffd}[[span]][[size 100%]][[span]]x[[/size]][[/span]][[/span]]b",
                "<p>a351xb</p>",
            ),
            (
                "a\u{fffd}[[span]][[size 100%]][[span]][[/size]][[/span]][[/span]]b",
                "<p>a351624b</p>",
            ),
            (
                "a\u{fffd}[[span]][[size 100%]][[span]]x[[/size]]y[[/span]][[/span]]b",
                "<p>a351xyb</p>",
            ),
            (
                "@@a@@\n\na\u{fffd}[[span]][[/span]]b",
                "<p><span style=\"white-space: pre-wrap;\">a</span></p><p>a23b</p>",
            ),
            ("a\u{fffd}[[span", "<p>a[[span</p>"),
        ] {
            let mut text = input.to_owned();
            crate::preprocess_for_layout(&mut text, crate::layout::Layout::Wikidot);
            let tokens = crate::tokenize(&text);
            let settings = crate::settings::WikitextSettings::from_mode(
                crate::settings::WikitextMode::Page,
                crate::layout::Layout::Wikidot,
            );
            let page_info = crate::data::PageInfo::dummy();
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            let html = crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body;
            assert_eq!(html, expected, "{input:?}");
        }
    }

    #[test]
    fn character_filter_preserves_replacement_marker_inside_raw_escapes() {
        for (input, expected) in [
            ("@@raw \u{fffd} text@@", "@@raw \u{fffd} text@@"),
            ("@<raw \u{fffd} text>@", "@<raw \u{fffd} text>@"),
            ("``raw \u{fffd} text``", "``raw \u{fffd} text``"),
            (
                "before \u{fffd} @@raw \u{fffd} text@@",
                "before  @@raw \u{fffd} text@@",
            ),
            ("@@raw \u{fffd} text", "@@raw  text"),
        ] {
            let mut text = input.to_owned();
            filter_characters(&mut text, false);
            assert_eq!(text, expected, "{input:?}");
        }
    }

    #[test]
    fn wikidot_preserves_a_continued_standalone_div_boundary() {
        for (opener, normalized) in [
            ("[[div]]", "[[div]]"),
            ("[[div class=\"box\"]]", "[[div class=\"box\"]]"),
            ("[[div_ class=\"box\"]]", "[[div_ class=\"box\"]]"),
            ("[[div\tclass=\"box\"]]", "[[div class=\"box\"]]"),
            ("[[div_\tclass=\"box\"]]", "[[div_ class=\"box\"]]"),
            ("[[div @=\"value\"]]", "[[div @=\"value\"]]"),
            ("[[div_ class]]", "[[div_ class]]"),
        ] {
            let mut wikidot = format!("alpha\\\n{opener}\nbody\n[[/div]]");
            substitute_wikidot(&mut wikidot);
            assert_eq!(wikidot, format!("alpha\\\n{normalized}\nbody\n[[/div]]"),);

            let mut wikijump = format!("alpha\\\n{opener}\nbody\n[[/div]]");
            substitute(&mut wikijump);
            assert_eq!(
                wikijump,
                format!("alpha{}\nbody\n[[/div]]", opener.replace('\t', "    ")),
            );
        }

        let mut inline = "alpha\\\nbeta".to_owned();
        substitute_wikidot(&mut inline);
        assert_eq!(inline, "alphabeta");
    }

    #[test]
    fn malformed_div_like_lines_remain_ordinary_continuations() {
        for opener in ["[[division]]", "[[div__]]", "[[divx]]"] {
            let mut text = format!("alpha\\\n{opener}");
            substitute_wikidot(&mut text);
            assert_eq!(text, format!("alpha{opener}"));
        }
    }

    #[test]
    fn wikidot_angle_raw_continuations_leave_syntax_barriers() {
        for source in ["@<a\\\nb>@", "@\\\n<ab>@", "@<ab>\\\n@", "@<a\\\nb\\\nc>@"] {
            let mut text = source.to_owned();
            substitute_wikidot(&mut text);
            assert!(text.contains('\u{001f}'), "{source:?} -> {text:?}");
            assert!(!text.contains("\\\n"), "{source:?} -> {text:?}");
        }

        for source in ["x\\\n@<ab>@", "@<ab>@ x\\\ny"] {
            let mut text = source.to_owned();
            substitute_wikidot(&mut text);
            assert!(!text.contains('\u{001f}'), "{source:?} -> {text:?}");
        }
    }

    #[test]
    fn wikidot_split_double_at_delimiters_keep_a_barrier() {
        for source in ["@\\\n@x@@", "@@x@\\\n@", "@\\\n@x@\\\n@"] {
            let mut text = source.to_owned();
            substitute_wikidot(&mut text);
            assert!(text.contains('\u{001f}'), "{source:?} -> {text:?}");
            assert!(!text.contains("\\\n"), "{source:?} -> {text:?}");
        }
    }

    #[test]
    fn line_continuations_cascade_across_exposed_boundaries() {
        for depth in [1, 2, 3, 8, 32] {
            let mut text =
                format!("prefix{}{}suffix", "\\".repeat(depth), "\n".repeat(depth),);
            let mut buffer = String::new();

            join_continued_lines(&mut text, &mut buffer, false);

            assert_eq!(text, "prefixsuffix", "cascade depth {depth}");
        }
    }

    #[test]
    fn linear_line_continuation_join_matches_repeated_replacement() {
        const ALPHABET: [char; 3] = ['\\', '\n', 'x'];

        for length in 0..=9 {
            let combinations = ALPHABET.len().pow(length);
            for mut encoded in 0..combinations {
                let mut input = String::with_capacity(length as usize);
                for _ in 0..length {
                    input.push(ALPHABET[encoded % ALPHABET.len()]);
                    encoded /= ALPHABET.len();
                }

                let mut expected = input.clone();
                while expected.contains("\\\n") {
                    expected = expected.replace("\\\n", "");
                }

                let mut actual = input.clone();
                let mut buffer = String::new();
                join_continued_lines(&mut actual, &mut buffer, false);

                assert_eq!(actual, expected, "input {input:?}");
            }
        }
    }

    #[test]
    fn line_continuation_cascade_scales_to_large_inputs() {
        const DEPTH: usize = 32 * 1024;
        let mut text =
            format!("prefix{}{}suffix", "\\".repeat(DEPTH), "\n".repeat(DEPTH),);
        let mut buffer = String::new();

        join_continued_lines(&mut text, &mut buffer, false);

        assert_eq!(text, "prefixsuffix");
    }

    #[test]
    fn wikidot_bibcite_tab_scan_tolerates_multibyte_text_after_double_paren() {
        let mut text = "a\tb\n((민민민".to_owned();
        preserve_wikidot_bibcite_tab_separator(&mut text);
        assert_eq!(text, "a\tb\n((민민민");

        let mut control = "((bibcite\tlabel".to_owned();
        preserve_wikidot_bibcite_tab_separator(&mut control);
        assert_eq!(control, "((bibcite \tlabel");

        let mut upper = "((BIBCITE\tlabel".to_owned();
        preserve_wikidot_bibcite_tab_separator(&mut upper);
        assert_eq!(upper, "((BIBCITE \tlabel");
    }

    #[test]
    fn regexes() {
        let _ = &*LEADING_NONSTANDARD_WHITESPACE;
        let _ = &*WHITESPACE_ONLY_LINE;
        let _ = &*WIKIDOT_WHITESPACE_ONLY_LINE;
        let _ = &*LEADING_DOCUMENT_WHITESPACE;
        let _ = &*TRAILING_NEWLINES;
        let _ = &*DOS_MAC_NEWLINES;
    }
}

#[cfg(test)]
mod targeted_whitespace_tests {
    use super::*;

    #[test]
    fn replacement_marker_exposure_covers_paragraphs_and_merged_list_items() {
        let mut text = "a\n\n* item\u{fffd}".to_owned();
        expose_wikidot_replacement_markers(&mut text);
        assert_eq!(text, "a\n\n* item4");

        for (source, expected) in [
            ("* a\u{fffd}\n  * b", "* a34b"),
            ("* a\u{fffd}\n  *", "* a34"),
        ] {
            let mut text = source.to_owned();
            expose_wikidot_replacement_markers(&mut text);
            assert_eq!(text, expected, "{source:?}");
        }
    }

    #[test]
    fn whitespace_helpers_cover_marker_bib_and_module_edges() {
        assert!(wikidot_body_has_known_inline_tag("[[code]]"));
        assert!(!wikidot_body_has_known_inline_tag("plain"));

        let mut ranges = Vec::new();
        wikidot_replacement_construct_shielded_ranges("x [y] [[url]]", &mut ranges);
        assert!(ranges.is_empty());
        let mut url_ranges = Vec::new();
        wikidot_replacement_construct_shielded_ranges("[http://x", &mut url_ranges);
        wikidot_replacement_construct_shielded_ranges("[[unclosed", &mut url_ranges);
        assert_eq!(url_ranges, vec![1..9]);
        assert!(wikidot_replacement_bib_ranges("[[bibliography").is_empty());
        assert!(wikidot_replacement_bib_ranges("[[bibliography]]\nbody").is_empty());
        assert!(!wikidot_exact_marker("abc", 10, "[[x]]"));
        assert!(!wikidot_user_block_head("x"));
        assert!(wikidot_user_block_head("[[user]]"));
        assert!(!wikidot_line_end_required_module_opener("[[module foo"));
        assert!(wikidot_line_end_required_module_opener("[[module foo]]"));
        assert!(!wikidot_continued_math_opener_with_body("[[mathX\nx"));
        assert!(!wikidot_continued_math_opener_with_body("[[math x\nx"));
        assert!(wikidot_continued_math_opener_with_body(
            "[[math x]] y\n[[/math]]"
        ));

        let mut unchanged = "abc".to_owned();
        join_continued_lines_wikidot(&mut unchanged);
        assert_eq!(unchanged, "abc");
    }

    #[test]
    fn empty_first_quote_token_rewrites_before_following_quote_line() {
        let mut text = "> {{}}\n> x".to_owned();
        rewrite_truly_empty_first_quote_token(&mut text);
        assert_eq!(text, "> {{ }}\n> x");
    }

    #[test]
    fn remove_space_before_footnote_covers_closer_and_plain_removals() {
        let mut closer = "[[/code]]\n\n[[footnote]]x[[/footnote]]".to_owned();
        remove_wikidot_space_before_footnote(&mut closer);
        assert_eq!(closer, "[[/code]]\n[[footnote]]x[[/footnote]]");

        let mut plain = "a [[footnote]]x[[/footnote]]".to_owned();
        remove_wikidot_space_before_footnote(&mut plain);
        assert_eq!(plain, "a[[footnote]]x[[/footnote]]");

        let mut same_line = "[[/code]] [[footnote]]x[[/footnote]]".to_owned();
        remove_wikidot_space_before_footnote(&mut same_line);
        assert_eq!(same_line, "[[/code]] [[footnote]]x[[/footnote]]");
    }

    #[test]
    fn math_closer_tabs_and_bibliography_prefixes_are_preserved() {
        let mut tabs = "[[/math]] \t\n[[/math]]\t[[x]]\n".to_owned();
        double_tabs_after_wikidot_math_closer_lines(&mut tabs);
        assert_eq!(tabs, "[[/math]] \t\t\n[[/math]]\t\t[[x]]\n",);

        let mut bibliography = concat!(
            "[[bibliography]]\n",
            ":\tLabel: value\n",
            ":\tBad! value\n",
            ":\t: value\n",
            "[[/bibliography]]\n",
        )
        .to_owned();
        preserve_wikidot_bibliography_tab_prefix(&mut bibliography);
        assert_eq!(
            bibliography,
            concat!(
                "[[bibliography]]\n",
                ": \tLabel: value\n",
                ":\tBad! value\n",
                ":\t: value\n",
                "[[/bibliography]]\n",
            ),
        );
    }

    #[test]
    fn pre_concatlines_barriers_cover_iframe_and_spaced_block_splits() {
        assert!(
            wikidot_pre_concatlines_block_continuation_barriers("[[if\\\nrame]]")
                .is_empty()
        );
        let iframe =
            wikidot_pre_concatlines_block_continuation_barriers("[[if\\\nrame x]\\\n]");
        assert!(iframe.contains(&14));
        let code =
            wikidot_pre_concatlines_block_continuation_barriers("[[co\\\nde x]\\\n]");
        assert!(code.contains(&12));
    }

    #[test]
    fn continued_line_joining_covers_html_heading_and_iframe_edges() {
        let mut html = "[[html]]x[[/html]]\na\\\nb".to_owned();
        join_continued_lines_wikidot(&mut html);
        assert_eq!(html, "[[html]]x[[/html]]\nab");

        let mut marked = "> \\\n[[code]]\n[[/code]]\n".to_owned();
        join_continued_lines_wikidot(&mut marked);
        assert_eq!(marked, "> [[code]]\n[[/code]]\n");

        let mut iframe = "[[iframe https://example.com/a\\\nb\\\nc]]".to_owned();
        wikidot_truncate_iframe_url_continuations(&mut iframe);
        assert_eq!(iframe, "[[iframe https://example.com/a\\]]");
        assert!(!wikidot_line_end_required_closer("[!-- unclosed"));
    }
}
