/*
 * preproc/block_heads/mod.rs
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

//! Rewrites Wikidot block heads that close later than their first `]]`.
//!
//! Wikidot ends a `[[div]]` head at the first `]]` that ends a line, and reads
//! everything before it as attribute text. The parser reads one bracket pair per
//! head, so a paired head is rewritten to the attributes that Wikidot keeps.

mod scan;

use self::scan::*;
use std::ops::Range;

use super::typography::WIKIDOT_STRIPPED_FFFD_SENTINEL as LITERAL_BRACKET;

const KEPT_ATTRIBUTES: [&str; 5] = ["id", "class", "style", "role", "type"];

fn mask_ranges(source: &mut [u8], ranges: impl IntoIterator<Item = Range<usize>>) {
    for range in ranges {
        source[range].fill(MASK);
    }
}

fn html_head(source: &[u8], at: usize) -> Option<usize> {
    bracket_head(source, at, b"[[html")
}

fn module_head(source: &[u8], at: usize) -> Option<usize> {
    let spaces = literal(source, at, b"[[module")?;
    let name = skip_whitespace(source, spaces);
    let length = source[name..]
        .iter()
        .take_while(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'/')
        })
        .count();
    let head = name > spaces && length > 0;
    line_head(
        source,
        bracket_head(source, at, b"[[module").filter(|_| head)?,
    )
    .map(|end| end.body)
}

type Head = fn(&[u8], usize) -> Option<usize>;

fn mask_hosted_bodies(source: &mut [u8]) {
    let hosts: [(&[u8], Head, &[u8]); 2] = [
        (b"[[html", html_head, b"[[/html]]"),
        (b"[[module", module_head, b"\n[[/module]]"),
    ];
    for (opener, head, closer) in hosts {
        let mut at = 0;
        while let Some(open) = find(source, at, opener) {
            at = open + opener.len();
            if open > 0 && source[open - 1] != b'\n' {
                continue;
            }
            let Some(body) = head(source, open) else {
                continue;
            };
            let Some(close) = find(source, body, closer) else {
                break;
            };
            if find(&source[..close], body, opener).is_none() {
                source[open..close + closer.len()].fill(MASK);
                at = close + closer.len();
            }
        }
    }
}

/// A footnote takes the whitespace before it, so a head on the line above does
/// not end that line.
fn mask_footnotes(source: &mut [u8]) {
    let mut at = 0;
    while let Some(open) = find(source, at, b"[[footnote]]") {
        let Some(close) = find(source, open, b"[[/footnote]]") else {
            break;
        };
        at = close + b"[[/footnote]]".len();
        let leading = source[..open]
            .iter()
            .rposition(|&byte| !is_space(byte))
            .map_or(0, |last| last + 1);
        source[leading..at].fill(MASK);
    }
}

fn mask_earlier_rules(text: &str) -> (Vec<u8>, Vec<usize>) {
    let mut source = text.as_bytes().to_vec();
    mask_ranges(
        &mut source,
        super::whitespace::wikidot_literal_body_ranges(text),
    );
    mask_ranges(
        &mut source,
        crate::wikidot_raw_escape::numbered_escapes(text)
            .into_iter()
            .map(|escape| escape.start..escape.end),
    );
    let mut at = 0;
    while let Some(open) = find(&source, at, b"[!--") {
        let Some(close) = find(&source, open + 4, b"--]") else {
            break;
        };
        at = close + 3;
        let line = usize::from(open > 0 && source[open - 1] == b'\n');
        source[open - line..at].fill(b' ');
    }
    mask_hosted_bodies(&mut source);
    mask_footnotes(&mut source);
    at = 0;
    while let Some(open) = find(&source, at, b"[[# ") {
        at = open + 1;
        let name = open + 4;
        let length = source[name..]
            .iter()
            .take_while(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'%')
            })
            .count();
        if length > 0
            && let Some(end) = literal(&source, name + length, b"]]")
        {
            source[open..end].fill(MASK);
        }
    }
    at = 0;
    while let Some(open) = find(&source, at, b"[[[") {
        at = open + 1;
        let target = open + 3;
        let length = source[target..]
            .iter()
            .take_while(|byte| !matches!(byte, b'[' | b']'))
            .count();
        if length > 0
            && let Some(end) = literal(&source, target + length, b"]]]")
        {
            source[open..end].fill(MASK);
        }
    }
    at = 0;
    while let Some(close) = find(&source, at, b"[[/div]]") {
        at = close + b"[[/div]]".len();
        let next = skip_whitespace(&source, at);
        if literal(&source, next, DIV.prefix).is_some() {
            source[at..next].fill(MASK);
        }
    }
    let mut inline: Vec<usize> = [&ANCHOR, &SPAN, &SIZE]
        .into_iter()
        .flat_map(|rule| replace_pairs(&mut source, rule))
        .map(|pair| pair.head.start)
        .collect();
    inline.sort_unstable();
    (source, inline)
}

/// The `name="value"` pairs of a head, split the way Wikidot splits them.
fn attributes(text: &str) -> Vec<(&str, &str)> {
    const TRIMMED: [char; 6] = [' ', '\t', '\n', '\r', '\0', '\u{b}'];
    let mut sections = text.trim_matches(TRIMMED).split("=\"");
    let mut key = sections.next().unwrap_or_default().trim_matches(TRIMMED);
    let mut pairs = Vec::new();
    for section in sections {
        let end = section.rfind('"');
        pairs.push((key, &section[..end.unwrap_or(0)]));
        let skipped = end.map_or_else(
            || section.chars().next().map_or(0, char::len_utf8),
            |end| end + 1,
        );
        key = section[skipped..].trim_matches(TRIMMED);
    }
    pairs
}

fn kept_attributes(text: &str) -> Option<String> {
    let mut kept = String::new();
    let given = attributes(text);
    for (index, (name, value)) in given.iter().enumerate() {
        let repeated = given[index + 1..].iter().any(|(later, _)| later == name);
        let allowed = KEPT_ATTRIBUTES.contains(name) || name.starts_with("data-");
        if repeated || !allowed || matches!(*value, "" | "0") {
            continue;
        }
        if value.contains('\n') || value.contains("\"]") {
            return None;
        }
        kept.push(' ');
        kept.push_str(name);
        kept.push_str("=\"");
        kept.push_str(value);
        kept.push('"');
    }
    Some(kept)
}

fn conditional(text: &str) -> bool {
    [&b"[[iftags"[..], b"[[/iftags", b"[[#if", b"[[footnote"]
        .iter()
        .any(|name| find(text.as_bytes(), 0, name).is_some())
}

fn div_edits(
    text: &str,
    source: &mut [u8],
    inline: &[usize],
    edits: &mut Vec<(Range<usize>, String)>,
) -> Vec<Pair> {
    let extended = |open: usize, brackets: usize| {
        let head = &text[open..brackets];
        head.find("]]").is_some_and(|close| close + 2 < head.len()) || head.contains('\n')
    };
    let pairs = replace_pairs(source, &DIV);
    let mut closers: Vec<usize> = pairs.iter().map(|pair| pair.closer.start).collect();
    closers.sort_unstable();
    let any_within = |sorted: &[usize], range: &Range<usize>| {
        let next = sorted.partition_point(|&start| start < range.start);
        sorted.get(next).is_some_and(|start| range.contains(start))
    };
    for pair in &pairs {
        let open = pair.head.start;
        let swallowed = open..pair.brackets;
        if !extended(open, pair.brackets)
            || any_within(inline, &swallowed)
            || any_within(&closers, &swallowed)
            || conditional(&text[swallowed])
        {
            continue;
        }
        if let Some(name) = div_name_end(text.as_bytes(), open)
            && let Some(kept) = kept_attributes(&text[name..pair.brackets - 2])
        {
            edits.push((name..pair.brackets, format!("{kept}]]")));
        }
    }
    pairs
}

/// Whether the last explicit list tag in the range leaves a list open.
fn last_list_tag_opens(source: &[u8], range: Range<usize>) -> Option<bool> {
    range.rev().find_map(|at| {
        let closes = [&b"[[/u"[..], b"[[/o"]
            .iter()
            .any(|tag| literal(source, at, tag).is_some());
        let opens = [&b"[[ul"[..], b"[[ol", b"[[li"]
            .iter()
            .any(|tag| literal(source, at, tag).is_some())
            && source.get(at + 4) != Some(&MASK);
        (closes || opens).then_some(opens)
    })
}

/// Keeps an unpaired div head inside a paired div from opening a block.
fn literal_edits(
    text: &str,
    source: &[u8],
    pairs: &[Pair],
    edits: &mut Vec<(Range<usize>, String)>,
) {
    if conditional(text) {
        return;
    }
    let mut at = 0;
    let mut paired = pairs.iter().peekable();
    let mut paired_until = 0;
    let mut in_list = false;
    while let Some(open) = find(source, at, DIV.prefix) {
        in_list = last_list_tag_opens(source, at..open).unwrap_or(in_list);
        at = open + DIV.prefix.len();
        while let Some(pair) = paired.next_if(|pair| pair.head.end <= open) {
            paired_until = paired_until.max(pair.closer.start);
        }
        let name = at + usize::from(source.get(at) == Some(&b'_'));
        let head = source
            .get(name)
            .is_some_and(|&byte| byte == b']' || is_space(byte));
        let joined = find(source, name, b"]]").is_some_and(|close| {
            line_end_after(source, close + 2).is_none()
                && line_end_after(text.as_bytes(), close + 2).is_some()
        });
        if head && open < paired_until && !joined && !in_list {
            let line = text[..open].trim_end_matches([' ', '\n']).len();
            if line
                .checked_sub(b"[[/div]]".len())
                .is_some_and(|close| (DIV.closer)(text.as_bytes(), close).is_some())
            {
                edits.push((line..open, String::new()));
            }
            edits.push((open + 1..open + 1, LITERAL_BRACKET.to_string()));
        }
    }
}

pub(super) fn canonicalize(text: &mut String) {
    if find(text.as_bytes(), 0, DIV.prefix).is_none() {
        return;
    }
    let (mut source, inline) = mask_earlier_rules(text);
    let mut edits = Vec::new();
    let pairs = div_edits(text, &mut source, &inline, &mut edits);
    literal_edits(text, &source, &pairs, &mut edits);
    if edits.is_empty() {
        return;
    }
    edits.sort_unstable_by_key(|(range, _)| (range.start, range.end));
    let mut output = String::with_capacity(text.len());
    let mut copied = 0;
    for (range, replacement) in edits {
        output.push_str(text.get(copied..range.start).unwrap_or_default());
        output.push_str(&replacement);
        copied = copied.max(range.end);
    }
    output.push_str(&text[copied..]);
    *text = output;
}
