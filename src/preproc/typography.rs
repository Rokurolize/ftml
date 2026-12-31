/*
 * preproc/typography.rs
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
use super::{Replacer, index_in_ranges, range_crosses_seam};
use crate::parsing::Token;
use regex::Regex;
use std::ops::Range;
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WikidotSeamEdit {
    pub range: Range<usize>,
    pub replacement: &'static str,
}

static SINGLE_QUOTES: LazyLock<Replacer> = LazyLock::new(|| Replacer::RegexSurround {
    regex: Regex::new(r"(?s)`(.*?)'").unwrap(),
    begin: "\u{2018}",
    end: "\u{2019}",
});

static DOUBLE_QUOTES: LazyLock<Replacer> = LazyLock::new(|| Replacer::RegexSurround {
    regex: Regex::new(r"(?s)``(.*?)''").unwrap(),
    begin: "\u{201c}",
    end: "\u{201d}",
});

static LOW_DOUBLE_QUOTES: LazyLock<Replacer> =
    LazyLock::new(|| Replacer::RegexSurround {
        regex: Regex::new(r"(?s),,(.*?)''").unwrap(),
        begin: "\u{201e}",
        end: "\u{201d}",
    });

static NATIVE_SINGLE_QUOTES: LazyLock<Replacer> =
    LazyLock::new(|| Replacer::RegexSurround {
        regex: Regex::new(r"`(.*?)'").unwrap(),
        begin: "\u{2018}",
        end: "\u{2019}",
    });

static NATIVE_DOUBLE_QUOTES: LazyLock<Replacer> =
    LazyLock::new(|| Replacer::RegexSurround {
        regex: Regex::new(r"``(.*?)''").unwrap(),
        begin: "\u{201c}",
        end: "\u{201d}",
    });

static NATIVE_LOW_DOUBLE_QUOTES: LazyLock<Replacer> =
    LazyLock::new(|| Replacer::RegexSurround {
        regex: Regex::new(r",,(.*?)''").unwrap(),
        begin: "\u{201e}",
        end: "\u{201d}",
    });

pub(crate) const WIKIDOT_LEFT_GUILLEMET_SENTINEL: char = '\u{fdd0}';
pub(crate) const WIKIDOT_RIGHT_GUILLEMET_SENTINEL: char = '\u{fdd1}';
pub(crate) const WIKIDOT_LITERAL_EM_DASH_SENTINEL: char = '\u{fdd2}';
pub(crate) const WIKIDOT_TYPOGRAPHY_NBSP_SENTINEL: char = '\u{fdd3}';
pub(crate) const WIKIDOT_STRIPPED_FFFD_SENTINEL: char = '\u{fdd4}';
pub(crate) const WIKIDOT_LITERAL_LSQUO_SENTINEL: char = '\u{fdd6}';
pub(crate) const WIKIDOT_LITERAL_RSQUO_SENTINEL: char = '\u{fdd7}';
pub(crate) const WIKIDOT_LITERAL_LDQUO_SENTINEL: char = '\u{fdd8}';
pub(crate) const WIKIDOT_LITERAL_RDQUO_SENTINEL: char = '\u{fdd9}';
pub(crate) const WIKIDOT_LITERAL_BDQUO_SENTINEL: char = '\u{fdda}';
pub(crate) const WIKIDOT_LITERAL_ELLIPSIS_SENTINEL: char = '\u{fddb}';
pub(crate) const WIKIDOT_LEFT_GUILLEMET_SENTINEL_STR: &str = "\u{fdd0}";
pub(crate) const WIKIDOT_RIGHT_GUILLEMET_SENTINEL_STR: &str = "\u{fdd1}";

pub(crate) fn wikidot_literal_typography_to_sentinel(ch: char) -> Option<char> {
    match ch {
        '\u{2014}' => Some(WIKIDOT_LITERAL_EM_DASH_SENTINEL),
        '\u{2018}' => Some(WIKIDOT_LITERAL_LSQUO_SENTINEL),
        '\u{2019}' => Some(WIKIDOT_LITERAL_RSQUO_SENTINEL),
        '\u{201c}' => Some(WIKIDOT_LITERAL_LDQUO_SENTINEL),
        '\u{201d}' => Some(WIKIDOT_LITERAL_RDQUO_SENTINEL),
        '\u{201e}' => Some(WIKIDOT_LITERAL_BDQUO_SENTINEL),
        '\u{2026}' => Some(WIKIDOT_LITERAL_ELLIPSIS_SENTINEL),
        _ => None,
    }
}

pub(crate) fn wikidot_literal_typography_from_sentinel(ch: char) -> Option<char> {
    match ch {
        WIKIDOT_LITERAL_EM_DASH_SENTINEL => Some('\u{2014}'),
        WIKIDOT_LITERAL_LSQUO_SENTINEL => Some('\u{2018}'),
        WIKIDOT_LITERAL_RSQUO_SENTINEL => Some('\u{2019}'),
        WIKIDOT_LITERAL_LDQUO_SENTINEL => Some('\u{201c}'),
        WIKIDOT_LITERAL_RDQUO_SENTINEL => Some('\u{201d}'),
        WIKIDOT_LITERAL_BDQUO_SENTINEL => Some('\u{201e}'),
        WIKIDOT_LITERAL_ELLIPSIS_SENTINEL => Some('\u{2026}'),
        _ => None,
    }
}

pub(crate) fn restore_wikidot_literal_typography_sentinels(
    s: &str,
) -> std::borrow::Cow<'_, str> {
    if !s
        .chars()
        .any(|ch| wikidot_literal_typography_from_sentinel(ch).is_some())
    {
        return std::borrow::Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        out.push(wikidot_literal_typography_from_sentinel(ch).unwrap_or(ch));
    }
    std::borrow::Cow::Owned(out)
}

static LEFT_ANGLE_QUOTES: LazyLock<Replacer> = LazyLock::new(|| Replacer::RegexReplace {
    regex: Regex::new(r"<<").unwrap(),
    replacement: WIKIDOT_LEFT_GUILLEMET_SENTINEL_STR,
});

static NUMBER_UNITS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?x)
        (?P<number>[0-9])\x20
        (?P<unit>
            (?:[pmcdhkMGT]|µ|&micro;|&\#0*181;|&\#[xX]0*[Bb]5;)?
            (?:mol|rad|Hz|Pa|Wb|lm|lx|Bq|Gy|Sv|kat|cd|Ohm|Ω|&Omega;|&\#0*937;|&\#[xX]0*3[Aa]9;|[mgstAKNJWCVFSTHBL])
            |
            [kKMGT]?(?:[oBb](?:ps)?|flops)
            |
            ¢|&cent;|&\#0*162;|&\#[xX]0*[Aa]2;
            |
            M?(?:£|&pound;|&\#0*163;|&\#[xX]0*[Aa]3;|¥|&yen;|&\#0*165;|&\#[xX]0*[Aa]5;|€|&euro;|&\#0*8364;|&\#[xX]0*20[Aa][Cc];)
            |
            (?:°|&deg;|&\#0*176;|&\#[xX]0*[Bb]0;)[CF]?
            |
            %|pt|pi|M?px|em|en|gal|lb|[NSEOW]|[NS][EOW]|ha|mbar
        )
        (?P<boundary>[^a-zA-Z0-9]|\z)",
    )
    .unwrap()
});

static WIKIDOT_NUMERIC_SIZE_HEAD: LazyLock<Regex> = LazyLock::new(|| {
    regex::RegexBuilder::new(
        r"\[\[(?i:size)[ \t\x0B\x0C]+(?P<value>[0-9.]{1,5}(?:em|px|%))[ \t\x0B\x0C]*\]\]",
    )
    .build()
    .unwrap()
});

static WIKIDOT_SIZE_CLOSER: LazyLock<Regex> = LazyLock::new(|| {
    regex::RegexBuilder::new(r"\[\[/size\]\]")
        .case_insensitive(true)
        .build()
        .unwrap()
});

static TIGHT_HORIZONTAL_ELLIPSIS: LazyLock<Replacer> =
    LazyLock::new(|| Replacer::RegexReplace {
        regex: Regex::new(r"(?<repl>\.\.\.)").unwrap(),
        replacement: "\u{2026}",
    });

static SPACED_HORIZONTAL_ELLIPSIS: LazyLock<Replacer> =
    LazyLock::new(|| Replacer::RegexReplace {
        regex: Regex::new(r"(?<repl>\. \. \.)").unwrap(),
        replacement: "\u{2026}",
    });

fn replace_horizontal_ellipsis(text: &mut String, buffer: &mut String) {
    TIGHT_HORIZONTAL_ELLIPSIS.replace(text, buffer);
    SPACED_HORIZONTAL_ELLIPSIS.replace(text, buffer);
}

fn horizontal_ellipsis_ranges(text: &str) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = TIGHT_HORIZONTAL_ELLIPSIS
        .regex()
        .find_iter(text)
        .map(|m| m.range())
        .collect();
    let tight_count = ranges.len();
    for m in SPACED_HORIZONTAL_ELLIPSIS.regex().find_iter(text) {
        let range = m.range();
        let overlaps_tight = ranges[..tight_count]
            .iter()
            .any(|tight| tight.start < range.end && range.start < tight.end);
        if !overlaps_tight {
            ranges.push(range);
        }
    }
    ranges.sort_unstable_by_key(|range| (range.start, range.end));
    ranges
}

struct WikidotQuoteLine {
    range: Range<usize>,
    is_boundary: bool,
    continues_item: bool,
    continued: bool,
    quote_depth: usize,
}

fn wikidot_quote_boundary_lines(text: &str) -> Vec<WikidotQuoteLine> {
    let mut lines = Vec::new();
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        crate::work::record_work(1);
        let content = line.strip_suffix('\n').unwrap_or(line);
        let content = content.strip_suffix('\r').unwrap_or(content);
        let mut body = content;
        let mut quote_depth = 0usize;
        while let Some(rest) = body.strip_prefix('>') {
            crate::work::record_work(1);
            quote_depth += 1;
            body = rest.trim_start_matches([' ', '\t']);
        }
        let plus_count = body.bytes().take_while(|byte| *byte == b'+').count();
        let heading = (1..=6).contains(&plus_count)
            && matches!(body.as_bytes().get(plus_count), Some(b' ' | b'\t'));
        let centered = matches!(body.as_bytes(), [b'=', b' ' | b'\t', ..]);
        let trimmed_start = body.trim_start_matches([' ', '\t']);
        let list_item =
            matches!(trimmed_start.as_bytes(), [b'*' | b'#', b' ' | b'\t', ..]);
        let trimmed = trimmed_start.trim_end_matches([' ', '\t']);
        let horizontal_rule =
            trimmed.len() >= 4 && trimmed.bytes().all(|byte| byte == b'-');
        let simple_table = trimmed_start.starts_with("||");
        lines.push(WikidotQuoteLine {
            range: offset..offset + line.len(),
            is_boundary: heading
                || centered
                || list_item
                || horizontal_rule
                || simple_table,
            continues_item: (list_item || simple_table) && content.ends_with(" _"),
            continued: content.ends_with(" _"),
            quote_depth,
        });
        offset += line.len();
    }
    lines
}

fn wikidot_quote_line_index(lines: &[WikidotQuoteLine], offset: usize) -> Option<usize> {
    let index = lines.partition_point(|line| line.range.end <= offset);
    lines
        .get(index)
        .filter(|line| line.range.start <= offset)
        .map(|_| index)
}

fn wikidot_quote_crosses_boundary(
    lines: &[WikidotQuoteLine],
    start: usize,
    end: usize,
) -> bool {
    let (Some(open_idx), Some(close_idx)) = (
        wikidot_quote_line_index(lines, start),
        wikidot_quote_line_index(lines, end.saturating_sub(1)),
    ) else {
        return false;
    };
    if open_idx == close_idx {
        return false;
    }
    let open = &lines[open_idx];
    let item_ends = open.is_boundary
        && !(open.continues_item
            && lines[open_idx + 1..close_idx]
                .iter()
                .all(|line| line.continued));
    item_ends
        || lines[open_idx + 1..=close_idx]
            .iter()
            .any(|line| line.is_boundary || line.quote_depth != open.quote_depth)
}

struct WikidotQuoteSpec {
    open: &'static str,
    close: &'static str,
    begin: &'static str,
    end: &'static str,
    include_subscripts: bool,
}

const WIKIDOT_DOUBLE_QUOTE_SPEC: WikidotQuoteSpec = WikidotQuoteSpec {
    open: "``",
    close: "''",
    begin: "\u{201c}",
    end: "\u{201d}",
    include_subscripts: false,
};

const WIKIDOT_LOW_DOUBLE_QUOTE_SPEC: WikidotQuoteSpec = WikidotQuoteSpec {
    open: ",,",
    close: "''",
    begin: "\u{201e}",
    end: "\u{201d}",
    include_subscripts: true,
};

const WIKIDOT_SINGLE_QUOTE_SPEC: WikidotQuoteSpec = WikidotQuoteSpec {
    open: "`",
    close: "'",
    begin: "\u{2018}",
    end: "\u{2019}",
    include_subscripts: false,
};

fn wikidot_footnote_ranges(
    text: &str,
    literal_regions: &LiteralRegionIndex,
) -> Vec<Range<usize>> {
    const OPEN: &str = "[[footnote]]";
    const CLOSE: &str = "[[/footnote]]";

    if !text.contains(OPEN) || !text.contains(CLOSE) {
        return Vec::new();
    }

    let mut ranges = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel_open) = text[cursor..].find(OPEN) {
        crate::work::record_work(1);
        let open = cursor + rel_open;
        if let Some(region_end) = literal_regions.range_end_containing(open) {
            cursor = region_end.max(open + OPEN.len());
            continue;
        }
        let mut close_cursor = open + OPEN.len();
        let close_end = loop {
            crate::work::record_work(1);
            let Some(rel_close) = text[close_cursor..].find(CLOSE) else {
                break None;
            };
            let close = close_cursor + rel_close;
            if let Some(region_end) = literal_regions.range_end_containing(close) {
                close_cursor = region_end.max(close + CLOSE.len());
                continue;
            }
            break Some(close + CLOSE.len());
        };
        let Some(end) = close_end else {
            break;
        };
        ranges.push(open..end);
        cursor = end;
    }
    ranges
}

fn substitute_wikidot_smart_quotes(text: &mut String, buffer: &mut String) {
    let literal_regions = LiteralRegionIndex::for_typography(text);
    let footnote_ranges = wikidot_footnote_ranges(text, &literal_regions);
    if footnote_ranges.is_empty() {
        substitute_wikidot_smart_quotes_flat(text, buffer);
        return;
    }

    let mut sentinel_open = String::from("\u{fdd2}");
    while text.contains(sentinel_open.as_str()) {
        crate::work::record_work(1);
        sentinel_open.push('\u{fdd2}');
    }
    let sentinel_close = '\u{fdd3}';

    let mut masked = String::with_capacity(text.len());
    let mut bodies = Vec::with_capacity(footnote_ranges.len());
    let mut cursor = 0usize;
    for (index, range) in footnote_ranges.iter().enumerate() {
        crate::work::record_work(1);
        masked.push_str(&text[cursor..range.start]);
        masked.push_str(&sentinel_open);
        let _ = std::fmt::Write::write_fmt(&mut masked, format_args!("{index}"));
        masked.push(sentinel_close);
        bodies.push(
            text[range.start + "[[footnote]]".len()..range.end - "[[/footnote]]".len()]
                .to_owned(),
        );
        cursor = range.end;
    }
    masked.push_str(&text[cursor..]);

    substitute_wikidot_smart_quotes_flat(&mut masked, buffer);
    for body in &mut bodies {
        crate::work::record_work(1);
        if body.contains("``") || body.contains(",,") || body.contains('`') {
            substitute_wikidot_smart_quotes_flat(body, buffer);
        }
    }

    let mut restored = String::with_capacity(text.len());
    let mut masked_cursor = 0usize;
    for (index, body) in bodies.iter().enumerate() {
        crate::work::record_work(1);
        let marker = format!("{sentinel_open}{index}{sentinel_close}");
        let Some(rel) = masked[masked_cursor..].find(&marker) else {
            unreachable!();
        };
        let at = masked_cursor + rel;
        restored.push_str(&masked[masked_cursor..at]);
        restored.push_str("[[footnote]]");
        restored.push_str(body);
        restored.push_str("[[/footnote]]");
        masked_cursor = at + marker.len();
    }
    restored.push_str(&masked[masked_cursor..]);
    *text = restored;
}

fn substitute_wikidot_smart_quotes_flat(text: &mut String, buffer: &mut String) {
    if text.contains("``") {
        replace_within_paragraphs(&WIKIDOT_DOUBLE_QUOTE_SPEC, text, buffer);
    }
    if text.contains(",,") {
        replace_within_paragraphs(&WIKIDOT_LOW_DOUBLE_QUOTE_SPEC, text, buffer);
    }
    if text.contains('`') {
        replace_within_paragraphs(&WIKIDOT_SINGLE_QUOTE_SPEC, text, buffer);
    }
}

fn replace_within_paragraphs(
    spec: &WikidotQuoteSpec,
    text: &mut String,
    buffer: &mut String,
) {
    let has_pair = text
        .find(spec.open)
        .is_some_and(|open| text[open + spec.open.len()..].contains(spec.close));
    if !has_pair {
        return;
    }
    let literal_regions = LiteralRegionIndex::for_typography(text);
    let protected_ranges = if spec.include_subscripts {
        let mut protected = typography_protected_ranges(text, true);
        protected.extend(wikidot_subscript_ranges(text, &literal_regions));
        super::merge_sorted_ranges(protected)
    } else {
        typography_protected_ranges(text, true)
    };
    let owner_ranges = typography_owner_ranges(text);
    let mut output = String::with_capacity(text.len());
    let mut paragraph_start = 0;
    for paragraph in text.split_inclusive("\n\n") {
        crate::work::record_work(1);
        let source_len = paragraph.len();
        let mut paragraph = paragraph.to_owned();
        replace_surround_outside_closed_iftags(
            spec,
            &mut paragraph,
            buffer,
            paragraph_start,
            &literal_regions,
            &protected_ranges,
            &owner_ranges,
        );
        output.push_str(&paragraph);
        paragraph_start += source_len;
    }
    *text = output;
}

fn wikidot_subscript_ranges(
    text: &str,
    literal_regions: &LiteralRegionIndex,
) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut cursor = 0usize;
    while let Some(relative_open) = text[cursor..].find(",,") {
        crate::work::record_work(1);
        let open = cursor + relative_open;
        if literal_regions.contains(open) {
            cursor = open + 2;
            continue;
        }
        if text[open..].starts_with(",,,,") {
            ranges.push(open..open + 4);
            cursor = open + 4;
            continue;
        }

        let body_start = open + 2;
        if body_start >= text.len()
            || text[body_start..]
                .chars()
                .next()
                .is_some_and(subscript_boundary_whitespace)
        {
            cursor = open + 2;
            continue;
        }

        let mut close_search = body_start;
        let mut matched = None;
        while let Some(relative_close) = text[close_search..].find(",,") {
            crate::work::record_work(1);
            let close = close_search + relative_close;
            if text[close_search..close].find("\n\n").is_some() {
                break;
            }
            if literal_regions.contains(close) {
                close_search = close + 2;
                continue;
            }
            if close > body_start
                && !text[..close]
                    .chars()
                    .next_back()
                    .is_some_and(subscript_boundary_whitespace)
            {
                matched = Some(close);
                break;
            }
            close_search = close + 2;
        }

        if let Some(close) = matched {
            ranges.push(open..close + 2);
            cursor = close + 2;
        } else {
            cursor = open + 2;
        }
    }
    ranges
}

fn subscript_boundary_whitespace(character: char) -> bool {
    matches!(character, ' ' | '\t' | '\r' | '\u{000b}' | '\u{000c}')
}

fn range_end_containing(ranges: &[Range<usize>], offset: usize) -> Option<usize> {
    let insertion = ranges.partition_point(|range| range.start <= offset);
    if insertion > 0 && offset < ranges[insertion - 1].end {
        Some(ranges[insertion - 1].end)
    } else {
        None
    }
}

fn find_wikidot_quote_closer(
    text: &str,
    from: usize,
    close_delim: &str,
    source_offset: usize,
    literal_regions: &LiteralRegionIndex,
    owner_ranges: &[Range<usize>],
) -> Option<usize> {
    let mut search = from;
    while let Some(rel_close) = text[search..].find(close_delim) {
        crate::work::record_work(1);
        let close_start = search + rel_close;
        let close_end = close_start + close_delim.len();
        let blocked_end = literal_regions
            .range_end_containing(source_offset + close_start)
            .or_else(|| {
                literal_regions.range_end_containing(source_offset + close_end - 1)
            })
            .or_else(|| range_end_containing(owner_ranges, source_offset + close_start))
            .or_else(|| {
                range_end_containing(owner_ranges, source_offset + close_end - 1)
            });
        if let Some(region_end) = blocked_end {
            search = region_end
                .saturating_sub(source_offset)
                .max(close_start + 1)
                .min(text.len());
            continue;
        }
        return Some(close_start);
    }
    None
}

fn replace_surround_outside_closed_iftags(
    spec: &WikidotQuoteSpec,
    text: &mut String,
    buffer: &mut String,
    source_offset: usize,
    literal_regions: &LiteralRegionIndex,
    protected_ranges: &[Range<usize>],
    owner_ranges: &[Range<usize>],
) {
    let mut last_copied = 0;
    let quote_boundary_lines = wikidot_quote_boundary_lines(text);
    buffer.clear();
    buffer.reserve(text.len());
    let mut search_from = 0usize;
    while let Some(rel_open) = text[search_from..].find(spec.open) {
        crate::work::record_work(1);
        let open_start = search_from + rel_open;
        if let Some(region_end) =
            literal_regions.range_end_containing(source_offset + open_start)
        {
            let next_start = region_end
                .saturating_sub(source_offset)
                .max(open_start + 1)
                .min(text.len());
            search_from = next_start;
            continue;
        }
        if let Some(region_end) =
            range_end_containing(protected_ranges, source_offset + open_start)
        {
            search_from = region_end
                .saturating_sub(source_offset)
                .max(open_start + 1)
                .min(text.len());
            continue;
        }
        let body_start = open_start + spec.open.len();
        let Some(close_start) = find_wikidot_quote_closer(
            text,
            body_start,
            spec.close,
            source_offset,
            literal_regions,
            owner_ranges,
        ) else {
            break;
        };
        let full_end = close_start + spec.close.len();
        if wikidot_quote_crosses_boundary(&quote_boundary_lines, open_start, full_end) {
            search_from = open_start + if spec.include_subscripts { 2 } else { 1 };
            continue;
        }
        if contains_closed_conditional(
            &text[open_start..full_end],
            &["iftags"],
            source_offset + open_start,
            literal_regions,
        ) {
            search_from = if spec.include_subscripts {
                open_start + 2
            } else {
                full_end
            };
            continue;
        }
        buffer.push_str(&text[last_copied..open_start]);
        buffer.push_str(spec.begin);
        buffer.push_str(&text[body_start..close_start]);
        buffer.push_str(spec.end);
        last_copied = full_end;
        search_from = full_end;
    }
    if last_copied == 0 {
        return;
    }
    buffer.push_str(&text[last_copied..]);
    std::mem::swap(text, buffer);
}

fn contains_closed_conditional(
    text: &str,
    names: &[&str],
    source_offset: usize,
    literal_regions: &LiteralRegionIndex,
) -> bool {
    let lower = text.to_ascii_lowercase();
    names.iter().any(|name| {
        let opener = format!("[[{name}");
        let closer = format!("[[/{name}");
        let mut search_start = 0;
        while let Some(relative_open) = lower[search_start..].find(&opener) {
            crate::work::record_work(1);
            let open = search_start + relative_open;
            let open_tail = &lower[open + opener.len()..];
            let valid_head = open_tail.chars().next().is_some_and(|character| {
                character == ']' || character.is_ascii_whitespace()
            });
            if valid_head && !literal_regions.contains(source_offset + open) {
                let mut close_search_start = 0;
                while let Some(relative_close) =
                    open_tail[close_search_start..].find(&closer)
                {
                    let close = close_search_start + relative_close;
                    let close_tail = &open_tail[close + closer.len()..];
                    let close_offset = source_offset + open + opener.len() + close;
                    if !literal_regions.contains(close_offset)
                        && close_tail.trim_start_matches([' ', '\t']).starts_with("]]")
                    {
                        return true;
                    }
                    close_search_start = close + closer.len();
                }
            }
            search_start = open + opener.len();
        }
        false
    })
}

fn wikidot_local_link_separator_ranges(text: &str) -> Vec<Range<usize>> {
    if !text.contains("[/") && !text.contains("[*/") {
        return Vec::new();
    }

    let mut ranges = Vec::new();
    let mut cursor = 0usize;
    let mut line_end_hint = Some(0usize);
    while let Some(relative_open) = text[cursor..].find('[') {
        crate::work::record_work(1);
        let open = cursor + relative_open;
        let body_start = open + '['.len_utf8();
        if text[body_start..].starts_with('[') {
            cursor = body_start + '['.len_utf8();
            continue;
        }
        let line_end = match line_end_hint {
            Some(newline) if newline >= body_start => newline,
            _ => {
                let newline = text[body_start..]
                    .find('\n')
                    .map_or(text.len(), |offset| body_start + offset);
                line_end_hint = Some(newline);
                newline
            }
        };
        let Some(relative_close) = text[body_start..line_end].find(']') else {
            break;
        };
        let close = body_start + relative_close;
        let body = &text[body_start..close];
        let Some(separator) = body.find(' ') else {
            cursor = close + ']'.len_utf8();
            continue;
        };
        let target = &body[..separator];
        let local_target = target.strip_prefix('*').unwrap_or(target);
        if local_target.starts_with('/')
            && local_target.len() > 1
            && !target.contains(char::is_whitespace)
        {
            let separator = body_start + separator;
            ranges.push(separator..separator + ' '.len_utf8());
        }
        cursor = close + ']'.len_utf8();
    }
    ranges
}

