/*
 * wikidot_literal.rs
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

use std::ops::Range;

/// The kind of a hidden or literal Wikidot source region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiteralRegionKind {
    Comment,
    Code,
    Html,
    RawBlock,
    RawInline,
    Form,
}

/// A hidden or literal byte range in Wikidot source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiteralRegion {
    pub range: Range<usize>,
    pub kind: LiteralRegionKind,
}

/// Scan Wikidot comment, literal block, and raw inline regions in linear time.
pub fn scan_literal_regions(source: &str) -> Vec<LiteralRegion> {
    crate::work::observe_input(source.len());
    let blocks = collect_block_ranges(source);
    let comments = collect_comment_ranges(source, &blocks);
    let unguarded_raw = raw_ranges(source, &[]);
    let opaque = merge_owned_ranges([&blocks, &unguarded_raw, &comments]);
    let opaque: Vec<Range<usize>> = opaque
        .into_iter()
        .filter_map(|region| {
            (source.as_bytes().get(region.range.start) == Some(&b'[')
                && region.range.end < source.len())
            .then_some(region.range)
        })
        .collect();
    let raw = raw_ranges(source, &opaque);
    merge_owned_ranges([&blocks, &raw, &comments])
}

fn raw_ranges(source: &str, opaque: &[Range<usize>]) -> Vec<LiteralRegion> {
    crate::wikidot_raw_escape::raw_spans(source, opaque)
        .into_iter()
        .map(|span| LiteralRegion {
            range: span.start..span.end,
            kind: LiteralRegionKind::RawInline,
        })
        .collect()
}

fn merge_owned_ranges<const N: usize>(
    streams: [&[LiteralRegion]; N],
) -> Vec<LiteralRegion> {
    let mut indices = [0usize; N];
    let mut selected: Vec<LiteralRegion> = Vec::new();
    loop {
        let next = streams
            .iter()
            .enumerate()
            .filter_map(|(stream, ranges)| {
                ranges
                    .get(indices[stream])
                    .map(|region| (region.range.start, region.range.end, stream))
            })
            .min();
        let Some((_, _, stream)) = next else {
            break;
        };
        let region = &streams[stream][indices[stream]];
        indices[stream] += 1;
        if selected
            .last()
            .is_none_or(|previous| previous.range.end <= region.range.start)
        {
            selected.push(region.clone());
        }
    }
    selected
}

fn collect_block_ranges(source: &str) -> Vec<LiteralRegion> {
    let bytes = source.as_bytes();
    let mut ranges = Vec::new();
    let mut index = 0usize;
    let mut line_prefix = true;
    while index < bytes.len() {
        crate::work::record_work(1);
        let byte = bytes[index];
        if line_prefix
            && byte == b'['
            && bytes.get(index + 1) == Some(&b'[')
            && let Some((kind, name, opener_end)) = parse_block_opener(bytes, index)
        {
            let end = find_block_closer(source, opener_end, name).unwrap_or(bytes.len());
            ranges.push(LiteralRegion {
                range: index..end,
                kind,
            });
            crate::work::record_work(end.saturating_sub(index).max(1));
            line_prefix = line_prefix_after(bytes, index, end, line_prefix);
            index = end;
            continue;
        }
        if matches!(byte, b'\n' | b'\r') {
            line_prefix = true;
        } else if line_prefix && !matches!(byte, b' ' | b'\t' | b'>') {
            line_prefix = false;
        }
        index += 1;
    }
    ranges
}

fn line_prefix_after(
    bytes: &[u8],
    start: usize,
    end: usize,
    mut line_prefix: bool,
) -> bool {
    for &byte in &bytes[start..end.min(bytes.len())] {
        if matches!(byte, b'\n' | b'\r') {
            line_prefix = true;
        } else if line_prefix && !matches!(byte, b' ' | b'\t' | b'>') {
            line_prefix = false;
        }
    }
    line_prefix
}

fn parse_block_opener(
    bytes: &[u8],
    start: usize,
) -> Option<(LiteralRegionKind, &'static str, usize)> {
    let line_end = bytes[start..]
        .iter()
        .position(|&byte| matches!(byte, b'\n' | b'\r'))
        .map_or(bytes.len(), |offset| start + offset);
    let head_start = start + 2;
    let head_end = bytes[head_start..line_end]
        .windows(2)
        .position(|window| window == b"]]")
        .map(|offset| head_start + offset)?;
    let head = trim_ascii(&bytes[head_start..head_end]);
    let name = head
        .split(|byte| byte.is_ascii_whitespace())
        .next()
        .filter(|name| !name.is_empty())?;
    let (kind, close_name) = if name.eq_ignore_ascii_case(b"code") {
        (LiteralRegionKind::Code, "code")
    } else if name.eq_ignore_ascii_case(b"html") {
        (LiteralRegionKind::Html, "html")
    } else if name.eq_ignore_ascii_case(b"raw") {
        (LiteralRegionKind::RawBlock, "raw")
    } else if head.eq_ignore_ascii_case(b"form") {
        (LiteralRegionKind::Form, "form")
    } else {
        return None;
    };
    Some((kind, close_name, head_end + 2))
}

fn trim_ascii(mut bytes: &[u8]) -> &[u8] {
    while bytes.first().is_some_and(u8::is_ascii_whitespace) {
        bytes = &bytes[1..];
    }
    while bytes.last().is_some_and(u8::is_ascii_whitespace) {
        bytes = &bytes[..bytes.len() - 1];
    }
    bytes
}

fn find_block_closer(source: &str, from: usize, name: &str) -> Option<usize> {
    let bytes = source.as_bytes();
    let name = name.as_bytes();
    let mut cursor = from;
    while cursor < bytes.len() {
        let relative = source[cursor..].find("[[/")?;
        let start = cursor + relative;
        crate::work::record_work(1);
        let name_start = start + 3;
        let name_end = name_start + name.len();
        if bytes
            .get(name_start..name_end)
            .is_some_and(|candidate| candidate.eq_ignore_ascii_case(name))
        {
            let mut end = name_end;
            while matches!(bytes.get(end), Some(b' ' | b'\t')) {
                end += 1;
            }
            if bytes
                .get(end..end + 2)
                .is_some_and(|candidate| candidate == b"]]")
            {
                return Some(end + 2);
            }
        }
        cursor = start + 3;
    }
    None
}

fn collect_comment_ranges(source: &str, blocks: &[LiteralRegion]) -> Vec<LiteralRegion> {
    let mut ranges = Vec::new();
    let mut cursor = 0usize;
    let mut block_index = 0usize;
    while let Some(relative) = source[cursor..].find("[!--") {
        crate::work::record_work(1);
        let start = cursor + relative;
        while blocks
            .get(block_index)
            .is_some_and(|block| block.range.end <= start)
        {
            block_index += 1;
        }
        if let Some(block) = blocks.get(block_index)
            && block.range.start <= start
        {
            cursor = block.range.end;
            continue;
        }
        let body = start + "[!--".len();
        let end = source[body..]
            .find("--]")
            .map_or(source.len(), |offset| body + offset + "--]".len());
        ranges.push(LiteralRegion {
            range: start..end,
            kind: LiteralRegionKind::Comment,
        });
        cursor = end;
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(source: &str) -> Vec<(Range<usize>, LiteralRegionKind)> {
        scan_literal_regions(source)
            .into_iter()
            .map(|region| (region.range, region.kind))
            .collect()
    }

    #[test]
    fn scans_comments_blocks_and_raw_spans() {
        let source = concat!(
            "a [!-- c --] b\n",
            "  [[code type=\"rust\"]]x[[/Code ]] y\n",
            "> [[html]]<b>h</b>[[/html]]\n",
            "[[raw]]r[[/raw]]\n",
            "[[form]]\nf\n[[/form]]\n",
            "@@raw@@ @<angle>@\n",
        );
        let regions = kinds(source);
        let mut ranges: Vec<(&str, LiteralRegionKind)> = regions
            .iter()
            .map(|(range, kind)| (&source[range.clone()], *kind))
            .collect();
        ranges.sort_unstable_by_key(|(text, _)| *text);
        assert!(ranges.contains(&("[!-- c --]", LiteralRegionKind::Comment)));
        assert!(
            ranges.contains(&(
                "[[code type=\"rust\"]]x[[/Code ]]",
                LiteralRegionKind::Code
            ))
        );
        assert!(ranges.contains(&("[[html]]<b>h</b>[[/html]]", LiteralRegionKind::Html)));
        assert!(ranges.contains(&("[[raw]]r[[/raw]]", LiteralRegionKind::RawBlock)));
        assert!(ranges.contains(&("[[form]]\nf\n[[/form]]", LiteralRegionKind::Form)));
        assert!(ranges.contains(&("@@raw@@", LiteralRegionKind::RawInline)));
        assert!(ranges.contains(&("@<angle>@", LiteralRegionKind::RawInline)));
        assert_eq!(regions.len(), ranges.len());
    }

    #[test]
    fn unclosed_comments_blocks_and_raw_ownership() {
        assert_eq!(
            kinds("[!-- open\nrest"),
            vec![(0..14, LiteralRegionKind::Comment)]
        );
        assert_eq!(
            kinds("[[code]]\nbody"),
            vec![(0..13, LiteralRegionKind::Code)]
        );
        assert_eq!(kinds("[[code\nbody"), vec![]);
        assert_eq!(
            kinds("@@[!--@@\n[[include live]]"),
            vec![(0..8, LiteralRegionKind::RawInline)]
        );
        assert_eq!(
            kinds("@@ [[code]] @@"),
            vec![(0..14, LiteralRegionKind::RawInline)]
        );
        assert_eq!(
            kinds("[!-- [[code]] --]"),
            vec![(0..17, LiteralRegionKind::Comment)]
        );
        assert_eq!(
            kinds("[[code]] [!-- x --] [[/code]]"),
            vec![(0..29, LiteralRegionKind::Code)]
        );
    }

    #[test]
    fn block_prefixes_and_non_block_lines() {
        assert_eq!(kinds("text [[code]]x[[/code]]"), vec![]);
        assert_eq!(kinds("[[codex]]x[[/codex]]"), vec![]);
        assert_eq!(
            kinds("[[ code ]]\nx\n[[/code]]"),
            vec![(0..22, LiteralRegionKind::Code)]
        );
        assert_eq!(kinds("[[]]x"), vec![]);
        assert_eq!(kinds("[[form id=\"x\"]]x[[/form]]"), vec![]);
        assert_eq!(
            kinds("[[code]]x[[/codex]][[/code ]]"),
            vec![(0..29, LiteralRegionKind::Code)]
        );
        let quoted = "> > [[code]]\n> x\n> [[/code]] tail\n[[html]]y[[/html]]";
        let (code_start, _) = quoted.split_once("[[code]]").unwrap();
        let code_len = quoted
            .find(" tail")
            .unwrap()
            .saturating_sub(code_start.len());
        let html_start = quoted.find("[[html]]").unwrap();
        let html_end = html_start + "[[html]]y[[/html]]".len();
        assert_eq!(
            kinds(quoted),
            vec![
                (
                    code_start.len()..code_start.len() + code_len,
                    LiteralRegionKind::Code
                ),
                (html_start..html_end, LiteralRegionKind::Html),
            ]
        );
        assert_eq!(
            kinds("[!-- c --] [[code]]x[[/code]]\n[[code]]y[[/code]]"),
            vec![
                (0..10, LiteralRegionKind::Comment),
                (30..48, LiteralRegionKind::Code),
            ]
        );
        assert_eq!(
            kinds("[!-- [[code]] x"),
            vec![(0..15, LiteralRegionKind::Comment)]
        );
    }

    #[test]
    fn later_block_does_not_reopen_comment_scan() {
        let source = "[[code]]\n[[include leaf]]\n[[/code]]\n[!--\n[[include live]]\n--]";
        let regions = kinds(source);
        assert_eq!(regions[0].1, LiteralRegionKind::Code);
        assert_eq!(regions[1].1, LiteralRegionKind::Comment);
        assert!(regions[1].0.start > regions[0].0.end);
    }

    #[test]
    fn comment_and_block_ranges_are_linear_work() {
        let source = format!(
            "{}[[code]]{}[[/code]]{}",
            "[!-- c --] ".repeat(256),
            "x".repeat(1024),
            "@@r@@ ".repeat(256),
        );
        crate::work::reset_work();
        let regions = scan_literal_regions(&source);
        assert!(!regions.is_empty());
        assert!(crate::work::work_within_linear_bound(256, 4096));
    }
}
