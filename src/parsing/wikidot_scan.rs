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

use std::collections::HashMap;
use std::ops::Range;

const MAX_TABLE_SCAN_DEPTH: usize = 64;

#[inline]
fn is_pcre_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | b'\x0c' | b'\x0b')
}

fn table_opener_preceded_by_pipe_row(src: &str, pos: usize) -> bool {
    let line_start = src[..pos].rfind('\n').map_or(0, |idx| idx + 1);
    let mut prefix = src[line_start..pos].trim_start_matches([' ', '\t']);
    while let Some(after) = prefix.strip_prefix('>') {
        prefix = after.trim_start_matches([' ', '\t']);
    }
    if !prefix.starts_with("||") {
        return false;
    }
    let line_end = src[pos..].find('\n').map_or(src.len(), |idx| pos + idx);
    find_ascii_case_insensitive(&src[pos..line_end], "[[/table]]").is_none()
}

fn line_quote_depth_at(bytes: &[u8], pos: usize) -> usize {
    let mut line_start = pos;
    while line_start > 0 && bytes[line_start - 1] != b'\n' {
        line_start -= 1;
    }
    let mut i = line_start;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    let mut depth = 0usize;
    while i < bytes.len() && bytes[i] == b'>' {
        depth += 1;
        i += 1;
    }
    depth
}

fn skip_table_ws(bytes: &[u8], mut pos: usize, quote_depth: usize) -> Option<usize> {
    loop {
        let start = pos;
        while pos < bytes.len() {
            if bytes[pos] == b'\n' {
                pos += 1;
                if quote_depth > 0 {
                    while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t') {
                        pos += 1;
                    }
                    let mut q = 0usize;
                    while q < quote_depth && pos < bytes.len() && bytes[pos] == b'>' {
                        q += 1;
                        pos += 1;
                    }
                    if q < quote_depth {
                        return None;
                    }
                }
            } else if is_pcre_space(bytes[pos]) {
                pos += 1;
            } else {
                break;
            }
        }
        // Skip Wikidot comments `[!-- ... --]` in structural gaps.
        if bytes.get(pos..pos + 4) == Some(b"[!--".as_slice()) {
            let mut c = pos + 4;
            let mut closed = false;
            while c + 3 <= bytes.len() {
                if bytes.get(c..c + 3) == Some(b"--]".as_slice()) {
                    pos = c + 3;
                    closed = true;
                    break;
                }
                c += 1;
            }
            if !closed {
                return None;
            }
        }
        if pos == start {
            return Some(pos);
        }
    }
}

#[inline]
fn starts_with_ascii_ci(bytes: &[u8], pos: usize, needle: &[u8]) -> bool {
    bytes
        .get(pos..pos + needle.len())
        .is_some_and(|slice| slice.eq_ignore_ascii_case(needle))
}

fn match_tag_open_no_rbracket(bytes: &[u8], pos: usize, tag: &[u8]) -> Option<usize> {
    if !starts_with_ascii_ci(bytes, pos, b"[[")
        || !starts_with_ascii_ci(bytes, pos + 2, tag)
    {
        return None;
    }
    let after = pos + 2 + tag.len();
    if bytes.get(after..after + 2) == Some(b"]]".as_slice()) {
        return Some(after + 2);
    }
    if bytes.get(after).is_some_and(|&b| is_pcre_space(b)) {
        let mut i = after + 1;
        while i < bytes.len() && bytes[i] != b']' {
            i += 1;
        }
        if bytes.get(i..i + 2) == Some(b"]]".as_slice()) {
            return Some(i + 2);
        }
    }
    None
}

fn match_cell_open_no_rbracket(bytes: &[u8], pos: usize) -> Option<usize> {
    match_tag_open_no_rbracket(bytes, pos, b"hcell")
        .or_else(|| match_tag_open_no_rbracket(bytes, pos, b"cell"))
}

fn match_cell_close_tag(bytes: &[u8], pos: usize) -> Option<(usize, bool)> {
    if starts_with_ascii_ci(bytes, pos, b"[[/hcell]]") {
        let is_lower = &bytes[pos + 3..pos + 8] == b"hcell";
        Some((pos + 10, is_lower))
    } else if starts_with_ascii_ci(bytes, pos, b"[[/cell]]") {
        Some((pos + 9, false))
    } else {
        None
    }
}

fn match_row_and_cell_open(
    bytes: &[u8],
    mut pos: usize,
    quote_depth: usize,
) -> Option<usize> {
    pos = skip_table_ws(bytes, pos, quote_depth)?;
    pos = match_tag_open_no_rbracket(bytes, pos, b"row")?;
    pos = skip_table_ws(bytes, pos, quote_depth)?;
    match_cell_open_no_rbracket(bytes, pos)
}

/// Anchored match for the REFCORR358 advanced-table opener:
/// `[[table(\s.*?)?]]\s*[[row(?:\s[^\]]*)?]]\s*[[h?cell(?:\s[^\]]*)?]]`
/// Returns `(head_close, body_start)` where `head_close` is the byte offset of
/// the `]]` closing the table head and `body_start` is right after `[[h?cell...]]`.
pub(crate) fn match_table_open(src: &str, p: usize) -> Option<(usize, usize)> {
    let bytes = src.as_bytes();
    if !starts_with_ascii_ci(bytes, p, b"[[table") {
        return None;
    }
    let quote_depth = line_quote_depth_at(bytes, p);
    let after = p + 7;
    if bytes.get(after..after + 2) == Some(b"]]".as_slice()) {
        let body_start = match_row_and_cell_open(bytes, after + 2, quote_depth)?;
        return Some((after, body_start));
    }
    if bytes.get(after).is_some_and(|&b| is_pcre_space(b)) {
        let mut search = after + 1;
        while let Some(rel) = src[search..].find("]]") {
            let cand = search + rel;
            if let Some(body_start) =
                match_row_and_cell_open(bytes, cand + 2, quote_depth)
            {
                return Some((cand, body_start));
            }
            search = cand + 1;
        }
    }
    None
}

/// Anchored match for the REFCORR358 advanced-table closer:
/// `[[/h?cell]]\s*[[/row]]\s*[[/table]]`
pub(crate) fn match_table_close(src: &str, pos: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    let quote_depth = line_quote_depth_at(bytes, pos);
    let (mut cur, _) = match_cell_close_tag(bytes, pos)?;
    cur = skip_table_ws(bytes, cur, quote_depth)?;
    if !starts_with_ascii_ci(bytes, cur, b"[[/row]]") {
        return None;
    }
    cur = skip_table_ws(bytes, cur + 8, quote_depth)?;
    if !starts_with_ascii_ci(bytes, cur, b"[[/table]]") {
        return None;
    }
    let end = cur + 10;
    let line_start = src[..pos].rfind('\n').map_or(0, |at| at + 1);
    let list_item = src[line_start..pos]
        .trim_start_matches([' ', '\t'])
        .strip_prefix(['*', '#'])
        .is_some_and(|body| body.starts_with([' ', '\t']));
    (!list_item || !src[pos..end].contains('\n')).then_some(end)
}

