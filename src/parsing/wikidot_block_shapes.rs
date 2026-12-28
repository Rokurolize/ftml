/*
 * parsing/wikidot_block_shapes.rs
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

pub(crate) fn find_ascii_case_insensitive(haystack: &str, needle: &str) -> Option<usize> {
    let hay = haystack.as_bytes();
    let needle = needle.as_bytes();
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    hay.windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle))
}

/// Whether a table row head comes next, which ends a Wikidot table head even
/// inside an open quote.
pub(crate) fn wikidot_row_head_follows(source: &str, at: usize) -> bool {
    const ROW: &[u8] = b"[[row";
    let rest = source.as_bytes()[at..].trim_ascii_start();
    rest.get(..ROW.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(ROW))
        && matches!(rest.get(ROW.len()), Some(b']' | b' ' | b'\t' | b'\n'))
}

pub(crate) fn wikidot_footnote_div_body_literalizes(
    source: &str,
    head_end: usize,
) -> bool {
    let Some(rest) = source.get(head_end..) else {
        return false;
    };
    let Some(rest) = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'))
    else {
        return false;
    };
    let Some(close) = find_ascii_case_insensitive(rest, "[[/div]]") else {
        return false;
    };
    let body = &rest[..close];
    if !body.is_empty()
        && body
            .chars()
            .all(|character| matches!(character, ' ' | '\t' | '\r' | '\n'))
    {
        return true;
    }
    let body = body.trim_start_matches([' ', '\t', '\r', '\n']);
    body.get(..6)
        .is_some_and(|head| head.eq_ignore_ascii_case("[[code"))
        && matches!(body.as_bytes().get(6), Some(b' ' | b'\t' | b']'))
}

pub(crate) fn wikidot_crossed_html_pair(source: &str, opener_start: usize) -> bool {
    let lower = source.to_ascii_lowercase();
    wikidot_crossed_html_pair_lower(&lower, opener_start)
}

pub(crate) fn wikidot_crossed_html_pair_lower(lower: &str, opener_start: usize) -> bool {
    let Some(head_end) = lower[opener_start..]
        .find("]]")
        .map(|offset| opener_start + offset + 2)
    else {
        return false;
    };
    let Some(html_close) = lower[head_end..]
        .find("[[/html]]")
        .map(|offset| head_end + offset)
    else {
        return false;
    };
    let before = &lower[..opener_start];
    let host_close = if before.ends_with("[[collapsible]]") {
        "[[/collapsible]]"
    } else if before.ends_with("[[span]]") {
        "[[/span]]"
    } else {
        return false;
    };
    lower[head_end..html_close].starts_with(host_close)
}

pub(crate) fn wikidot_crossed_inline_bare_div_close_in_body(
    source: &str,
    body_start_byte: usize,
    closer_byte: usize,
) -> bool {
    if body_start_byte >= closer_byte {
        return false;
    }
    let Some(body) = source.get(body_start_byte..closer_byte) else {
        return false;
    };
    let lower = body.to_ascii_lowercase();
    let mut search = 0usize;
    while let Some(relative) = lower[search..].find("[[div]]") {
        let opener = search + relative;
        let head_end = opener + "[[div]]".len();
        let mut tail = head_end;
        while lower.as_bytes().get(tail) == Some(&b' ') {
            tail += 1;
        }
        let inline_head = !matches!(lower.as_bytes().get(tail), Some(b'\n' | b'\r'));
        if inline_head {
            let absolute_head_end = body_start_byte + head_end;
            let after = source[absolute_head_end..].to_ascii_lowercase();
            if let Some(div_close) = after.find("[[/div]]")
                && absolute_head_end + div_close > closer_byte
            {
                return true;
            }
        }
        search = head_end;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targeted_block_shape_helpers_cover_invalid_offsets() {
        assert_eq!(find_ascii_case_insensitive("abc", ""), None);
        assert_eq!(find_ascii_case_insensitive("abc", "D"), None);
        assert!(!wikidot_footnote_div_body_literalizes("x", 2));
        assert!(!wikidot_footnote_div_body_literalizes("x", 3));
        assert!(!wikidot_footnote_div_body_literalizes("x\nbody", 0));
        assert!(wikidot_footnote_div_body_literalizes("\n \n[[/div]]", 0));
        assert!(wikidot_footnote_div_body_literalizes(
            "\r\n[[code x]][[/div]]",
            0
        ));
        assert!(!wikidot_crossed_html_pair("[[html]]x", 0));
        assert!(!wikidot_crossed_html_pair("[[html]]x[[/html]]", 0));
        let collapsible = "[[collapsible]][[html]][[/collapsible]][[/html]]";
        let html_pos = collapsible.find("[[html]]").unwrap();
        assert!(wikidot_crossed_html_pair(collapsible, html_pos));
        let span = "[[span]][[html]][[/span]][[/html]]";
        let html_pos = span.find("[[html]]").unwrap();
        assert!(wikidot_crossed_html_pair(span, html_pos));
        let other = "x[[html]][[/span]][[/html]]";
        let html_pos = other.find("[[html]]").unwrap();
        assert!(!wikidot_crossed_html_pair(other, html_pos));
        assert!(!wikidot_crossed_inline_bare_div_close_in_body("x", 1, 0));
        assert!(!wikidot_crossed_inline_bare_div_close_in_body("é", 1, 2));
        assert!(!wikidot_crossed_inline_bare_div_close_in_body("abc", 1, 2));
    }
}
