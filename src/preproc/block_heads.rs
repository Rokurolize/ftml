/*
 * preproc/block_heads.rs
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

use std::collections::HashMap;
use std::ops::Range;

use super::typography::WIKIDOT_STRIPPED_FFFD_SENTINEL as LITERAL_BRACKET;

const MASK: u8 = 0;
const MAX_NESTING: usize = 128;
const MAX_PASSES: usize = 64;
const KEPT_ATTRIBUTES: [&str; 5] = ["id", "class", "style", "role", "type"];

/// The end of a head's closing brackets and the start of its body.
#[derive(Clone, Copy)]
struct HeadEnd {
    brackets: usize,
    body: usize,
}

struct PairRule {
    prefix: &'static [u8],
    opener: fn(&[u8], usize, &[HeadEnd]) -> Option<HeadEnd>,
    closer: fn(&[u8], usize) -> Option<usize>,
    replace: fn(&mut [u8], &Pair),
    nests: bool,
}

const DIV: PairRule = PairRule {
    prefix: b"[[div",
    opener: div_opener,
    closer: |source, at| literal(source, at, b"[[/div]]"),
    replace: replace_div,
    nests: true,
};

const SPAN: PairRule = PairRule {
    prefix: b"[[span",
    opener: |source, at, _| inline_head(scored_head(source, at, b"[[span")),
    closer: |source, at| literal(source, at, b"[[/span]]"),
    replace: replace_inline,
    nests: true,
};

const ANCHOR: PairRule = PairRule {
    prefix: b"[[a",
    opener: |source, at, _| inline_head(scored_head(source, at, b"[[a")),
    closer: |source, at| literal(source, at, b"[[/a]]"),
    replace: replace_inline,
    nests: false,
};

const SIZE: PairRule = PairRule {
    prefix: b"[[size",
    opener: |source, at, _| inline_head(bracket_head(source, at, b"[[size")),
    closer: |source, at| literal(source, at, b"[[/size]]"),
    replace: mask_pair,
    nests: true,
};

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

fn skip_whitespace(source: &[u8], mut at: usize) -> usize {
    while source.get(at).copied().is_some_and(is_space) {
        at += 1;
    }
    at
}

fn literal(source: &[u8], at: usize, needle: &[u8]) -> Option<usize> {
    source
        .get(at..at + needle.len())
        .is_some_and(|text| text.eq_ignore_ascii_case(needle))
        .then_some(at + needle.len())
}

fn find(source: &[u8], at: usize, needle: &[u8]) -> Option<usize> {
    source
        .get(at..)?
        .windows(needle.len())
        .position(|text| text.eq_ignore_ascii_case(needle))
        .map(|offset| at + offset)
}

fn inline_head(end: Option<usize>) -> Option<HeadEnd> {
    end.map(|end| HeadEnd {
        brackets: end,
        body: end,
    })
}

fn line_head(source: &[u8], brackets: usize) -> Option<HeadEnd> {
    line_end_after(source, brackets).map(|body| HeadEnd { brackets, body })
}

fn line_end_after(source: &[u8], mut at: usize) -> Option<usize> {
    while source.get(at) == Some(&b' ') {
        at += 1;
    }
    match source.get(at) {
        Some(b'\n') => Some(at + 1),
        None => Some(at),
        Some(_) => None,
    }
}

fn div_name_end(source: &[u8], at: usize) -> Option<usize> {
    let name = literal(source, at, b"[[div")?;
    Some(name + usize::from(source.get(name) == Some(&b'_')))
}

fn line_heads(source: &[u8]) -> Vec<HeadEnd> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(close) = find(source, at, b"]]") {
        found.extend(line_head(source, close + 2));
        at = close + 1;
    }
    found
}

fn div_opener(source: &[u8], at: usize, line_heads: &[HeadEnd]) -> Option<HeadEnd> {
    let name = div_name_end(source, at)?;
    if !source.get(name).copied().is_some_and(is_space) {
        return line_head(source, literal(source, name, b"]]")?);
    }
    let next = line_heads.partition_point(|end| end.brackets < name + 3);
    line_heads.get(next).copied()
}

fn bracket_head(source: &[u8], at: usize, name: &[u8]) -> Option<usize> {
    let name = literal(source, at, name)?;
    if source.get(name).copied().is_some_and(is_space) {
        let close = name + source[name..].iter().position(|&byte| byte == b']')?;
        return literal(source, close, b"]]");
    }
    literal(source, name, b"]]")
}

fn scored_head(source: &[u8], at: usize, name: &[u8]) -> Option<usize> {
    let end = literal(source, at, name)?;
    if source.get(end) == Some(&b'_') {
        let mut scored = name.to_vec();
        scored.push(b'_');
        return bracket_head(source, at, &scored);
    }
    bracket_head(source, at, name)
}

struct Scan<'s> {
    source: &'s [u8],
    rule: &'s PairRule,
    line_heads: Vec<HeadEnd>,
    blocks: HashMap<usize, Option<Pair>>,
    closers: HashMap<usize, Option<Range<usize>>>,
}

#[derive(Clone)]
struct Pair {
    head: Range<usize>,
    brackets: usize,
    closer: Range<usize>,
}

impl Scan<'_> {
    fn block(&mut self, at: usize, depth: usize) -> Option<Pair> {
        if let Some(known) = self.blocks.get(&at) {
            return known.clone();
        }
        let pair =
            (self.rule.opener)(self.source, at, &self.line_heads).and_then(|end| {
                let closer = self.body(end.body, depth)?;
                Some(Pair {
                    head: at..end.body,
                    brackets: end.brackets,
                    closer,
                })
            });
        self.blocks.insert(at, pair.clone());
        pair
    }

    fn body(&mut self, start: usize, depth: usize) -> Option<Range<usize>> {
        let mut visited = Vec::new();
        let mut nested_openers = Vec::new();
        let mut next = Some(start);
        let found = loop {
            crate::work::record_work(1);
            let Some(at) = next.filter(|&at| at < self.source.len()) else {
                let Some((opener, reached)) = nested_openers.pop() else {
                    break None;
                };
                for position in visited.drain(reached..) {
                    self.closers.insert(position, None);
                }
                next = find(self.source, opener + 1, b"[[");
                continue;
            };
            match self.closers.get(&at) {
                Some(Some(known)) => break Some(known.clone()),
                Some(None) => {
                    next = None;
                    continue;
                }
                None => visited.push(at),
            }
            if let Some(end) = (self.rule.closer)(self.source, at) {
                break Some(at..end);
            }
            if self.rule.nests
                && depth < MAX_NESTING
                && literal(self.source, at, self.rule.prefix).is_some()
                && let Some(nested) = self.block(at, depth + 1)
            {
                nested_openers.push((at, visited.len()));
                next = Some(nested.closer.end);
                continue;
            }
            next = find(self.source, at + 1, b"[[");
        };
        for position in visited {
            self.closers.insert(position, found.clone());
        }
        found
    }
}

fn replace_pairs(source: &mut [u8], rule: &PairRule) -> Vec<Pair> {
    let mut found = Vec::new();
    for _ in 0..MAX_PASSES {
        let mut pairs = Vec::new();
        let mut scan = Scan {
            line_heads: line_heads(source),
            source,
            rule,
            blocks: HashMap::new(),
            closers: HashMap::new(),
        };
        let mut at = 0;
        while let Some(candidate) = find(scan.source, at, rule.prefix) {
            at = match scan.block(candidate, 0) {
                Some(pair) => {
                    let end = pair.closer.end;
                    pairs.push(pair);
                    end
                }
                None => candidate + 1,
            };
        }
        if pairs.is_empty() {
            break;
        }
        for pair in pairs {
            (rule.replace)(source, &pair);
            found.push(pair);
        }
    }
    found.sort_unstable_by_key(|pair| pair.head.start);
    found
}

fn mask_pair(source: &mut [u8], pair: &Pair) {
    source[pair.head.clone()].fill(MASK);
    source[pair.closer.clone()].fill(MASK);
}

fn mask_scored_edges(source: &mut [u8], pair: &Pair) {
    let body = pair.head.end..pair.closer.start;
    let leading = skip_whitespace(&source[..body.end], body.start);
    source[body.start..leading].fill(MASK);
    let trailing = source[body.clone()]
        .iter()
        .rev()
        .take_while(|&&byte| is_space(byte))
        .count();
    source[body.end - trailing..body.end].fill(MASK);
}

/// A scored inline tag drops the line breaks around it.
fn replace_inline(source: &mut [u8], pair: &Pair) {
    let opening = &source[pair.head.clone()];
    let scored = opening
        .iter()
        .find(|&&byte| byte == b'_' || byte == b']' || is_space(byte))
        == Some(&b'_');
    mask_pair(source, pair);
    if !scored {
        return;
    }
    mask_scored_edges(source, pair);
    let before = source[..pair.head.start]
        .iter()
        .rposition(|&byte| !is_space(byte))
        .map_or(0, |last| last + 1);
    if let Some(line) = source[before..pair.head.start]
        .iter()
        .position(|&byte| byte == b'\n')
    {
        source[before + line..pair.head.start].fill(MASK);
    }
    if source.get(pair.closer.end) == Some(&b'\n') {
        let after = skip_whitespace(source, pair.closer.end);
        source[pair.closer.end..after].fill(MASK);
    }
}

/// Wikidot trims a scored body and pads any other with blank lines, which can
/// complete another head in the text beside the pair.
fn replace_div(source: &mut [u8], pair: &Pair) {
    let scored = source[pair.head.start + DIV.prefix.len()] == b'_';
    mask_pair(source, pair);
    if scored {
        mask_scored_edges(source, pair);
    } else {
        source[pair.head.end - 1] = b'\n';
        source[pair.closer.start] = b'\n';
    }
}

fn mask_ranges(source: &mut [u8], ranges: impl IntoIterator<Item = Range<usize>>) {
    for range in ranges {
        source[range].fill(MASK);
    }
}

fn mask_hosted_bodies(source: &mut [u8]) {
    for (opener, closer) in [
        (&b"[[html"[..], &b"[[/html]]"[..]),
        (b"[[module", b"[[/module]]"),
    ] {
        let mut at = 0;
        while let Some(open) = find(source, at, opener) {
            at = open + opener.len();
            if open > 0 && source[open - 1] != b'\n' {
                continue;
            }
            let Some(body) = bracket_head(source, open, opener) else {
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

#[cfg(test)]
mod tests {
    use super::canonicalize;

    fn canonical(source: &str) -> String {
        let mut text = source.to_owned();
        canonicalize(&mut text);
        text
    }

    #[test]
    fn hosted_bodies_keep_their_div_examples() {
        for source in [
            "[[html unclosed\n[[div]]\nx\n[[/div]]",
            "[[html]]\n[[div]]\nx\n[[/div]]",
            "[[html]]\n[[div class=\"a\"]] text [[toc]]\nx\n[[/div]]\n[[/html]]",
            "[[module CSS]]\n[[div class=\"a\"]] text [[toc]]\nx\n[[/div]]\n[[/module]]",
        ] {
            assert_eq!(canonical(source), source);
        }
    }

    #[test]
    fn sibling_divs_do_not_count_as_nesting() {
        let source = format!(
            "[[div]]\n{}[[/div]]",
            "[[div]]\nx\n[[/div]]\n".repeat(1_000),
        );
        assert_eq!(canonical(&source), source);
    }

    #[test]
    fn a_parent_takes_the_only_closer_from_a_nested_opener() {
        assert_eq!(
            canonical("[[div]]\n[[div]]\nx\n[[/div]]"),
            "[[div]]\n[\u{fdd4}[div]]\nx\n[[/div]]",
        );
    }
}