/// Whether the table close candidate at `close_start..close_end` is poisoned
/// by a definition-list line inside an explicit list item in
/// `src[body_start..close_start]` (REFCORR359): in the PHP pipeline the
/// Deflist rule runs after the List rule, so a deflist line that ends an
/// explicit list item has its logical line extended by the line feeds the
/// List rule consumes at the list close, and the deflist's closing tokens
/// land inside the `[[/h?cell]]\s*[[/row]]\s*[[/table]]` sequence, breaking
/// the whitespace-only adjacency the Tableadv close pattern requires.
fn table_close_poisoned(
    src: &str,
    body_start: usize,
    close_start: usize,
    close_end: usize,
) -> bool {
    TablePoisonIndex::new(src, body_start).poisoned(close_start, close_end)
}

/// One `[[/li]]` whose deflist landing was computed by a
/// [`TablePoisonIndex`] walk. The landing poisons a candidate close only
/// for query bounds in `[live_lo, live_hi)`: the item state the original
/// per-candidate rescan derives at a `[[/li]]` is the head end of the most
/// recent `[[li` open whose own `]]` ends at or before the bound. Head
/// ends are nondecreasing in walk order (the first `]]` at or after a
/// later search start cannot end earlier), so as the bound grows the
/// governing open only moves later, the deflist content check can only
/// turn false, and the set of poisoning bounds is one interval. Records
/// exist only for `[[/li]]` markers before the largest bound seen, which
/// is why no per-record marker-position check is needed.
struct PoisonRecord {
    landing: usize,
    live_lo: usize,
    live_hi: usize,
}

/// Incremental form of the `table_close_poisoned` marker walk for one body
/// span: the walk advances monotonically as query bounds grow, so repeated
/// candidates over the same span cost one pass over the span instead of a
/// rescan from `body_start` per candidate. Query bounds must be
/// nondecreasing across calls on one index (both candidate walks advance
/// monotonically); records that can no longer poison any later bound are
/// pruned amortized so the per-query record scan stays bounded by the
/// live set instead of growing with the span.
struct TablePoisonIndex<'a> {
    src: &'a str,
    scan: usize,
    list_scored: Vec<bool>,
    /// Head ends of the `[[li` opens since the last `[[/li]]`, in walk
    /// order; `usize::MAX` when no `]]` follows the open anywhere.
    item_opens: Vec<usize>,
    records: Vec<PoisonRecord>,
    /// `records.len()` just after the last prune; the next prune waits
    /// until the vector has more than doubled past it, so each record is
    /// scanned by a prune only logarithmically many times.
    retained: usize,
}

impl<'a> TablePoisonIndex<'a> {
    fn new(src: &'a str, body_start: usize) -> Self {
        TablePoisonIndex {
            src,
            scan: body_start,
            list_scored: Vec::new(),
            item_opens: Vec::new(),
            records: Vec::new(),
            retained: 0,
        }
    }

    fn poisoned(&mut self, close_start: usize, close_end: usize) -> bool {
        self.extend(close_start);
        if self.records.len() > 2 * self.retained + 32 {
            self.records.retain(|record| {
                record.live_hi > close_start && record.landing >= close_start
            });
            self.retained = self.records.len();
        }
        self.records.iter().any(|record| {
            record.live_lo <= close_start
                && close_start < record.live_hi
                && close_start <= record.landing
                && record.landing < close_end
        })
    }

    fn extend(&mut self, close_start: usize) {
        let bytes = self.src.as_bytes();
        while self.scan < close_start {
            let Some(rel) =
                find_ascii_case_insensitive(&self.src[self.scan..close_start], "[[")
            else {
                break;
            };
            let pos = self.scan + rel;
            if starts_with_ascii_ci(bytes, pos, b"[[/li]]") {
                if let Some(&scored) = self.list_scored.last()
                    && let Some(landing) =
                        deflist_line_extent_end(self.src, pos + 7, scored)
                    && let Some(last_real) = deflist_line_last_real_byte(self.src, pos)
                    && let Some(good) =
                        self.item_opens.iter().rposition(|&end| end <= last_real)
                {
                    let live_lo = self.item_opens.iter().copied().min().unwrap_or(0);
                    let live_hi =
                        self.item_opens.get(good + 1).copied().unwrap_or(usize::MAX);
                    // live_lo < live_hi always holds here: head ends are
                    // nondecreasing in walk order, so live_lo is at most
                    // the governing open's head end, which is at most
                    // last_real, while the next open's head end (live_hi)
                    // is past last_real by the choice of `good`.
                    self.records.push(PoisonRecord {
                        landing,
                        live_lo,
                        live_hi,
                    });
                }
                self.item_opens.clear();
                self.scan = pos + 7;
                continue;
            }
            if starts_with_ascii_ci(bytes, pos, b"[[li")
                && matches!(bytes.get(pos + 4), Some(b']' | b' ' | b'\t'))
            {
                let open_end = self.src[pos + 4..]
                    .find("]]")
                    .map_or(usize::MAX, |rel| pos + 4 + rel + 2);
                self.item_opens.push(open_end);
                self.scan = pos + 4;
                continue;
            }
            if starts_with_ascii_ci(bytes, pos, b"[[ul_]]")
                || starts_with_ascii_ci(bytes, pos, b"[[ol_]]")
            {
                self.list_scored.push(true);
                self.scan = pos + 7;
                continue;
            }
            if starts_with_ascii_ci(bytes, pos, b"[[ul]]")
                || starts_with_ascii_ci(bytes, pos, b"[[ol]]")
            {
                self.list_scored.push(false);
                self.scan = pos + 6;
                continue;
            }
            if starts_with_ascii_ci(bytes, pos, b"[[/ul]]")
                || starts_with_ascii_ci(bytes, pos, b"[[/ol]]")
            {
                self.list_scored.pop();
                self.scan = pos + 7;
                continue;
            }
            self.scan = pos + 2;
        }
    }
}

/// The bound-independent part of `deflist_item_line`: if the line ending at
/// the `[[/li]]` at `li_close` has the definition-list line shape, the
/// greatest byte offset before the line start that holds real content (not
/// a blockquote marker, space, tab, or line feed). The original check with
/// item head end `end` then holds exactly when `end` is at most this value
/// (which also implies `end` precedes the line start).
fn deflist_line_last_real_byte(src: &str, li_close: usize) -> Option<usize> {
    let line_start = src[..li_close].rfind('\n').map_or(0, |idx| idx + 1);
    let mut rest = src[line_start..li_close].trim_start_matches([' ', '\t']);
    while let Some(stripped) = rest.strip_prefix('>') {
        rest = stripped.trim_start_matches([' ', '\t']);
    }
    if !rest.starts_with(": ") {
        return None;
    }
    src[..line_start]
        .bytes()
        .rposition(|b| !matches!(b, b'>' | b' ' | b'\t' | b'\n' | b'\r'))
}