/// The `[[date]]` head is not typographed by live: `[[date 123 45]]` still
/// reads its first token as the timestamp. Nested gate seams can sit inside
/// the head, so the closing `]]` is found with bracket nesting.
pub(crate) fn wikidot_date_head_ranges(text: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut cursor = 0usize;
    while let Some(relative_open) = text[cursor..].find("[[") {
        crate::work::record_work(1);
        let open = cursor + relative_open;
        let Some(head_end) = wikidot_nested_head_end(text, open) else {
            break;
        };
        let head = &text[open + 2..head_end];
        let lead = head.len() - head.trim_start().len();
        let trimmed = &head[lead..];
        let name_len = trimmed.find(char::is_whitespace).unwrap_or(trimmed.len());
        let name = trimmed[..name_len]
            .strip_prefix('*')
            .unwrap_or(&trimmed[..name_len]);
        if name.eq_ignore_ascii_case("date") {
            ranges.push(open + 2 + lead + name_len..head_end);
        }
        cursor = head_end + 2;
        if cursor >= text.len() {
            break;
        }
    }
    ranges
}

fn wikidot_nested_head_end(text: &str, open: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 1usize;
    let mut index = open + 2;
    while index + 1 < bytes.len() {
        crate::work::record_work(1);
        if bytes[index] == b'[' && bytes[index + 1] == b'[' {
            depth += 1;
            index += 2;
        } else if bytes[index] == b']' && bytes[index + 1] == b']' {
            depth -= 1;
            if depth == 0 {
                return Some(index);
            }
            index += 2;
        } else {
            index += 1;
        }
    }
    None
}

