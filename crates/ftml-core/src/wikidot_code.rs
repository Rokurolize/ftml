/*
 * wikidot_code.rs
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

use std::collections::BTreeMap;
use std::ops::Range;

pub mod document;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WikidotCodeCandidate {
    pub body: Range<usize>,
    pub owner_end: usize,
    pub end_blocks_to_skip: usize,
}

pub fn candidate_at(source: &str, opener_start: usize) -> Option<WikidotCodeCandidate> {
    candidates(source).remove(&opener_start)
}

pub fn candidate_at_owned_opener(
    source: &str,
    opener_start: usize,
    allow_inner: bool,
) -> Option<WikidotCodeCandidate> {
    if has_physical_line_ownership(source, opener_start) {
        return candidate_at(source, opener_start);
    }
    if allow_inner {
        return candidate_at_inner(source, opener_start, false);
    }
    None
}

fn candidate_at_inner(
    source: &str,
    opener_start: usize,
    require_line_owner: bool,
) -> Option<WikidotCodeCandidate> {
    let mut ownership = LineOwnership::new();
    let mut close_brackets = CloseBracketCursor::new(source);
    let body_start = code_opener_end_checked(
        source,
        opener_start,
        require_line_owner.then(|| ownership.at(source, opener_start)),
        &mut close_brackets,
    )?;
    let mut cursor = body_start;
    let mut nested_depth = 0usize;
    let mut end_blocks_to_skip = 0usize;

    while let Some(relative_marker) = source[cursor..].find("[[") {
        crate::work::record_work(1);
        let marker_start = cursor + relative_marker;
        if let Some(marker_end) =
            code_closer_end(source, marker_start, &mut close_brackets)
        {
            if nested_depth > 0 {
                nested_depth -= 1;
                end_blocks_to_skip += 1;
                cursor = marker_end;
                continue;
            }

            let body = body_start..marker_start;
            if crosses_bold_closer(&source[body.clone()], &source[marker_end..]) {
                unreachable!();
            }
            return Some(WikidotCodeCandidate {
                body,
                owner_end: marker_end,
                end_blocks_to_skip,
            });
        }

        if let Some(nested_body_start) = code_opener_end_checked(
            source,
            marker_start,
            Some(ownership.at(source, marker_start)),
            &mut close_brackets,
        ) {
            nested_depth += 1;
            cursor = nested_body_start;
            continue;
        }
        cursor = marker_start + 2;
    }

    None
}

#[inline]
fn find_byte_pair(bytes: &[u8], b0: u8, b1: u8) -> Option<usize> {
    let mut offset = 0usize;
    while let Some(relative) = memchr::memchr(b0, bytes.get(offset..)?) {
        crate::work::record_work(1);
        let index = offset + relative;
        if bytes.get(index + 1) == Some(&b1) {
            return Some(index);
        }
        offset = index + 1;
    }
    None
}

fn candidates_scan(source: &str) -> BTreeMap<usize, WikidotCodeCandidate> {
    #[derive(Debug)]
    struct OpenCode {
        opener_start: usize,
        body_start: usize,
        nested_closes: usize,
        fallback_closer: Option<(usize, usize)>,
    }

    let mut output = BTreeMap::new();
    let mut stack = Vec::<OpenCode>::new();
    let mut ownership = LineOwnership::new();
    let mut close_brackets = CloseBracketCursor::new(source);
    let bytes = source.as_bytes();
    let mut cursor = 0usize;
    while let Some(relative_marker) = find_byte_pair(&bytes[cursor..], b'[', b'[') {
        crate::work::record_work(1);
        let marker_start = cursor + relative_marker;
        if let Some(marker_end) =
            code_closer_marker_end(source, marker_start, &mut close_brackets)
        {
            if code_closer_terminates(source, marker_end)
                && let Some(open) = stack.pop()
            {
                let candidate = WikidotCodeCandidate {
                    body: open.body_start..marker_start,
                    owner_end: marker_end,
                    end_blocks_to_skip: open.nested_closes,
                };
                if !crosses_bold_closer(
                    &source[candidate.body.clone()],
                    &source[marker_end..],
                ) {
                    output.insert(open.opener_start, candidate);
                } else {
                    unreachable!();
                }
                if let Some(parent) = stack.last_mut() {
                    parent.nested_closes += 1 + open.nested_closes;
                    parent.fallback_closer = Some((marker_start, marker_end));
                }
            }
            cursor = marker_end;
            continue;
        }

        if let Some(body_start) = code_opener_end_checked(
            source,
            marker_start,
            Some(ownership.at(source, marker_start)),
            &mut close_brackets,
        ) {
            stack.push(OpenCode {
                opener_start: marker_start,
                body_start,
                nested_closes: 0,
                fallback_closer: None,
            });
            cursor = body_start;
            continue;
        }
        cursor = marker_start + 2;
    }

    while let Some(open) = stack.pop() {
        crate::work::record_work(1);
        let Some((closer_start, closer_end)) = open.fallback_closer else {
            continue;
        };
        let candidate = WikidotCodeCandidate {
            body: open.body_start..closer_start,
            owner_end: closer_end,
            end_blocks_to_skip: open.nested_closes - 1,
        };
        if !crosses_bold_closer(&source[candidate.body.clone()], &source[closer_end..]) {
            output.insert(open.opener_start, candidate);
        } else {
            unreachable!();
        }
        if let Some(parent) = stack.last_mut() {
            parent.nested_closes += open.nested_closes;
            parent.fallback_closer = Some((closer_start, closer_end));
        }
    }

    output
}

thread_local! {
    static CODE_SCAN_CACHE: std::cell::RefCell<Option<CodeScanCacheEntry>> =
        const { std::cell::RefCell::new(None) };
}

#[derive(Debug)]
struct CodeScanCacheEntry {
    text: Box<str>,
    candidates: BTreeMap<usize, WikidotCodeCandidate>,
    active: Vec<Range<usize>>,
}

fn code_scan_entry(source: &str) -> CodeScanCacheEntry {
    let candidates = candidates_scan(source);
    let active = active_ranges_from_candidates(source, &candidates);
    CodeScanCacheEntry {
        text: source.into(),
        candidates,
        active,
    }
}

pub fn candidates(source: &str) -> BTreeMap<usize, WikidotCodeCandidate> {
    if crate::work::metered() {
        return candidates_scan(source);
    }
    let hit = CODE_SCAN_CACHE.with(|cache| {
        cache
            .borrow()
            .as_ref()
            .filter(|entry| entry.text.as_ref() == source)
            .map(|entry| entry.candidates.clone())
    });
    if let Some(candidates) = hit {
        return candidates;
    }
    let entry = code_scan_entry(source);
    let candidates = entry.candidates.clone();
    CODE_SCAN_CACHE.with(|cache| *cache.borrow_mut() = Some(entry));
    candidates
}

pub fn active_ranges(source: &str) -> Vec<Range<usize>> {
    if crate::work::metered() {
        return active_ranges_from_candidates(source, &candidates_scan(source));
    }
    let hit = CODE_SCAN_CACHE.with(|cache| {
        cache
            .borrow()
            .as_ref()
            .filter(|entry| entry.text.as_ref() == source)
            .map(|entry| entry.active.clone())
    });
    if let Some(active) = hit {
        return active;
    }
    let entry = code_scan_entry(source);
    let active = entry.active.clone();
    CODE_SCAN_CACHE.with(|cache| *cache.borrow_mut() = Some(entry));
    active
}

pub fn active_ranges_from_candidates(
    source: &str,
    candidates: &BTreeMap<usize, WikidotCodeCandidate>,
) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let bytes = source.as_bytes();
    let mut cursor = 0usize;

    while let Some(relative_marker) = find_byte_pair(&bytes[cursor..], b'[', b'[') {
        crate::work::record_work(1);
        let opener_start = cursor + relative_marker;
        if let Some(candidate) = candidates.get(&opener_start) {
            ranges.push(opener_start..candidate.owner_end);
            cursor = candidate.owner_end;
        } else {
            cursor = opener_start + 2;
        }
    }

    ranges
}

pub fn active_body_ranges(source: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let candidates = candidates(source);
    let bytes = source.as_bytes();
    let mut cursor = 0usize;

    while let Some(relative_marker) = find_byte_pair(&bytes[cursor..], b'[', b'[') {
        crate::work::record_work(1);
        let opener_start = cursor + relative_marker;
        if let Some(candidate) = candidates.get(&opener_start) {
            ranges.push(candidate.body.clone());
            cursor = candidate.owner_end;
        } else {
            cursor = opener_start + 2;
        }
    }

    ranges
}

#[derive(Debug)]
struct CloseBracketCursor<'a> {
    source: &'a str,
    scanned_from: usize,
    found: Option<usize>,
}

impl<'a> CloseBracketCursor<'a> {
    fn new(source: &'a str) -> Self {
        CloseBracketCursor {
            source,
            scanned_from: 0,
            found: None,
        }
    }

    fn next_at(&mut self, position: usize) -> Option<usize> {
        let tail = self.source.as_bytes().get(position..)?;
        if position < self.scanned_from {
            return find_byte_pair(tail, b']', b']').map(|offset| position + offset);
        }
        if let Some(found) = self.found {
            if found >= position {
                return Some(found);
            }
        } else if self.scanned_from != 0 {
            return None;
        }
        let found = find_byte_pair(tail, b']', b']').map(|offset| position + offset);
        self.scanned_from = position;
        self.found = found;
        found
    }
}

fn code_opener_end_checked(
    source: &str,
    opener_start: usize,
    line_ownership: Option<bool>,
    close_brackets: &mut CloseBracketCursor<'_>,
) -> Option<usize> {
    let suffix = source.get(opener_start..)?;
    let head_start = opener_start + "[[".len();
    if !suffix.starts_with("[[") || line_ownership == Some(false) {
        return None;
    }

    let relative_end = close_brackets.next_at(head_start)? - head_start;
    let head_end = head_start + relative_end;
    let head = &source[head_start..head_end];
    let name_end = head
        .find(|character: char| {
            character.is_ascii_whitespace() || character == '\u{000b}'
        })
        .unwrap_or(head.len());
    let name = &head[..name_end];

    (name.eq_ignore_ascii_case("code") && !head.contains(']')).then_some(head_end + 2)
}

fn code_closer_end(
    source: &str,
    closer_start: usize,
    close_brackets: &mut CloseBracketCursor<'_>,
) -> Option<usize> {
    let closer_end = code_closer_marker_end(source, closer_start, close_brackets)?;
    code_closer_terminates(source, closer_end).then_some(closer_end)
}

fn code_closer_marker_end(
    source: &str,
    closer_start: usize,
    close_brackets: &mut CloseBracketCursor<'_>,
) -> Option<usize> {
    let suffix = source.get(closer_start..)?;
    if !suffix.starts_with("[[/") {
        return None;
    }
    let head_start = closer_start + "[[/".len();
    let relative_end = close_brackets.next_at(head_start)? - head_start;
    let head_end = head_start + relative_end;
    let name = &source[head_start..head_end];

    if !name.eq_ignore_ascii_case("code") {
        return None;
    }
    Some(head_end + 2)
}

fn code_closer_terminates(source: &str, closer_end: usize) -> bool {
    // Live Wikidot closes a code block at the first `[[/code]]` followed by
    // whitespace or the end of the source; whatever follows the whitespace
    // is outer content (scp-9844's `[[/code]] ` blocks render, and a closer
    // followed by ` x` closes the same way). A closer followed directly by
    // any other byte (a letter, `[[`, `]`) is body text instead.
    match source[closer_end..].bytes().next() {
        None => true,
        Some(byte) => matches!(byte, b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c),
    }
}

#[cfg(test)]
thread_local! {
    static LINE_OWNERSHIP_SCANNED_BYTES: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

struct LineOwnership {
    scanned_upto: usize,
    clean: bool,
}

impl LineOwnership {
    fn new() -> Self {
        LineOwnership {
            scanned_upto: 0,
            clean: true,
        }
    }

    fn at(&mut self, source: &str, position: usize) -> bool {
        #[cfg(test)]
        LINE_OWNERSHIP_SCANNED_BYTES
            .with(|scanned| scanned.set(scanned.get() + position - self.scanned_upto));
        for byte in &source.as_bytes()[self.scanned_upto..position] {
            match byte {
                b'\n' => self.clean = true,
                b' ' | b'\t' | b'\0' => {}
                _ => self.clean = false,
            }
        }
        self.scanned_upto = position;
        self.clean
    }
}

fn has_physical_line_ownership(source: &str, opener_start: usize) -> bool {
    let line_start = source[..opener_start]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    source[line_start..opener_start]
        .bytes()
        .all(|byte| matches!(byte, b' ' | b'\t' | b'\0'))
}

fn crosses_bold_closer(body: &str, suffix: &str) -> bool {
    let Some((closing, name, _)) = marker_at(suffix, 0) else {
        return false;
    };
    if !closing || !name.eq_ignore_ascii_case("bold") {
        return false;
    }

    let mut depth = 0usize;
    let mut cursor = 0usize;
    while let Some(relative_marker) = body[cursor..].find("[[") {
        let marker_start = cursor + relative_marker;
        let Some((closing, name, marker_end)) = marker_at(body, marker_start) else {
            cursor = marker_start + 2;
            continue;
        };
        cursor = marker_end;
        if !name.eq_ignore_ascii_case("bold") {
            continue;
        }
        if closing {
            depth = depth.saturating_sub(1);
        } else {
            depth += 1;
        }
    }
    depth > 0
}

fn marker_at(source: &str, marker_start: usize) -> Option<(bool, &str, usize)> {
    let suffix = source.get(marker_start..)?;
    if !suffix.starts_with("[[") {
        return None;
    }
    let closing = suffix.starts_with("[[/");
    let head_start = marker_start + if closing { "[[/".len() } else { "[[".len() };
    let relative_end = source[head_start..].find("]]")?;
    let head_end = head_start + relative_end;
    let head = source[head_start..head_end]
        .trim_matches(|character: char| character.is_ascii_whitespace());
    let name_end = head
        .find(|character: char| character.is_ascii_whitespace())
        .unwrap_or(head.len());
    let name = &head[..name_end];
    (!name.is_empty()).then_some((closing, name, head_end + 2))
}

#[cfg(test)]
mod tests {
    #[test]
    fn candidates_line_ownership_scans_source_once() {
        let source = "[[span]]".repeat(512);
        LINE_OWNERSHIP_SCANNED_BYTES.with(|scanned| scanned.set(0));
        let found = candidates(&source);
        assert!(found.is_empty());
        let scanned = LINE_OWNERSHIP_SCANNED_BYTES.with(|scanned| scanned.get());
        assert!(
            scanned <= source.len(),
            "scanned {scanned} bytes for {} source bytes",
            source.len(),
        );
    }

    use super::*;

    #[test]
    fn candidate_tracks_nested_closer_ownership() {
        let source = "[[code]]\n[[code]]\nnested\n[[/code]]\n[[/code]]";
        let candidate = candidate_at(source, 0).expect("outer code candidate");

        assert_eq!(candidate.body, 8..35);
        assert_eq!(candidate.owner_end, source.len());
        assert_eq!(candidate.end_blocks_to_skip, 1);
    }

    #[test]
    fn candidate_rejects_unclosed_prefixed_and_crossed_blocks() {
        for source in [
            "[[code]]\nunclosed",
            "prefix[[code]]\nbody\n[[/code]]",
            "[[code]]\nouter [[bold]]inner\n[[/code]][[/bold]]",
        ] {
            let opener = source.find("[[code]]").unwrap();
            assert!(candidate_at(source, opener).is_none(), "{source:?}");
        }
    }

    #[test]
    fn candidate_pairs_outer_opener_with_the_last_jumped_closer() {
        let source = "[[code]]\n[[code]]\ninner\n[[/code]]\nafter\n[[/code ]]";
        let candidate = candidate_at(source, 0).expect("outer code candidate");
        let closer = source.find("[[/code]]").unwrap();

        assert_eq!(&source[candidate.body.clone()], "\n[[code]]\ninner\n");
        assert_eq!(candidate.owner_end, closer + "[[/code]]".len());
        assert_eq!(candidate.end_blocks_to_skip, 0);
    }

    #[test]
    fn candidate_fallback_skips_closers_of_earlier_jumped_blocks() {
        let source = "[[code]]\n[[code]]\na\n[[/code]]\n[[code]]\nb\n[[/code]]";
        let candidate = candidate_at(source, 0).expect("outer code candidate");
        let closer = source.rfind("[[/code]]").unwrap();

        assert_eq!(
            &source[candidate.body.clone()],
            "\n[[code]]\na\n[[/code]]\n[[code]]\nb\n",
        );
        assert_eq!(candidate.owner_end, closer + "[[/code]]".len());
        assert_eq!(candidate.end_blocks_to_skip, 1);
    }

    #[test]
    fn candidate_rejects_spaced_code_closer() {
        let source = "[[code]]\nbody\n[[/code ]]\nafter";

        assert!(candidates(source).is_empty());
    }

    #[test]
    fn candidate_accepts_trailing_line_whitespace_after_closer() {
        let source =
            "[[code]]\nfn one() {}\n[[/code]] \n[[code]] \nfn two() {}\n[[/code]]\t\n";
        let candidates = candidates(source);
        let first = source.find("[[code]]").unwrap();
        let second = source[first + 1..]
            .find("[[code]]")
            .map(|index| index + first + 1)
            .unwrap();

        let first_candidate = candidates.get(&first).expect("first code candidate");
        assert_eq!(&source[first_candidate.body.clone()], "\nfn one() {}\n");
        let second_candidate = candidates.get(&second).expect("second code candidate");
        assert_eq!(&source[second_candidate.body.clone()], " \nfn two() {}\n");
    }

    #[test]
    fn candidate_closes_at_a_closer_followed_by_whitespace_and_text() {
        let source = "[[code]]\nbody\n[[/code]] x\n";
        let candidate = candidate_at(source, 0).expect("code candidate");

        assert_eq!(&source[candidate.body.clone()], "\nbody\n");
        assert_eq!(candidate.end_blocks_to_skip, 0);
    }

    #[test]
    fn candidate_rejects_closer_followed_directly_by_text() {
        for source in [
            "[[code]]\nbody\n[[/code]]x\n",
            "[[code]]\nbody\n[[/code]], x\n",
            "[[code]]\nbody\n[[/code]]]\n",
            "[[code]]\nbody\n[[/code]][[div]]\nx\n[[/div]]",
        ] {
            assert!(
                candidates(source).is_empty(),
                "directly suffixed closer must not close: {source:?}"
            );
        }
    }

    #[test]
    fn candidate_accepts_an_iftags_fragment_in_the_head() {
        let source = "[[code type=\"py[[iftags -zzz]]thon[[/iftags]]\"]]x = 1[[/code]]";
        let candidate = candidate_at(source, 0).expect("code candidate");

        assert_eq!(&source[candidate.body.clone()], "thon[[/iftags]]\"]]x = 1",);
        assert_eq!(candidate.owner_end, source.len());
        assert_eq!(candidate.end_blocks_to_skip, 0);
    }

    #[test]
    fn candidate_rejects_a_close_bracket_in_the_head() {
        for source in [
            "[[code type=\"a]b\"]]\nbody\n[[/code]]",
            "[[code]x]]\nbody\n[[/code]]",
        ] {
            assert!(candidates(source).is_empty(), "{source:?}");
        }

        let source = "[[code type=\"ab\"]]\nbody\n[[/code]]";
        assert!(candidate_at(source, 0).is_some());
    }

    #[test]
    fn candidate_body_ranges_are_never_reversed() {
        let source = "[[code type=\"cssV][[/code]]\n[[code]][[/code]]";

        let later = source.rfind("[[code]]").unwrap();
        let candidates = candidates(source);

        let candidate = candidates.get(&later).expect("later valid code candidate");
        assert!(candidate.body.start <= candidate.body.end);
        for candidate in candidates.values() {
            assert!(candidate.body.start <= candidate.body.end);
            assert!(candidate.body.end <= candidate.owner_end);
        }
    }
    #[test]
    fn marker_helpers_cover_nested_and_unclosed_bold_closers() {
        assert!(crosses_bold_closer("[[span]][[bold]]", "[[/bold]]"));
        assert!(!crosses_bold_closer("[[bold]][[/bold]]", "[[/bold]]"));
        let inner = "x[[code]]\n[[bold]]\n[[/code]][[/bold]]";
        assert!(candidate_at_owned_opener(inner, 1, true).is_none());
        let leading = "[[code]]\n[[bold]]\n[[/code]][[/bold]]";
        assert!(candidates(leading).is_empty());
        let nested = "[[code]]\n[[bold]]\n[[code]]\ninner\n[[/code]][[/bold]]";
        let _ = candidates(nested);
    }
}

#[cfg(test)]
mod targeted_tests {
    use super::*;

    #[test]
    fn candidate_owned_opener_and_inner_paths_cover_nesting_and_rejection() {
        let owned = "[[code]]\nbody\n[[/code]]";
        assert!(candidate_at_owned_opener(owned, 0, false).is_some());
        assert!(
            candidate_at_owned_opener("x[[code]]\nbody\n[[/code]]", 1, false).is_none()
        );
        assert!(
            candidate_at_owned_opener("x[[code]]\nbody\n[[/code]]", 1, true).is_some()
        );
        let nested = "x[[code]]\n[[code]]\ninner\n[[/code]]\n[[/code]]";
        let candidate = candidate_at_owned_opener(nested, 1, true).unwrap();
        assert_eq!(candidate.end_blocks_to_skip, 1);
        let bold = "x[[code]]\nbody\n[[/code]][[/bold]]";
        assert!(candidate_at_owned_opener(bold, 1, true).is_none());
        assert!(candidate_at_owned_opener("x[[span]]", 1, true).is_none());
        let fallback = "x[[code]]\n[[code]]\na\n[[/code]]\nx[[code]]\nb\n[[/code]]";
        let nested_candidates = candidates(fallback);
        assert_eq!(nested_candidates.len(), 1);
        let nested_candidate = candidates("x[[code]]\n[[code]]\na\n[[/code]]\n[[/code]]");
        assert_eq!(nested_candidate.len(), 1);
    }

    #[test]
    fn marker_helpers_reject_nonbold_blank_and_unclosed_markers() {
        assert!(!crosses_bold_closer("[[bold]]", "[[/span]]"));
        assert!(!crosses_bold_closer("[[bold]]", "[[span]]"));
        assert!(crosses_bold_closer("[[bold]]", "[[/bold]]"));
        assert!(!crosses_bold_closer("[[bold]]x[[/bold]]", "[[/bold]]"));
        assert!(!crosses_bold_closer("[[bold]] [[/bold]]", "[[/bold]]"));
        assert!(!crosses_bold_closer("[[  ]]", "[[/bold]]"));
        assert!(!crosses_bold_closer("[[bl", "[[/bold]]"));
        assert_eq!(marker_at("[[  ]]", 0), None);
        assert_eq!(marker_at("[[name]]", 0), Some((false, "name", 8)));
        assert_eq!(marker_at("[[/ name ]]", 0), Some((true, "name", 11)));
        assert_eq!(marker_at("not", 0), None);
        assert_eq!(marker_at("[[unclosed", 0), None);
        assert_eq!(candidates("[[code]]\nbody\n[[/code]][[/bold]]").len(), 0);
    }

    #[test]
    fn memoized_scans_hit_and_evict_on_exact_text() {
        let text = "x[[code]]\nbody\n[[/code]]\ny";
        let first = candidates(text);
        let second = candidates(text);
        assert_eq!(first, second);
        let first_active = active_ranges(text);
        let second_active = active_ranges(text);
        assert_eq!(first_active, second_active);
        let other = candidates("plain text without markers");
        assert!(other.is_empty());
        let third = candidates(text);
        assert_eq!(first, third);
    }
}