/// Whether the line ending at the `[[/li]]` at `li_close` is a
/// definition-list line (optional blockquote markers, then `: `) inside the
/// explicit list item opened at `item_open_end`, with real content on an
/// earlier line of the item (a deflist line that is the item's first
/// content line never becomes a deflist in the PHP pipeline).
fn deflist_item_line(src: &str, item_open_end: usize, li_close: usize) -> bool {
    let line_start = src[..li_close].rfind('\n').map_or(0, |idx| idx + 1);
    if line_start <= item_open_end {
        return false;
    }
    let mut rest = src[line_start..li_close].trim_start_matches([' ', '\t']);
    while let Some(stripped) = rest.strip_prefix('>') {
        rest = stripped.trim_start_matches([' ', '\t']);
    }
    if !rest.starts_with(": ") {
        return false;
    }
    src[item_open_end..line_start]
        .bytes()
        .any(|b| !matches!(b, b'>' | b' ' | b'\t' | b'\n' | b'\r'))
}

/// The byte offset of the line feed that ends the logical line of a deflist
/// line whose item closes at `from`, following the PHP List rule's line
/// feed consumption at the list close: an unscored list consumes exactly
/// one line feed after `[[/ul]]`/`[[/ol]]`, a scored list (`[[ul_]]` /
/// `[[ol_]]`) consumes the whole run. Comment lines are transparent.
/// Returns `None` when no list close follows the item close.
fn deflist_line_extent_end(src: &str, from: usize, scored: bool) -> Option<usize> {
    let bytes = src.as_bytes();
    let mut pos = from;
    loop {
        while matches!(bytes.get(pos), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            pos += 1;
        }
        match table_comment_line_end(src, pos) {
            Some(end) => pos = end,
            None => break,
        }
    }
    if starts_with_ascii_ci(bytes, pos, b"[[/ul]]")
        || starts_with_ascii_ci(bytes, pos, b"[[/ol]]")
    {
        pos += 7;
    } else {
        return None;
    }
    loop {
        if let Some(end) = table_comment_line_end(src, pos) {
            pos = end;
            continue;
        }
        if bytes.get(pos) == Some(&b'\n') {
            pos += 1;
        } else if src[pos..].starts_with("\r\n") {
            pos += 2;
        } else {
            break;
        }
        if !scored {
            break;
        }
    }
    loop {
        if pos >= src.len() {
            return Some(src.len());
        }
        if let Some(end) = table_comment_line_end(src, pos) {
            pos = end;
            continue;
        }
        if bytes[pos] == b'\n' {
            return Some(pos);
        }
        pos += 1;
    }
}

/// If a `[!-- ... --]` comment starts at the beginning of the line at
/// `pos`, the offset just past the comment and one following line feed
/// (the PHP Comment rule consumes the comment together with one adjacent
/// line feed, so a comment line leaves no line boundary behind).
fn table_comment_line_end(src: &str, pos: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    if pos > 0 && bytes[pos - 1] != b'\n' {
        return None;
    }
    if !starts_with_ascii_ci(bytes, pos, b"[!--") {
        return None;
    }
    let rel = find_ascii_case_insensitive(&src[pos + 4..], "--]")?;
    let mut end = pos + 4 + rel + 3;
    if src[end..].starts_with("\r\n") {
        end += 2;
    } else if src[end..].starts_with('\n') {
        end += 1;
    }
    Some(end)
}

/// The line-feed offset at which a definition-list line inside an item of
/// the explicit list spanning `src[list_start..list_end]` ends, when that
/// line reaches the list's own close (REFCORR359): in the PHP pipeline the
/// Deflist rule appends a blank line at that point, so the text after it
/// starts a new paragraph run even though no blank line exists in the
/// source. Returns `None` when no item deflist line reaches the list close.
pub(crate) fn wikidot_deflist_landing_after_list(
    src: &str,
    list_start: usize,
    list_end: usize,
) -> Option<usize> {
    let bytes = src.as_bytes();
    find_ascii_case_insensitive(&src[list_start..list_end], "[[/li]]")?;
    let mut list_scored: Vec<bool> = Vec::new();
    let mut item_open_end: Option<usize> = None;
    let mut landing = None;
    let mut scan = list_start;
    while scan < list_end {
        let Some(rel) = find_ascii_case_insensitive(&src[scan..list_end], "[[") else {
            break;
        };
        let pos = scan + rel;
        if starts_with_ascii_ci(bytes, pos, b"[[/li]]") {
            if list_scored.len() == 1
                && let Some(open_end) = item_open_end
                && let Some(&scored) = list_scored.last()
                && deflist_item_line(src, open_end, pos)
                && let Some(end) = deflist_line_extent_end(src, pos + 7, scored)
            {
                landing = Some(end);
            }
            item_open_end = None;
            scan = pos + 7;
            continue;
        }
        if starts_with_ascii_ci(bytes, pos, b"[[li")
            && matches!(bytes.get(pos + 4), Some(b']' | b' ' | b'\t'))
        {
            item_open_end = src[pos + 4..list_end]
                .find("]]")
                .map(|rel| pos + 4 + rel + 2)
                .or(item_open_end);
            scan = pos + 4;
            continue;
        }
        if starts_with_ascii_ci(bytes, pos, b"[[ul_]]")
            || starts_with_ascii_ci(bytes, pos, b"[[ol_]]")
        {
            list_scored.push(true);
            scan = pos + 7;
            continue;
        }
        if starts_with_ascii_ci(bytes, pos, b"[[ul]]")
            || starts_with_ascii_ci(bytes, pos, b"[[ol]]")
        {
            list_scored.push(false);
            scan = pos + 6;
            continue;
        }
        if starts_with_ascii_ci(bytes, pos, b"[[/ul]]")
            || starts_with_ascii_ci(bytes, pos, b"[[/ol]]")
        {
            list_scored.pop();
            scan = pos + 7;
            continue;
        }
        scan = pos + 2;
    }
    landing
}

/// One complete outermost or nested `[[table]]...[[/table]]` match produced by
/// the REFCORR358 memoized paired scanner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PairedTableMatch {
    /// Byte offset of `[[table`.
    pub start: usize,
    /// Byte offset right after `[[table` (`start + 7`).
    pub head_start: usize,
    /// Byte offset of the `]]` closing the table head.
    pub head_close: usize,
    /// Byte offset right after `[[table...]]\s*[[row...]]\s*[[h?cell...]]`.
    pub body_start: usize,
    /// Byte offset of the matched `[[/h?cell]]\s*[[/row]]\s*[[/table]]`.
    pub close_start: usize,
    /// Byte offset right after `[[/table]]`.
    pub end: usize,
}

/// Memoization tables for `scan_table_block` / `scan_paired_tables`.
#[derive(Debug, Default)]
pub(crate) struct TableScanMemo {
    blocks: HashMap<usize, Option<PairedTableMatch>>,
    bodies: HashMap<usize, Option<(usize, usize)>>,
}

