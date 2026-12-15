/*
 * parsing/wikidot_scan.rs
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

#![allow(dead_code)]

use super::wikidot_block_shapes::find_ascii_case_insensitive;
use super::wikidot_visibility::is_wikidot_void_block_line;

/// Classification of a single trimmed Wikidot source line for lookahead heuristics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WikidotLineKind {
    Empty,
    VoidDivider,
    Heading,
    Blockquote,
    TableRow,
    ListMarker,
    BlockTagOpen,
    BlockTagClose,
    Other,
}

/// Classify a Wikidot source line (trimmed or untrimmed) into a coarse structural kind.
pub(crate) fn classify_wikidot_line(line: &str) -> WikidotLineKind {
    let trimmed = line.trim_matches([' ', '\t', '\r']);
    if trimmed.is_empty() {
        return WikidotLineKind::Empty;
    }
    if is_wikidot_void_block_line(trimmed) {
        return WikidotLineKind::VoidDivider;
    }
    if trimmed.starts_with('+') {
        let pluses = trimmed.bytes().take_while(|&b| b == b'+').count();
        if (1..=6).contains(&pluses)
            && trimmed
                .as_bytes()
                .get(pluses)
                .is_some_and(|b| matches!(b, b' ' | b'\t'))
        {
            return WikidotLineKind::Heading;
        }
    }
    if trimmed.starts_with('>') {
        return WikidotLineKind::Blockquote;
    }
    if trimmed.starts_with("||") {
        return WikidotLineKind::TableRow;
    }
    if trimmed.starts_with("* ") || trimmed.starts_with("# ") || trimmed.starts_with(": ")
    {
        return WikidotLineKind::ListMarker;
    }
    if trimmed.starts_with("[[/") {
        return WikidotLineKind::BlockTagClose;
    }
    if trimmed.starts_with("[[") {
        return WikidotLineKind::BlockTagOpen;
    }
    WikidotLineKind::Other
}

/// UTF-8-safe cursor over a `&str` source buffer for Wikidot lookahead scans.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SourceCursor<'t> {
    source: &'t str,
    pos: usize,
}

impl<'t> SourceCursor<'t> {
    /// Construct a cursor at `pos`, returning `None` if `pos` is out of bounds or mid-codepoint.
    pub(crate) fn new(source: &'t str, pos: usize) -> Option<Self> {
        source.is_char_boundary(pos).then_some(Self { source, pos })
    }

    /// Construct a cursor at the start of `source`.
    pub(crate) fn from_start(source: &'t str) -> Self {
        Self { source, pos: 0 }
    }

    /// Current byte offset in `source`.
    pub(crate) fn pos(&self) -> usize {
        self.pos
    }

    /// Remaining slice from the current offset.
    pub(crate) fn rest(&self) -> &'t str {
        &self.source[self.pos..]
    }

    /// Whether the cursor has reached the end of `source`.
    pub(crate) fn is_eof(&self) -> bool {
        self.pos >= self.source.len()
    }

    /// Advance past horizontal ASCII whitespace (`' '` and `'\t'`).
    pub(crate) fn skip_inline_ws(&mut self) -> usize {
        let rest = self.rest();
        let trimmed = rest.trim_start_matches([' ', '\t']);
        let advanced = rest.len() - trimmed.len();
        self.pos += advanced;
        advanced
    }

    /// Advance past ASCII whitespace including `\r` and `\n`.
    pub(crate) fn skip_ws(&mut self) -> usize {
        let rest = self.rest();
        let trimmed = rest.trim_start_matches([' ', '\t', '\r', '\n']);
        let advanced = rest.len() - trimmed.len();
        self.pos += advanced;
        advanced
    }

    /// Consume a single `\r\n` or `\n` if present at the cursor.
    pub(crate) fn strip_newline(&mut self) -> bool {
        let rest = self.rest();
        if rest.starts_with("\r\n") {
            self.pos += 2;
            true
        } else if rest.starts_with('\n') {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    /// Read the next line (without trailing `\r`/`\n`) and advance past its line ending.
    pub(crate) fn next_line(&mut self) -> Option<&'t str> {
        if self.is_eof() {
            return None;
        }
        let rest = self.rest();
        if let Some(nl) = rest.find('\n') {
            let line = rest[..nl].strip_suffix('\r').unwrap_or(&rest[..nl]);
            self.pos += nl + 1;
            Some(line)
        } else {
            self.pos = self.source.len();
            Some(rest.strip_suffix('\r').unwrap_or(rest))
        }
    }

    /// Case-insensitive ASCII prefix check at the current position.
    pub(crate) fn starts_with_ci(&self, needle: &str) -> bool {
        self.rest()
            .get(..needle.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(needle))
    }

    /// Check whether the cursor is at `[[<tag>` followed by whitespace or `]]`.
    pub(crate) fn starts_with_tag_open(&self, tag: &str) -> bool {
        let rest = self.rest();
        let Some(prefix) = rest.get(..2) else {
            return false;
        };
        if prefix != "[[" {
            return false;
        }
        let after_open = &rest[2..];
        let Some(head) = after_open.get(..tag.len()) else {
            return false;
        };
        if !head.eq_ignore_ascii_case(tag) {
            return false;
        }
        let tail = &after_open[tag.len()..];
        tail.starts_with("]]")
            || tail
                .as_bytes()
                .first()
                .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
    }

    /// Check whether the cursor is at `[[/<tag>]]` (case-insensitive).
    pub(crate) fn starts_with_tag_close(&self, tag: &str) -> bool {
        let rest = self.rest();
        let needed = 3 + tag.len() + 2;
        let Some(slice) = rest.get(..needed) else {
            return false;
        };
        slice.starts_with("[[/")
            && slice.as_bytes()[3..3 + tag.len()].eq_ignore_ascii_case(tag.as_bytes())
            && slice.ends_with("]]")
    }

    /// Case-insensitive ASCII search within `self.rest()`, returning an offset relative to `self.pos`.
    pub(crate) fn find_ci(&self, needle: &str) -> Option<usize> {
        find_ascii_case_insensitive(self.rest(), needle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_prefixes_can_end_inside_multibyte_characters() {
        let cursor = SourceCursor::new("[[/ab漢]]", 0).unwrap();
        assert!(!cursor.starts_with_tag_close("div"));
        let cursor = SourceCursor::new("[[漢字]]", 0).unwrap();
        assert!(!cursor.starts_with_ci("[[li]]"));
        assert!(
            SourceCursor::new("[[Li]]", 0)
                .unwrap()
                .starts_with_ci("[[li]]")
        );
    }

    #[test]
    fn cursor_rejects_mid_utf8_boundary_and_handles_multibyte_lines() {
        let src = "あいう\n[[DIV class=\"x\"]]\n[[/div]]";
        assert!(SourceCursor::new(src, 1).is_none());
        let mut cursor = SourceCursor::new(src, 0).expect("valid start");
        assert_eq!(cursor.next_line(), Some("あいう"));
        assert!(cursor.starts_with_tag_open("div"));
        assert!(!cursor.starts_with_tag_open("di"));
        assert_eq!(cursor.next_line(), Some("[[DIV class=\"x\"]]"));
        assert!(cursor.starts_with_tag_close("div"));
        assert_eq!(cursor.next_line(), Some("[[/div]]"));
        assert!(cursor.is_eof());
        assert_eq!(cursor.next_line(), None);
    }

    #[test]
    fn classifies_wikidot_lines() {
        assert_eq!(classify_wikidot_line("   "), WikidotLineKind::Empty);
        assert_eq!(classify_wikidot_line("----"), WikidotLineKind::VoidDivider);
        assert_eq!(classify_wikidot_line("~~~~<"), WikidotLineKind::VoidDivider);
        assert_eq!(
            classify_wikidot_line("[[toc]]"),
            WikidotLineKind::VoidDivider
        );
        assert_eq!(
            classify_wikidot_line("++ Heading"),
            WikidotLineKind::Heading
        );
        assert_eq!(
            classify_wikidot_line("> quote"),
            WikidotLineKind::Blockquote
        );
        assert_eq!(
            classify_wikidot_line("|| cell ||"),
            WikidotLineKind::TableRow
        );
        assert_eq!(classify_wikidot_line("* item"), WikidotLineKind::ListMarker);
        assert_eq!(
            classify_wikidot_line("[[div]]"),
            WikidotLineKind::BlockTagOpen
        );
        assert_eq!(
            classify_wikidot_line("[[/div]]"),
            WikidotLineKind::BlockTagClose
        );
        assert_eq!(classify_wikidot_line("plain text"), WikidotLineKind::Other);
    }
}