fn next_index_at_or_after(
    text: &str,
    from: usize,
    hint: &mut Option<usize>,
    predicate: impl Fn(char) -> bool,
) -> usize {
    match *hint {
        Some(position) if position >= from => position,
        _ => {
            let position = text[from..]
                .find(&predicate)
                .map_or(text.len(), |relative| from + relative);
            *hint = Some(position);
            position
        }
    }
}

fn wikidot_head_value_ranges(text: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut cursor = 0usize;
    while let Some(open) = crate::text::find_double_left_bracket(text, cursor) {
        crate::work::record_work(1);
        let Some(relative_close) = text[open + 2..].find("]]") else {
            break;
        };
        let head_end = open + 2 + relative_close;
        let head = &text[open + 2..head_end];
        let lead = head.len() - head.trim_start().len();
        let trimmed = &head[lead..];
        if trimmed.starts_with('#') {
            ranges.push(open + 2 + lead + 1..head_end);
        } else {
            let name_len = trimmed.find(char::is_whitespace).unwrap_or(trimmed.len());
            let name = trimmed[..name_len]
                .strip_prefix('*')
                .unwrap_or(&trimmed[..name_len]);
            if [
                "tab", "user", "file", "image", "=image", "<image", ">image", "f<image",
                "f=image", "f>image",
            ]
            .iter()
            .any(|candidate| name.eq_ignore_ascii_case(candidate))
            {
                ranges.push(open + 2 + lead + name_len..head_end);
            }
        }
        cursor = head_end + 2;
        if cursor >= text.len() {
            break;
        }
    }

    let mut cursor = 0usize;
    let mut name_delimiter_hint: Option<usize> = None;
    let mut close_bracket_hint: Option<usize> = None;
    while let Some(relative_open) = text[cursor..].find("[#") {
        crate::work::record_work(1);
        let open = cursor + relative_open;
        if open > 0 && text.as_bytes()[open - 1] == b'[' {
            cursor = open + 2;
            continue;
        }
        let mut name_start = open + 2;
        while matches!(text.as_bytes().get(name_start), Some(b' ' | b'\t')) {
            crate::work::record_work(1);
            name_start += 1;
        }
        let name_end = next_index_at_or_after(
            text,
            name_start,
            &mut name_delimiter_hint,
            |character: char| character.is_whitespace() || character == ']',
        );
        if name_end > name_start
            && text[name_start..name_end].bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'%')
            })
        {
            let span_end = next_index_at_or_after(
                text,
                name_start,
                &mut close_bracket_hint,
                |character: char| character == ']',
            );
            ranges.push(name_start..span_end);
        }
        cursor = name_end.max(open + 2);
        if cursor >= text.len() {
            break;
        }
    }
    ranges
}

fn native_head_value_ranges(text: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut cursor = 0usize;
    while let Some(open) = crate::text::find_double_left_bracket(text, cursor) {
        crate::work::record_work(1);
        let Some(relative_close) = text[open + 2..].find("]]") else {
            break;
        };
        let head_end = open + 2 + relative_close;
        let head = &text[open + 2..head_end];
        let lead = head.len() - head.trim_start().len();
        let trimmed = &head[lead..];
        let name_len = trimmed.find(char::is_whitespace).unwrap_or(trimmed.len());
        let name = trimmed[..name_len]
            .strip_prefix('*')
            .unwrap_or(&trimmed[..name_len]);
        if ["video", "audio", "target", "anchortarget"]
            .iter()
            .any(|candidate| name.eq_ignore_ascii_case(candidate))
        {
            ranges.push(open + 2 + lead + name_len..head_end);
        }
        cursor = head_end + 2;
        if cursor >= text.len() {
            break;
        }
    }
    ranges
}

fn typography_owner_ranges(text: &str) -> Vec<Range<usize>> {
    // One tokenization serves both the inline-math ranges and the link
    // ranges; computing the math ranges from the text separately would
    // tokenize the whole text a second time.
    let tokenization = crate::tokenize(text);
    let tokens = tokenization.tokens();
    let mut ranges = wikidot_head_value_ranges(text);
    ranges.extend(wikidot_block_attribute_ranges(text));
    ranges.extend(inline_math_ranges_from_tokens(tokens));
    ranges.extend(wikidot_local_link_separator_ranges(text));
    collect_link_ranges(tokens, &mut ranges, false);
    super::merge_sorted_ranges(ranges)
}

fn wikidot_numeric_size_value_ranges(text: &str) -> Vec<Range<usize>> {
    let mut hidden_closer_ranges = crate::wikidot_code::active_ranges(text);
    hidden_closer_ranges.extend(
        crate::wikidot_raw_escape::rawold_escapes(text)
            .into_iter()
            .map(|escape| escape.start..escape.end),
    );
    let hidden_closer_ranges = super::merge_sorted_ranges(hidden_closer_ranges);
    WIKIDOT_NUMERIC_SIZE_HEAD
        .captures_iter(text)
        .filter_map(|captures| {
            let whole = captures.get(0)?;
            let value = captures.name("value")?;
            WIKIDOT_SIZE_CLOSER
                .find_iter(&text[whole.end()..])
                .any(|closer| {
                    !index_in_ranges(&hidden_closer_ranges, whole.end() + closer.start())
                })
                .then_some(value.range())
        })
        .collect()
}

thread_local! {
    static TYPOGRAPHY_PROTECTED_CACHE: std::cell::RefCell<
        Option<TypographyProtectedCacheEntry>,
    > = const { std::cell::RefCell::new(None) };
}

#[derive(Debug)]
struct TypographyProtectedCacheEntry {
    text: Box<str>,
    wikidot_ranges: Option<Vec<Range<usize>>>,
    native_ranges: Option<Vec<Range<usize>>>,
}

fn typography_protected_entry<'a>(
    borrowed: &'a mut Option<TypographyProtectedCacheEntry>,
    text: &str,
) -> &'a mut TypographyProtectedCacheEntry {
    if !matches!(borrowed.as_ref(), Some(entry) if entry.text.as_ref() == text) {
        *borrowed = Some(TypographyProtectedCacheEntry {
            text: text.into(),
            wikidot_ranges: None,
            native_ranges: None,
        });
    }
    borrowed.as_mut().expect("cache entry just stored")
}

fn typography_protected_ranges(text: &str, wikidot: bool) -> Vec<Range<usize>> {
    let hit = TYPOGRAPHY_PROTECTED_CACHE.with(|cache| {
        cache
            .borrow()
            .as_ref()
            .filter(|entry| entry.text.as_ref() == text)
            .and_then(|entry| {
                if wikidot {
                    entry.wikidot_ranges.clone()
                } else {
                    entry.native_ranges.clone()
                }
            })
    });
    if let Some(hit) = hit {
        return hit;
    }
    let ranges = typography_protected_ranges_uncached(text, wikidot);
    TYPOGRAPHY_PROTECTED_CACHE.with(|cache| {
        let mut borrowed = cache.borrow_mut();
        let entry = typography_protected_entry(&mut borrowed, text);
        if wikidot {
            entry.wikidot_ranges = Some(ranges.clone());
        } else {
            entry.native_ranges = Some(ranges.clone());
        }
    });
    ranges
}

fn typography_protected_ranges_uncached(text: &str, wikidot: bool) -> Vec<Range<usize>> {
    let tokenization = crate::tokenize(text);
    let tokens = tokenization.tokens();
    let math_ranges = inline_math_ranges_from_tokens(tokens);
    let mut ranges =
        wikidot_angle_quote_protected_ranges_impl(text, wikidot, tokens, &math_ranges);
    ranges.extend(math_ranges.iter().cloned());
    ranges.extend(wikidot_block_attribute_ranges(text));
    ranges.extend(wikidot_local_link_separator_ranges(text));
    if wikidot {
        ranges.extend(wikidot_date_head_ranges(text));
        ranges.extend(wikidot_numeric_size_value_ranges(text));
    }
    if !wikidot {
        ranges.extend(native_head_value_ranges(text));
    }
    super::merge_sorted_ranges(ranges)
}

fn inline_math_ranges_from_tokens(
    tokens: &[crate::parsing::ExtractedToken<'_>],
) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut start = None;
    for token in tokens {
        crate::work::record_work(1);
        match token.token {
            Token::LeftMath if start.is_none() => start = Some(token.span_start()),
            Token::RightMath => {
                if let Some(start) = start.take() {
                    ranges.push(start..token.span_end());
                }
            }
            // Live Wikidot keeps typography inert inside a paired math marker
            // even when a paragraph break makes that pair invalid for the
            // parser and the source later falls back to literal text. Keep the
            // lexical owner until a matching right marker or true EOF.
            Token::InputEnd => start = None,
            _ => {}
        }
    }
    ranges
}