/// Memoized paired scan for one `[[table]]...[[/table]]` starting at byte `p`
/// in `src` (REFCORR355 / REFCORR358 `WikidotRecursiveScanner::scanBlock`).
pub(crate) fn scan_table_block(
    src: &str,
    p: usize,
    memo: &mut TableScanMemo,
) -> Option<PairedTableMatch> {
    scan_table_block_depth(src, p, memo, 0)
}

fn scan_table_block_depth(
    src: &str,
    p: usize,
    memo: &mut TableScanMemo,
    depth: usize,
) -> Option<PairedTableMatch> {
    if depth > MAX_TABLE_SCAN_DEPTH || table_opener_preceded_by_pipe_row(src, p) {
        return None;
    }
    if let Some(&cached) = memo.blocks.get(&p) {
        return cached;
    }
    let Some((head_close, body_start)) = match_table_open(src, p) else {
        memo.blocks.insert(p, None);
        return None;
    };
    if find_ascii_case_insensitive(&src[body_start..], "[[/table]]").is_none() {
        memo.blocks.insert(p, None);
        return None;
    }
    let Some((close_start, end)) = scan_table_body_depth(src, body_start, memo, depth)
    else {
        memo.blocks.insert(p, None);
        return None;
    };
    let matched = PairedTableMatch {
        start: p,
        head_start: p + 7,
        head_close,
        body_start,
        close_start,
        end,
    };
    memo.blocks.insert(p, Some(matched));
    Some(matched)
}

fn scan_table_body_depth(
    src: &str,
    start_pos: usize,
    memo: &mut TableScanMemo,
    depth: usize,
) -> Option<(usize, usize)> {
    if start_pos >= src.len() || depth > MAX_TABLE_SCAN_DEPTH {
        return None;
    }
    let bytes = src.as_bytes();
    let mut poison = TablePoisonIndex::new(src, start_pos);
    let mut visited = Vec::new();
    let mut pos = start_pos;
    let result = loop {
        if let Some(&cached) = memo.bodies.get(&pos) {
            break cached;
        }
        if let Some(close_end) = match_table_close(src, pos)
            && !poison.poisoned(pos, close_end)
        {
            memo.bodies.insert(pos, Some((pos, close_end)));
            break Some((pos, close_end));
        }
        visited.push(pos);
        if starts_with_ascii_ci(bytes, pos, b"[[table")
            && let Some(sub) = scan_table_block_depth(src, pos, memo, depth + 1)
            && let Some(rest) = scan_table_body_depth(src, sub.end, memo, depth + 1)
        {
            break Some(rest);
        }
        let step = src[pos..].chars().next().map_or(1, char::len_utf8);
        match src[pos + step..].find("[[") {
            Some(rel) => pos = pos + step + rel,
            None => break None,
        }
    };
    for v in visited {
        memo.bodies.insert(v, result);
    }
    result
}

/// Scan `src[range]` left-to-right for all outermost matched `[[table]]...[[/table]]`
/// spans, returning absolute byte offsets into `src`.
pub(crate) fn scan_paired_tables(
    src: &str,
    range: Range<usize>,
) -> Vec<PairedTableMatch> {
    let slice = &src[range.start..range.end];
    let mut memo = TableScanMemo::default();
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < slice.len() {
        let Some(rel) = find_ascii_case_insensitive(&slice[pos..], "[[table") else {
            break;
        };
        let cand = pos + rel;
        if let Some(mut m) = scan_table_block(slice, cand, &mut memo) {
            pos = m.end;
            m.start += range.start;
            m.head_start += range.start;
            m.head_close += range.start;
            m.body_start += range.start;
            m.close_start += range.start;
            m.end += range.start;
            out.push(m);
        } else {
            pos = cand + 1;
        }
    }
    out
}

/// One matched `[[row]]...[[/row]]` span from the REFCORR358 row pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PairedRowMatch {
    pub start: usize,
    pub head_end: usize,
    pub inner_start: usize,
    pub inner_end: usize,
    pub close_start: usize,
    pub close_end: usize,
    pub match_end: usize,
}

/// One matched `[[h?cell]]...[[/h?cell]]` span from the REFCORR358 cell pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PairedCellMatch {
    pub start: usize,
    pub head_end: usize,
    pub body_start: usize,
    pub body_end: usize,
    pub close_start: usize,
    pub close_end: usize,
    pub match_end: usize,
    pub is_header: bool,
}

fn nested_table_at(nested: &[PairedTableMatch], pos: usize) -> Option<usize> {
    let idx = nested.partition_point(|nt| nt.end <= pos);
    nested
        .get(idx)
        .filter(|nt| nt.start <= pos && pos < nt.end)
        .map(|nt| nt.end)
}

fn opaque_range_at(opaque: &[(usize, usize)], pos: usize) -> Option<usize> {
    let idx = opaque.partition_point(|(start, _)| *start <= pos);
    if idx == 0 {
        return None;
    }
    let (_, end) = opaque[idx - 1];
    (pos < end).then_some(end)
}

pub(crate) fn table_span_skip_end(
    nested: &[PairedTableMatch],
    opaque: &[(usize, usize)],
    pos: usize,
) -> Option<usize> {
    match (nested_table_at(nested, pos), opaque_range_at(opaque, pos)) {
        (Some(nested_end), Some(opaque_end)) => Some(nested_end.max(opaque_end)),
        (Some(nested_end), None) => Some(nested_end),
        (None, Some(opaque_end)) => Some(opaque_end),
        (None, None) => None,
    }
}

/// Scan `src[range]` for REFCORR358 `ROW` matches, treating `nested` table spans
/// and `opaque` byte ranges as atomic tokens.
/// One structural `[[/h?cell]]\s*[[/row]]` close pair in a scanned range,
/// precomputed once per quote depth so each row attempt answers its close
/// search with a `partition_point` instead of rescanning every remaining
/// close candidate. The poison check stays per row attempt because it
/// depends on the row start.
#[derive(Debug, Clone, Copy)]
struct RowClosePair {
    cand: usize,
    after_cell_close: usize,
    after_ws: usize,
    close_end: usize,
    match_end: usize,
}

fn row_close_pairs(
    src: &str,
    range: &Range<usize>,
    nested: &[PairedTableMatch],
    opaque: &[(usize, usize)],
    quote_depth: usize,
) -> Vec<RowClosePair> {
    let bytes = src.as_bytes();
    let end = range.end;
    let mut out = Vec::new();
    let mut scan = range.start;
    while scan < end {
        let Some(rel) = src[scan..end].find("[[/") else {
            break;
        };
        crate::work::record_work(1);
        let cand = scan + rel;
        if table_span_skip_end(nested, opaque, cand).is_none()
            && let Some((after_cell_close, _)) = match_cell_close_tag(bytes, cand)
            && after_cell_close <= end
            && let Some(after_ws) = skip_table_ws(bytes, after_cell_close, quote_depth)
            && after_ws + 8 <= end
            && table_span_skip_end(nested, opaque, after_ws).is_none()
            && starts_with_ascii_ci(bytes, after_ws, b"[[/row]]")
        {
            let close_end = after_ws + 8;
            let match_end = if close_end < end && bytes[close_end] == b'\n' {
                close_end + 1
            } else {
                close_end
            };
            out.push(RowClosePair {
                cand,
                after_cell_close,
                after_ws,
                close_end,
                match_end,
            });
        }
        scan = cand + 3;
    }
    out
}

