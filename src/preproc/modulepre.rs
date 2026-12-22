/*
 * preproc/modulepre.rs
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

const OPENER: &[u8] = b"[[module654";
const CLOSER: &[u8] = b"[[/module]]";

fn find_from(bytes: &[u8], start: usize, needle: &[u8]) -> Option<usize> {
    if start > bytes.len() || needle.is_empty() {
        return None;
    }
    bytes[start..]
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|offset| start + offset)
}

fn find_ignore_case_from(bytes: &[u8], start: usize, needle: &[u8]) -> Option<usize> {
    if start > bytes.len() || needle.is_empty() {
        return None;
    }
    bytes[start..]
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle))
        .map(|offset| start + offset)
}

fn match_end(source: &[u8], start: usize, require_eol_newline: bool) -> Option<usize> {
    let mut cursor = start + OPENER.len();
    let separator_start = cursor;
    while matches!(source.get(cursor), Some(b' ' | b'\t')) {
        cursor += 1;
    }
    if cursor == separator_start {
        return None;
    }

    let name_start = cursor;
    while source.get(cursor).is_some_and(|byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'/')
    }) {
        cursor += 1;
    }
    if cursor == name_start {
        return None;
    }

    let head_close = find_from(source, cursor, b"]]")?;
    if head_close > cursor && !source[cursor].is_ascii_whitespace() {
        return None;
    }

    let after_head = head_close + 2;
    let body_search_start = if require_eol_newline {
        let mut eol = after_head;
        while matches!(source.get(eol), Some(b' ' | b'\t')) {
            eol += 1;
        }
        if source.get(eol) != Some(&b'\n') {
            return None;
        }
        eol + 1
    } else {
        after_head
    };

    let Some(body_close) = find_ignore_case_from(source, body_search_start, CLOSER)
    else {
        return Some(after_head);
    };
    Some(body_close + CLOSER.len())
}

pub(crate) fn rewrite(text: &mut String) {
    if !text.contains("654") {
        return;
    }

    let source = text.as_bytes();
    let mut output = String::with_capacity(text.len());
    let mut copied = 0usize;
    let mut pos = 0usize;

    while pos + OPENER.len() <= source.len() {
        let at_line_start = pos == 0 || matches!(source[pos - 1], b'\n' | b'\r');
        if at_line_start && source[pos..pos + OPENER.len()].eq_ignore_ascii_case(OPENER) {
            let exact_lower = &source[pos..pos + OPENER.len()] == OPENER;
            if let Some(end) = match_end(source, pos, !exact_lower) {
                output.push_str(&text[copied..pos]);
                output.push_str("[[module");
                copied = pos + OPENER.len();
                pos = end;
                continue;
            }
        }
        pos += 1;
    }

    if copied > 0 {
        output.push_str(&text[copied..]);
        *text = output;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_helpers_reject_out_of_range_and_empty_needles() {
        assert_eq!(find_from(b"abc", 4, b"a"), None);
        assert_eq!(find_from(b"abc", 0, b""), None);
        assert_eq!(find_ignore_case_from(b"abc", 4, b"a"), None);
        assert_eq!(find_ignore_case_from(b"abc", 0, b""), None);
        assert_eq!(find_from(b"abcabc", 1, b"bc"), Some(1));
        assert_eq!(find_ignore_case_from(b"abcABC", 1, b"BC"), Some(1));
    }

    #[test]
    fn match_end_requires_newline_after_uppercase_opener() {
        let source = b"[[MODULE654 CSS]] x\nbody\n[[/module]]";
        assert_eq!(match_end(source, 0, true), None);
        let source = b"[[MODULE654 CSS]] \t\nbody\n[[/module]]";
        assert_eq!(match_end(source, 0, true), Some(source.len()));
        let lower = b"[[module654 css]] body [[/module]]";
        assert_eq!(match_end(lower, 0, false), Some(lower.len()));
        assert_eq!(match_end(b"[[module654 ]]", 0, false), None);
        assert_eq!(match_end(b"[[module654 css", 0, false), None);
    }

    #[test]
    fn rewrite_handles_case_and_line_starts() {
        let mut text =
            "[[MODULE654 CSS]]\nbody\n[[/module]]\n[[module654 rate]]".to_owned();
        rewrite(&mut text);
        assert_eq!(text, "[[module CSS]]\nbody\n[[/module]]\n[[module rate]]",);
        let mut lower = "[[module654 css]] body [[/module]]".to_owned();
        rewrite(&mut lower);
        assert_eq!(lower, "[[module css]] body [[/module]]");
        let mut unchanged = "x [[module654 css]]".to_owned();
        rewrite(&mut unchanged);
        assert_eq!(unchanged, "x [[module654 css]]");
    }
}
