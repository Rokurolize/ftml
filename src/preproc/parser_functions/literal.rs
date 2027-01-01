/*
 * preproc/parser_functions/literal.rs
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

use crate::preproc::quote_depth_and_body;
use std::ops::Range;

#[derive(Debug, Default, Clone)]
pub(crate) struct LiteralRegionIndex {
    ranges: Vec<Range<usize>>,
    module_body_ranges: Vec<Range<usize>>,
}

#[derive(Clone, Copy, Debug)]
enum LiteralIndexKind {
    Plain,
    Typography,
    TypographyConditionals,
    ParserFunctions,
}

thread_local! {
    static LITERAL_INDEX_CACHE: std::cell::RefCell<Option<LiteralIndexCacheEntry>> =
        const { std::cell::RefCell::new(None) };
}

#[derive(Debug)]
struct LiteralIndexCacheEntry {
    text: Box<str>,
    plain: Option<LiteralRegionIndex>,
    typography: Option<LiteralRegionIndex>,
    typography_conditionals: Option<LiteralRegionIndex>,
    parser_functions: Option<LiteralRegionIndex>,
}

impl LiteralIndexCacheEntry {
    fn slot(&mut self, kind: LiteralIndexKind) -> &mut Option<LiteralRegionIndex> {
        match kind {
            LiteralIndexKind::Plain => &mut self.plain,
            LiteralIndexKind::Typography => &mut self.typography,
            LiteralIndexKind::TypographyConditionals => &mut self.typography_conditionals,
            LiteralIndexKind::ParserFunctions => &mut self.parser_functions,
        }
    }

    fn get(&self, kind: LiteralIndexKind) -> Option<LiteralRegionIndex> {
        match kind {
            LiteralIndexKind::Plain => self.plain.clone(),
            LiteralIndexKind::Typography => self.typography.clone(),
            LiteralIndexKind::TypographyConditionals => {
                self.typography_conditionals.clone()
            }
            LiteralIndexKind::ParserFunctions => self.parser_functions.clone(),
        }
    }
}

thread_local! {
    static EARLIER_LITERAL_CACHE: std::cell::RefCell<Option<EarlierLiteralCacheEntry>> =
        const { std::cell::RefCell::new(None) };
}

#[derive(Debug)]
struct EarlierLiteralCacheEntry {
    text: Box<str>,
    with_html: Option<Vec<Range<usize>>>,
    without_html: Option<Vec<Range<usize>>>,
}

fn earlier_literal_entry<'a>(
    borrowed: &'a mut Option<EarlierLiteralCacheEntry>,
    source: &str,
) -> &'a mut EarlierLiteralCacheEntry {
    if !matches!(borrowed.as_ref(), Some(entry) if entry.text.as_ref() == source) {
        *borrowed = Some(EarlierLiteralCacheEntry {
            text: source.into(),
            with_html: None,
            without_html: None,
        });
    }
    borrowed.as_mut().expect("cache entry just stored")
}

impl LiteralIndexCacheEntry {
    fn fresh(source: &str) -> Self {
        LiteralIndexCacheEntry {
            text: source.into(),
            plain: None,
            typography: None,
            typography_conditionals: None,
            parser_functions: None,
        }
    }
}

fn literal_index_entry<'a>(
    borrowed: &'a mut Option<LiteralIndexCacheEntry>,
    source: &str,
) -> &'a mut LiteralIndexCacheEntry {
    if !matches!(borrowed.as_ref(), Some(entry) if entry.text.as_ref() == source) {
        *borrowed = Some(LiteralIndexCacheEntry::fresh(source));
    }
    borrowed.as_mut().expect("cache entry just stored")
}

fn cached_literal_index(
    source: &str,
    kind: LiteralIndexKind,
    compute: impl FnOnce(&str) -> LiteralRegionIndex,
) -> LiteralRegionIndex {
    if crate::work::metered() {
        return compute(source);
    }
    let fresh_key = LITERAL_INDEX_CACHE.with(|cache| {
        let mut borrowed = cache.borrow_mut();
        literal_index_entry(&mut borrowed, source).get(kind)
    });
    if let Some(hit) = fresh_key {
        return hit;
    }
    let index = compute(source);
    LITERAL_INDEX_CACHE.with(|cache| {
        let mut borrowed = cache.borrow_mut();
        *literal_index_entry(&mut borrowed, source).slot(kind) = Some(index.clone());
    });
    index
}

impl LiteralRegionIndex {
    pub(crate) fn new(source: &str) -> Self {
        cached_literal_index(source, LiteralIndexKind::Plain, |source| {
            let code_candidates = crate::wikidot_code::candidates(source);
            Self::build(source, &code_candidates, false, true)
        })
    }

    pub(crate) fn new_with_code_candidates(
        source: &str,
        code_candidates: &std::collections::BTreeMap<
            usize,
            crate::wikidot_code::WikidotCodeCandidate,
        >,
    ) -> Self {
        Self::build(source, code_candidates, false, true)
    }

    fn build(
        source: &str,
        code_candidates: &std::collections::BTreeMap<
            usize,
            crate::wikidot_code::WikidotCodeCandidate,
        >,
        require_code_terminator: bool,
        include_unclosed: bool,
    ) -> Self {
        let mut ranges = Vec::new();
        if include_unclosed {
            collect_wikidot_literal_blocks(source, &mut ranges, require_code_terminator);
        } else {
            collect_closed_wikidot_literal_blocks(
                source,
                &mut ranges,
                require_code_terminator,
            );
        }
        ranges.extend(crate::wikidot_code::active_ranges_from_candidates(
            source,
            code_candidates,
        ));
        let (has_double_at, has_at_lt) = scan_at_markers(source);
        if has_double_at {
            collect_same_line_paired_ranges(source, "@@", "@@", &mut ranges);
            collect_cross_line_at_ranges(source, &mut ranges);
        }
        // Live Wikidot parses @<...>@ with a same-line closer as raw, so
        // preprocessing (typography, comments, whitespace, block scans)
        // must leave its contents alone exactly like @@...@@.
        if has_at_lt {
            collect_same_line_paired_ranges(source, "@<", ">@", &mut ranges);
        }
        if source.contains("[[#") && source.contains("[[footnote]]") {
            let merged = crate::preproc::merge_sorted_ranges(ranges.clone());
            collect_parser_function_footnote_ranges(source, &merged, &mut ranges);
        }
        Self {
            ranges: crate::preproc::merge_sorted_ranges(ranges),
            module_body_ranges: Vec::new(),
        }
    }

    pub(crate) fn for_comments(source: &str) -> Self {
        let code_candidates = crate::wikidot_code::candidates(source);
        let base = Self::build(source, &code_candidates, true, false);
        Self::for_comments_from_base(source, &base)
    }

    pub(crate) fn for_comments_from_base(source: &str, base: &Self) -> Self {
        let mut ranges = base.ranges.clone();
        ranges.extend(
            crate::wikidot_raw_escape::rawold_escapes(source)
                .into_iter()
                .map(|escape| escape.start..escape.end),
        );
        let mut module_body_ranges = Vec::new();
        collect_module_comment_literal_ranges(source, base, &mut module_body_ranges);
        collect_form_body_ranges(source, base, &mut ranges);
        ranges.extend(module_body_ranges.iter().cloned());
        Self {
            ranges: crate::preproc::merge_sorted_ranges(ranges),
            module_body_ranges: crate::preproc::merge_sorted_ranges(module_body_ranges),
        }
    }

    pub(crate) fn for_typography(source: &str) -> Self {
        cached_literal_index(source, LiteralIndexKind::Typography, |source| {
            let code_candidates: std::collections::BTreeMap<_, _> =
                crate::wikidot_code::candidates(source)
                    .into_iter()
                    .filter(|(start, _)| {
                        *start == 0 || source.as_bytes()[*start - 1] == b'\n'
                    })
                    .collect();
            let mut ranges = Self::build(source, &code_candidates, true, false).ranges;
            collect_module_body_ranges(source, &mut ranges);
            collect_rawold_ranges(source, &mut ranges);
            Self {
                ranges: crate::preproc::merge_sorted_ranges(ranges),
                module_body_ranges: Vec::new(),
            }
        })
    }

    pub(crate) fn for_typography_conditionals(source: &str) -> Self {
        cached_literal_index(source, LiteralIndexKind::TypographyConditionals, |source| {
            let code_candidates = crate::wikidot_code::candidates(source);
            let mut ranges = Self::build(source, &code_candidates, false, false).ranges;
            collect_module_body_ranges(source, &mut ranges);
            collect_rawold_ranges(source, &mut ranges);
            Self {
                ranges: crate::preproc::merge_sorted_ranges(ranges),
                module_body_ranges: Vec::new(),
            }
        })
    }

    pub(crate) fn for_parser_functions(source: &str) -> Self {
        cached_literal_index(source, LiteralIndexKind::ParserFunctions, |source| {
            let code_ranges = crate::preproc::merge_sorted_ranges(
                crate::wikidot_code::active_ranges(source),
            );
            let mut ranges = Vec::new();
            collect_parser_function_literal_blocks(source, &code_ranges, &mut ranges);
            ranges.extend(code_ranges);
            ranges.extend(
                crate::wikidot_raw_escape::rawold_escapes(source)
                    .into_iter()
                    .map(|escape| escape.start..escape.end),
            );
            let (has_double_at, has_at_lt) = scan_at_markers(source);
            if has_double_at || has_at_lt {
                collect_wikidot_raw_ranges(source, &mut ranges);
            }
            let base = LiteralRegionIndex {
                ranges: crate::preproc::merge_sorted_ranges(ranges.clone()),
                module_body_ranges: Vec::new(),
            };
            let mut module_body_ranges = Vec::new();
            collect_module_comment_literal_ranges(source, &base, &mut module_body_ranges);
            collect_form_body_ranges(source, &base, &mut ranges);
            ranges.extend(module_body_ranges.iter().cloned());
            Self {
                ranges: crate::preproc::merge_sorted_ranges(ranges),
                module_body_ranges: crate::preproc::merge_sorted_ranges(
                    module_body_ranges,
                ),
            }
        })
    }

    pub(crate) fn for_post_comment_parser_functions(source: &str) -> Self {
        let base = Self::for_parser_functions(source);
        let mut ranges = base.ranges.clone();
        let mut cursor = 0usize;
        let open_finder = memchr::memmem::Finder::new(b"[!--");
        let close_finder = memchr::memmem::Finder::new(b"--]");
        while let Some(rel_open) = open_finder.find(&source.as_bytes()[cursor..]) {
            let open = cursor + rel_open;
            if base.contains(open) {
                cursor = open + "[!--".len();
                continue;
            }
            let mut search = open + "[!--".len();
            let mut close_end = None;
            while let Some(rel_close) = close_finder.find(&source.as_bytes()[search..]) {
                let end = search + rel_close + "--]".len();
                if !base.contains(end - "--]".len()) {
                    close_end = Some(end);
                    break;
                }
                search = end;
            }
            let Some(end) = close_end else {
                break;
            };
            ranges.push(open..end);
            cursor = end;
        }
        Self {
            ranges: crate::preproc::merge_sorted_ranges(ranges),
            module_body_ranges: base.module_body_ranges.clone(),
        }
    }

    pub(crate) fn contains(&self, offset: usize) -> bool {
        let insertion = self.ranges.partition_point(|range| range.start <= offset);
        insertion > 0 && offset < self.ranges[insertion - 1].end
    }

    pub(crate) fn range_containing(&self, offset: usize) -> Option<&Range<usize>> {
        let insertion = self.ranges.partition_point(|range| range.start <= offset);
        if insertion > 0 && offset < self.ranges[insertion - 1].end {
            Some(&self.ranges[insertion - 1])
        } else {
            None
        }
    }

    pub(crate) fn range_end_containing(&self, offset: usize) -> Option<usize> {
        self.range_containing(offset).map(|range| range.end)
    }

    pub(crate) fn ranges(&self) -> &[Range<usize>] {
        &self.ranges
    }

    pub(crate) fn module_body_contains(&self, offset: usize) -> bool {
        let insertion = self
            .module_body_ranges
            .partition_point(|range| range.start <= offset);
        insertion > 0 && offset < self.module_body_ranges[insertion - 1].end
    }
}

const BODYLESS_MODULES: [&str; 5] =
    ["rate", "backlinks", "categories", "join", "pagetree"];

fn collect_rawold_ranges(source: &str, ranges: &mut Vec<Range<usize>>) {
    if !source.contains("``") {
        return;
    }
    let raw_escapes = if source.contains("@<") || source.contains("@@") {
        crate::wikidot_raw_escape::raw_escapes(source)
    } else {
        Vec::new()
    };
    let in_raw_escape = |pos: usize| {
        raw_escapes
            .iter()
            .any(|range| pos >= range.start && pos < range.end)
    };
    let bytes = source.as_bytes();
    let mut cursor = 0usize;
    while let Some(relative) = source[cursor..].find("``") {
        let start = cursor + relative;
        if (start > 0 && bytes[start - 1] == b'`')
            || in_raw_escape(start)
            || in_raw_escape(start + 1)
        {
            cursor = start + 1;
            continue;
        }
        let body_start = start + 2;
        let Some(relative_close) = source[body_start..].find("``") else {
            break;
        };
        let body_end = body_start + relative_close;
        if in_raw_escape(body_end) || in_raw_escape(body_end + 1) {
            cursor = start + 1;
            continue;
        }
        let body = &source[body_start..body_end];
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
            ranges.push(start..body_end + 2);
            cursor = body_end + 2;
        } else {
            cursor = start + 1;
        }
    }
}

fn collect_module_body_ranges(source: &str, ranges: &mut Vec<Range<usize>>) {
    let lower = source.to_ascii_lowercase();
    let mut cursor = 0usize;
    let open_finder = memchr::memmem::Finder::new(b"[[module");
    let close_finder = memchr::memmem::Finder::new(b"[[/module");
    while let Some(relative) = open_finder.find(&lower.as_bytes()[cursor..]) {
        let open = cursor + relative;
        let after = open + "[[module".len();
        cursor = after;
        let Some(head_end) = module_opener_body_start(source, open, true) else {
            continue;
        };
        let Some(relative_close) = close_finder.find(&lower.as_bytes()[head_end..])
        else {
            continue;
        };
        let close = head_end + relative_close;
        if lower[close + "[[/module".len()..]
            .trim_start_matches([' ', '\t'])
            .starts_with("]]")
        {
            ranges.push(head_end..close);
            cursor = close;
        }
    }
}

fn ranges_contain(ranges: &[Range<usize>], offset: usize) -> bool {
    let insertion = ranges.partition_point(|range| range.start <= offset);
    insertion > 0 && offset < ranges[insertion - 1].end
}

fn collect_parser_function_footnote_ranges(
    source: &str,
    existing: &[Range<usize>],
    ranges: &mut Vec<Range<usize>>,
) {
    let mut cursor = 0usize;
    let open_finder = memchr::memmem::Finder::new(b"[[#");
    let close_finder = memchr::memmem::Finder::new(b"]]");
    while let Some(rel) = open_finder.find(&source.as_bytes()[cursor..]) {
        let open = cursor + rel;
        cursor = open + "[[#".len();
        if ranges_contain(existing, open) {
            continue;
        }
        let rest = &source[cursor..];
        let body_start = if let Some(after) = rest.strip_prefix("ifexpr") {
            if after.starts_with([' ', '\t']) {
                cursor + "ifexpr".len() + 1
            } else {
                continue;
            }
        } else if let Some(after) = rest.strip_prefix("if") {
            if after.starts_with([' ', '\t']) {
                cursor + "if".len() + 1
            } else {
                continue;
            }
        } else {
            continue;
        };
        let mut scan = body_start;
        while let Some(rel_close) = close_finder.find(&source.as_bytes()[scan..]) {
            let close = scan + rel_close;
            if !ranges_contain(existing, close) {
                let close_end = close + 2;
                if source[body_start..close_end].ends_with("[[footnote]]") {
                    ranges.push(open..close_end);
                }
                break;
            }
            scan = close + 2;
        }
    }
}

fn collect_parser_function_literal_blocks(
    source: &str,
    code_ranges: &[Range<usize>],
    ranges: &mut Vec<Range<usize>>,
) {
    let mut offset = 0usize;
    let mut active: Option<ParserFunctionLiteralBlock> = None;

    for line in source.split_inclusive('\n') {
        let body = line
            .strip_suffix('\n')
            .unwrap_or(line)
            .strip_suffix('\r')
            .unwrap_or_else(|| line.strip_suffix('\n').unwrap_or(line));
        let (quote_depth, logical) = quote_depth_and_body(body);
        let logical_start = offset + body.len() - logical.len();
        let lower = logical.to_ascii_lowercase();

        if let Some(block) = active.as_mut() {
            if strict_parser_function_literal_name(&lower) == Some(block.name) {
                block.depth += 1;
                offset += line.len();
                continue;
            }
            if let Some(close_start) = lower.find(block.close) {
                if block.depth > 1 {
                    block.depth -= 1;
                } else {
                    ranges.push(
                        block.start..logical_start + close_start + block.close.len(),
                    );
                    active = None;
                }
            }
            offset += line.len();
            continue;
        }

        if quote_depth > 0
            || !logical.starts_with("[[")
            || ranges_contain(code_ranges, logical_start)
        {
            offset += line.len();
            continue;
        }
        let Some(head_end) = lower.find("]]") else {
            offset += line.len();
            continue;
        };
        let head = &lower[2..head_end];
        if head.starts_with(|character: char| character.is_ascii_whitespace()) {
            offset += line.len();
            continue;
        }
        let close = match head.split_ascii_whitespace().next().unwrap_or_default() {
            "html" => "[[/html]]",
            _ => {
                offset += line.len();
                continue;
            }
        };
        let body_start = head_end + 2;
        if let Some(relative_close) = lower[body_start..].find(close) {
            ranges.push(
                logical_start..logical_start + body_start + relative_close + close.len(),
            );
        } else {
            active = Some(ParserFunctionLiteralBlock {
                name: "html",
                close,
                start: logical_start,
                depth: 1,
            });
        }
        offset += line.len();
    }
}

#[derive(Clone, Copy, Debug)]
struct ParserFunctionLiteralBlock {
    name: &'static str,
    close: &'static str,
    start: usize,
    depth: usize,
}

fn strict_parser_function_literal_name(lower: &str) -> Option<&str> {
    let marker = lower.strip_prefix("[[")?;
    if marker.starts_with(|character: char| character.is_ascii_whitespace()) {
        return None;
    }
    let (head, _) = marker.split_once("]]")?;
    Some(head.split_ascii_whitespace().next().unwrap_or_default())
}

#[derive(Clone, Copy, Debug)]
struct LiteralBlock {
    close: &'static str,
    quote_depth: usize,
    start: usize,
    invalid_closer: bool,
}

#[inline]
fn scan_at_markers(source: &str) -> (bool, bool) {
    let bytes = source.as_bytes();
    let mut has_double_at = false;
    let mut has_at_lt = false;
    let mut cursor = 0usize;
    while let Some(rel) = source[cursor..].find('@') {
        let at = cursor + rel;
        match bytes.get(at + 1) {
            Some(b'@') => {
                has_double_at = true;
                if has_at_lt {
                    break;
                }
            }
            Some(b'<') => {
                has_at_lt = true;
                if has_double_at {
                    break;
                }
            }
            _ => {}
        }
        cursor = at + 1;
    }
    (has_double_at, has_at_lt)
}

fn literal_block_kind(close: &str) -> usize {
    match close {
        "[[/code]]" => 0,
        "[[/html]]" => 1,
        _ => 2,
    }
}

fn collect_closed_wikidot_literal_blocks(
    source: &str,
    ranges: &mut Vec<Range<usize>>,
    require_code_terminator: bool,
) {
    let mut no_close_before_depth0 = [0usize; 3];
    let mut no_close_before_quoted = [(0usize, 0usize); 3];
    let mut offset = 0usize;

    while offset < source.len() {
        let rest = &source[offset..];
        let line_len = rest.find('\n').map_or(rest.len(), |idx| idx + 1);
        let line = &rest[..line_len];
        let body = line.strip_suffix('\n').unwrap_or(line);
        let (quote_depth, logical) = quote_depth_and_body(body);
        let logical_start = offset + body.len() - logical.len();

        if !logical.starts_with("[[") {
            offset += line_len;
            continue;
        }
        let lower = logical.to_ascii_lowercase();
        let Some((close, opener_end)) = literal_block(&lower) else {
            offset += line_len;
            continue;
        };
        if require_code_terminator && close == "[[/code]]" && logical_start > offset {
            offset += line_len;
            continue;
        }

        match literal_block_close(
            source,
            &lower,
            close,
            opener_end,
            logical_start,
            require_code_terminator,
        ) {
            LiteralBlockClose::Found(close_end) => {
                ranges.push(logical_start..close_end);
                offset += line_len;
                continue;
            }
            LiteralBlockClose::Invalid => {
                offset += line_len;
                continue;
            }
            LiteralBlockClose::Absent => {}
        }

        let kind = literal_block_kind(close);
        if quote_depth == 0 {
            if offset < no_close_before_depth0[kind] {
                offset += line_len;
                continue;
            }
        } else {
            let (cached_depth, cached_end) = no_close_before_quoted[kind];
            if cached_depth == quote_depth && offset < cached_end {
                offset += line_len;
                continue;
            }
        }

        let mut scan_offset = offset + line_len;
        let mut found: Option<(usize, usize)> = None;
        while scan_offset < source.len() {
            let scan_rest = &source[scan_offset..];
            let scan_line_len =
                scan_rest.find('\n').map_or(scan_rest.len(), |idx| idx + 1);
            let scan_line = &scan_rest[..scan_line_len];
            let scan_body = scan_line.strip_suffix('\n').unwrap_or(scan_line);
            let (scan_quote_depth, scan_logical) = quote_depth_and_body(scan_body);
            if quote_depth > 0 && scan_quote_depth < quote_depth {
                break;
            }
            let close_depth_matches = quote_depth == 0 || scan_quote_depth == quote_depth;
            if close_depth_matches
                && find_byte_pair(scan_logical.as_bytes(), b'[', b'[').is_some()
            {
                let scan_logical_start =
                    scan_offset + scan_body.len() - scan_logical.len();
                let scan_lower = scan_logical.to_ascii_lowercase();
                match literal_block_close(
                    source,
                    &scan_lower,
                    close,
                    0,
                    scan_logical_start,
                    require_code_terminator,
                ) {
                    LiteralBlockClose::Found(close_end) => {
                        found = Some((close_end, scan_offset + scan_line_len));
                        break;
                    }
                    LiteralBlockClose::Invalid => {
                        break;
                    }
                    LiteralBlockClose::Absent => {}
                }
            }
            scan_offset += scan_line_len;
        }

        if let Some((close_end, next_offset)) = found {
            ranges.push(logical_start..close_end);
            offset = next_offset;
        } else {
            if quote_depth == 0 {
                no_close_before_depth0[kind] = scan_offset;
            } else {
                no_close_before_quoted[kind] = (quote_depth, scan_offset);
            }
            offset += line_len;
        }
    }
}

fn collect_wikidot_literal_blocks(
    source: &str,
    ranges: &mut Vec<Range<usize>>,
    require_code_terminator: bool,
) {
    let mut offset = 0usize;
    let mut active: Option<LiteralBlock> = None;
    let last_html_close = last_html_close(source);

    for line in source.split_inclusive('\n') {
        let body = line.strip_suffix('\n').unwrap_or(line);
        let (quote_depth, logical) = quote_depth_and_body(body);
        let logical_start = offset + body.len() - logical.len();

        if let Some(block) = active {
            if block.quote_depth > 0 && quote_depth < block.quote_depth {
                if !block.invalid_closer {
                    ranges.push(block.start..offset);
                }
                active = None;
            } else {
                let close_depth_matches =
                    block.quote_depth == 0 || quote_depth == block.quote_depth;
                if close_depth_matches
                    && find_byte_pair(logical.as_bytes(), b'[', b'[').is_some()
                {
                    let lower = logical.to_ascii_lowercase();
                    match literal_block_close(
                        source,
                        &lower,
                        block.close,
                        0,
                        logical_start,
                        require_code_terminator,
                    ) {
                        LiteralBlockClose::Found(close_end) => {
                            ranges.push(block.start..close_end);
                            active = None;
                        }
                        LiteralBlockClose::Invalid => {
                            active
                                .as_mut()
                                .expect("active literal block")
                                .invalid_closer = true;
                        }
                        LiteralBlockClose::Absent => {}
                    }
                }
                offset += line.len();
                continue;
            }
        }

        if !logical.starts_with("[[") {
            offset += line.len();
            continue;
        }
        let lower = logical.to_ascii_lowercase();
        if let Some((close, opener_end)) = literal_block(&lower)
            && (close != "[[/html]]"
                || last_html_close.is_some_and(|last| last > logical_start))
        {
            let mut block = LiteralBlock {
                close,
                quote_depth,
                start: logical_start,
                invalid_closer: false,
            };
            match literal_block_close(
                source,
                &lower,
                close,
                opener_end,
                logical_start,
                require_code_terminator,
            ) {
                LiteralBlockClose::Found(close_end) => {
                    ranges.push(logical_start..close_end);
                }
                LiteralBlockClose::Invalid => {
                    block.invalid_closer = true;
                    active = Some(block);
                }
                LiteralBlockClose::Absent => active = Some(block),
            }
        }
        offset += line.len();
    }

    if let Some(block) = active
        && !block.invalid_closer
    {
        let end = if block.close == "[[/code]]" {
            source[block.start..]
                .to_ascii_lowercase()
                .find("[[/div]]")
                .map_or(source.len(), |relative| block.start + relative)
        } else {
            source.len()
        };
        ranges.push(block.start..end);
    }
}

enum LiteralBlockClose {
    Found(usize),
    Invalid,
    Absent,
}

fn literal_block_close(
    source: &str,
    lower: &str,
    close: &str,
    from: usize,
    logical_start: usize,
    require_code_terminator: bool,
) -> LiteralBlockClose {
    let requires_terminator = require_code_terminator && close == "[[/code]]";
    let mut invalid = false;
    let mut search = from;
    while let Some(relative) = lower.get(search..).and_then(|tail| tail.find(close)) {
        let end = logical_start + search + relative + close.len();
        if !requires_terminator || literal_block_close_terminates(source, end) {
            return LiteralBlockClose::Found(end);
        }
        invalid = true;
        search += relative + close.len();
    }
    if invalid {
        LiteralBlockClose::Invalid
    } else {
        LiteralBlockClose::Absent
    }
}

fn literal_block_close_terminates(source: &str, end: usize) -> bool {
    matches!(
        source.as_bytes().get(end).copied(),
        None | Some(b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c)
    )
}

#[inline]
fn find_byte_pair(bytes: &[u8], b0: u8, b1: u8) -> Option<usize> {
    let mut index = 0;
    while index + 1 < bytes.len() {
        if bytes[index] == b0 && bytes[index + 1] == b1 {
            return Some(index);
        }
        index += 1;
    }
    None
}

fn literal_block(lower: &str) -> Option<(&'static str, usize)> {
    let marker = lower.strip_prefix("[[")?.trim_start();
    let close_rel = find_byte_pair(marker.as_bytes(), b']', b']')?;
    let head = &marker[..close_rel];
    let opener_end = find_byte_pair(lower.as_bytes(), b']', b']')? + 2;
    let close = match head.trim_end().split_ascii_whitespace().next()? {
        "code" => "[[/code]]",
        "html" => "[[/html]]",
        "raw" => "[[/raw]]",
        _ => return None,
    };
    Some((close, opener_end))
}

fn collect_same_line_paired_ranges(
    source: &str,
    opening: &str,
    closing: &str,
    ranges: &mut Vec<Range<usize>>,
) {
    let open_bytes = opening.as_bytes();
    let close_bytes = closing.as_bytes();
    let mut line_offset = 0usize;
    for line in source.split_inclusive('\n') {
        let bytes = line.as_bytes();
        let mut cursor = 0usize;
        while let Some(relative_start) = match open_bytes {
            [b0, b1] => find_byte_pair(&bytes[cursor..], *b0, *b1),
            _ => line[cursor..].find(opening),
        } {
            let start = cursor + relative_start;
            if opening == "@<" && start > 0 && bytes[start - 1] == b'@' {
                cursor = start + opening.len();
                continue;
            }
            let body_start = start + opening.len();
            let Some(relative_end) = (match close_bytes {
                [b0, b1] => find_byte_pair(&bytes[body_start..], *b0, *b1),
                _ => line[body_start..].find(closing),
            }) else {
                break;
            };
            if opening == "@<"
                && bytes[body_start..body_start + relative_end].contains(&0x1f)
            {
                cursor = body_start;
                continue;
            }
            let end = body_start + relative_end + closing.len();
            ranges.push(line_offset + start..line_offset + end);
            cursor = end;
            if opening == "@@" && closing == "@@" {
                while cursor < bytes.len() && bytes[cursor] == b'@' {
                    cursor += 1;
                }
                if cursor > end
                    && bytes.get(cursor) == Some(&b'<')
                    && let Some(relative_angle_end) =
                        find_byte_pair(&bytes[cursor + 1..], b'>', b'@')
                {
                    let angle_end = cursor + 1 + relative_angle_end + 2;
                    ranges.push(line_offset + cursor - 1..line_offset + angle_end);
                    cursor = angle_end;
                }
            }
        }
        line_offset += line.len();
    }
}

fn find_angle_raw_end(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start..start + 2) != Some(b"@<".as_slice()) {
        return None;
    }
    let body_start = start + 2;
    let line_end = bytes[body_start..]
        .iter()
        .position(|&b| b == b'\n')
        .map_or(bytes.len(), |rel| body_start + rel);
    let line_tail = &bytes[body_start..line_end];
    let rel_close = find_byte_pair(line_tail, b'>', b'@')?;
    if line_tail[..rel_close].contains(&0x1f) {
        return None;
    }
    Some(body_start + rel_close + 2)
}

fn ordinary_double_raw_closer_exists(bytes: &[u8], body_start: usize) -> bool {
    let Some(rel_close) = find_byte_pair(&bytes[body_start..], b'@', b'@') else {
        return false;
    };
    let close = body_start + rel_close;
    let Some(rel_nl) = bytes[body_start..].iter().position(|&b| b == b'\n') else {
        return true;
    };
    let nl = body_start + rel_nl;
    close < nl || close == nl + 1
}

fn body_contains_complete_angle_raw(body: &[u8]) -> bool {
    let mut cursor = 0usize;
    while let Some(rel_open) = find_byte_pair(&body[cursor..], b'@', b'<') {
        let open = cursor + rel_open;
        if find_angle_raw_end(body, open).is_some() {
            return true;
        }
        cursor = open + 2;
    }
    false
}

fn collect_wikidot_raw_ranges(source: &str, ranges: &mut Vec<Range<usize>>) {
    let bytes = source.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    let mut at_raw_boundary = false;

    while i < n {
        if bytes[i] != b'@' {
            let Some(rel_at) = bytes[i..].iter().position(|&b| b == b'@') else {
                break;
            };
            i += rel_at;
            at_raw_boundary = false;
        }

        if bytes.get(i..i + 2) == Some(b"@<".as_slice())
            && (at_raw_boundary || !(i > 0 && bytes[i - 1] == b'@'))
            && let Some(end) = find_angle_raw_end(bytes, i)
        {
            ranges.push(i..end);
            i = end;
            at_raw_boundary = true;
            continue;
        }

        if bytes.get(i..i + 2) != Some(b"@@".as_slice())
            || (!at_raw_boundary && i > 0 && bytes[i - 1] == b'@')
        {
            i += 1;
            at_raw_boundary = false;
            continue;
        }

        at_raw_boundary = false;
        let mut j = i;
        while j < n && bytes[j] == b'@' {
            j += 1;
        }
        let run = j - i;

        if find_angle_raw_end(bytes, j - 1).is_some()
            && (run >= 4 || !ordinary_double_raw_closer_exists(bytes, j))
        {
            i = j - 1;
            at_raw_boundary = true;
            continue;
        }

        if run > 2 {
            let close = find_byte_pair(&bytes[j..], b'@', b'@').map(|rel| j + rel);
            let line_end = bytes[j..]
                .iter()
                .position(|&b| b == b'\n')
                .map_or(n, |rel| j + rel);
            let close_run = match close {
                Some(close_pos) => {
                    let mut cr = close_pos;
                    while cr < n && bytes[cr] == b'@' {
                        cr += 1;
                    }
                    cr - close_pos
                }
                None => 0,
            };
            let later_run = if let Some(close_pos) = close
                && close_run <= 3
            {
                let scan = close_pos + close_run;
                scan < line_end
                    && find_byte_pair(&bytes[scan..line_end], b'@', b'@').is_some()
            } else {
                false
            };
            if close.is_none()
                || (run >= 4
                    && (close.is_some_and(|c| c >= line_end)
                        || close_run >= 4
                        || later_run))
            {
                i = j;
                continue;
            }
        }

        let Some(rel_close) = find_byte_pair(&bytes[j..], b'@', b'@') else {
            i = j;
            continue;
        };
        let close = j + rel_close;
        let mut k = close;
        while k < n && bytes[k] == b'@' {
            k += 1;
        }
        let close_run = k - close;
        let body = &bytes[j..close];

        if body.ends_with(b"\n")
            && body.iter().filter(|&&b| b == b'\n').count() == 1
            && close_run >= 2
        {
            ranges.push(i..k);
            i = k;
            continue;
        }

        if body.contains(&b'\n') {
            i = j;
            continue;
        }

        if (run == 2 || run == 3) && body_contains_complete_angle_raw(body) {
            ranges.push(i..k);
            i = k;
            continue;
        }

        let lead = run - 2;
        let trail = close_run - 2;
        if body.is_empty() || lead >= 2 {
            i = k;
            continue;
        }

        if trail >= 1 && find_angle_raw_end(bytes, k - 1).is_some() {
            ranges.push(i..k - 1);
            i = k - 1;
            at_raw_boundary = true;
            continue;
        }

        ranges.push(i..k);
        i = k;
    }
}

fn collect_cross_line_at_ranges(source: &str, ranges: &mut Vec<Range<usize>>) {
    let mut offset = 0usize;
    let mut previous_unclosed = None;
    for line in source.split_inclusive('\n') {
        let bytes = line.as_bytes();
        let mut cursor = 0usize;
        let mut unclosed = None;
        while let Some(relative_start) = find_byte_pair(&bytes[cursor..], b'@', b'@') {
            let start = cursor + relative_start;
            let body_start = start + 2;
            if let Some(relative_end) = find_byte_pair(&bytes[body_start..], b'@', b'@') {
                cursor = body_start + relative_end + 2;
                while cursor < bytes.len() && bytes[cursor] == b'@' {
                    cursor += 1;
                }
            } else {
                unclosed = Some(offset + start);
                break;
            }
        }
        if let Some(start) = previous_unclosed.take()
            && line.starts_with("@@")
        {
            ranges.push(start..offset + 2);
        }
        previous_unclosed = unclosed;
        offset += line.len();
    }
}

fn collect_module_comment_literal_ranges(
    source: &str,
    base: &LiteralRegionIndex,
    ranges: &mut Vec<Range<usize>>,
) {
    collect_module_ranges(source, base, ranges, true, false);
}

pub(crate) fn collect_wikidot_module_body_ranges(
    source: &str,
    base: &LiteralRegionIndex,
    ranges: &mut Vec<Range<usize>>,
) {
    collect_module_ranges(source, base, ranges, false, true);
}

fn collect_module_ranges(
    source: &str,
    base: &LiteralRegionIndex,
    ranges: &mut Vec<Range<usize>>,
    skip_bodyless: bool,
    require_nonblank_body: bool,
) {
    let mut stack: Vec<usize> = Vec::new();
    let mut offset = 0usize;
    let bytes = source.as_bytes();
    while offset < source.len() {
        let line_end = source[offset..]
            .find('\n')
            .map_or(source.len(), |rel| offset + rel + 1);
        let has_newline = line_end > offset && bytes[line_end - 1] == b'\n';
        let line_body = if has_newline {
            source[offset..line_end - 1]
                .strip_suffix('\r')
                .unwrap_or(&source[offset..line_end - 1])
        } else {
            source[offset..line_end]
                .strip_suffix('\r')
                .unwrap_or(&source[offset..line_end])
        };
        if !base.contains(offset) {
            if line_body
                .get(.."[[/module]]".len())
                .is_some_and(|head| head.eq_ignore_ascii_case("[[/module]]"))
            {
                if let Some(&body_start) = stack.last()
                    && offset > body_start
                {
                    stack.pop();
                    if !require_nonblank_body
                        || !source[body_start..offset].trim().is_empty()
                    {
                        ranges.push(body_start..offset);
                    }
                }
            } else if let Some(body_start) =
                module_opener_body_start(source, offset, skip_bodyless)
            {
                stack.push(body_start);
                offset = body_start;
                continue;
            }
        }
        offset = line_end;
    }
}

pub(crate) fn wikidot_module_name_range(
    source: &str,
    offset: usize,
) -> Option<Range<usize>> {
    let tail = source.get(offset..)?;
    if !tail
        .get(.."[[module".len())
        .is_some_and(|kw| kw.eq_ignore_ascii_case("[[module"))
    {
        return None;
    }
    let after_kw = &tail["[[module".len()..];
    let first = after_kw.bytes().next()?;
    if !first.is_ascii_whitespace() {
        return None;
    }
    let after_ws = after_kw.trim_start_matches(|c: char| c.is_ascii_whitespace());
    let name_len = after_ws
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'/'))
        .count();
    if name_len == 0 {
        return None;
    }
    let start = source.len() - after_ws.len();
    Some(start..start + name_len)
}

fn after_line_ended_block_closer(tail: &str) -> Option<&str> {
    let after_close = tail.strip_prefix("]]")?.trim_start_matches([' ', '\t']);
    after_close
        .strip_prefix("\r\n")
        .or_else(|| after_close.strip_prefix('\n'))
        .or_else(|| after_close.is_empty().then_some(after_close))
}

pub(crate) fn wikidot_line_ended_block_closers(
    source: &str,
) -> impl Iterator<Item = Range<usize>> {
    source.match_indices(']').filter_map(|(start, _)| {
        let rest = after_line_ended_block_closer(&source[start..])?;
        Some(start..source.len() - rest.len())
    })
}

fn module_opener_body_start(
    source: &str,
    offset: usize,
    skip_bodyless: bool,
) -> Option<usize> {
    let name = wikidot_module_name_range(source, offset)?;
    let after_name = &source[name.end..];
    if skip_bodyless
        && BODYLESS_MODULES
            .iter()
            .any(|bodyless| source[name.clone()].eq_ignore_ascii_case(bodyless))
    {
        return None;
    }
    let end = if after_name.starts_with("]]") {
        source.len() - after_line_ended_block_closer(after_name)?.len()
    } else if after_name
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_whitespace)
    {
        name.end + wikidot_line_ended_block_closers(after_name).next()?.end
    } else {
        return None;
    };
    (source.as_bytes()[end - 1] == b'\n').then_some(end)
}

fn form_opener_body_start(source: &str, opener_start: usize) -> Option<usize> {
    let tail = source.get(opener_start..)?;
    if !tail
        .get(.."[[form]]".len())
        .is_some_and(|head| head.eq_ignore_ascii_case("[[form]]"))
    {
        return None;
    }
    let line_start = source[..opener_start]
        .rfind(['\n', '\r'])
        .map_or(0, |index| index + 1);
    if line_start != opener_start {
        return None;
    }
    let after_open = opener_start + "[[form]]".len();
    let bytes = source.as_bytes();
    let mut pos = after_open;
    while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
        if bytes[pos] == b'\n' {
            return Some(pos + 1);
        }
        pos += 1;
    }
    None
}

fn last_html_close(source: &str) -> Option<usize> {
    const NAME: &[u8] = b"[[/html";
    let bytes = source.as_bytes();
    (0..bytes.len()).rev().find(|&at| {
        let rest = &bytes[at..];
        rest.get(..NAME.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(NAME))
            && rest[NAME.len()..].trim_ascii_start().starts_with(b"]]")
    })
}

fn contains_ascii_case_insensitive(haystack: &str, needle: &[u8]) -> bool {
    crate::text::find_ascii_case_insensitive(haystack.as_bytes(), needle, 0).is_some()
}

fn find_wikidot_form_closer(
    source: &str,
    body_start: usize,
    base: Option<&LiteralRegionIndex>,
    blocked: &[Range<usize>],
) -> Option<usize> {
    let mut search = body_start;
    while let Some(rel_close) = source[search..].find("\n[[/") {
        let close_start = search + rel_close + 1;
        let close_end = close_start + "[[/form]]".len();
        if source
            .get(close_start..close_end)
            .is_some_and(|head| head.eq_ignore_ascii_case("[[/form]]"))
        {
            if base.is_none_or(|regions| !regions.contains(close_start))
                && !ranges_contain(blocked, close_start)
            {
                return Some(close_end);
            }
            search = close_end;
        } else {
            search = close_start + "[[/".len();
        }
    }
    None
}

pub(crate) fn wikidot_form_block_end(source: &str, opener_start: usize) -> Option<usize> {
    let body_start = form_opener_body_start(source, opener_start)?;
    let code_ranges = if contains_ascii_case_insensitive(source, b"[[code") {
        crate::preproc::merge_sorted_ranges(crate::wikidot_code::active_ranges(source))
    } else {
        Vec::new()
    };
    if ranges_contain(&code_ranges, opener_start) {
        return None;
    }
    find_wikidot_form_closer(source, body_start, None, &code_ranges)
}

fn collect_wikidot_form_ranges(
    source: &str,
    blocked: &[Range<usize>],
    out: &mut Vec<Range<usize>>,
) {
    if !source.contains("\n[[/") || !contains_ascii_case_insensitive(source, b"[[form]]")
    {
        return;
    }
    let lower = source.to_ascii_lowercase();
    let mut cursor = 0usize;
    while let Some(rel_open) = lower[cursor..].find("[[form]]") {
        let open = cursor + rel_open;
        let after_open = open + "[[form]]".len();
        if ranges_contain(blocked, open) {
            cursor = after_open;
            continue;
        }
        let Some(body_start) = form_opener_body_start(source, open) else {
            cursor = after_open;
            continue;
        };
        if let Some(close_end) =
            find_wikidot_form_closer(source, body_start, None, blocked)
        {
            out.push(open..close_end);
            cursor = close_end;
        } else {
            break;
        }
    }
}

fn collect_wikidot_html_ranges(
    source: &str,
    blocked: &[Range<usize>],
    out: &mut Vec<Range<usize>>,
) {
    if !contains_ascii_case_insensitive(source, b"[[html")
        || !contains_ascii_case_insensitive(source, b"[[/html]]")
    {
        return;
    }
    let lower = source.to_ascii_lowercase();
    let bytes = source.as_bytes();
    let mut cursor = 0usize;
    while let Some(rel_open) = lower[cursor..].find("[[html") {
        let open = cursor + rel_open;
        let after_name = open + "[[html".len();
        if (open > 0 && bytes[open - 1] != b'\n')
            || ranges_contain(blocked, open)
            || !bytes
                .get(after_name)
                .is_some_and(|b| *b == b']' || b.is_ascii_whitespace())
        {
            cursor = after_name;
            continue;
        }
        let line_end = source[after_name..]
            .find('\n')
            .map_or(source.len(), |rel| after_name + rel);
        let Some(rel_head_end) = source[after_name..line_end].find("]]") else {
            cursor = after_name;
            continue;
        };
        let body_start = after_name + rel_head_end + 2;
        let mut search = body_start;
        let mut found_end = None;
        while let Some(rel_close) = lower[search..].find("[[/html]]") {
            let close_start = search + rel_close;
            let close_end = close_start + "[[/html]]".len();
            if !ranges_contain(blocked, close_start) {
                found_end = Some(close_end);
                break;
            }
            search = close_end;
        }
        if let Some(close_end) = found_end {
            out.push(open..close_end);
            cursor = close_end;
        } else {
            break;
        }
    }
}

pub(crate) fn wikidot_earlier_literal_ranges(
    source: &str,
    include_html: bool,
) -> Vec<Range<usize>> {
    if crate::work::metered() {
        return wikidot_earlier_literal_ranges_uncached(source, include_html);
    }
    let hit = EARLIER_LITERAL_CACHE.with(|cache| {
        cache
            .borrow()
            .as_ref()
            .filter(|entry| entry.text.as_ref() == source)
            .and_then(|entry| {
                if include_html {
                    entry.with_html.clone()
                } else {
                    entry.without_html.clone()
                }
            })
    });
    if let Some(hit) = hit {
        return hit;
    }
    let ranges = wikidot_earlier_literal_ranges_uncached(source, include_html);
    EARLIER_LITERAL_CACHE.with(|cache| {
        let mut borrowed = cache.borrow_mut();
        let entry = earlier_literal_entry(&mut borrowed, source);
        if include_html {
            entry.with_html = Some(ranges.clone());
        } else {
            entry.without_html = Some(ranges.clone());
        }
    });
    ranges
}

fn wikidot_earlier_literal_ranges_uncached(
    source: &str,
    include_html: bool,
) -> Vec<Range<usize>> {
    let has_code = contains_ascii_case_insensitive(source, b"[[code");
    let has_form = contains_ascii_case_insensitive(source, b"[[form]]");
    let has_html = include_html && contains_ascii_case_insensitive(source, b"[[html");
    if !has_code && !has_form && !has_html {
        return Vec::new();
    }
    let mut ranges = if has_code {
        crate::preproc::merge_sorted_ranges(crate::wikidot_code::active_ranges(source))
    } else {
        Vec::new()
    };
    if has_form {
        let mut form_ranges = Vec::new();
        collect_wikidot_form_ranges(source, &ranges, &mut form_ranges);
        if !form_ranges.is_empty() {
            ranges.extend(form_ranges);
            ranges = crate::preproc::merge_sorted_ranges(ranges);
        }
    }
    if has_html {
        let mut html_ranges = Vec::new();
        collect_wikidot_html_ranges(source, &ranges, &mut html_ranges);
        if !html_ranges.is_empty() {
            ranges.extend(html_ranges);
            ranges = crate::preproc::merge_sorted_ranges(ranges);
        }
    }
    ranges
}

fn collect_form_body_ranges(
    source: &str,
    base: &LiteralRegionIndex,
    ranges: &mut Vec<Range<usize>>,
) {
    if !source.contains("\n[[/") {
        return;
    }
    let lower = source.to_ascii_lowercase();
    let mut cursor = 0usize;
    while let Some(rel_open) = lower[cursor..].find("[[form]]") {
        let open = cursor + rel_open;
        let after_open = open + "[[form]]".len();
        if base.contains(open) {
            cursor = after_open;
            continue;
        }
        let Some(body_start) = form_opener_body_start(source, open) else {
            cursor = after_open;
            continue;
        };
        if let Some(close_end) =
            find_wikidot_form_closer(source, body_start, Some(base), &[])
        {
            ranges.push(open..close_end);
            cursor = close_end;
        } else {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexes_code_html_raw_and_escape_regions() {
        let source = concat!(
            "outside\n",
            "[[code]]\ncode-example\n[[/code]]\n",
            "> [[html]]\n> html-example\n> [[/html]]\n",
            "[[raw]]\nraw-example\n[[/raw]]\n",
            "@@escaped-example@@\n",
            "[!-- comment-example --]\n",
            "<code>html-code-example</code>\n",
            "<pre><pre>nested-pre-example</pre></pre>\n",
            r#"<div class="code"><div>panel-example</div></div>"#,
        );
        let index = LiteralRegionIndex::new(source);

        assert!(!index.contains(source.find("outside").unwrap()));
        for needle in [
            "code-example",
            "html-example",
            "raw-example",
            "escaped-example",
        ] {
            assert!(index.contains(source.find(needle).unwrap()), "{needle}");
        }
        for needle in [
            "comment-example",
            "html-code-example",
            "nested-pre-example",
            "panel-example",
        ] {
            assert!(!index.contains(source.find(needle).unwrap()), "{needle}");
        }
    }

    #[test]
    fn ends_literal_region_at_exact_closer_boundary() {
        let source = "[[code]]inside[[/code]]outside";
        let index = LiteralRegionIndex::new(source);

        assert!(index.contains(source.find("inside").unwrap()));
        assert!(!index.contains(source.find("outside").unwrap()));
    }

    #[test]
    fn nested_code_keeps_the_complete_outer_body_literal() {
        let source = concat!(
            "[[code]]\n",
            "[[code]]\ninner\n[[/code]]\n",
            "[[#expr 1 + 1]]\n",
            "[[/code]]\n",
            "outside",
        );
        let index = LiteralRegionIndex::new(source);

        assert!(index.contains(source.find("[[#expr").unwrap()));
        assert!(!index.contains(source.find("outside").unwrap()));
    }

    #[test]
    fn inline_escape_regions_require_a_same_line_closer() {
        let source = concat!(
            "closed @@inside@@ outside\n",
            "unclosed @@not-inside...\n",
            "later @@ still-outside...\n",
        );
        let index = LiteralRegionIndex::new(source);

        assert!(index.contains(source.find("inside").unwrap()));
        assert!(!index.contains(source.find("not-inside").unwrap()));
        assert!(!index.contains(source.find("still-outside").unwrap()));
    }

    #[test]
    fn shallower_quote_ends_unclosed_quoted_literal_candidate() {
        let source = "> [[code]]\n> inside\noutside";
        let index = LiteralRegionIndex::new(source);

        assert!(index.contains(source.find("inside").unwrap()));
        assert!(!index.contains(source.find("outside").unwrap()));
    }

    #[test]
    fn leaves_html_attributes_and_following_text_outside_literal_body() {
        let source =
            r#"<code data-example="marker">outside</code> marker <textarea>body"#;
        let index = LiteralRegionIndex::new(source);
        let markers = source
            .match_indices("marker")
            .map(|(offset, _)| offset)
            .collect::<Vec<_>>();

        assert!(!index.contains(markers[0]));
        assert!(!index.contains(source.find("outside").unwrap()));
        assert!(!index.contains(markers[1]));
        assert!(!index.contains(source.find("body").unwrap()));
    }

    #[test]
    fn unclosed_html_tag_does_not_zone_out_the_tail() {
        let source = concat!(
            "[[div]]\n",
            "marker <code> unclosed\n",
            "[[/div]]\n",
            "after",
        );
        let index = LiteralRegionIndex::new(source);

        assert!(index.ranges.is_empty());
        assert!(!index.contains(source.find("unclosed").unwrap()));
        assert!(!index.contains(source.find("[[/div]]").unwrap()));
        assert!(!index.contains(source.find("after").unwrap()));
    }

    #[test]
    fn merges_nested_ranges_into_an_unclosed_wikidot_literal_block() {
        let source = "[[code]]@@inside@@[!-- comment --]";
        let index = LiteralRegionIndex::new(source);

        assert_eq!(index.ranges, vec![0..source.len()]);
        assert!(index.contains(source.find("inside").unwrap()));
        assert!(index.contains(source.find("comment").unwrap()));
    }

    #[test]
    fn ignores_non_literal_and_unclosed_html_tags() {
        let source = "<!doctype html><span>outside</span><code";
        let index = LiteralRegionIndex::new(source);

        assert!(!index.contains(source.find("outside").unwrap()));
        assert!(index.ranges.is_empty());
    }

    #[test]
    fn angle_raw_regions_cover_a_same_line_closer() {
        let source = "outside @<inside>@ outside\nunclosed @<not-inside...\n@<a>@<b>@";
        let index = LiteralRegionIndex::new(source);

        assert!(!index.contains(source.find("outside").unwrap()));
        assert!(index.contains(source.find("inside").unwrap()));
        assert!(!index.contains(source.find("not-inside").unwrap()));
        assert!(index.contains(source.find("@<a>").unwrap()));
        assert!(index.contains(source.find("@<b>").unwrap()));
    }

    #[test]
    fn for_comments_protects_closed_module_and_form_bodies_only() {
        let source = concat!(
            "[[module CSS]]\n[!-- keep-css --]\n[[/module]]\n",
            "[[module ListPages]]\n[!-- keep-lp --]\n[[/module]]\n",
            "[[module CSS]]\n[!-- strip-unclosed-css --]\n",
            "[[module ListPages]]\n[!-- keep-nested-lp --]\n[[/module]]\n",
            "[[form]]\n[!-- keep-form --]\n[[/form]]\n",
            "[[form]]\n[!-- strip-unclosed-form --]\n",
            "<code>[!-- strip-raw-html --]</code>\n",
        );
        let index = LiteralRegionIndex::for_comments(source);

        for kept in ["keep-css", "keep-lp", "keep-nested-lp", "keep-form"] {
            assert!(index.contains(source.find(kept).unwrap()), "{kept}");
        }
        for stripped in [
            "strip-unclosed-css",
            "strip-unclosed-form",
            "strip-raw-html",
        ] {
            assert!(
                !index.contains(source.find(stripped).unwrap()),
                "{stripped}"
            );
        }
    }

    #[test]
    fn for_comments_ignores_bodyless_module_openers() {
        let source = concat!(
            "[[module rate]]\n",
            "\n",
            "[!-- strip-rate-comment --]\n",
            "\n",
            "[[/module]]\n",
        );
        let index = LiteralRegionIndex::for_comments(source);
        assert!(!index.contains(source.find("strip-rate-comment").unwrap()));

        let source = concat!(
            "[[module pagetree]]\n",
            "[!-- strip-pagetree-comment --]\n",
            "[[/module]]\n",
        );
        let index = LiteralRegionIndex::for_comments(source);
        assert!(!index.contains(source.find("strip-pagetree-comment").unwrap()));
    }

    #[test]
    fn for_parser_functions_tracks_code_owner_spans() {
        for source in [
            "[[code]][[#expr 1+1]][[/code]]\n",
            "[[code\n]][[#expr 1+1]][[/code]]",
            "[[code\x0b]][[#expr 1+1]][[/code]]",
            "[[code]]x[[/code]]y\n[[#expr 9+9]]\n[[/code]] ",
        ] {
            let index = LiteralRegionIndex::for_parser_functions(source);
            assert!(
                index.contains(source.find("[[#expr").unwrap()),
                "{source:?}",
            );
        }

        let source = "[[code]][[#expr 1+1]][[/code]]|";
        let index = LiteralRegionIndex::for_parser_functions(source);
        assert!(!index.contains(source.find("[[#expr").unwrap()));
    }

    #[test]
    fn for_parser_functions_leaves_unowned_blocks_outside() {
        for source in [
            "[[code]]\n[[#expr 1+1]]",
            "[[raw]]\n[[#expr 1+1]]",
            "[[html]]\n[[#expr 1+1]]",
            "> [[html]]\n> [[#expr 1+1]]\n> [[/html]]",
        ] {
            let index = LiteralRegionIndex::for_parser_functions(source);
            assert!(
                !index.contains(source.find("[[#expr").unwrap()),
                "{source:?}",
            );
        }
    }

    #[test]
    fn for_parser_functions_keeps_rawold_spans_literal() {
        let source = "``[[#expr 1+1]]``";
        let index = LiteralRegionIndex::for_parser_functions(source);
        assert!(index.contains(source.find("[[#expr").unwrap()));
    }

    #[test]
    fn for_parser_functions_ignores_unclosed_html_inside_code_blocks() {
        let source = concat!(
            "[[code]]\n",
            "[[html]]\n",
            "[[/code]]\n",
            "[[#expr 1+1]]\n",
            "[[/html]]",
        );
        let index = LiteralRegionIndex::for_parser_functions(source);
        assert!(index.contains(source.find("[[html]]").unwrap()));
        assert!(!index.contains(source.find("[[#expr").unwrap()));

        let typed = concat!(
            "[[code type=\"html\"]]\n",
            "[[html]]\n",
            "[[/code]]\n",
            "[[#expr 3+4]]\n",
            "[[/html]]",
        );
        let typed_index = LiteralRegionIndex::for_parser_functions(typed);
        assert!(!typed_index.contains(typed.find("[[#expr").unwrap()));

        let real_html = "[[html]]\n[[#expr 1+1]]\n[[/html]]";
        let real_index = LiteralRegionIndex::for_parser_functions(real_html);
        assert!(real_index.contains(real_html.find("[[#expr").unwrap()));
    }

    #[test]
    fn unclosed_form_lines_do_not_trigger_quadratic_scan() {
        let source = format!("{}\n[[/div]]\n[[#expr 1+1]]", "[[form]]\n".repeat(4000));
        let index = LiteralRegionIndex::for_parser_functions(&source);
        assert!(!index.contains(source.find("[[#expr").unwrap()));
    }

    #[test]
    fn for_typography_ignores_unclosed_code_html_and_raw_blocks() {
        for source in [
            "[[code]]\n``a'' <<d>>",
            "[[code]]\n``a''\n[[/div]]\n``b''",
            "[[html]]\n``a'' <<d>>",
            "[[raw]]\n``a'' <<d>>",
            "> [[code]]\n> ``a'' <<d>>\noutside",
            "> [[html]]\n> ``a'' <<d>>\noutside",
        ] {
            let index = LiteralRegionIndex::for_typography(source);
            assert!(!index.contains(source.find("``a''").unwrap()), "{source:?}",);
        }

        let unclosed_code_before_html = concat!(
            "[[code]]\n",
            "``before''\n",
            "[[html]]\n",
            "<p>``inside''</p>\n",
            "[[/html]]\n",
            "``after''",
        );
        let index = LiteralRegionIndex::for_typography(unclosed_code_before_html);
        assert!(!index.contains(unclosed_code_before_html.find("``before''").unwrap()));
        assert!(index.contains(unclosed_code_before_html.find("``inside''").unwrap()));
        assert!(!index.contains(unclosed_code_before_html.find("``after''").unwrap()));

        let unclosed_html_before_code = concat!(
            "[[html]]\n",
            "``before''\n",
            "[[code]]\n",
            "``inside''\n",
            "[[/code]]\n",
            "``after''",
        );
        let index = LiteralRegionIndex::for_typography(unclosed_html_before_code);
        assert!(!index.contains(unclosed_html_before_code.find("``before''").unwrap()));
        assert!(index.contains(unclosed_html_before_code.find("``inside''").unwrap()));
        assert!(!index.contains(unclosed_html_before_code.find("``after''").unwrap()));

        let many_unclosed = format!("{}``tail''", "[[code]]\n".repeat(4000));
        let index = LiteralRegionIndex::for_typography(&many_unclosed);
        assert!(!index.contains(many_unclosed.find("``tail''").unwrap()));
    }

    #[test]
    fn for_parser_functions_tracks_wikidot_raw_angle_and_crossline_spans() {
        for source in [
            "[[iftags zz]]a@<x[[/iftags]]y>@b",
            "[[iftags zz]]a@@<x[[/iftags]]y>@b",
            "[[iftags zz]]a@@@<x[[/iftags]]y>@b",
            "[[iftags zz]]a@@@@<x[[/iftags]]y>@b",
            "[[iftags zz]]a@@@@<x[[/iftags]]y>@b@@c",
            "[[iftags zz]]a@<>@@<x[[/iftags]]y>@b",
            "[[iftags zz]]a@<1>@@<x[[/iftags]]y>@b",
            "[[iftags zz]]a@@x[[/iftags]]y\n@@b",
        ] {
            let index = LiteralRegionIndex::for_parser_functions(source);
            assert!(
                index.contains(source.find("[[/iftags]]").unwrap()),
                "expected raw span to shield closer in {source:?}",
            );
        }

        let cancelled = "[[iftags zz]]@@@@x[[/iftags]]y@@";
        let cancelled_index = LiteralRegionIndex::for_parser_functions(cancelled);
        assert!(!cancelled_index.contains(cancelled.find("[[/iftags]]").unwrap()));
    }

    #[test]
    fn typography_ignores_invalid_code_openers_and_closers() {
        for source in [
            "[[code type=\"txt\"]]\n<<a -- b>>\n[[/code]]**",
            "[[code type=\"txt\"]]\n<<a -- b>>\n[[/code]]##",
            "  [[code type=\"txt\"]]\n<<a -- b>>\n[[/code]]",
            "> [[code type=\"txt\"]]\n> <<a -- b>>\n> [[/code]]",
        ] {
            let index = LiteralRegionIndex::for_typography(source);
            assert!(
                !index.contains(source.find("<<a").unwrap()),
                "invalid code block should not shield typography in {source:?}",
            );
        }
    }
}

#[cfg(test)]
mod targeted_literal_tests {
    use super::*;

    #[test]
    fn literal_region_constructors_cover_comment_and_block_edges() {
        let sources = [
            "[[code]]x[[/code]]",
            "[[code]]unclosed",
            "[[code type=\"x\"]]y[[/code]]",
            "[[html]]x[[/html]]",
            "[[html]]x",
            "[[form]]x[[/form]]",
            "[[form]]x",
            "[[module x]]",
            "[[module x]]y[[/module]]",
            "[[raw]]x[[/raw]]",
            "[[nowiki]]x[[/nowiki]]",
            "[[!-- c --]] [[$x$]]",
            "[!-- unclosed",
            "[!-- a [!-- nested --] b --]",
            "[[footnote]]x[[/footnote]]",
            "[[include x]]",
            "[[#if 1|a|b]]",
            "plain text",
            "",
            "[[code]][![--x--]]][[/code]]",
            "[!-- [[code]] --]",
            "[[form]][![--x--]]][[/form]]",
            "[[module]][![--x--]]][[/module]]",
            "[[html]][![--x--]]][[/html]]",
            "[[math]]x[[/math]]",
            "[[math]]x",
        ];
        for source in sources {
            let base = LiteralRegionIndex::new(source);
            let comments = LiteralRegionIndex::for_comments(source);
            let functions = LiteralRegionIndex::for_parser_functions(source);
            let post = LiteralRegionIndex::for_post_comment_parser_functions(source);
            for index in [&base, &comments, &functions, &post] {
                let _ = index.contains(0);
                let _ = index.ranges().len();
                let _ = wikidot_earlier_literal_ranges(source, true).len();
            }
        }
        assert!(
            LiteralRegionIndex::for_post_comment_parser_functions(
                "[!-- comment --] [[$x$]]"
            )
            .contains(0)
        );
    }
}

#[cfg(test)]
mod targeted_literal_edge_tests {
    use super::*;

    #[test]
    fn post_comment_parser_function_ranges_skip_literal_comment_openers() {
        let source = "[[code]]\n[!--x--]\n[[/code]]\n[!--y--]";
        let index = LiteralRegionIndex::for_post_comment_parser_functions(source);
        assert!(index.contains(source.find("y").unwrap()));

        let nested = "[!--a\n[[code]]\n--] x\n[[/code]]\n--]";
        let index = LiteralRegionIndex::for_post_comment_parser_functions(nested);
        assert!(index.contains(nested.find('x').unwrap()));

        let quoted = "> [[html]]\n> [[html]]\n";
        let index = LiteralRegionIndex::for_comments(quoted);
        assert!(index.ranges.is_empty());
    }

    #[test]
    fn parser_function_footnote_ranges_require_spaced_names_and_skip_literal_closes() {
        for source in [
            "[[#ifexprX 1]] [[footnote]]",
            "[[#ifX 1]] [[footnote]]",
            "[[#if x ]] [[footnote]]",
        ] {
            assert!(
                LiteralRegionIndex::new(source).ranges().is_empty(),
                "{source}"
            );
        }
        let source = "[[#if x\n[[code]]\n]]\n[[/code]]\n[[footnote]]";
        let index = LiteralRegionIndex::new(source);
        assert!(index.contains(source.find("[[footnote]]").unwrap()));
    }

    #[test]
    fn closed_literal_cache_and_unclosed_invalid_closers_are_exercised() {
        let repeated = "> [[code]]\n> a\n> [[code]]\n> b\n";
        assert!(
            LiteralRegionIndex::for_comments(repeated)
                .ranges()
                .is_empty()
        );

        let quoted = "> [[code]]\n> [[/code]]x\noutside";
        let mut ranges = Vec::new();
        collect_wikidot_literal_blocks(quoted, &mut ranges, true);
        assert!(ranges.is_empty());

        let opener_invalid = "[[code]] [[/code]]x\noutside";
        let mut ranges = Vec::new();
        collect_wikidot_literal_blocks(opener_invalid, &mut ranges, true);
        assert!(ranges.is_empty());
    }

    #[test]
    fn same_line_paired_ranges_support_non_pair_delimiters() {
        let source = "a@@@b@@@c";
        let mut ranges = Vec::new();
        collect_same_line_paired_ranges(source, "@@@", "@@@", &mut ranges);
        assert_eq!(ranges, vec![1..8]);
    }

    #[test]
    fn module_form_and_html_collectors_cover_blocked_and_body_branches() {
        let source = "[[module foo]]\nbody\n[[/module]]\n";
        let base = LiteralRegionIndex::default();
        let mut ranges = Vec::new();
        collect_wikidot_module_body_ranges(source, &base, &mut ranges);
        assert_eq!(ranges.len(), 1);
        assert_eq!(&source[ranges[0].clone()], "body\n");

        let form = "[[code]]\n[[form]]\n[[/form]]\n[[/code]]";
        let opener = form.find("[[form]]").unwrap();
        assert_eq!(wikidot_form_block_end(form, opener), None);

        let blocked_form = "x[[form]]\n[[/form]]";
        let mut ranges = Vec::new();
        collect_wikidot_form_ranges(
            blocked_form,
            std::slice::from_ref(&(1..9)),
            &mut ranges,
        );
        assert!(ranges.is_empty());

        let html = "[[html]]\nbody\n[[/html]]\n[[/html]]\n";
        let first_close = html.find("[[/html]]").unwrap();
        let mut ranges = Vec::new();
        collect_wikidot_html_ranges(
            html,
            std::slice::from_ref(&(first_close..first_close + 9)),
            &mut ranges,
        );
        assert_eq!(ranges, vec![0..html.len() - 1]);

        let blank = "[[module foo]]\n\n[[/module]]\n";
        let mut ranges = Vec::new();
        collect_wikidot_module_body_ranges(
            blank,
            &LiteralRegionIndex::default(),
            &mut ranges,
        );
        assert!(ranges.is_empty());
    }
    #[test]
    fn literal_index_cache_hits_and_evicts_per_variant() {
        let text = "x\n[[code]]\nbody\n[[/code]]\ny -- z...";
        let first = LiteralRegionIndex::new(text);
        let second = LiteralRegionIndex::new(text);
        assert_eq!(first.ranges().len(), second.ranges().len());
        let typo_first = LiteralRegionIndex::for_typography(text);
        let typo_second = LiteralRegionIndex::for_typography(text);
        assert_eq!(typo_first.ranges().len(), typo_second.ranges().len());
        let _ = LiteralRegionIndex::new("unrelated text");
        let third = LiteralRegionIndex::new(text);
        assert_eq!(first.ranges().len(), third.ranges().len());
    }
}