pub(crate) fn scan_table_rows(
    src: &str,
    range: Range<usize>,
    nested: &[PairedTableMatch],
    opaque: &[(usize, usize)],
) -> Vec<PairedRowMatch> {
    let bytes = src.as_bytes();
    let end = range.end;
    let mut out = Vec::new();
    // Close pairs depend on the row line's quote depth through
    // `skip_table_ws`; cache a few depths and rebuild past the cap rather
    // than letting an adversarial depth spread force unbounded tables.
    let mut pair_cache: Vec<(usize, Vec<RowClosePair>)> = Vec::new();
    let mut pos = range.start;
    while pos < end {
        if let Some(skip_end) = table_span_skip_end(nested, opaque, pos) {
            pos = skip_end.min(end);
            continue;
        }
        let Some(rel) = find_ascii_case_insensitive(&src[pos..end], "[[row") else {
            break;
        };
        let row_start = pos + rel;
        if let Some(skip_end) = table_span_skip_end(nested, opaque, row_start) {
            pos = skip_end.min(end);
            continue;
        }
        let Some(head_end) = match_tag_open_no_rbracket(bytes, row_start, b"row") else {
            pos = row_start + 5;
            continue;
        };
        if head_end > end {
            break;
        }
        let quote_depth = line_quote_depth_at(bytes, row_start);
        let Some(inner_start) = skip_table_ws(bytes, head_end, quote_depth) else {
            pos = row_start + 5;
            continue;
        };
        let inner_start = inner_start.min(end);
        let Some(first_cell_head_end) = match_cell_open_no_rbracket(bytes, inner_start)
        else {
            pos = row_start + 5;
            continue;
        };
        if first_cell_head_end > end {
            break;
        }
        // Find the earliest `[[/h?cell]]\s*[[/row]]` outside nested tables
        // from the precomputed pairs for this quote depth; only the poison
        // check remains per candidate, in the same order the rescan
        // visited them.
        let uncached;
        let pairs: &[RowClosePair] = if let Some(index) = pair_cache
            .iter()
            .position(|(depth, _)| *depth == quote_depth)
        {
            &pair_cache[index].1
        } else if pair_cache.len() < 8 {
            pair_cache.push((
                quote_depth,
                row_close_pairs(src, &range, nested, opaque, quote_depth),
            ));
            &pair_cache.last().expect("just pushed").1
        } else {
            uncached = row_close_pairs(src, &range, nested, opaque, quote_depth);
            &uncached
        };
        let mut poison = TablePoisonIndex::new(src, row_start);
        let first = pairs.partition_point(|pair| pair.cand < first_cell_head_end);
        let mut found = None;
        for pair in &pairs[first..] {
            crate::work::record_work(1);
            // REFCORR359: a deflist line inside the row whose extent lands
            // between this cell close and the row close breaks the pair the
            // same way it breaks a table close; the row walk continues to a
            // later cell/row close pair.
            if !poison.poisoned(pair.after_cell_close, pair.close_end) {
                found = Some(PairedRowMatch {
                    start: row_start,
                    head_end,
                    inner_start,
                    inner_end: pair.after_ws,
                    close_start: pair.after_ws,
                    close_end: pair.close_end,
                    match_end: pair.match_end,
                });
                break;
            }
        }
        if let Some(row) = found {
            pos = row.match_end;
            out.push(row);
        } else {
            pos = row_start + 5;
        }
    }
    out
}

/// One usable `[[/h?cell]]` close in a scanned range, precomputed once so
/// each cell attempt answers its close search with a `partition_point`
/// instead of rescanning the remaining range for the next close.
#[derive(Debug, Clone, Copy)]
struct CellClose {
    cand: usize,
    close_end: usize,
    is_header: bool,
}

fn cell_closes(
    src: &str,
    range: &Range<usize>,
    nested: &[PairedTableMatch],
    opaque: &[(usize, usize)],
) -> Vec<CellClose> {
    let bytes = src.as_bytes();
    let end = range.end;
    let mut out = Vec::new();
    let mut scan = range.start;
    while scan < end {
        let Some(rel) = src[scan..end].find("[[/") else {
            break;
        };
        crate::work::record_work(1);
        let cand = scan + rel;
        if table_span_skip_end(nested, opaque, cand).is_none()
            && let Some((close_end, is_header)) = match_cell_close_tag(bytes, cand)
            && close_end <= end
        {
            out.push(CellClose {
                cand,
                close_end,
                is_header,
            });
        }
        scan = cand + 3;
    }
    out
}

