/*
 * wikidot_code/document.rs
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

use std::borrow::Cow;
use std::ops::Range;
use wikidot_normalize::normalize;

pub const MAX_CODE_BLOCKS: usize = 4096;
pub const MAX_SCAN_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeScanError {
    ScanTooLarge,
    TooManyBlocks,
    MalformedHead(usize),
    NestedOpen(usize),
    UnmatchedClose(usize),
    UnclosedBlock(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedCodeBlock<'a> {
    /// Byte span from the first opening bracket through the last closing bracket.
    pub source_range: Range<usize>,
    pub start_line: usize,
    pub end_line: usize,
    pub head: &'a str,
    pub language: Option<&'a str>,
    pub name: Option<String>,
    pub url: Option<&'a str>,
    /// Physical body lines, including their original terminators.
    pub raw_contents: &'a str,
    /// Storage form with CRLF folded to LF and trailing newlines removed.
    pub contents: Cow<'a, str>,
    pub comment_wrapped: bool,
}

#[derive(Default)]
struct Head<'a> {
    language: Option<&'a str>,
    name: Option<String>,
    url: Option<&'a str>,
}

struct OpenBlock<'a> {
    line: usize,
    offset: usize,
    head: &'a str,
    fields: Head<'a>,
    body_start: usize,
}

fn parse_head(mut rest: &str) -> Option<Head<'_>> {
    rest = rest.strip_suffix("]]")?;
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let mut head = Head::default();
    while !rest.trim_start().is_empty() {
        let (key, quoted) = rest.split_once('=')?;
        let key = key.trim();
        if key.is_empty() || key.contains(char::is_whitespace) {
            return None;
        }
        let quote = quoted.chars().next()?;
        if !matches!(quote, '"' | '\'') {
            return None;
        }
        let (value, tail) = quoted[1..].split_once(quote)?;
        rest = tail;
        if key.eq_ignore_ascii_case("type") {
            if head.language.is_some() || !(1..=64).contains(&value.len()) {
                return None;
            }
            head.language = Some(value);
        } else if key.eq_ignore_ascii_case("name") {
            if head.name.is_some() || !(1..=255).contains(&value.len()) {
                return None;
            }
            let mut name = value.to_owned();
            normalize(&mut name);
            head.name = Some(name);
        } else if key.eq_ignore_ascii_case("url") {
            head.url = Some(value);
        }
    }
    Some(head)
}

fn storage_contents(raw: &str) -> Cow<'_, str> {
    if raw.contains("\r\n") {
        let mut text = raw.replace("\r\n", "\n");
        text.truncate(text.trim_end_matches('\n').len());
        Cow::Owned(text)
    } else {
        Cow::Borrowed(raw.trim_end_matches('\n'))
    }
}

/// Scan a single source document in physical line order. Error lines are zero-based.
/// The independent scan allowance also applies when the parser has exhausted its budget.
pub fn scan_code_blocks(
    source: &str,
) -> Result<Vec<ScannedCodeBlock<'_>>, CodeScanError> {
    if source.len() > MAX_SCAN_BYTES {
        return Err(CodeScanError::ScanTooLarge);
    }
    let mut blocks = Vec::new();
    let mut open: Option<OpenBlock<'_>> = None;
    let mut in_comment = false;
    let mut offset = 0;
    for (index, physical) in source.split_inclusive('\n').enumerate() {
        let start = offset;
        offset += physical.len();
        let line = physical
            .strip_suffix("\r\n")
            .or_else(|| physical.strip_suffix('\n'))
            .unwrap_or(physical);
        let marker = line.trim_start();
        let marker_start = start + (line.len() - marker.len());
        if marker.trim_end().eq_ignore_ascii_case("[[/code]]") {
            let Some(block) = open.take() else {
                return Err(CodeScanError::UnmatchedClose(index));
            };
            if blocks.len() == MAX_CODE_BLOCKS {
                return Err(CodeScanError::TooManyBlocks);
            }
            let raw_contents = &source[block.body_start..start];
            blocks.push(ScannedCodeBlock {
                source_range: block.offset..marker_start + "[[/code]]".len(),
                start_line: block.line,
                end_line: index,
                head: block.head,
                language: block.fields.language,
                name: block.fields.name,
                url: block.fields.url,
                raw_contents,
                contents: storage_contents(raw_contents),
                comment_wrapped: in_comment,
            });
        } else if let Some((prefix, rest)) = marker.split_at_checked("[[code".len())
            && prefix.eq_ignore_ascii_case("[[code")
            && (rest.starts_with("]]") || rest.starts_with(char::is_whitespace))
        {
            if open.is_some() {
                return Err(CodeScanError::NestedOpen(index));
            }
            let fields = parse_head(rest).ok_or(CodeScanError::MalformedHead(index))?;
            open = Some(OpenBlock {
                line: index,
                offset: marker_start,
                head: marker,
                fields,
                body_start: offset,
            });
        } else if open.is_none() {
            let mut rest = line;
            while let Some((_, tail)) =
                rest.split_once(if in_comment { "--]" } else { "[!--" })
            {
                in_comment = !in_comment;
                rest = tail;
            }
        }
    }
    if let Some(block) = open {
        return Err(CodeScanError::UnclosedBlock(block.line));
    }
    Ok(blocks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordered_blocks_preserve_source_and_normalize_storage() {
        let input = "前\r\n　[[CODE TYPE='JavaScript' Name=\"Ａ/B C\" URL='a?b=木' extra='']]\r\n😀\r\n[[/code]] trailing\n\r\n [[/CODE]] \t\r\n[[code]]\n[[/code]]";
        let blocks = scan_code_blocks(input).unwrap();
        assert_eq!(blocks.len(), 2);
        let block = &blocks[0];
        assert_eq!((block.start_line, block.end_line), (1, 5));
        assert_eq!(block.language, Some("JavaScript"));
        assert_eq!(block.name.as_deref(), Some("a-b-c"));
        assert_eq!(block.url, Some("a?b=木"));
        assert_eq!(block.raw_contents, "😀\r\n[[/code]] trailing\n\r\n");
        assert_eq!(block.contents, "😀\n[[/code]] trailing");
        assert_eq!(
            &input[block.source_range.clone()],
            format!("{}\r\n{} [[/CODE]]", block.head, block.raw_contents)
        );
        assert_eq!(blocks[1].contents, "");
        assert_eq!(blocks[1].end_line, 7);
        let space = scan_code_blocks("[[code name=' ']]\nx\n\n[[/code]]").unwrap();
        assert_eq!(space[0].name.as_deref(), Some(""));
        assert_eq!(space[0].contents, "x");
    }

    #[test]
    fn comments_only_change_ownership_outside_blocks() {
        let input = "stray --] [!-- x --] [!--\n[[code]]\n--]\n[[/code]]\n[[code]]\nx\n[[/code]]\n--]\n[[code]]\n[!--\n[[/code]]\n[[code]]\ny\n[[/code]]\n[!--\n[[code]]\nz\n[[/code]]";
        let blocks = scan_code_blocks(input).unwrap();
        assert_eq!(
            blocks.iter().map(|b| b.comment_wrapped).collect::<Vec<_>>(),
            [true, true, false, false, true]
        );
    }

    #[test]
    fn whole_document_rejection_discards_earlier_blocks() {
        for input in ["", "[[é\n[[codex]]\n[[code-example]]\n[[代码]]"] {
            assert_eq!(scan_code_blocks(input), Ok(vec![]));
        }
        for (tail, error) in [
            ("[[code]]", CodeScanError::UnclosedBlock(2)),
            ("[[/code]]", CodeScanError::UnmatchedClose(2)),
            (
                "[[code]]\n[[code]]\n[[/code]]",
                CodeScanError::NestedOpen(3),
            ),
        ] {
            assert_eq!(
                scan_code_blocks(&format!("[[code]]\n[[/code]]\n{tail}")),
                Err(error)
            );
        }
        for head in [
            "[[code]] ",
            "[[code]] x]]",
            "[[code flag]]",
            "[[code type=x]]",
            "[[code type=]]",
            "[[code type='x]]",
            "[[code ='v']]",
            "[[code a b='v']]",
            "[[code type='']]",
            "[[code name='']]",
            "[[code type='a' TYPE='b']]",
            "[[code name='a' NAME='b']]",
            &format!("[[code type='{}']]", "x".repeat(65)),
            &format!("[[code name='{}']]", "Ａ".repeat(86)),
        ] {
            assert_eq!(
                scan_code_blocks(&format!("{head}\nx\n[[/code]]")),
                Err(CodeScanError::MalformedHead(0)),
                "{head}"
            );
        }
    }

    #[test]
    fn independent_limits_are_inclusive() {
        let mut input = "[[code]]\nx\n[[/code]]\n".repeat(MAX_CODE_BLOCKS);
        assert_eq!(scan_code_blocks(&input).unwrap().len(), MAX_CODE_BLOCKS);
        input.push_str("[[code]]\nx\n[[/code]]");
        assert_eq!(scan_code_blocks(&input), Err(CodeScanError::TooManyBlocks));
        let input = "x".repeat(MAX_SCAN_BYTES + 1);
        assert_eq!(scan_code_blocks(&input), Err(CodeScanError::ScanTooLarge));
        assert_eq!(scan_code_blocks(&input[..MAX_SCAN_BYTES]), Ok(vec![]));
    }
}