fn wikidot_block_attribute_ranges(text: &str) -> Vec<Range<usize>> {
    if !text.contains("=\"") {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    let mut cursor = 0usize;
    while let Some(open) = crate::text::find_double_left_bracket(text, cursor) {
        crate::work::record_work(1);
        let head_end = text[open + 2..]
            .find("]]")
            .map_or(text.len(), |relative| open + 2 + relative + 2);
        let head = &text[open..head_end];
        let mut value_cursor = 0usize;
        while let Some(relative_delimiter) = head[value_cursor..].find("=\"") {
            crate::work::record_work(1);
            let value_start = value_cursor + relative_delimiter + 2;
            let section_end = head[value_start..]
                .find("=\"")
                .map_or(head.len(), |next| value_start + next);
            if let Some(relative_quote) = head[value_start..section_end].rfind('"') {
                let value_end = value_start + relative_quote;
                ranges.push(open + value_start..open + value_end);
            }
            value_cursor = section_end;
        }
        cursor = head_end.max(open + 2);
        if cursor >= text.len() {
            break;
        }
    }
    ranges
}

fn digit_space_positions(text: &str) -> Vec<usize> {
    text.match_indices(' ')
        .filter_map(|(space_index, _)| {
            space_index
                .checked_sub(1)
                .and_then(|index| text.as_bytes().get(index))
                .is_some_and(u8::is_ascii_digit)
                .then_some(space_index)
        })
        .collect()
}

fn shift_ranges_after_edits(
    ranges: &mut [Range<usize>],
    edits: &[usize],
    delta_per_edit: usize,
) {
    for range in ranges.iter_mut() {
        let shift = |position: usize| {
            position + delta_per_edit * edits.partition_point(|&edit| edit < position)
        };
        *range = shift(range.start)..shift(range.end);
    }
}

fn replace_number_spaces(
    text: &mut String,
    protected: &[Range<usize>],
    digit_spaces: &[usize],
    nbsp: char,
) -> Vec<usize> {
    let mut spaces = Vec::new();
    for &space_index in digit_spaces {
        crate::work::record_work(1);
        if !text
            .as_bytes()
            .get(space_index + 1)
            .is_some_and(u8::is_ascii_digit)
        {
            continue;
        }
        if index_in_ranges(protected, space_index) {
            continue;
        }
        spaces.push(space_index);
    }
    if spaces.is_empty() {
        return spaces;
    }

    let mut buffer = String::with_capacity(text.len() + spaces.len());
    let mut last_copied = 0;
    for &space_index in &spaces {
        crate::work::record_work(1);
        buffer.push_str(&text[last_copied..space_index]);
        buffer.push(nbsp);
        last_copied = space_index + 1;
    }
    buffer.push_str(&text[last_copied..]);
    *text = buffer;
    spaces
}

fn replace_unit_spaces(text: &mut String, protected: &[Range<usize>], nbsp: char) {
    let mut buffer = String::with_capacity(text.len());
    let mut last_copied = 0;

    for captures in NUMBER_UNITS.captures_iter(text) {
        crate::work::record_work(1);
        let number = captures.name("number").unwrap();
        let unit = captures.name("unit").unwrap();
        if index_in_ranges(protected, number.end()) {
            continue;
        }
        buffer.push_str(&text[last_copied..number.end()]);
        buffer.push(nbsp);
        buffer.push_str(unit.as_str());
        last_copied = unit.end();
    }

    if last_copied > 0 {
        buffer.push_str(&text[last_copied..]);
        *text = buffer;
    }
}

fn wikidot_url_boundary_space_ranges(text: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let tokenization = crate::tokenize(text);
    for token in tokenization.tokens() {
        crate::work::record_work(1);
        if matches!(token.token, Token::Url | Token::UrlStar)
            && text.as_bytes().get(token.span_end()) == Some(&b' ')
        {
            ranges.push(token.span_end()..token.span_end() + 1);
        }
    }
    ranges
}

pub(crate) fn wikidot_nbsp_space_positions(text: &str) -> Vec<usize> {
    let mut positions = Vec::new();
    for space_index in digit_space_positions(text) {
        crate::work::record_work(1);
        if text
            .as_bytes()
            .get(space_index + 1)
            .is_some_and(u8::is_ascii_digit)
        {
            positions.push(space_index);
        }
    }
    for captures in NUMBER_UNITS.captures_iter(text) {
        crate::work::record_work(1);
        let number = captures.name("number").unwrap();
        positions.push(number.end());
    }
    positions.sort_unstable();
    positions.dedup();
    positions
}

pub fn substitute(text: &mut String) {
    crate::work::observe_input(text.len());
    let mut buffer = String::new();
    replace_native_quotes(&NATIVE_DOUBLE_QUOTES, text, &mut buffer);
    replace_native_quotes(&NATIVE_LOW_DOUBLE_QUOTES, text, &mut buffer);
    replace_native_quotes(&NATIVE_SINGLE_QUOTES, text, &mut buffer);
    let protected_ranges = if text.contains("...") || text.contains(". . .") {
        typography_protected_ranges(text, false)
    } else {
        Vec::new()
    };
    replace_ellipsis_outside_ranges(text, &mut buffer, &protected_ranges);
}

fn replace_native_quotes(replacer: &Replacer, text: &mut String, buffer: &mut String) {
    let Replacer::RegexSurround { regex, begin, end } = replacer else {
        unreachable!("native quote replacement requires a surround replacer");
    };
    if !regex.is_match(text.as_str()) {
        return;
    }
    let mut last_copied = 0;
    let literal_regions = LiteralRegionIndex::for_typography(text);
    let protected_ranges = typography_protected_ranges(text, false);
    buffer.clear();
    buffer.reserve(text.len());
    let mut search_from = 0;
    let mut line_end = 0;
    while let Some(captures) = regex.captures_at(text.as_str(), search_from) {
        crate::work::record_work(1);
        let full = captures.get(0).unwrap();
        let open_start = full.start();
        if let Some(region_end) = literal_regions
            .range_end_containing(open_start)
            .or_else(|| range_end_containing(&protected_ranges, open_start))
        {
            search_from = region_end;
            continue;
        }
        let content = captures.get(1).unwrap();
        if line_end < content.end() {
            line_end = text[content.end()..]
                .find('\n')
                .map_or(text.len(), |offset| content.end() + offset);
        }
        let Some(close_start) = find_wikidot_quote_closer(
            &text[..line_end],
            content.end(),
            &text[content.end()..full.end()],
            0,
            &literal_regions,
            &protected_ranges,
        ) else {
            search_from = line_end;
            continue;
        };
        let full_end = close_start + full.end() - content.end();
        search_from = full_end;
        if contains_closed_conditional(
            &text[open_start..full_end],
            &["iftags", "ifcategory"],
            open_start,
            &literal_regions,
        ) {
            continue;
        }
        buffer.push_str(&text[last_copied..open_start]);
        buffer.push_str(begin);
        buffer.push_str(&text[content.start()..close_start]);
        buffer.push_str(end);
        last_copied = full_end;
    }
    if last_copied == 0 {
        return;
    }
    buffer.push_str(&text[last_copied..]);
    std::mem::swap(text, buffer);
}

/// Performs Wikidot-compatible typographic substitutions in-place.
///
/// This takes self-contained text: every character run in the input is
/// grouped using only the context visible in this call. Delayed callers
/// typograph the whole row template with this function, not individual
/// segments, so a run that a hidden conditional block would have split
/// is resolved by the seam code after suppression instead.
///
/// This is available separately for typed delayed inputs whose authored
/// segments have already passed the other layout-specific preprocessing
/// phases.
pub fn substitute_wikidot(text: &mut String) {
    substitute_wikidot_impl(text, false);
}

pub(crate) fn substitute_wikidot_deferring_conditionals(text: &mut String) {
    crate::work::observe_input(text.len());
    substitute_wikidot_impl(text, true);
}

pub(crate) fn substitute_wikidot_after_iftags(text: &mut String) {
    crate::work::observe_input(text.len());
    substitute_wikidot_impl(text, false);
}

fn remove_empty_inline_tokens_in_typography_runs(text: &mut String) {
    const TOKENS: &[&[u8; 4]] = &[b"{{}}", b"****", b"////", b"____", b"^^^^", b",,,,"];

    if !TOKENS
        .iter()
        .any(|token| text.contains(std::str::from_utf8(*token).expect("ascii token")))
    {
        return;
    }
    let literal_regions = LiteralRegionIndex::for_typography(text);
    let protected_ranges = typography_protected_ranges(text, true);
    let mut enclosed_ranges: Vec<Range<usize>> = literal_regions.ranges().to_vec();
    enclosed_ranges.extend_from_slice(&protected_ranges);
    enclosed_ranges.sort_unstable_by_key(|range| range.start);
    let bytes = text.as_bytes();
    let mut candidates: Vec<usize> = Vec::new();
    for token in TOKENS {
        let needle = std::str::from_utf8(*token).expect("ascii token");
        let mut scan = 0usize;
        while let Some(relative) = text[scan..].find(needle) {
            crate::work::record_work(1);
            let at = scan + relative;
            candidates.push(at);
            scan = at + 1;
        }
    }
    candidates.sort_unstable();
    let mut output = String::with_capacity(text.len());
    let mut cursor = 0usize;
    let mut consumed_until = 0usize;
    for &index in &candidates {
        crate::work::record_work(1);
        if index < consumed_until {
            continue;
        }
        let previous = index.checked_sub(1).and_then(|at| bytes.get(at)).copied();
        let next = bytes.get(index + 4).copied();
        let typography_pair = matches!(
            (previous, next),
            (Some(b'-'), Some(b'-')) | (Some(b'.'), Some(b'.'))
        );
        let enclosed = enclosed_ranges
            .iter()
            .any(|range| range.start < index && index + 4 < range.end);
        if typography_pair && !enclosed {
            output.push_str(&text[cursor..index]);
            cursor = index + 4;
            consumed_until = index + 4;
        }
    }
    if cursor == 0 {
        return;
    }
    output.push_str(&text[cursor..]);
    *text = output;
}

fn substitute_wikidot_impl(text: &mut String, defer_conditionals: bool) {
    let mut buffer = String::new();
    debug!("Performing typography substitutions");

    remove_empty_inline_tokens_in_typography_runs(text);
    if text.contains("``") || text.contains(",,") || text.contains('`') {
        substitute_wikidot_smart_quotes(text, &mut buffer);
    }
    if defer_conditionals {
        replace_wikidot_angle_quotes_deferring(text, &mut buffer);
    } else {
        replace_wikidot_angle_quotes_outside_owners(text, &mut buffer);
    }

    if text.bytes().any(|byte| byte.is_ascii_digit()) {
        let digit_spaces = digit_space_positions(text);
        let mut protected_ranges = typography_protected_ranges(text, true);
        protected_ranges.extend(wikidot_url_boundary_space_ranges(text));
        protected_ranges = super::merge_sorted_ranges(protected_ranges);
        let space_edits = replace_number_spaces(
            text,
            &protected_ranges,
            &digit_spaces,
            WIKIDOT_TYPOGRAPHY_NBSP_SENTINEL,
        );
        if !space_edits.is_empty() {
            shift_ranges_after_edits(
                &mut protected_ranges,
                &space_edits,
                WIKIDOT_TYPOGRAPHY_NBSP_SENTINEL.len_utf8() - 1,
            );
        }
        replace_unit_spaces(text, &protected_ranges, WIKIDOT_TYPOGRAPHY_NBSP_SENTINEL);
    }

    if text.contains('.') {
        if defer_conditionals {
            replace_wikidot_ellipsis_deferring(text, &mut buffer);
        } else {
            replace_wikidot_ellipsis_outside_literals(text, &mut buffer);
        }
    }
}

fn conditional_deferral_spans(text: &str) -> Vec<Range<usize>> {
    let literal_regions = LiteralRegionIndex::for_typography_conditionals(text);
    let lower = text.to_ascii_lowercase();
    let mut edges: Vec<usize> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    let mut cursor = 0usize;
    while cursor < lower.len() {
        crate::work::record_work(1);
        let opener = lower[cursor..].find("[[iftags").map(|rel| cursor + rel);
        let closer = lower[cursor..].find("[[/iftags").map(|rel| cursor + rel);
        let (start, is_closer, name_len) = match (opener, closer) {
            (Some(open), Some(close)) if close < open => (close, true, "[[/iftags".len()),
            (Some(open), _) => (open, false, "[[iftags".len()),
            (None, Some(close)) => (close, true, "[[/iftags".len()),
            (None, None) => break,
        };
        let after_name = start + name_len;
        let valid_head = lower[after_name..]
            .chars()
            .next()
            .is_some_and(|character| character == ']' || character.is_ascii_whitespace());
        if !valid_head || literal_regions.contains(start) {
            cursor = after_name;
            continue;
        }
        let Some(relative_end) = lower[after_name..].find("]]") else {
            break;
        };
        let tag_end = after_name + relative_end + 2;
        if is_closer {
            if let Some(opener_end) = stack.pop() {
                edges.push(opener_end);
                edges.push(tag_end);
            }
        } else {
            stack.push(tag_end);
        }
        cursor = tag_end;
    }

    let mut spans: Vec<Range<usize>> = Vec::new();
    for edge in edges {
        crate::work::record_work(1);
        let rest = &text[edge..];
        if rest.starts_with('<') {
            let len = rest.bytes().take_while(|byte| *byte == b'<').count();
            spans.push(edge..edge + len);
        } else if rest.starts_with('>') {
            let len = rest.bytes().take_while(|byte| *byte == b'>').count();
            spans.push(edge..edge + len);
        } else if rest.starts_with(['.', ' ']) {
            let len = rest
                .bytes()
                .take_while(|byte| *byte == b'.' || *byte == b' ')
                .count();
            if rest[..len].contains('.') {
                spans.push(edge..edge + len);
            }
        }
    }
    spans.sort_unstable_by_key(|range| (range.start, range.end));
    spans.dedup();
    spans
}

fn replace_wikidot_angle_quotes_deferring(text: &mut String, buffer: &mut String) {
    if !text.contains("<<") && !text.contains(">>") {
        return;
    }
    let spans = conditional_deferral_spans(text);
    let left_deferred: Vec<Range<usize>> = spans
        .iter()
        .filter(|range| text[range.start..].starts_with('<'))
        .cloned()
        .collect();
    let right_deferred: Vec<Range<usize>> = spans
        .iter()
        .filter(|range| text[range.start..].starts_with('>'))
        .cloned()
        .collect();
    if left_deferred.is_empty() && right_deferred.is_empty() {
        replace_wikidot_angle_quotes_outside_owners(text, buffer);
        return;
    }

    let protected = wikidot_angle_quote_protected_ranges(text, true);
    let source = std::mem::take(text);
    let mut output = String::with_capacity(source.len());
    let mut cursor = 0;
    for range in protected {
        crate::work::record_work(1);
        replace_angle_quotes_in_segment_deferring(
            &source[cursor..range.start],
            cursor,
            cursor == 0 || source.as_bytes()[cursor - 1] == b'\n',
            &left_deferred,
            &right_deferred,
            &mut output,
            buffer,
        );
        output.push_str(&source[range.clone()]);
        cursor = range.end;
    }
    replace_angle_quotes_in_segment_deferring(
        &source[cursor..],
        cursor,
        cursor == 0 || source.as_bytes()[cursor - 1] == b'\n',
        &left_deferred,
        &right_deferred,
        &mut output,
        buffer,
    );
    *text = output;
}

fn replace_angle_quotes_in_segment_deferring(
    segment: &str,
    segment_start: usize,
    zero_is_line_start: bool,
    left_deferred: &[Range<usize>],
    right_deferred: &[Range<usize>],
    output: &mut String,
    buffer: &mut String,
) {
    let mut converted = String::with_capacity(segment.len());
    let segment_end = segment_start + segment.len();
    let mut cursor = 0usize;
    for range in left_deferred {
        crate::work::record_work(1);
        if range.end <= segment_start || range.start >= segment_end {
            continue;
        }
        let local_start = range.start.max(segment_start) - segment_start;
        let local_end = range.end.min(segment_end) - segment_start;
        if local_start < cursor {
            continue;
        }
        let mut part = segment[cursor..local_start].to_owned();
        LEFT_ANGLE_QUOTES.replace(&mut part, buffer);
        converted.push_str(&part);
        converted.push_str(&segment[local_start..local_end]);
        cursor = local_end;
    }
    let mut part = segment[cursor..].to_owned();
    LEFT_ANGLE_QUOTES.replace(&mut part, buffer);
    converted.push_str(&part);
    if right_deferred
        .iter()
        .all(|range| range.end <= segment_start || range.start >= segment_end)
    {
        replace_right_angle_quotes(&mut converted, buffer, zero_is_line_start);
        output.push_str(&converted);
        return;
    }
    let part_zero_is_line_start = |converted: &str, offset: usize| {
        if offset == 0 {
            zero_is_line_start
        } else {
            converted.as_bytes()[offset - 1] == b'\n'
        }
    };
    let mut cursor = 0usize;
    for range in right_deferred {
        crate::work::record_work(1);
        if range.end <= segment_start || range.start >= segment_end {
            continue;
        }
        let local_start = range.start.max(segment_start) - segment_start;
        let local_end = range.end.min(segment_end) - segment_start;
        if local_start < cursor {
            continue;
        }
        let mut part = converted[cursor..local_start].to_owned();
        replace_right_angle_quotes(
            &mut part,
            buffer,
            part_zero_is_line_start(&converted, cursor),
        );
        output.push_str(&part);
        output.push_str(&converted[local_start..local_end]);
        cursor = local_end;
    }
    let mut part = converted[cursor..].to_owned();
    replace_right_angle_quotes(
        &mut part,
        buffer,
        part_zero_is_line_start(&converted, cursor),
    );
    output.push_str(&part);
}

fn replace_wikidot_ellipsis_deferring(text: &mut String, buffer: &mut String) {
    let mut protected_ranges = typography_protected_ranges(text, true);
    protected_ranges.extend(
        conditional_deferral_spans(text)
            .into_iter()
            .filter(|range| text[range.start..].starts_with(['.', ' '])),
    );
    let protected_ranges = super::merge_sorted_ranges(protected_ranges);
    replace_ellipsis_outside_ranges(text, buffer, &protected_ranges);
}

pub(crate) fn wikidot_seam_edits(text: &str, seams: &[usize]) -> Vec<WikidotSeamEdit> {
    if seams.is_empty() {
        return Vec::new();
    }

    let mut edits = Vec::new();
    let mut paired_ranges = Vec::new();
    collect_surround_seam_edits(
        &DOUBLE_QUOTES,
        text,
        seams,
        "\u{201c}",
        "\u{201d}",
        &mut paired_ranges,
        &mut edits,
    );
    collect_surround_seam_edits(
        &LOW_DOUBLE_QUOTES,
        text,
        seams,
        "\u{201e}",
        "\u{201d}",
        &mut paired_ranges,
        &mut edits,
    );
    collect_surround_seam_edits(
        &SINGLE_QUOTES,
        text,
        seams,
        "\u{2018}",
        "\u{2019}",
        &mut paired_ranges,
        &mut edits,
    );

    for candidate in LEFT_ANGLE_QUOTES.regex().find_iter(text) {
        crate::work::record_work(1);
        let range = candidate.range();
        let bytes = text.as_bytes();
        let mut run_start = range.start;
        while run_start > 0 && bytes[run_start - 1] == b'<' {
            crate::work::record_work(1);
            run_start -= 1;
        }
        let mut run_end = range.end;
        while run_end < bytes.len() && bytes[run_end] == b'<' {
            crate::work::record_work(1);
            run_end += 1;
        }
        if seam_touches_run(run_start, run_end, seams) {
            edits.push(WikidotSeamEdit {
                range,
                replacement: WIKIDOT_LEFT_GUILLEMET_SENTINEL_STR,
            });
        }
    }
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        crate::work::record_work(1);
        if bytes[index] != b'>' {
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len() && bytes[index] == b'>' {
            crate::work::record_work(1);
            index += 1;
        }
        let end = index;
        if end - start < 2 {
            continue;
        }
        let touches = if start == 0 {
            seams.iter().any(|seam| *seam < end)
        } else {
            text[..start]
                .chars()
                .next_back()
                .is_some_and(|before| before != '\n')
                && seams.iter().any(|seam| *seam >= start && *seam <= end)
        };
        if touches {
            for pair in 0..(end - start) / 2 {
                crate::work::record_work(1);
                edits.push(WikidotSeamEdit {
                    range: start + pair * 2..start + pair * 2 + 2,
                    replacement: WIKIDOT_RIGHT_GUILLEMET_SENTINEL_STR,
                });
            }
        }
    }
    for range in horizontal_ellipsis_ranges(text) {
        crate::work::record_work(1);
        let bytes = text.as_bytes();
        let mut run_start = range.start;
        while run_start > 0 && matches!(bytes[run_start - 1], b'.' | b' ') {
            crate::work::record_work(1);
            run_start -= 1;
        }
        let mut run_end = range.end;
        while run_end < bytes.len() && matches!(bytes[run_end], b'.' | b' ') {
            crate::work::record_work(1);
            run_end += 1;
        }
        if seam_touches_run(run_start, run_end, seams) {
            edits.push(WikidotSeamEdit {
                range,
                replacement: "\u{2026}",
            });
        }
    }

    edits.sort_unstable_by_key(|edit| (edit.range.start, edit.range.end));
    edits
}

pub(crate) fn native_seam_edits(text: &str, seams: &[usize]) -> Vec<WikidotSeamEdit> {
    if seams.is_empty() {
        return Vec::new();
    }

    let mut edits = Vec::new();
    let mut paired_ranges = Vec::new();
    collect_surround_seam_edits(
        &NATIVE_DOUBLE_QUOTES,
        text,
        seams,
        "\u{201c}",
        "\u{201d}",
        &mut paired_ranges,
        &mut edits,
    );
    collect_surround_seam_edits(
        &NATIVE_LOW_DOUBLE_QUOTES,
        text,
        seams,
        "\u{201e}",
        "\u{201d}",
        &mut paired_ranges,
        &mut edits,
    );
    collect_surround_seam_edits(
        &NATIVE_SINGLE_QUOTES,
        text,
        seams,
        "\u{2018}",
        "\u{2019}",
        &mut paired_ranges,
        &mut edits,
    );
    for range in horizontal_ellipsis_ranges(text) {
        crate::work::record_work(1);
        if range_crosses_seam(&range, seams) {
            edits.push(WikidotSeamEdit {
                range,
                replacement: "\u{2026}",
            });
        }
    }
    edits.sort_unstable_by_key(|edit| (edit.range.start, edit.range.end));
    edits
}

fn collect_surround_seam_edits(
    replacer: &Replacer,
    text: &str,
    seams: &[usize],
    begin: &'static str,
    end: &'static str,
    paired_ranges: &mut Vec<Range<usize>>,
    edits: &mut Vec<WikidotSeamEdit>,
) {
    let regex = replacer.regex();
    for captures in regex.captures_iter(text) {
        crate::work::record_work(1);
        let full = captures.get(0).unwrap().range();
        if paired_ranges
            .iter()
            .any(|range| range.start < full.end && full.start < range.end)
            || !range_crosses_seam(&full, seams)
        {
            continue;
        }
        let content = captures.get(1).unwrap().range();
        edits.push(WikidotSeamEdit {
            range: full.start..content.start,
            replacement: begin,
        });
        edits.push(WikidotSeamEdit {
            range: content.end..full.end,
            replacement: end,
        });
        paired_ranges.push(full);
    }
}

fn seam_touches_run(start: usize, end: usize, seams: &[usize]) -> bool {
    let candidate = seams.partition_point(|seam| *seam < start);
    seams.get(candidate).is_some_and(|seam| *seam <= end)
}

fn replace_wikidot_angle_quotes_outside_owners(text: &mut String, buffer: &mut String) {
    if !text.contains("<<") && !text.contains(">>") {
        return;
    }

    let protected = wikidot_angle_quote_protected_ranges(text, true);
    if protected.is_empty() {
        LEFT_ANGLE_QUOTES.replace(text, buffer);
        replace_right_angle_quotes(text, buffer, true);
        return;
    }

    let source = std::mem::take(text);
    let mut output = String::with_capacity(source.len());
    let mut cursor = 0;
    for range in protected {
        crate::work::record_work(1);
        replace_angle_quotes_in_segment(
            &source[cursor..range.start],
            cursor == 0 || source.as_bytes()[cursor - 1] == b'\n',
            &mut output,
            buffer,
        );
        output.push_str(&source[range.clone()]);
        cursor = range.end;
    }
    replace_angle_quotes_in_segment(
        &source[cursor..],
        cursor == 0 || source.as_bytes()[cursor - 1] == b'\n',
        &mut output,
        buffer,
    );
    *text = output;
}

fn replace_angle_quotes_in_segment(
    segment: &str,
    zero_is_line_start: bool,
    output: &mut String,
    buffer: &mut String,
) {
    let mut segment = segment.to_owned();
    LEFT_ANGLE_QUOTES.replace(&mut segment, buffer);
    replace_right_angle_quotes(&mut segment, buffer, zero_is_line_start);
    output.push_str(&segment);
}

fn replace_right_angle_quotes(
    text: &mut String,
    buffer: &mut String,
    zero_is_line_start: bool,
) {
    if !text.contains(">>") {
        return;
    }

    buffer.clear();
    buffer.reserve(text.len());
    let bytes = text.as_bytes();
    let mut cursor = 0;
    while cursor < bytes.len() {
        crate::work::record_work(1);
        if bytes[cursor] != b'>' {
            let end = cursor
                + text[cursor..]
                    .chars()
                    .next()
                    .expect("cursor remains on a character boundary")
                    .len_utf8();
            buffer.push_str(&text[cursor..end]);
            cursor = end;
            continue;
        }

        let start = cursor;
        while cursor < bytes.len() && bytes[cursor] == b'>' {
            crate::work::record_work(1);
            cursor += 1;
        }
        let count = cursor - start;
        let eligible = if start > 0 {
            bytes[start - 1] != b'\n'
        } else {
            !zero_is_line_start
        };
        if eligible && count >= 2 {
            for _ in 0..count / 2 {
                crate::work::record_work(1);
                buffer.push(WIKIDOT_RIGHT_GUILLEMET_SENTINEL);
            }
            if count % 2 != 0 {
                buffer.push('>');
            }
        } else {
            buffer.push_str(&text[start..cursor]);
        }
    }
    std::mem::swap(text, buffer);
}

fn wikidot_url_protected_angle_end(text: &str, start: usize, end: usize) -> usize {
    let mut trimmed = end;
    let mut saw_gt = false;
    while let Some(ch) = text[start..trimmed].chars().next_back() {
        crate::work::record_work(1);
        if ch == '>' {
            saw_gt = true;
            trimmed -= 1;
        } else if matches!(
            ch,
            ',' | '*'
                | '-'
                | '}'
                | '{'
                | '.'
                | ';'
                | ':'
                | '!'
                | ')'
                | ']'
                | '^'
                | '`'
                | '|'
                | '#'
                | '\u{1b}'
                | '\u{7f}'
        ) || (!ch.is_ascii() && !ch.is_whitespace())
        {
            trimmed -= ch.len_utf8();
        } else {
            break;
        }
    }
    if saw_gt { trimmed } else { end }
}

fn wikidot_angle_quote_protected_ranges(text: &str, wikidot: bool) -> Vec<Range<usize>> {
    let tokenization = crate::tokenize(text);
    let tokens = tokenization.tokens();
    let math_ranges = inline_math_ranges_from_tokens(tokens);
    wikidot_angle_quote_protected_ranges_impl(text, wikidot, tokens, &math_ranges)
}

fn wikidot_angle_quote_protected_ranges_impl(
    text: &str,
    wikidot: bool,
    tokens: &[crate::parsing::ExtractedToken<'_>],
    math_ranges: &[Range<usize>],
) -> Vec<Range<usize>> {
    let mut ranges = LiteralRegionIndex::for_typography(text).ranges().to_vec();
    ranges.extend(math_ranges.iter().cloned());
    ranges.extend(wikidot_block_attribute_ranges(text));
    ranges.extend(wikidot_head_value_ranges(text));

    for token in tokens {
        crate::work::record_work(1);
        if matches!(token.token, Token::Url | Token::UrlStar) {
            let end = wikidot_url_protected_angle_end(
                text,
                token.span_start(),
                token.span_end(),
            );
            ranges.push(token.span_start()..end);
        }
    }

    collect_link_ranges(tokens, &mut ranges, wikidot);
    ranges = super::merge_sorted_ranges(ranges);
    let literal_ranges = ranges.clone();
    collect_math_ranges(tokens, text, &literal_ranges, &mut ranges, wikidot);
    super::merge_sorted_ranges(ranges)
}

fn collect_link_ranges(
    tokens: &[crate::parsing::ExtractedToken<'_>],
    ranges: &mut Vec<Range<usize>>,
    wikidot: bool,
) {
    let mut triple_start = None;
    let mut single_start = None;
    let mut bracketed_scheme_start = None;
    for (index, token) in tokens.iter().enumerate() {
        crate::work::record_work(1);
        match token.token {
            Token::LeftLink | Token::LeftLinkStar if triple_start.is_none() => {
                triple_start = Some(token.span_start());
            }
            Token::RightLink => {
                if let Some(start) = triple_start.take() {
                    ranges.push(start..token.span_end());
                }
            }
            Token::LeftBlock
                if wikidot
                    && bracketed_scheme_start.is_none()
                    && tokens.get(index + 1).is_some_and(|next| {
                        next.token == Token::Url && next.span_start() == token.span_end()
                    }) =>
            {
                bracketed_scheme_start = Some(token.span_start());
            }
            Token::RightBlock => {
                if let Some(start) = bracketed_scheme_start.take() {
                    ranges.push(start..token.span_end());
                }
            }
            Token::LeftBracketAnchor => {
                single_start = Some(token.span_start());
            }
            Token::LeftBracketStar
                if tokens.get(index + 1).is_some_and(|next| {
                    next.token == Token::Url
                        || ((next.slice.starts_with('/') || next.slice.starts_with('#'))
                            && !next.slice.contains(['\'', '"']))
                }) || wikidot_colon_target_after(tokens, index) =>
            {
                single_start = Some(token.span_start());
            }
            Token::LeftBracket
                if tokens.get(index + 1).is_some_and(|next| {
                    next.token == Token::Url
                        || (next.slice.starts_with('/')
                            && !next.slice.contains(['\'', '"']))
                }) || wikidot_colon_target_after(tokens, index) =>
            {
                single_start = Some(token.span_start());
            }
            Token::RightBracket => {
                if let Some(start) = single_start.take() {
                    ranges.push(start..token.span_end());
                }
            }
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                single_start = None;
                bracketed_scheme_start = None;
            }
            _ => {}
        }
    }
}

fn wikidot_colon_target_after(
    tokens: &[crate::parsing::ExtractedToken<'_>],
    opener: usize,
) -> bool {
    let mut previous_end = tokens[opener].span_end();
    for token in &tokens[opener + 1..] {
        crate::work::record_work(1);
        if token.span_start() != previous_end {
            return false;
        }
        match token.token {
            Token::Colon => return true,
            Token::Whitespace
            | Token::LineBreak
            | Token::ParagraphBreak
            | Token::LeftBracket
            | Token::LeftBracketStar
            | Token::RightBracket
            | Token::RightBlock
            | Token::InputEnd => return false,
            _ => {}
        }
        previous_end = token.span_end();
    }
    false
}

fn collect_math_ranges(
    tokens: &[crate::parsing::ExtractedToken<'_>],
    text: &str,
    existing: &[Range<usize>],
    ranges: &mut Vec<Range<usize>>,
    wikidot: bool,
) {
    let mut next_right_block = vec![None; tokens.len() + 1];
    let mut next = None;
    for index in (0..tokens.len()).rev() {
        crate::work::record_work(1);
        if tokens[index].token == Token::RightBlock {
            next = Some(index);
        }
        next_right_block[index] = next;
    }

    let mut active = None;
    let mut index = 0;
    while index < tokens.len() {
        crate::work::record_work(1);
        let token = &tokens[index];
        if token.token == Token::LeftBlock
            && active.is_none()
            && !index_in_ranges(existing, token.span_start())
            && block_name_after(tokens, index + 1)
                .is_some_and(|name| name.eq_ignore_ascii_case("math"))
            && (!wikidot
                || (math_opener_owns_its_line_start(text, token.span_start())
                    && math_head_protects(tokens, index, text, &next_right_block)))
        {
            active = Some(token.span_start());
        } else if token.token == Token::LeftBlockEnd
            && active.is_some()
            && block_name_after(tokens, index + 1)
                .is_some_and(|name| name.eq_ignore_ascii_case("math"))
            && let Some(close_index) = next_right_block[index]
        {
            let close = &tokens[close_index];
            ranges.push(active.take().unwrap()..close.span_end());
        }
        index += 1;
    }
    if !wikidot && let Some(start) = active {
        ranges.push(start..text.len());
    }
}

fn math_opener_owns_its_line_start(text: &str, opener: usize) -> bool {
    let line_start = text[..opener].rfind('\n').map_or(0, |index| index + 1);
    !text[line_start..opener].starts_with('+')
}

fn math_head_protects(
    tokens: &[crate::parsing::ExtractedToken<'_>],
    opener: usize,
    text: &str,
    next_right_block: &[Option<usize>],
) -> bool {
    let Some(head_close) = next_right_block.get(opener + 1).copied().flatten() else {
        return true;
    };
    let head_end = tokens[head_close].span_start();
    let mut index = opener + 1;
    while tokens
        .get(index)
        .is_some_and(|token| token.token == Token::Whitespace)
    {
        index += 1;
    }
    let Some(name_token) = tokens.get(index) else {
        return true;
    };
    if name_token.token != Token::Identifier {
        return true;
    }
    let remainder = text[name_token.span_end()..head_end].trim();
    if remainder.is_empty() {
        return true;
    }
    let attr_led = |chunk: &str| {
        chunk.split_once('=').is_some_and(|(key, _)| {
            !key.is_empty()
                && key.bytes().all(|byte| {
                    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')
                })
        })
    };
    let chunks = math_head_chunks(remainder);
    if chunks.iter().all(|chunk| attr_led(chunk)) {
        return true;
    }
    let name =
        if !chunks[0].contains('=') && chunks[1..].iter().all(|chunk| attr_led(chunk)) {
            chunks[0]
        } else {
            remainder
        };
    crate::parsing::wikidot_math_name(name)
}

fn math_head_chunks(head: &str) -> Vec<&str> {
    let mut chunks = Vec::new();
    let mut start = None;
    let mut quoted = false;
    for (index, byte) in head.bytes().enumerate() {
        crate::work::record_work(1);
        if byte == b'"' {
            quoted = !quoted;
        }
        if byte.is_ascii_whitespace() && !quoted {
            if let Some(begin) = start.take() {
                chunks.push(&head[begin..index]);
            }
        } else if start.is_none() {
            start = Some(index);
        }
    }
    if let Some(begin) = start {
        chunks.push(&head[begin..]);
    }
    chunks
}

fn block_name_after<'t>(
    tokens: &[crate::parsing::ExtractedToken<'t>],
    mut index: usize,
) -> Option<&'t str> {
    while tokens.get(index)?.token == Token::Whitespace {
        crate::work::record_work(1);
        index += 1;
    }
    let token = tokens.get(index)?;
    (token.token == Token::Identifier).then_some(token.slice)
}

fn replace_wikidot_ellipsis_outside_literals(text: &mut String, buffer: &mut String) {
    let protected_ranges = typography_protected_ranges(text, true);
    replace_ellipsis_outside_ranges(text, buffer, &protected_ranges);
}

fn replace_ellipsis_outside_ranges(
    text: &mut String,
    buffer: &mut String,
    protected_ranges: &[Range<usize>],
) {
    if protected_ranges.is_empty() {
        replace_horizontal_ellipsis(text, buffer);
        return;
    }

    let source = std::mem::take(text);
    let mut output = String::with_capacity(source.len());
    let mut cursor = 0;
    for range in protected_ranges {
        crate::work::record_work(1);
        let mut authored = source[cursor..range.start].to_owned();
        replace_horizontal_ellipsis(&mut authored, buffer);
        output.push_str(&authored);
        output.push_str(&source[range.clone()]);
        cursor = range.end;
    }
    let mut authored = source[cursor..].to_owned();
    replace_horizontal_ellipsis(&mut authored, buffer);
    output.push_str(&authored);
    *text = output;
}

#[cfg(test)]
const TEST_CASES: [(&str, &str); 39] = [
    (
        "John laughed. ``You'll never defeat me!''\n``That's where you're wrong...''",
        "John laughed. “You'll never defeat me!”\n“That's where you're wrong…”",
    ),
    ("``outer ``inner'' outer''", "``outer ``inner'' outer''"),
    (
        ",,あんたは馬鹿です！''\n``Ehh?''\n,,本当！''\n[[footnoteblock]]",
        ",,あんたは馬鹿です！''\n“Ehh?”\n,,本当！''\n[[footnoteblock]]",
    ),
    ("`one\nline'", "‘one\nline’"),
    ("`one\n\nline'", "`one\n\nline'"),
    (
        "**ENTITY MAKES DRAMATIC MOTION** . . . ",
        "**ENTITY MAKES DRAMATIC MOTION** … ",
    ),
    ("Whales... they are cool", "Whales… they are cool"),
    ("Whales ... they are cool", "Whales … they are cool"),
    ("Whales. . . they are cool", "Whales… they are cool"),
    ("Whales . . . they are cool", "Whales … they are cool"),
    ("...why would you think that?", "…why would you think that?"),
    (
        "... why would you think that?",
        "… why would you think that?",
    ),
    (
        ". . .why would you think that?",
        "…why would you think that?",
    ),
    (
        ". . . why would you think that?",
        "… why would you think that?",
    ),
    ("how could you...", "how could you…"),
    ("how could you ...", "how could you …"),
    ("how could you. . .", "how could you…"),
    ("how could you . . .", "how could you …"),
    (". . .. ....", "…. …."),
    ("... . . . . . .", "… … …"),
    (".... ..", "…. .."),
    (".....", "….."),
    ("......", "……"),
    (".......", "……."),
    ("........", "…….."),
    (".........", "………"),
    ("..........", "………."),
    ("...........", "……….."),
    ("............", "…………"),
    ("... ... ...", "… … …"),
    ("... . . . ...", "… … …"),
    ("x... ...y. . . z", "x… …y… z"),
    ("<<French quotes>>", "\u{fdd0}French quotes\u{fdd1}"),
    ("1 234 567", "1\u{fdd3}234\u{fdd3}567"),
    ("12 kg", "12\u{fdd3}kg"),
    ("12 m", "12\u{fdd3}m"),
    ("12 Mpx", "12\u{fdd3}Mpx"),
    ("12 foo", "12 foo"),
    ("12 kgx", "12 kgx"),
];

#[test]
fn regexes() {
    let _ = &*SINGLE_QUOTES;
    let _ = &*DOUBLE_QUOTES;
    let _ = &*LOW_DOUBLE_QUOTES;
    let _ = &*NATIVE_SINGLE_QUOTES;
    let _ = &*NATIVE_DOUBLE_QUOTES;
    let _ = &*NATIVE_LOW_DOUBLE_QUOTES;
    let _ = &*LEFT_ANGLE_QUOTES;
    let _ = &*NUMBER_UNITS;
    let _ = &*TIGHT_HORIZONTAL_ELLIPSIS;
    let _ = &*SPACED_HORIZONTAL_ELLIPSIS;
}

#[test]
fn test_substitute() {
    use super::test::test_substitution;

    test_substitution("typography", substitute_wikidot, &TEST_CASES);
}

#[test]
fn wikidot_typography_leaves_an_unmatched_local_bracket_literal() {
    let mut text = "1 [".to_owned();

    substitute_wikidot(&mut text);

    assert_eq!(text, "1 [");
}

#[test]
fn wikijump_substitution_keeps_native_typography_scope() {
    let mut text = "`one\nline' << 1 234".to_owned();
    substitute(&mut text);
    assert_eq!(text, "`one\nline' << 1 234");
}

#[test]
fn wikijump_quotes_pair_across_protected_spans() {
    for (input, expected) in [
        ("``outer @@inner''@@ end''", "“outer @@inner''@@ end”"),
        ("``outer @<inner''>@ end''", "“outer @<inner''>@ end”"),
        (",,outer @@inner''@@ end''", "„outer @@inner''@@ end”"),
        ("`outer @@inner'@@ end'", "‘outer @@inner'@@ end’"),
        ("@@``@@ opens ``word''", "@@``@@ opens “word”"),
        ("``a @@''@@ b @@''@@ c'' ``d''", "“a @@''@@ b @@''@@ c” “d”"),
        (
            "``outer @@inner''@@ end\n``next''",
            "``outer @@inner''@@ end\n“next”",
        ),
        ("``漢 @@字''@@ 末''", "“漢 @@字''@@ 末”"),
        (
            "@@``literal'' and a...b@@ outside ``quoted...''",
            "@@``literal'' and a...b@@ outside “quoted…”",
        ),
    ] {
        let mut text = input.to_owned();
        substitute(&mut text);
        assert_eq!(text, expected, "{input}");
    }
}

#[test]
fn literal_conditional_shapes_do_not_defer_existing_quote_typography() {
    let mut text = "@@``[[iftags]]x[[/iftags]]''@@".to_owned();

    substitute_wikidot(&mut text);

    assert_eq!(text, "@@``[[iftags]]x[[/iftags]]''@@");

    let mut literal_close = "`[[iftags +missing]]@@[[/iftags]]@@'".to_owned();
    substitute_wikidot(&mut literal_close);
    assert_eq!(literal_close, "‘[[iftags +missing]]@@[[/iftags]]@@’",);
}

#[test]
fn wikidot_preprocessing_keeps_literal_dot_runs_outside_authored_prose() {
    let mut text = concat!(
        "PROSE:x....x\n",
        "SPACED:x. . .x\n",
        "[[code]]\n",
        "CODE:x....x\n",
        "[[/code]]\n",
        "@@ESCAPED:x....x@@",
    )
    .to_owned();

    crate::preprocess_for_layout(&mut text, crate::layout::Layout::Wikidot);

    assert!(text.contains("PROSE:x….x"), "{text}");
    assert!(text.contains("SPACED:x…x"), "{text}");
    assert!(text.contains("CODE:x....x"), "{text}");
    assert!(text.contains("ESCAPED:x....x"), "{text}");
}

#[test]
fn wikidot_typography_preserves_invalid_multiline_math_literal_bytes() {
    let mut text = "NEWLINES\n[[$ E =\n\nmc^2 $]]".to_owned();

    substitute_wikidot(&mut text);

    assert!(text.contains("mc^2 $]]"), "{text}");
    assert!(!text.contains("mc^2\u{00a0}$]]"), "{text}");
    assert!(!text.contains("mc^2\u{fdd3}$]]"), "{text}");
}

#[test]
fn wikidot_unit_typography_skips_quoted_block_attributes() {
    let mut text = concat!(
        "NUMBER: 1 2\n",
        "[[hcell style =\"padding: 0 2px; width: 75%;\"]]CELL[[/hcell]]\n",
        "[[hcell style=\"padding: 0\u{00a0}2px; width: 75%;\"]]NBSP[[/hcell]]\n",
        "PROSE: 0 2px",
    )
    .to_owned();

    crate::preprocess_for_layout(&mut text, crate::layout::Layout::Wikidot);

    assert!(text.contains("NUMBER: 1\u{fdd3}2"), "{text}");
    assert!(
        text.contains(r#"style ="padding: 0 2px; width: 75%;""#),
        "{text}",
    );
    assert!(
        text.contains("style=\"padding: 0\u{00a0}2px; width: 75%;\""),
        "{text}",
    );
    assert!(text.contains("PROSE: 0\u{fdd3}2px"), "{text}");
}

#[test]
fn wikidot_unit_typography_keeps_local_link_label_separators() {
    let mut text = concat!(
        "[/scp-536-fr/offset/0 V]\n",
        "[/other/12 M]\n",
        "PROSE: 0 V",
    )
    .to_owned();

    substitute_wikidot(&mut text);

    assert!(text.contains("[/scp-536-fr/offset/0 V]"), "{text}");
    assert!(text.contains("[/other/12 M]"), "{text}");
    assert!(text.contains("PROSE: 0\u{fdd3}V"), "{text}");
}

#[test]
fn wikidot_typography_skips_nested_quotes_in_block_attributes() {
    let mut text = concat!(
        "[[div style=\"a: url(\"b\"); c: 0 1px;\"]]\nhi\n[[/div]]\n",
        "[[div style=\"background: url(\"https://example.com/a.png\"); box-shadow: 0 1px 2 3px;\" class=\"c\"]]\nbody 0 1px\n[[/div]]\n",
        "[[span style=\"a: url(\"b\"); c: 0 1px;\"]]hi 0 2px[[/span]]",
    )
    .to_owned();

    substitute_wikidot(&mut text);

    assert!(text.contains(r#"style="a: url("b"); c: 0 1px;""#), "{text}");
    assert!(
        text.contains(
            r#"style="background: url("https://example.com/a.png"); box-shadow: 0 1px 2 3px;" class="c""#,
        ),
        "{text}",
    );
    assert!(text.contains("body 0\u{fdd3}1px"), "{text}");
    assert!(text.contains("hi 0\u{fdd3}2px"), "{text}");
}

#[cfg(feature = "html")]
#[test]
fn wikidot_typography_skips_starred_local_and_anchor_links() {
    let mut text = concat!(
        "[*/a-1 2 b]\n",
        "[*/terror-contest-2024 2024년 공포 경연]\n",
        "[*/page-1 2 3 10 kg]\n",
        "[*#sec-1 2 b]\n",
        "[*not-a-link-1 2 b]",
    )
    .to_owned();

    substitute_wikidot(&mut text);

    assert!(text.contains("[*/a-1 2 b]"), "{text}");
    assert!(
        text.contains("[*/terror-contest-2024 2024년 공포 경연]"),
        "{text}"
    );
    assert!(text.contains("[*/page-1 2 3 10 kg]"), "{text}");
    assert!(text.contains("[*#sec-1 2 b]"), "{text}");
    assert!(text.contains("[*not-a-link-1\u{fdd3}2\u{fdd3}b]"), "{text}");

    let render_wikidot = |input: &str| {
        use crate::prelude::PageInfo;
        use crate::render::Render;
        use crate::render::html::HtmlRender;
        let page_info = PageInfo::dummy();
        let settings = crate::settings::WikitextSettings::from_mode(
            crate::settings::WikitextMode::Page,
            crate::layout::Layout::Wikidot,
        );
        let mut pre = input.to_owned();
        crate::preprocess_for_layout(&mut pre, settings.layout);
        let tokens = crate::tokenize(&pre);
        let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };
    assert_eq!(
        render_wikidot("[*#sec-1 2 b]"),
        r##"<p><a href="#sec-1" target="_blank">2 b</a></p>"##,
    );
    assert_eq!(
        render_wikidot("[*not-a-link-1 2 b]"),
        "<p>[*not-a-link-1&#160;2&#160;b]</p>",
    );
}

#[test]
fn wikidot_inline_escape_markers_do_not_pair_across_lines() {
    let mut text = concat!(
        "UNCLOSED:@@OPEN...\n",
        "CROSS:@@OPEN\n",
        "CLOSE:END...@@ AFTER...\n",
        "CLOSED:@@KEEP...@@ CHANGE...",
    )
    .to_owned();

    crate::preprocess_for_layout(&mut text, crate::layout::Layout::Wikidot);

    assert!(text.contains("UNCLOSED:@@OPEN…"), "{text}");
    assert!(text.contains("CROSS:@@OPEN"), "{text}");
    assert!(text.contains("CLOSE:END…@@ AFTER…"), "{text}");
    assert!(text.contains("CLOSED:@@KEEP...@@ CHANGE…"), "{text}");
}

#[test]
fn wikidot_angle_quotes_respect_literal_and_link_owners() {
    let mut text = concat!(
        "PROSE:<<A>>\n",
        "[[code]]\n<<CODE>>\n[[/code]]\n",
        "[[math]]\n<<MATH>>\n[[/math]]\n",
        "[[[scp-002|<<LINK>>]]]\n",
        "[https://example.com/x <<EXTERNAL>>]\n",
        "https://example.com/a>>b\n",
        "@@<<RAW>>@@",
    )
    .to_owned();

    substitute_wikidot(&mut text);

    assert!(text.contains("PROSE:\u{fdd0}A\u{fdd1}"), "{text}");
    assert!(text.contains("<<CODE>>"), "{text}");
    assert!(text.contains("<<MATH>>"), "{text}");
    assert!(text.contains("[[[scp-002|<<LINK>>]]]"), "{text}");
    assert!(
        text.contains("[https://example.com/x <<EXTERNAL>>]"),
        "{text}",
    );
    assert!(text.contains("https://example.com/a>>b"), "{text}");
    assert!(text.contains("@@<<RAW>>@@"), "{text}");
}

#[test]
fn deferring_conditionals_holds_back_only_left_edge_runs() {
    use super::test::test_substitution;

    const DEFERRED_CASES: [(&str, &str); 8] = [
        (
            "<[[iftags +zz-no-such-tag]]x[[/iftags]]<<<",
            "<[[iftags +zz-no-such-tag]]x[[/iftags]]<<<",
        ),
        (
            ".[[iftags +zz-no-such-tag]]x[[/iftags]]...",
            ".[[iftags +zz-no-such-tag]]x[[/iftags]]...",
        ),
        (
            ".[[iftags +zz-no-such-tag]]x[[/iftags]].....",
            ".[[iftags +zz-no-such-tag]]x[[/iftags]].....",
        ),
        (
            "<[[iftags -zz-no-such-tag]]<<<[[/iftags]]",
            "<[[iftags -zz-no-such-tag]]<<<[[/iftags]]",
        ),
        (
            "<[[iftags -zz-no-such-tag]]x[[/iftags]]<<<",
            "<[[iftags -zz-no-such-tag]]x[[/iftags]]<<<",
        ),
        (
            "<[[iftags -zz-no-such-tag]]**b**[[/iftags]]<<<",
            "<[[iftags -zz-no-such-tag]]**b**[[/iftags]]<<<",
        ),
        (
            ". [[iftags +zz-no-such-tag]]x[[/iftags]]. . .",
            ". [[iftags +zz-no-such-tag]]x[[/iftags]]. . .",
        ),
        (
            "[[iftags +a]]1 234[[/iftags]]",
            "[[iftags +a]]1\u{fdd3}234[[/iftags]]",
        ),
    ];
    test_substitution(
        "deferring typography",
        substitute_wikidot_deferring_conditionals,
        &DEFERRED_CASES,
    );
}

#[test]
fn deferring_conditionals_still_converts_undeferred_runs() {
    use super::test::test_substitution;

    const CONVERTED_CASES: [(&str, &str); 9] = [
        ("[[/iftags]]...", "[[/iftags]]\u{2026}"),
        ("[[/iftags]]<<<", "[[/iftags]]\u{fdd0}<"),
        (
            "<[[iftags -zz-no-such-tag]]<<<",
            "<[[iftags -zz-no-such-tag]]\u{fdd0}<",
        ),
        (
            "[[code]][[iftags +x]][[/code]]y[[/iftags]]...",
            "[[code]][[iftags +x]][[/code]]y[[/iftags]]\u{2026}",
        ),
        (
            "@@[[iftags +x]]@@y[[/iftags]]...",
            "@@[[iftags +x]]@@y[[/iftags]]\u{2026}",
        ),
        (
            "[[ifcategory x]]y[[/ifcategory]]...",
            "[[ifcategory x]]y[[/ifcategory]]\u{2026}",
        ),
        (
            "[[iftags +a]]<<<[[iftags +b]]x[[/iftags]]",
            "[[iftags +a]]\u{fdd0}<[[iftags +b]]x[[/iftags]]",
        ),
        (
            "x[[iftags +a]]y[[/iftags]]<>>",
            "x[[iftags +a]]y[[/iftags]]<\u{fdd1}",
        ),
        (
            "x[[iftags +a]]y[[/iftags]]<<>>",
            "x[[iftags +a]]y[[/iftags]]<<\u{fdd1}",
        ),
    ];
    test_substitution(
        "deferring typography negatives",
        substitute_wikidot_deferring_conditionals,
        &CONVERTED_CASES,
    );
}

#[test]
fn deferring_conditionals_is_idempotent_and_public_call_undoes_deferral() {
    for source in [
        "<[[iftags +zz-no-such-tag]]x[[/iftags]]<<<",
        ".[[iftags +zz-no-such-tag]]x[[/iftags]].....",
        "<[[iftags -zz-no-such-tag]]<<<[[/iftags]]",
        "[[/iftags]]...",
        "``q'' [[iftags +a]]x[[/iftags]]...",
    ] {
        let mut once = source.to_owned();
        substitute_wikidot_deferring_conditionals(&mut once);
        let mut twice = once.clone();
        substitute_wikidot_deferring_conditionals(&mut twice);
        assert_eq!(once, twice, "deferring entry must be idempotent: {source}");

        let mut deferred_then_public = once.clone();
        substitute_wikidot(&mut deferred_then_public);
        let mut public_only = source.to_owned();
        substitute_wikidot(&mut public_only);
        assert_eq!(
            deferred_then_public, public_only,
            "public-after-preprocess must match public alone: {source}",
        );
    }

    let mut stray = "[[/iftags]]...".to_owned();
    substitute_wikidot(&mut stray);
    assert_eq!(stray, "[[/iftags]]\u{2026}");
}

#[test]
fn seam_edits_expand_runs_touching_a_seam() {
    assert_eq!(
        wikidot_seam_edits("<<<", &[0]),
        vec![WikidotSeamEdit {
            range: 0..2,
            replacement: WIKIDOT_LEFT_GUILLEMET_SENTINEL_STR,
        }],
    );
    assert_eq!(
        wikidot_seam_edits("...", &[3]),
        vec![WikidotSeamEdit {
            range: 0..3,
            replacement: "\u{2026}",
        }],
    );
    assert_eq!(
        wikidot_seam_edits(". . .", &[0]),
        vec![WikidotSeamEdit {
            range: 0..5,
            replacement: "\u{2026}",
        }],
    );
    assert!(wikidot_seam_edits("<\u{ab}<", &[1]).is_empty());
    assert!(wikidot_seam_edits("a<<<b", &[0]).is_empty());
    assert_eq!(wikidot_seam_edits("<<<", &[3]).len(), 1);
}

#[test]
fn typography_preserves_literal_regions_and_module_bodies_in_both_layouts() {
    use crate::layout::Layout;

    for source in [
        "[[code]]\na... {...x} `q'\n[[/code]]",
        "[[html]]\n<script>f({...o})</script>\n[[/html]]",
        "[[raw]]\n...\n[[/raw]]",
        "@@ ... @@",
        "[[module CSS]]\na::after { content: \"...\"; }\n[[/module]]",
    ] {
        for layout in [Layout::Wikidot, Layout::Wikijump] {
            let mut text = source.to_owned();
            crate::preproc::preprocess_for_layout(&mut text, layout);
            assert!(!text.contains('\u{2026}'), "{layout:?}: {source:?}");
            assert!(!text.contains('\u{2018}'), "{layout:?}: {source:?}");
        }
    }

    for layout in [Layout::Wikidot, Layout::Wikijump] {
        let mut text =
            "[[module Rate]]\nWait... [[module CSS]]\n...\n[[/module]]\nend..."
                .to_owned();
        crate::preproc::preprocess_for_layout(&mut text, layout);
        assert_eq!(
            text, "[[module Rate]]\nWait… [[module CSS]]\n...\n[[/module]]\nend…",
            "{layout:?}"
        );
    }
}

#[test]
fn typography_triggerless_text_is_unchanged() {
    let mut text = "[!-- a ".repeat(64);
    let original = text.clone();
    substitute_wikidot(&mut text);
    assert_eq!(text, original);

    let mut deferring = original.clone();
    substitute_wikidot_deferring_conditionals(&mut deferring);
    assert_eq!(deferring, original);
}

#[test]
fn typography_trigger_guards_keep_their_substitutions() {
    for (input, expected) in [
        ("``double''", "“double”"),
        (",,low''", "„low”"),
        ("`single'", "‘single’"),
        ("wait...", "wait…"),
        ("5 g", "5\u{fdd3}g"),
    ] {
        let mut text = input.to_owned();
        substitute_wikidot(&mut text);
        assert_eq!(text, expected, "{input:?}");
    }
}

#[test]
fn wikidot_head_value_ranges_keep_their_exact_ranges() {
    assert_eq!(wikidot_head_value_ranges("[# page]"), vec![3..7]);
    assert_eq!(wikidot_head_value_ranges("[# x "), vec![3..5]);
    assert!(wikidot_head_value_ranges("[# ").is_empty());
    assert_eq!(wikidot_head_value_ranges("[[# apple 1 2]]"), vec![3..13]);
}

#[test]
fn anchor_head_text_stays_out_of_typography() {
    let mut plain = "1 2".to_owned();
    crate::preproc::preprocess_for_layout(&mut plain, crate::layout::Layout::Wikidot);
    assert_eq!(plain, "1\u{fdd3}2");

    let mut text = "[# page 1 2]".to_owned();
    crate::preproc::preprocess_for_layout(&mut text, crate::layout::Layout::Wikidot);
    assert_eq!(text, "[# page 1 2]");
}

#[test]
fn wikidot_single_bracket_links_keep_ellipsis_and_quotes_literal() {
    for source in [
        "[# hello... world]",
        "[*https://example.com Dear Dr...]",
        "[# hello . . . world]",
        "[# ``hello'' -- world]",
    ] {
        let mut text = source.to_owned();
        crate::preproc::preprocess_for_layout(&mut text, crate::layout::Layout::Wikidot);
        assert_eq!(text, source, "{source:?}");
    }
}

#[test]
fn wikidot_smart_quotes_skip_raw_spans_urls_and_footnotes() {
    use super::test::test_substitution;

    const CASES: [(&str, &str); 25] = [
        ("``a @@b'' c@@ d''", "“a @@b'' c@@ d”"),
        ("``a @<b'' c>@ d''", "“a @<b'' c>@ d”"),
        ("`a @@b' c@@ d'", "‘a @@b' c@@ d’"),
        ("`a @<b' c>@ d'", "‘a @<b' c>@ d’"),
        (",,a @@b'' c@@ d''", "„a @@b'' c@@ d”"),
        (",,a @<b'' c>@ d''", "„a @<b'' c>@ d”"),
        ("``a @@b'' c@@ d", "``a @@b'' c@@ d"),
        ("``a @@''@@ b''", "“a @@''@@ b”"),
        ("`a @@''@@ b'", "‘a @@''@@ b’"),
        ("``a @@b''@@ @@c''@@ d''", "“a @@b''@@ @@c''@@ d”"),
        ("``a @@b''@@ c'' ``d''", "“a @@b''@@ c” “d”"),
        (
            "``a [http://example.com b'' c] d''",
            "“a [http://example.com b'' c] d”",
        ),
        (
            "`a [http://example.com b' c] d'",
            "‘a [http://example.com b' c] d’",
        ),
        (
            ",,a [http://example.com b'' c] d''",
            "„a [http://example.com b'' c] d”",
        ),
        (
            "``a [http://example.com b'' c] d",
            "``a [http://example.com b'' c] d",
        ),
        ("``a [/page b'' c] d''", "“a [/page b'' c] d”"),
        (
            "``a [*http://example.com b'' c] d''",
            "“a [*http://example.com b'' c] d”",
        ),
        ("``a [[[page|b'' c]]] d''", "“a [[[page|b'' c]]] d”"),
        ("``a [[$ b'' $]] c''", "“a [[$ b'' $]] c”"),
        (
            "``a[[footnote]]b''[[/footnote]] c''",
            "“a[[footnote]]b''[[/footnote]] c”",
        ),
        (
            "`a[[footnote]]b'[[/footnote]] c'",
            "‘a[[footnote]]b'[[/footnote]] c’",
        ),
        (
            ",,a[[footnote]]b''[[/footnote]] c''",
            "„a[[footnote]]b''[[/footnote]] c”",
        ),
        (
            "``a[[footnote]]b''\n\nc[[/footnote]] d''",
            "“a[[footnote]]b''\n\nc[[/footnote]] d”",
        ),
        (
            "[[footnote]]``a[[/footnote]] b''",
            "[[footnote]]``a[[/footnote]] b''",
        ),
        (
            "``a[[footnote]]b''[[/footnote]] c",
            "``a[[footnote]]b''[[/footnote]] c",
        ),
    ];

    test_substitution("wikidot smart quotes", substitute_wikidot, &CASES);
}

#[test]
fn wikidot_smart_quotes_handle_nested_and_adjacent_footnote_cases() {
    use super::test::test_substitution;

    const CASES: [(&str, &str); 10] = [
        (
            "`a [[footnote]]`b'[[/footnote]] c'",
            "‘a [[footnote]]‘b’[[/footnote]] c’",
        ),
        (
            ",,a [[footnote]],,b''[[/footnote]] c''",
            "„a [[footnote]]„b”[[/footnote]] c”",
        ),
        (
            "``a [[footnote]]`b'[[/footnote]] c''",
            "“a [[footnote]]‘b’[[/footnote]] c”",
        ),
        (
            "`a[[footnote]]``b''[[/footnote]] c'",
            "‘a[[footnote]]“b”[[/footnote]] c’",
        ),
        (
            "[[footnote]]``a\n\nb''[[/footnote]]",
            "[[footnote]]``a\n\nb''[[/footnote]]",
        ),
        (
            ",,a[[footnote]]b,,c,,d''[[/footnote]] e''",
            "„a[[footnote]]b,,c,,d''[[/footnote]] e”",
        ),
        (
            "``a[[footnote]]@@[[/footnote]]@@ b''[[/footnote]] c''",
            "“a[[footnote]]@@[[/footnote]]@@ b''[[/footnote]] c”",
        ),
        (
            "``a @@[[footnote]]b''[[/footnote]]@@ c''",
            "“a @@[[footnote]]b''[[/footnote]]@@ c”",
        ),
        ("``a''``b''", "“a”“b”"),
        ("``a `b' c''", "“a ‘b’ c”"),
    ];

    test_substitution(
        "wikidot smart quotes nested/adjacent",
        substitute_wikidot,
        &CASES,
    );
}

#[cfg(feature = "html")]
#[test]
fn wikidot_unclosed_code_html_and_math_do_not_suppress_quotes_or_guillemets() {
    let render_wikidot = |input: &str| {
        use crate::prelude::PageInfo;
        use crate::render::Render;
        use crate::render::html::HtmlRender;
        let page_info = PageInfo::dummy();
        let settings = crate::settings::WikitextSettings::from_mode(
            crate::settings::WikitextMode::Page,
            crate::layout::Layout::Wikidot,
        );
        let mut pre = input.to_owned();
        crate::preprocess_for_layout(&mut pre, settings.layout);
        let tokens = crate::tokenize(&pre);
        let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    assert_eq!(
        render_wikidot("[[code]]\n``a'' `b' ,,c'' <<d>> -- ... 1 000"),
        "<p>[[code]]<br />\n&#8220;a&#8221; &#8216;b&#8217; &#8222;c&#8221; &#171;d&#187; &#8212; &#8230; 1&#160;000</p>",
    );
    assert_eq!(
        render_wikidot("[[html]]\n``a'' <<d>>"),
        "<p>[[html]]<br />\n&#8220;a&#8221; &#171;d&#187;</p>",
    );
    assert_eq!(
        render_wikidot("[[math]]\n``a'' <<d>>"),
        "<p>[[math]]<br />\n&#8220;a&#8221; &#171;d&#187;</p>",
    );
    assert_eq!(
        render_wikidot("[[math label1]]\n``a'' <<d>>"),
        "<p>[[math label1]]<br />\n&#8220;a&#8221; &#171;d&#187;</p>",
    );
    assert_eq!(
        render_wikidot("[[code]]\n``a''\n[[/div]]\n``b''"),
        "<p>[[code]]<br />\n&#8220;a&#8221;<br />\n[[/div]]<br />\n&#8220;b&#8221;</p>",
    );
    assert_eq!(
        render_wikidot("> [[code]]\n> ``a'' <<d>>\noutside"),
        "<blockquote><p>[[code]]<br />\n&#8220;a&#8221; &#171;d&#187;</p></blockquote><p>outside</p>",
    );

    let closed_code = render_wikidot("[[code]]\n``a'' <<d>>\n[[/code]]\n``e'' <<f>>");
    assert!(
        closed_code.contains("<code>``a'' &lt;&lt;d&gt;&gt;</code>"),
        "{closed_code}"
    );
    assert!(
        closed_code.contains("&#8220;e&#8221; &#171;f&#187;"),
        "{closed_code}"
    );

    let unclosed_html_then_code =
        render_wikidot("[[html]]\n``a''\n[[code]]\n``b''\n[[/code]]\n``c''");
    assert!(
        unclosed_html_then_code.contains("&#8220;a&#8221;"),
        "{unclosed_html_then_code}"
    );
    assert!(
        unclosed_html_then_code.contains("<code>``b''</code>"),
        "{unclosed_html_then_code}"
    );
    assert!(
        unclosed_html_then_code.contains("&#8220;c&#8221;"),
        "{unclosed_html_then_code}"
    );

    let unclosed_code_then_math =
        render_wikidot("[[code]]\n``a''\n[[math]]\n``b'' <<e>>\n[[/math]]\n``c''");
    assert!(
        unclosed_code_then_math.contains("&#8220;a&#8221;"),
        "{unclosed_code_then_math}"
    );
    assert!(
        unclosed_code_then_math
            .contains(r"\begin{equation} ``b'' &lt;&lt;e&gt;&gt; \end{equation}"),
        "{unclosed_code_then_math}",
    );
    assert!(
        unclosed_code_then_math.contains("&#8220;c&#8221;"),
        "{unclosed_code_then_math}"
    );
}

#[cfg(feature = "html")]
#[test]
fn wikidot_url_trailing_guillemet_before_format_closer() {
    let render_wikidot = |source: &str| {
        use crate::render::Render;
        let mut text = source.to_string();
        let page_info = crate::data::PageInfo::dummy();
        let settings = crate::settings::WikitextSettings::from_mode(
            crate::settings::WikitextMode::Page,
            crate::layout::Layout::Wikidot,
        );
        crate::preprocess_for_layout(&mut text, settings.layout);
        let tokens = crate::tokenize(&text);
        let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
        crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body
    };
    let mono = render_wikidot("{{https://example.com/u>>}}");
    assert_eq!(
        mono,
        "<p><tt><a href=\"https://example.com/u\">https://example.com/u</a>&#187;</tt></p>"
    );
    let dot = render_wikidot("https://example.com/u>>.");
    assert_eq!(
        dot,
        "<p><a href=\"https://example.com/u\">https://example.com/u</a>&#187;.</p>"
    );
    let inner_lt = render_wikidot("{{https://example.com/<<u>>}}");
    assert!(
        inner_lt.contains("<tt>") && inner_lt.contains("&#187;</tt>"),
        "inner << stays protected while trailing >> converts: {inner_lt}"
    );
}

#[cfg(test)]
mod targeted_typography_edge_tests {
    use super::*;
    use crate::parsing::ExtractedToken;

    #[test]
    fn literal_sentinel_restoration_covers_all_typographic_characters() {
        for (sentinel, expected) in [
            (WIKIDOT_LITERAL_EM_DASH_SENTINEL, '\u{2014}'),
            (WIKIDOT_LITERAL_LSQUO_SENTINEL, '\u{2018}'),
            (WIKIDOT_LITERAL_RSQUO_SENTINEL, '\u{2019}'),
            (WIKIDOT_LITERAL_LDQUO_SENTINEL, '\u{201c}'),
            (WIKIDOT_LITERAL_RDQUO_SENTINEL, '\u{201d}'),
            (WIKIDOT_LITERAL_BDQUO_SENTINEL, '\u{201e}'),
            (WIKIDOT_LITERAL_ELLIPSIS_SENTINEL, '\u{2026}'),
        ] {
            assert_eq!(
                wikidot_literal_typography_from_sentinel(sentinel),
                Some(expected)
            );
        }
        assert_eq!(wikidot_literal_typography_from_sentinel('x'), None);
    }

    #[test]
    fn horizontal_ellipsis_ranges_merge_tight_and_spaced_matches() {
        assert_eq!(
            horizontal_ellipsis_ranges("a . . . b...c"),
            vec![2..7, 9..12],
        );
        assert_eq!(horizontal_ellipsis_ranges("... . ."), vec![0..3]);
    }

    #[test]
    fn quote_boundary_and_sentinel_quote_paths_cover_early_returns() {
        assert!(!wikidot_quote_crosses_boundary(&[], 0, 1));

        let mut text = "\u{fdd2}[[footnote]]``a''[[/footnote]]".to_owned();
        let mut buffer = String::new();
        substitute_wikidot_smart_quotes(&mut text, &mut buffer);
        assert_eq!(text, "\u{fdd2}[[footnote]]\u{201c}a\u{201d}[[/footnote]]",);
    }

    #[test]
    fn conditional_quote_helpers_cover_subscript_and_native_skips() {
        let original = ",,a[[iftags x]]b[[/iftags]]c''";
        let mut text = original.to_owned();
        let literal = LiteralRegionIndex::for_typography(&text);
        let protected = typography_protected_ranges(&text, true);
        let owners = typography_owner_ranges(&text);
        let mut buffer = String::new();
        replace_surround_outside_closed_iftags(
            &WIKIDOT_LOW_DOUBLE_QUOTE_SPEC,
            &mut text,
            &mut buffer,
            0,
            &literal,
            &protected,
            &owners,
        );
        assert_eq!(text, original);

        assert!(!contains_closed_conditional(
            "[[iftags x]]body",
            &["iftags"],
            0,
            &LiteralRegionIndex::default(),
        ));
        assert!(!contains_closed_conditional(
            "[[iftagsX]][[/iftags]]",
            &["iftags"],
            0,
            &LiteralRegionIndex::default(),
        ));

        let original = "``a[[iftags x]]b[[/iftags]]c''";
        let mut text = original.to_owned();
        let mut buffer = String::new();
        replace_native_quotes(&NATIVE_DOUBLE_QUOTES, &mut text, &mut buffer);
        assert_eq!(text, original);
    }

    #[test]
    fn deferred_angle_segments_skip_outside_and_overlapping_ranges() {
        let mut output = String::new();
        let mut buffer = String::new();
        replace_angle_quotes_in_segment_deferring(
            "abc",
            0,
            false,
            std::slice::from_ref(&(10..12)),
            &[],
            &mut output,
            &mut buffer,
        );
        assert_eq!(output, "abc");

        let mut output = String::new();
        replace_angle_quotes_in_segment_deferring(
            "abcdef",
            0,
            false,
            &[1..3, 2..4],
            &[],
            &mut output,
            &mut buffer,
        );
        assert_eq!(output, "abcdef");

        let mut output = String::new();
        replace_angle_quotes_in_segment_deferring(
            "abcdef",
            0,
            false,
            &[],
            &[10..12, 1..3, 2..4],
            &mut output,
            &mut buffer,
        );
        assert_eq!(output, "abcdef");
    }

    #[test]
    fn seam_edit_helpers_cover_empty_seams_and_native_ellipsis() {
        assert!(wikidot_seam_edits("abc", &[]).is_empty());
        assert!(wikidot_seam_edits("a>>b", &[0]).is_empty());
        assert_eq!(wikidot_seam_edits("a>>b", &[2]).len(), 1);

        assert!(native_seam_edits("abc", &[]).is_empty());
        assert_eq!(
            native_seam_edits("a...b", &[2]),
            vec![WikidotSeamEdit {
                range: 1..4,
                replacement: "\u{2026}",
            }],
        );
    }

    #[test]
    fn colon_target_and_math_head_helpers_cover_early_returns() {
        let gap_tokens = [
            ExtractedToken {
                token: Token::LeftBracket,
                slice: "[",
                span: 0..1,
            },
            ExtractedToken {
                token: Token::Identifier,
                slice: "a",
                span: 2..3,
            },
        ];
        assert!(!wikidot_colon_target_after(&gap_tokens, 0));

        let plain_tokens = [
            ExtractedToken {
                token: Token::LeftBracket,
                slice: "[",
                span: 0..1,
            },
            ExtractedToken {
                token: Token::Identifier,
                slice: "a",
                span: 1..2,
            },
        ];
        assert!(!wikidot_colon_target_after(&plain_tokens, 0));

        let whitespace_tokens = [
            ExtractedToken {
                token: Token::LeftBlock,
                slice: "[[",
                span: 0..2,
            },
            ExtractedToken {
                token: Token::Whitespace,
                slice: "  ",
                span: 2..4,
            },
        ];
        assert!(math_head_protects(
            &whitespace_tokens,
            0,
            "",
            &[None, Some(1), None],
        ));

        let colon_tokens = [
            ExtractedToken {
                token: Token::LeftBlock,
                slice: "[[",
                span: 0..2,
            },
            ExtractedToken {
                token: Token::Colon,
                slice: ":",
                span: 2..3,
            },
        ];
        assert!(math_head_protects(
            &colon_tokens,
            0,
            "[[",
            &[None, Some(1), None],
        ));

        assert_eq!(math_head_chunks("a b "), vec!["a", "b"]);
        assert_eq!(math_head_chunks("a b"), vec!["a", "b"]);
    }
}

#[test]
fn shift_ranges_after_edits_tracks_cumulative_deltas() {
    let mut ranges = vec![0..5, 10..12, 20..25];
    shift_ranges_after_edits(&mut ranges, &[7, 15], 2);
    assert_eq!(ranges, vec![0..5, 12..14, 24..29]);

    let mut boundary = vec![3..7, 9..15];
    shift_ranges_after_edits(&mut boundary, &[7, 15], 2);
    assert_eq!(boundary, vec![3..7, 11..17]);

    let mut empty: Vec<std::ops::Range<usize>> = Vec::new();
    shift_ranges_after_edits(&mut empty, &[3], 2);
    assert!(empty.is_empty());
}