/// Scan `src[range]` for REFCORR358 `CELL` matches, treating `nested` table spans
/// and `opaque` byte ranges as atomic tokens.
pub(crate) fn scan_table_cells(
    src: &str,
    range: Range<usize>,
    nested: &[PairedTableMatch],
    opaque: &[(usize, usize)],
) -> Vec<PairedCellMatch> {
    let bytes = src.as_bytes();
    let end = range.end;
    let closes = cell_closes(src, &range, nested, opaque);
    let mut out = Vec::new();
    let mut pos = range.start;
    while pos < end {
        if let Some(skip_end) = table_span_skip_end(nested, opaque, pos) {
            pos = skip_end.min(end);
            continue;
        }
        let Some(rel) = src[pos..end].find("[[") else {
            break;
        };
        let cell_start = pos + rel;
        if let Some(skip_end) = table_span_skip_end(nested, opaque, cell_start) {
            pos = skip_end.min(end);
            continue;
        }
        let Some(head_end) = match_cell_open_no_rbracket(bytes, cell_start) else {
            pos = cell_start + 2;
            continue;
        };
        if head_end > end {
            break;
        }
        let first = closes.partition_point(|close| close.cand < head_end);
        let found = closes.get(first).map(|close| {
            crate::work::record_work(1);
            let match_end = if close.close_end < end && bytes[close.close_end] == b'\n' {
                close.close_end + 1
            } else {
                close.close_end
            };
            PairedCellMatch {
                start: cell_start,
                head_end,
                body_start: head_end,
                body_end: close.cand,
                close_start: close.cand,
                close_end: close.close_end,
                match_end,
                is_header: close.is_header,
            }
        });
        if let Some(cell) = found {
            pos = cell.match_end;
            out.push(cell);
        } else {
            pos = cell_start + 2;
        }
    }
    out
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
        assert_eq!(classify_wikidot_line("+x"), WikidotLineKind::Other);
        assert_eq!(classify_wikidot_line("+++++++ x"), WikidotLineKind::Other);
    }

    #[test]
    fn paired_table_scanner_handles_refcorr355_and_358_shapes() {
        // REFCORR355: trailing gap before [[/table]] rejects the whole table.
        let s = "[[table]][[row]][[cell]]abc[[/cell]][[/row]]end[[/table]]";
        assert!(scan_paired_tables(s, 0..s.len()).is_empty());

        // REFCORR358 bu01: malformed first table absorbs through second table closer.
        let s = "[[table]][[row]][[cell]]a[[/cell]][[/row]]tail[[/table]][[table]][[row]][[cell]]b[[/cell]][[/row]][[/table]]";
        let ms = scan_paired_tables(s, 0..s.len());
        assert_eq!(ms.len(), 1);
        assert_eq!((ms[0].start, ms[0].end), (0, s.len()));
        let rows = scan_table_rows(s, ms[0].head_close + 2..ms[0].end - 10, &[], &[]);
        assert_eq!(rows.len(), 2);

        // REFCORR358 bz10: whitespace-introduced head extends past ]].
        let s = "[[table class=\"first\"]][[row_]][[cell]]z[[/cell]][[/row]][[/table]]\n[[table class=\"second\"]][[row]][[cell]]Y[[/cell]][[/row]][[/table]]";
        let ms = scan_paired_tables(s, 0..s.len());
        assert_eq!(ms.len(), 1);
        assert_eq!((ms[0].start, ms[0].end), (0, s.len()));
        assert!(&s[ms[0].head_start..ms[0].head_close].contains("class=\"first\""));

        // REFCORR358 cc05: bare [[table]] cannot extend past ]], inner table matches.
        let s = "[[table]] [[table class=\"i\"]][[row]][[cell]]A[[/cell]][[/row]][[/table]][[/table]]";
        let ms = scan_paired_tables(s, 0..s.len());
        assert_eq!(ms.len(), 1);
        assert_eq!(ms[0].start, 10);

        // REFCORR358 bv15: inner table demoted when outer tail is invalid.
        let s = "[[table]][[row]][[cell]]a[[table]][[row]][[cell]]0[[/cell]][[/row]][[/table]]z[[/cell]][[/row]]bad[[/table]]";
        let ms = scan_paired_tables(s, 0..s.len());
        assert_eq!(ms.len(), 1);
        assert_eq!(ms[0].start, 0);
        assert_eq!(&s[ms[0].end..], "z[[/cell]][[/row]]bad[[/table]]");
    }
    #[test]
    fn pipe_row_table_opener_stays_out_of_paired_scanner() {
        for source in [
            "||[[table]]\n[[row]][[cell]]x[[/cell]][[/row]][[/table]]",
            "x\n||[[table]]\n[[row]][[cell]]x[[/cell]][[/row]][[/table]]",
            "  > || [[table]]\n[[row]][[cell]]x[[/cell]][[/row]][[/table]]",
        ] {
            assert!(scan_paired_tables(source, 0..source.len()).is_empty());
            let table = source.find("[[table").unwrap();
            let mut memo = TableScanMemo::default();
            assert!(scan_table_block(source, table, &mut memo).is_none());
        }
        let plain = "> [[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]";
        let mut memo = TableScanMemo::default();
        assert!(
            scan_table_block(plain, plain.find("[[table").unwrap(), &mut memo).is_some()
        );
        let single_line = "|| [[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]] ||";
        let mut memo = TableScanMemo::default();
        assert!(
            scan_table_block(
                single_line,
                single_line.find("[[table").unwrap(),
                &mut memo
            )
            .is_some()
        );
    }

    #[test]
    fn table_scanners_skip_opaque_ranges() {
        let src = "[[cell]]a[[/cell]][[cell]]b[[/cell]]";
        let first_open = 0;
        let first_close = src.find("[[/cell]]").unwrap();
        let second_open = src.rfind("[[cell]]").unwrap();
        let second_close = src.rfind("[[/cell]]").unwrap();
        let cells = scan_table_cells(
            src,
            0..src.len(),
            &[],
            &[(first_open, first_open + 8), (first_close, first_close + 9)],
        );
        assert_eq!(cells.len(), 1);
        assert_eq!(cells[0].start, second_open);
        assert_eq!(cells[0].close_start, second_close);
        let candidate_src = "x[[cell]]a[[/cell]]";
        let candidate_open = candidate_src.find("[[cell]]").unwrap();
        assert!(
            scan_table_cells(
                candidate_src,
                0..candidate_src.len(),
                &[],
                &[(candidate_open, candidate_open + 8)],
            )
            .is_empty()
        );
        let scan_start_src = "[[cell]]ab[[/cell]]";
        let scan_start_close = scan_start_src.find("[[/cell]]").unwrap();
        let scan_start_cells = scan_table_cells(
            scan_start_src,
            0..scan_start_src.len(),
            &[],
            &[("[[cell]]".len(), scan_start_close)],
        );
        assert_eq!(scan_start_cells.len(), 1);
        assert_eq!(scan_start_cells[0].close_start, scan_start_close);

        let row_src =
            "[[row]][[cell]]a[[/cell]][[/row]][[row]][[cell]]b[[/cell]][[/row]]";
        let first_row_close = row_src.find("[[/row]]").unwrap();
        let second_row = row_src.rfind("[[row]]").unwrap();
        let second_row_close = row_src.rfind("[[/row]]").unwrap();
        let rows = scan_table_rows(
            row_src,
            0..row_src.len(),
            &[],
            &[(first_row_close, first_row_close + 8)],
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].close_start, second_row_close);
        let rows =
            scan_table_rows(row_src, 0..row_src.len(), &[], &[(0, "[[row]]".len())]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].start, second_row);
        let candidate_row_src = "x[[row]][[cell]]a[[/cell]][[/row]]";
        let candidate_row = candidate_row_src.find("[[row]]").unwrap();
        assert!(
            scan_table_rows(
                candidate_row_src,
                0..candidate_row_src.len(),
                &[],
                &[(candidate_row, candidate_row + "[[row]]".len())],
            )
            .is_empty()
        );
        let scan_start_row_src = "[[row]][[cell]]ab[[/cell]][[/row]]";
        let scan_start_row_cells = "[[row]][[cell]]".len();
        let scan_start_row_rows = scan_table_rows(
            scan_start_row_src,
            0..scan_start_row_src.len(),
            &[],
            &[(scan_start_row_cells, scan_start_row_cells + 1)],
        );
        assert_eq!(scan_start_row_rows.len(), 1);

        let table = "[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]";
        let nested = scan_paired_tables(table, 0..table.len());
        assert_eq!(table_span_skip_end(&nested, &[], 0), Some(table.len()));
        assert_eq!(table_span_skip_end(&[], &[(0, 4)], 0), Some(4));
        assert_eq!(table_span_skip_end(&[], &[(5, 10)], 0), None);
        assert_eq!(table_span_skip_end(&[], &[(5, 10)], 10), None);
        assert_eq!(
            table_span_skip_end(&nested, &[(0, table.len() + 3)], 0),
            Some(table.len() + 3)
        );
        assert_eq!(
            table_span_skip_end(&nested, &[(0, 2)], 0),
            Some(table.len())
        );
        assert_eq!(table_span_skip_end(&[], &[], 0), None);
    }

    #[test]
    fn deflist_item_line_classification() {
        let src = "[[li]]k\n: a : b[[/li]]";
        let open_end = src.find("]]").unwrap() + 2;
        let close = src.find("[[/li]]").unwrap();
        assert!(deflist_item_line(src, open_end, close));
        // Blockquote-prefixed deflist lines count too.
        let src = "[[li]]k\n> : a : b[[/li]]";
        let open_end = src.find("]]").unwrap() + 2;
        let close = src.find("[[/li]]").unwrap();
        assert!(deflist_item_line(src, open_end, close));
        // A deflist line that is the item's first content line does not.
        let src = "[[li]]\n: a : b[[/li]]";
        let open_end = src.find("]]").unwrap() + 2;
        let close = src.find("[[/li]]").unwrap();
        assert!(!deflist_item_line(src, open_end, close));
        // A plain line is not a deflist line.
        let src = "[[li]]k\nzz[[/li]]";
        let open_end = src.find("]]").unwrap() + 2;
        let close = src.find("[[/li]]").unwrap();
        assert!(!deflist_item_line(src, open_end, close));
    }

    #[test]
    fn deflist_extent_consumption_and_landing() {
        // Unscored: one feed after the list close is consumed; the
        // landing is the feed ending the following line.
        let src = "[[/li]]\n[[/ul]]\n[[/cell]]\n[[/row]]";
        let from = src.find("[[/li]]").unwrap() + 7;
        assert_eq!(
            deflist_line_extent_end(src, from, false),
            Some(src.find("[[/row]]").unwrap() - 1),
        );
        // No list close after the item close: no extent.
        let src = "[[/li]] zz";
        assert_eq!(deflist_line_extent_end(src, 7, false), None);
        // A comment line between the item close and the list close is
        // transparent.
        let src = "[[/li]]\n[!--c--]\n[[/ul]]\nzz\n";
        assert_eq!(deflist_line_extent_end(src, 7, false), Some(src.len() - 1),);
        // Scored (the close keeps the unscored spelling, as in the
        // live-backed corpus): a comment line after the first consumed
        // feed is also transparent.
        let src = "[[/li]]\n[[/ul]]\n[!--c--]\n[[/cell]]\n";
        assert_eq!(deflist_line_extent_end(src, 7, true), Some(src.len() - 1),);
        // A comment line in the landing scan is skipped.
        let src = "[[/li]]\n[[/ul]]\n[!--c--]\nzz\n";
        assert_eq!(deflist_line_extent_end(src, 7, false), Some(src.len() - 1),);
        // No trailing feed: the extent lands at the end of input.
        let src = "[[/li]]\n[[/ul]]zz";
        assert_eq!(deflist_line_extent_end(src, 7, false), Some(src.len()),);
        // CRLF feeds are consumed as units.
        let src = "[[/li]]\r\n[[/ul]]\r\nzz\r\n";
        assert_eq!(deflist_line_extent_end(src, 7, false), Some(src.len() - 1),);
    }

    #[test]
    fn table_comment_line_end_shapes() {
        // Mid-line positions are not comment lines.
        assert_eq!(table_comment_line_end("x[!--c--]", 1), None);
        // A line-start non-comment is not a comment line.
        assert_eq!(table_comment_line_end("zz\n[!--c--]", 0), None);
        // Comment plus one following feed.
        assert_eq!(table_comment_line_end("[!--c--]\nzz", 0), Some(9));
        assert_eq!(table_comment_line_end("[!--c--]\r\nzz", 0), Some(10));
        // Comment at the end of input without a feed.
        assert_eq!(table_comment_line_end("[!--c--]", 0), Some(8));
        // An unterminated comment is not a comment line.
        assert_eq!(table_comment_line_end("[!--c", 0), None);
    }

    #[test]
    fn table_close_poisoned_by_deflist_landing() {
        let src = "[[table]]\n[[row]][[cell]]\n[[ul]]\n[[li]]k\n: a : b[[/li]]\n[[/ul]]\n[[/cell]][[/row]]\n[[/table]]";
        let close_start = src.find("[[/cell]]").unwrap();
        let close_end = src.len();
        assert!(table_close_poisoned(src, 0, close_start, close_end));
        // A content line after the list close absorbs the extent.
        let src = "[[table]]\n[[row]][[cell]]\n[[ul]]\n[[li]]k\n: a : b[[/li]]\n[[/ul]]\nzz\n[[/cell]][[/row]]\n[[/table]]";
        let close_start = src.find("[[/cell]]").unwrap();
        assert!(!table_close_poisoned(src, 0, close_start, src.len()));
        // No item close in the body: never poisoned.
        assert!(!table_close_poisoned("[[table]]x[[/table]]", 0, 9, 19));
    }

    #[test]
    fn table_poison_index_open_state_depends_on_bound() {
        // The second item open's first `]]` is the one inside `[[/li]]`
        // itself, so at a bound inside the item close the first open still
        // governs (and its item has real content before the deflist line),
        // while at a bound past the item close the second open governs and
        // its head end already sits past the deflist line start.
        let src =
            "[[ul]]\n[[li]]one\n[[li abc\n: a : b[[/li]]\n[[/ul]]\n[[/cell]][[/row]]\n";
        let item_close = src.find("[[/li]]").unwrap();
        assert!(table_close_poisoned(src, 0, item_close + 3, src.len()));
        assert!(!table_close_poisoned(src, 0, item_close + 7, src.len()));
        // The same answers through one incrementally extended index.
        let mut index = TablePoisonIndex::new(src, 0);
        assert!(index.poisoned(item_close + 3, src.len()));
        assert!(!index.poisoned(item_close + 7, src.len()));
    }

    #[test]
    fn table_poison_index_matches_one_shot_queries() {
        let src = "[[table]]\n[[row]][[cell]]\n[[ul]]\n[[li]]k\n: a : b[[/li]]\n[[/ul]]\n[[/cell]][[/row]]\n[[/table]]";
        let mut index = TablePoisonIndex::new(src, 0);
        let mut bound = 0;
        while bound <= src.len() {
            assert_eq!(
                index.poisoned(bound, src.len()),
                table_close_poisoned(src, 0, bound, src.len()),
                "bound {bound}"
            );
            bound += 7;
        }
        // The landing must also fall before the candidate close end.
        let cell_close = src.find("[[/cell]]").unwrap();
        assert!(table_close_poisoned(src, 0, cell_close, src.len()));
        assert!(!table_close_poisoned(src, 0, cell_close, cell_close + 9));
    }

    #[test]
    fn table_poison_index_records_stay_bounded_over_a_storm() {
        // Each unit's deflist landing poisons its own cell/row candidate,
        // so the walk queries once per unit while records accumulate;
        // pruning must keep the retained set bounded instead of letting
        // the per-query scan grow with the number of units.
        let unit = "[[li]]k\n: a : b[[/li]]\n[[/ul]]\n[[/cell]]\n[[/row]]\n[[ul]]\n";
        let mut src = String::from("[[table]]\n[[row]][[cell]]\n[[ul]]\n");
        for _ in 0..512 {
            src.push_str(unit);
        }
        src.push_str("[[/ul]]\n[[/table]]");
        let mut index = TablePoisonIndex::new(&src, 0);
        let mut queries = 0;
        let mut from = 0;
        while let Some(rel) = src[from..].find("[[/cell]]") {
            let cell_close = from + rel;
            let after_cell_close = cell_close + 9;
            assert!(index.poisoned(after_cell_close, after_cell_close + 9));
            queries += 1;
            from = after_cell_close;
        }
        assert_eq!(queries, 512);
        assert!(
            index.records.len() <= 64,
            "records grew to {}",
            index.records.len()
        );
    }

    #[test]
    fn deflist_landing_after_list_scan() {
        let src = "[[ul]]\n[[li]]k\n: a : b[[/li]]\n[[/ul]][[/cell]][[/row]]\n[[/table]]";
        assert_eq!(
            wikidot_deflist_landing_after_list(src, 0, src.find("[[/ul]]").unwrap() + 7),
            Some(src.find("[[/table]]").unwrap() - 1),
        );
        // A list without a deflist line has no landing.
        let src = "[[ul]]\n[[li]]k[[/li]]\n[[/ul]]\nzz";
        assert_eq!(wikidot_deflist_landing_after_list(src, 0, src.len()), None,);
        // A deflist line in a non-final item does not reach the close.
        let src = "[[ul]]\n[[li]]k\n: a : b[[/li]]\n[[li]]x[[/li]]\n[[/ul]]\nzz";
        assert_eq!(wikidot_deflist_landing_after_list(src, 0, src.len()), None,);
        // A deflist line in the final item does.
        let src = "[[ul]]\n[[li]]x[[/li]]\n[[li]]k\n: a : b[[/li]]\n[[/ul]]\nzz\nww";
        assert_eq!(
            wikidot_deflist_landing_after_list(src, 0, src.len()),
            Some(src.find("ww").unwrap() - 1),
        );
    }
    #[test]
    fn table_row_close_search_stays_bounded_over_failed_rows() {
        // Rows whose cell closes are never followed by a row close: every
        // row attempt used to rescan all remaining close candidates.
        let unit = "[[row]][[cell]]x[[/cell]]\n";
        let src = unit.repeat(512);
        crate::reset_work();
        let rows = scan_table_rows(&src, 0..src.len(), &[], &[]);
        eprintln!("rows storm: len={} work={}", src.len(), crate::work_units());
        assert!(rows.is_empty());
        assert!(
            crate::work_units() <= 4 * src.len() + 1024,
            "work {} for {} bytes",
            crate::work_units(),
            src.len()
        );
    }

    #[test]
    fn table_cell_close_search_stays_bounded_over_unclosed_cells() {
        // No usable cell close anywhere: every cell attempt used to examine
        // every remaining close candidate.
        let src = format!("{}{}", "[[cell]]".repeat(512), "[[/div]]".repeat(512));
        crate::reset_work();
        let cells = scan_table_cells(&src, 0..src.len(), &[], &[]);
        eprintln!(
            "cells storm: len={} work={}",
            src.len(),
            crate::work_units()
        );
        assert!(cells.is_empty());
        assert!(
            crate::work_units() <= 4 * src.len() + 1024,
            "work {} for {} bytes",
            crate::work_units(),
            src.len()
        );
    }

    #[test]
    fn table_row_close_pairs_cache_across_quote_depths() {
        // One row per quote depth past the pair-cache cap, then a repeat of
        // the first depth for the cache-hit path; every row still pairs
        // with its own cell/row close.
        let mut src = String::new();
        for depth in 0..9 {
            src.push_str(&">".repeat(depth));
            if depth > 0 {
                src.push(' ');
            }
            src.push_str("[[row]][[cell]]x[[/cell]][[/row]]\n");
        }
        src.push_str("[[row]][[cell]]y[[/cell]][[/row]]\n");
        let rows = scan_table_rows(&src, 0..src.len(), &[], &[]);
        assert_eq!(rows.len(), 10);
    }

    #[test]
    fn targeted_source_cursor_and_table_scan_bounds() {
        let mut cursor = SourceCursor::from_start(" \t\r\nx");
        assert_eq!(cursor.skip_ws(), 4);
        assert_eq!(cursor.rest(), "x");
        assert_eq!(cursor.skip_ws(), 0);
        let mut cursor = SourceCursor::from_start("");
        assert_eq!(cursor.next_line(), None);
        let mut cursor = SourceCursor::from_start("a\r\nb");
        assert_eq!(cursor.next_line(), Some("a"));
        assert_eq!(cursor.next_line(), Some("b"));
        assert_eq!(cursor.next_line(), None);
        let mut cursor = SourceCursor::from_start("a\r");
        assert_eq!(cursor.next_line(), Some("a"));
        assert!(!SourceCursor::from_start("x").starts_with_tag_open("x"));
        assert!(!SourceCursor::from_start("xx").starts_with_tag_open("x"));
        assert!(!SourceCursor::from_start("[[di").starts_with_tag_open("div"));
        assert!(!SourceCursor::from_start("[[div").starts_with_tag_open("abc"));
        assert!(!SourceCursor::from_start("[[di").starts_with_tag_close("div"));
        assert!(!SourceCursor::from_start("[[div]]").starts_with_tag_close("div"));
        assert_eq!(skip_table_ws(b"\n  >x", 0, 1), Some(4));
        assert_eq!(skip_table_ws(b"\n  x", 0, 1), None);
        assert_eq!(match_table_open("x", 0), None);
        assert_eq!(match_table_open("[[table]]", 0), None);
        assert_eq!(scan_table_rows("[[row x]]", 0..5, &[], &[]), Vec::new());
        assert_eq!(
            scan_table_rows("[[row]][[cell]]", 0..12, &[], &[]),
            Vec::new()
        );
        assert_eq!(scan_table_cells("[[cell]]", 0..5, &[], &[]), Vec::new());
        let mut memo = TableScanMemo::default();
        assert_eq!(scan_table_body_depth("[[table]]", 9, &mut memo, 0), None);
        assert_eq!(scan_table_body_depth("[[table]]a", 9, &mut memo, 0), None);
        assert_eq!(scan_table_body_depth("x", 1, &mut memo, 0), None);
        assert_eq!(scan_table_body_depth("x[[", 0, &mut memo, 0), None);
        assert_eq!(scan_table_body_depth("x[[table]]", 0, &mut memo, 0), None);
        let _ = scan_table_block_depth("[[table]]", 0, &mut memo, 0);
        let _ = scan_table_block_depth("[[table]]x", 0, &mut memo, 0);
        let _ = deflist_line_extent_end("[[/li]]\n[[/ul]]\n[[/row]]", 7, true);
        let _ = table_comment_line_end("[!--x--]\r\n", 0);
        let _ = wikidot_deflist_landing_after_list(
            "[[ul]]\n[[li]]\n: a : b[[/li]]\n[[/ul]]\n[[/table]]",
            0,
            40,
        );
    }
}
