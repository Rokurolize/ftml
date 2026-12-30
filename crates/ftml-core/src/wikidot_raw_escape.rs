/*
 * wikidot_raw_escape.rs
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

//! Wikidot raw inline escape placeholders.
//!
//! Live Wikidot escapes every complete single-line raw inline construct
//! (`@@...@@` or `@<...>@`) before block parsing and replaces it with a
//! placeholder token. The token is the byte `0xFF`, the 1-based ordinal of the
//! construct in source order as decimal digits, and `0xFF` again. Block heads
//! and attribute values observe the placeholders, which is why e.g. a date
//! `format` attribute containing raw markup serializes as `format_%FF1%FF`.
//!
//! Rust strings cannot carry `0xFF` (it is not valid UTF-8), so placeholders
//! are represented with private-use sentinels here and rendered to the live
//! byte spelling only where live exposes it.

use std::ops::Range;

/// Opening sentinel of an escaped raw placeholder (`0xFF` in live).
pub const PLACEHOLDER_OPEN: char = '\u{E000}';

/// Closing sentinel of an escaped raw placeholder (`0xFF` in live).
pub const PLACEHOLDER_CLOSE: char = '\u{E001}';

/// A complete raw inline construct as live's pre-parse escape pass finds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawEscape {
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawSpanKind {
    Angle,
    DoubledAt { nests_angle: bool },
}

/// A raw construct as live's two ordered passes delimit it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawSpan {
    pub start: usize,
    pub end: usize,
    pub kind: RawSpanKind,
}

const CONTINUATION_MARKER: u8 = 0x1f;

/// Private-use stand-in for a `<<` that typography already folded.
pub const LEFT_GUILLEMET_SENTINEL_STR: &str = "\u{fdd0}";

/// Private-use stand-in for a `>>` that typography already folded.
pub const RIGHT_GUILLEMET_SENTINEL_STR: &str = "\u{fdd1}";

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

fn ends_raw_line(bytes: &[u8], index: usize) -> bool {
    match bytes[index] {
        b'\n' | b'\r' => true,
        CONTINUATION_MARKER => bytes.get(index + 1) != Some(&b'\n'),
        _ => false,
    }
}

fn scan_angle_spans(source: &str, opaque: &[Range<usize>]) -> Vec<RawSpan> {
    let bytes = source.as_bytes();
    let mut spans = Vec::new();
    let mut opaque = opaque.iter().peekable();
    let mut open = None;
    let mut index = 0;
    while index < bytes.len() {
        while opaque.next_if(|range| range.end <= index).is_some() {}
        if let Some(range) = opaque.peek().filter(|range| range.start <= index) {
            open = None;
            index = range.end;
            continue;
        }
        if let Some(start) = open {
            if let Some(len) = angle_closer_len(&bytes[index..]) {
                index += len;
                spans.push(RawSpan {
                    start,
                    end: index,
                    kind: RawSpanKind::Angle,
                });
                open = None;
                continue;
            }
            if matches!(bytes[index], b'\n' | b'\r' | CONTINUATION_MARKER) {
                open = None;
            }
        } else if let Some(len) = angle_opener_len(&bytes[index..]) {
            open = Some(index);
            index += len;
            continue;
        }
        index += 1;
    }
    spans
}

/// Delimit every raw construct in `source` exactly as live does: the
/// `@<...>@` pass claims its single-line pairs first, then the `@@...@@` pass
/// runs over what is left, where a body may end with one line break when the
/// closer starts the next line. `opaque` ranges belong to earlier passes.
pub fn raw_spans(source: &str, opaque: &[Range<usize>]) -> Vec<RawSpan> {
    let bytes = source.as_bytes();
    let mut spans = scan_angle_spans(source, opaque);
    let mut claimed: Vec<(Range<usize>, bool)> = spans
        .iter()
        .map(|span| (span.start..span.end, true))
        .chain(opaque.iter().map(|range| (range.clone(), false)))
        .collect();
    claimed.sort_unstable_by_key(|(range, _)| range.start);
    let mut claimed = claimed.into_iter().peekable();
    let mut open: Option<(usize, bool)> = None;
    let mut index = 0;
    let mut after_at = false;
    while index < bytes.len() {
        while claimed.next_if(|(range, _)| range.end <= index).is_some() {}
        if let Some((range, is_angle)) =
            claimed.peek().filter(|(range, _)| range.start <= index)
        {
            open = open.filter(|_| *is_angle).map(|(start, _)| (start, true));
            index = range.end;
            after_at = false;
            continue;
        }
        let next_claimed = claimed
            .peek()
            .map_or(bytes.len(), |(range, _)| range.start.min(bytes.len()));
        let pair_at = |at: usize| at + 2 <= next_claimed && &bytes[at..at + 2] == b"@@";
        if let Some((start, nests_angle)) = open {
            let crosses_line = bytes[index] == b'\n' && pair_at(index + 1);
            if crosses_line || pair_at(index) {
                index += if crosses_line { 3 } else { 2 };
                spans.push(RawSpan {
                    start,
                    end: index,
                    kind: RawSpanKind::DoubledAt { nests_angle },
                });
                open = None;
                after_at = true;
                continue;
            }
            if ends_raw_line(bytes, index) {
                open = None;
            }
        } else if !after_at && pair_at(index) {
            open = Some((index, false));
            index += 2;
            continue;
        }
        after_at = bytes[index] == b'@';
        index += 1;
    }
    spans.sort_unstable_by_key(|span| (span.start, std::cmp::Reverse(span.end)));
    let mut covered = 0;
    spans.retain(|span| {
        let outermost = span.end > covered;
        covered = covered.max(span.end);
        outermost
    });
    spans
}

/// Scan `source` for the complete `@<...>@` raw constructs live escapes.
fn scan_raw_html_escapes(source: &str) -> Vec<RawEscape> {
    let bytes = source.as_bytes();
    let mut escapes = Vec::new();
    let mut index = 0;
    let mut unclosed_line_end = None;
    while index + 1 < bytes.len() {
        let Some(at) = memchr::memchr(b'@', &bytes[index..]) else {
            break;
        };
        index += at;
        if index + 1 < bytes.len() && bytes[index + 1] == b'<' {
            if unclosed_line_end.is_some_and(|end| index < end) {
                index += 1;
                continue;
            }

            let mut probe = index + 2;
            let mut close = None;
            while probe + 1 < bytes.len() {
                if matches!(bytes[probe], b'\n' | b'\r' | 0x1f) {
                    break;
                }
                if bytes[probe] == b'>' && bytes[probe + 1] == b'@' {
                    close = Some(probe);
                    break;
                }
                probe += 1;
            }

            if let Some(close) = close {
                let end = close + 2;
                escapes.push(RawEscape { start: index, end });
                index = end;
                continue;
            }
            unclosed_line_end = Some(probe);
        }
        index += 1;
    }
    escapes
}

/// Scan `source` for the complete `@@...@@` raw constructs live escapes.
///
/// Runs of adjacent closing/opening pairs (`@@x@@@@y@@`) count as one escaped
/// construct: live does not start a new construct at the junction of two
/// doubled-at runs.
fn scan_raw_at_escapes(source: &str, html: &[RawEscape]) -> Vec<RawEscape> {
    debug_assert!(
        html.windows(2).all(|pair| pair[0].end <= pair[1].start),
        "html ranges must be sorted and disjoint",
    );
    let bytes = source.as_bytes();
    let mut escapes = Vec::new();
    let mut index = 0;
    let mut html_at = 0;

    while index + 1 < bytes.len() {
        while html_at < html.len() && html[html_at].end <= index {
            html_at += 1;
        }
        if let Some(escape) = html.get(html_at)
            && index >= escape.start
            && index < escape.end
        {
            index = escape.end;
            html_at += 1;
            continue;
        }
        if bytes[index] != b'@' {
            let Some(at) = memchr::memchr(b'@', &bytes[index + 1..]) else {
                break;
            };
            index += 1 + at;
            continue;
        }
        if bytes[index] == b'@' && bytes[index + 1] == b'@' {
            let mut cursor = index + 2;
            let cursor_html = html_at;
            let mut closed = None;
            while cursor + 1 < bytes.len() {
                debug_assert!(
                    !(cursor_html < html.len() && html[cursor_html].end <= cursor),
                    "at-escape cursor never skips past html escape",
                );

                if let Some(escape) = html.get(cursor_html)
                    && cursor >= escape.start
                    && cursor < escape.end
                {
                    break;
                }
                if matches!(bytes[cursor], b'\n' | b'\r') {
                    break;
                }
                if bytes[cursor] == b'@' && bytes[cursor + 1] == b'@' {
                    closed = Some(cursor);
                    break;
                }
                cursor += 1;
            }
            if let Some(close) = closed {
                if close == index + 2 {
                    index = close + 2;
                    while index + 1 < bytes.len()
                        && bytes[index] == b'@'
                        && bytes[index + 1] == b'@'
                    {
                        index += 2;
                    }
                    continue;
                }
                escapes.push(RawEscape {
                    start: index,
                    end: close + 2,
                });
                index = close + 2;
                while index + 1 < bytes.len()
                    && bytes[index] == b'@'
                    && bytes[index + 1] == b'@'
                {
                    index += 2;
                }
                continue;
            }
        }
        index += 1;
    }
    escapes
}

/// All raw inline constructs live escapes, in live's numbering order: the
/// `@<...>@` pass runs first, then the `@@...@@` pass.
pub fn raw_escapes(source: &str) -> Vec<RawEscape> {
    let html = scan_raw_html_escapes(source);
    let mut escapes = html.clone();
    escapes.extend(scan_raw_at_escapes(source, &html));
    escapes
}

/// A raw escape paired with the placeholder ordinal live assigns it.
#[derive(Debug, Clone, Copy)]
pub struct NumberedEscape {
    pub start: usize,
    pub end: usize,
    pub ordinal: usize,
}

pub fn rawold_escapes(source: &str) -> Vec<RawEscape> {
    let html = scan_raw_html_escapes(source);
    let at = scan_raw_at_escapes(source, &html);
    scan_rawold_escapes(source, &html, &at)
}

/// Placeholder ordinals for attribute-value encoding.
///
/// Live numbers `@<...>@` escapes first, then reserves one number for each
/// recognized code block (whose bodies are opaque), then numbers `@@...@@`
/// escapes in document order, including those inside comments, and finally
/// numbers `` ``...`` `` escapes. Reserved code-block numbers emit no
/// placeholder themselves.
pub fn numbered_escapes(source: &str) -> Vec<NumberedEscape> {
    let html = scan_raw_html_escapes(source);
    let at = scan_raw_at_escapes(source, &html);
    let html: Vec<RawEscape> = html
        .into_iter()
        .filter(|escape| {
            !at.iter()
                .any(|other| escape.start < other.end && other.start < escape.end)
        })
        .collect();
    let rawold = scan_rawold_escapes(source, &html, &at);
    let code_ranges = crate::wikidot_code::active_ranges(source);

    let mut ordinal = 0;
    let mut numbered = Vec::new();

    for escape in &html {
        ordinal += 1;
        numbered.push(NumberedEscape {
            start: escape.start,
            end: escape.end,
            ordinal,
        });
    }

    ordinal += code_ranges.len();

    for escape in at.iter().chain(rawold.iter()) {
        if code_ranges
            .iter()
            .any(|range| escape.start >= range.start && escape.end <= range.end)
        {
            continue;
        }
        ordinal += 1;
        numbered.push(NumberedEscape {
            start: escape.start,
            end: escape.end,
            ordinal,
        });
    }

    numbered
}

fn scan_rawold_escapes(
    source: &str,
    html: &[RawEscape],
    at: &[RawEscape],
) -> Vec<RawEscape> {
    let bytes = source.as_bytes();
    let mut escapes = Vec::new();
    let mut index = 0;
    let in_raw = |pos: usize| {
        html.iter()
            .chain(at.iter())
            .any(|range| pos >= range.start && pos < range.end)
    };

    while index + 1 < bytes.len() {
        if bytes[index] != b'`'
            || bytes[index + 1] != b'`'
            || (index > 0 && bytes[index - 1] == b'`')
        {
            index += 1;
            continue;
        }
        if in_raw(index) || in_raw(index + 1) {
            index += 1;
            continue;
        }
        let body_start = index + 2;
        let mut cursor = body_start;
        let mut body_end = None;
        while let Some(offset) = source.get(cursor..).and_then(|rest| rest.find("``")) {
            let candidate_end = cursor + offset;
            if in_raw(candidate_end) || in_raw(candidate_end + 1) {
                cursor = candidate_end + 1;
                continue;
            }
            let body = &source[body_start..candidate_end];
            let body_prefix = body
                .char_indices()
                .next_back()
                .map_or("", |(idx, _)| &body[..idx]);
            if !body.is_empty()
                && !body_prefix
                    .chars()
                    .any(|c| matches!(c, '\'' | '\u{2018}' | '\u{2019}'))
                && !body.ends_with('`')
            {
                body_end = Some(candidate_end);
                break;
            }
            cursor = candidate_end + 1;
        }
        let Some(body_end) = body_end else {
            index += 1;
            continue;
        };
        let end = body_end + 2;
        escapes.push(RawEscape { start: index, end });
        index = end;
    }

    escapes
}

/// Append `text` to `output` using live's date-format percent encoding,
/// spelling escaped placeholders as their `%FF<ordinal>%FF` byte run.
pub fn push_percent_encoded_placeholders(output: &mut String, text: &str) {
    fn push_plain(output: &mut String, character: char) {
        for byte in character.to_string().bytes() {
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    output.push(char::from(byte));
                }
                _ => {
                    output.push('%');
                    let written = format!("{byte:02X}");
                    output.push_str(&written);
                }
            }
        }
    }

    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        if character != PLACEHOLDER_OPEN {
            push_plain(output, character);
            continue;
        }
        let mut digits = String::new();
        while let Some(&next) = chars.peek() {
            if next == PLACEHOLDER_CLOSE {
                chars.next();
                break;
            }
            if next.is_ascii_digit() {
                digits.push(next);
                chars.next();
                continue;
            }
            digits.clear();
            break;
        }
        if digits.is_empty() {
            push_plain(output, character);
            continue;
        }
        output.push_str("%FF");
        output.push_str(&digits);
        output.push_str("%FF");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_complete_single_line_raw_constructs() {
        assert_eq!(raw_escapes("@@a@@"), vec![RawEscape { start: 0, end: 5 }]);
        assert_eq!(raw_escapes("@<b>@"), vec![RawEscape { start: 0, end: 5 }],);
        assert!(raw_escapes("@@a").is_empty());
        assert!(raw_escapes("@@a\nb@@").is_empty());
        assert_eq!(
            raw_escapes("x@@a@@ @@b@@"),
            vec![
                RawEscape { start: 1, end: 6 },
                RawEscape { start: 7, end: 12 },
            ],
        );
    }

    #[test]
    fn html_and_at_escapes_do_not_overlap() {
        fn reference(source: &str) -> Vec<RawEscape> {
            let bytes = source.as_bytes();
            let html = scan_raw_html_escapes(source);
            let mut escapes = Vec::new();
            let mut index = 0;

            while index + 1 < bytes.len() {
                if let Some(range) = html
                    .iter()
                    .find(|escape| index >= escape.start && index < escape.end)
                {
                    index = range.end;
                    continue;
                }
                if bytes[index] == b'@' && bytes[index + 1] == b'@' {
                    let mut cursor = index + 2;
                    let mut closed = None;

                    while cursor + 1 < bytes.len() {
                        if html
                            .iter()
                            .any(|escape| cursor >= escape.start && cursor < escape.end)
                        {
                            break;
                        }
                        if matches!(bytes[cursor], b'\n' | b'\r') {
                            break;
                        }
                        if bytes[cursor] == b'@' && bytes[cursor + 1] == b'@' {
                            closed = Some(cursor);
                            break;
                        }
                        cursor += 1;
                    }

                    if let Some(close) = closed {
                        escapes.push(RawEscape {
                            start: index,
                            end: close + 2,
                        });
                        index = close + 2;
                        while index + 1 < bytes.len()
                            && bytes[index] == b'@'
                            && bytes[index + 1] == b'@'
                        {
                            index += 2;
                        }
                        continue;
                    }
                }
                index += 1;
            }

            escapes
        }

        for source in [
            "@<x>@ @@a@@",
            "@@a@@@<x>@",
            "@@a@<x>@b@@",
            "@@a@<x>@",
            "@@a@@@<x>@@@b@@",
            "@@a\nb@@",
            "@@a@@@@b@@",
            "@@a@<x>@b@@c@@",
            "no escapes at all",
            "@@",
            "@",
        ] {
            let html = scan_raw_html_escapes(source);
            assert_eq!(
                scan_raw_at_escapes(source, &html),
                reference(source),
                "at-escape scan differs for {source:?}",
            );
        }
    }

    #[test]
    fn percent_encodes_placeholders_like_live() {
        let mut output = String::new();
        push_percent_encoded_placeholders(
            &mut output,
            &format!("x{PLACEHOLDER_OPEN}1{PLACEHOLDER_CLOSE}y"),
        );
        assert_eq!(output, "x%FF1%FFy");
    }

    fn ordinal_after(source: &str, needle: &str) -> usize {
        let start = source.find(needle).unwrap();
        numbered_escapes(source)
            .into_iter()
            .find(|escape| escape.start == start)
            .unwrap()
            .ordinal
    }

    #[test]
    fn code_blocks_reserve_one_number_and_hide_their_bodies() {
        let anchor = "[[a href=\"@@x@@\"]]y[[/a]]";
        assert_eq!(ordinal_after(anchor, "@@x@@"), 1);
        assert_eq!(
            ordinal_after(&format!("[[code]]plain[[/code]]\n{anchor}"), "@@x@@"),
            2
        );
        assert_eq!(
            ordinal_after(&format!("{anchor}\n[[code]]plain[[/code]]"), "@@x@@"),
            2
        );
        assert_eq!(
            ordinal_after(
                &format!("[[code]]a[[/code]]\n[[code]]b[[/code]]\n{anchor}"),
                "@@x@@"
            ),
            3
        );
        let opaque = format!("[[code]]@@q@@ @@r@@[[/code]]\n{anchor}");
        assert_eq!(ordinal_after(&opaque, "@@x@@"), 2);
        assert!(
            numbered_escapes(&opaque)
                .iter()
                .all(|escape| escape.start != opaque.find("@@q@@").unwrap())
        );
    }

    #[test]
    fn comment_tokens_count_in_document_order() {
        let anchor = "[[a href=\"@@x@@\"]]y[[/a]]";
        assert_eq!(
            ordinal_after(&format!("[!-- @@q@@ --]\n{anchor}"), "@@x@@"),
            2
        );
        assert_eq!(
            ordinal_after(&format!("{anchor}\n[!-- @@q@@ --]"), "@@x@@"),
            1
        );
        assert_eq!(
            ordinal_after(&format!("[!-- plain --]\n{anchor}"), "@@x@@"),
            1
        );
    }

    #[test]
    fn rawold_tokens_are_numbered_after_at_escapes() {
        let source = "[[a href=\"@@x@@ ``y``\"]]z[[/a]]";
        assert_eq!(ordinal_after(source, "@@x@@"), 1);
        assert_eq!(ordinal_after(source, "``y``"), 2);
        assert_eq!(ordinal_after("``y``\n@@x@@", "@@x@@"), 1);
    }
    #[test]
    fn raw_escape_scanners_cover_unclosed_and_junction_paths() {
        for source in [
            "@<x>@a@@b@@",
            "@<unclosed\n@@b@@",
            "@<x>@@@a@@",
            "@@a\nb@@",
            "@@a@@@@b@@",
            "@@a @<x>@ b@@",
            "@@x@@@@",
        ] {
            let html = scan_raw_html_escapes(source);
            assert_eq!(
                scan_raw_at_escapes(source, &html),
                reference_raw_at_escapes_for_test(source),
                "at-escape scan differs for {source:?}",
            );
        }
        let mut output = String::new();
        push_percent_encoded_placeholders(
            &mut output,
            &format!("{PLACEHOLDER_OPEN}1x{PLACEHOLDER_CLOSE}"),
        );
        assert!(output.contains('x'));
        let mut output = String::new();
        push_percent_encoded_placeholders(
            &mut output,
            &format!("{PLACEHOLDER_OPEN}12{PLACEHOLDER_CLOSE}"),
        );
        assert_eq!(output, "%FF12%FF");
    }

    fn reference_raw_at_escapes_for_test(source: &str) -> Vec<RawEscape> {
        let bytes = source.as_bytes();
        let html = scan_raw_html_escapes(source);
        let mut escapes = Vec::new();
        let mut index = 0;
        while index + 1 < bytes.len() {
            if html
                .iter()
                .any(|escape| index >= escape.start && index < escape.end)
            {
                index += 1;
                continue;
            }
            if bytes[index] == b'@' && bytes[index + 1] == b'@' {
                let mut cursor = index + 2;
                let mut closed = None;
                while cursor + 1 < bytes.len() {
                    if html
                        .iter()
                        .any(|escape| cursor >= escape.start && cursor < escape.end)
                    {
                        break;
                    }
                    if matches!(bytes[cursor], b'\n' | b'\r') {
                        break;
                    }
                    if bytes[cursor] == b'@' && bytes[cursor + 1] == b'@' {
                        closed = Some(cursor);
                        break;
                    }
                    cursor += 1;
                }
                if let Some(close) = closed {
                    escapes.push(RawEscape {
                        start: index,
                        end: close + 2,
                    });
                    index = close + 2;
                    while index + 1 < bytes.len()
                        && bytes[index] == b'@'
                        && bytes[index + 1] == b'@'
                    {
                        index += 2;
                    }
                    continue;
                }
            }
            index += 1;
        }
        escapes
    }
}
