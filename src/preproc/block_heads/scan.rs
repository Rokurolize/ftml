/*
 * preproc/block_heads/scan.rs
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

//! Pairs openers and closers in the order that Wikidot's recursive patterns do.

use std::collections::HashMap;
use std::ops::Range;

pub(super) const MASK: u8 = 0;
const MAX_NESTING: usize = 128;
const MAX_PASSES: usize = 64;

/// The end of a head's closing brackets and the start of its body.
#[derive(Clone, Copy)]
pub(super) struct HeadEnd {
    pub(super) brackets: usize,
    pub(super) body: usize,
}

pub(super) struct PairRule {
    pub(super) prefix: &'static [u8],
    opener: fn(&[u8], usize, &[HeadEnd]) -> Option<HeadEnd>,
    pub(super) closer: fn(&[u8], usize) -> Option<usize>,
    replace: fn(&mut [u8], &Pair),
    nests: bool,
}

pub(super) const DIV: PairRule = PairRule {
    prefix: b"[[div",
    opener: div_opener,
    closer: |source, at| literal(source, at, b"[[/div]]"),
    replace: replace_div,
    nests: true,
};

pub(super) const SPAN: PairRule = PairRule {
    prefix: b"[[span",
    opener: |source, at, _| inline_head(scored_head(source, at, b"[[span")),
    closer: |source, at| literal(source, at, b"[[/span]]"),
    replace: replace_inline,
    nests: true,
};

pub(super) const ANCHOR: PairRule = PairRule {
    prefix: b"[[a",
    opener: |source, at, _| inline_head(scored_head(source, at, b"[[a")),
    closer: |source, at| literal(source, at, b"[[/a]]"),
    replace: replace_inline,
    nests: false,
};

pub(super) const SIZE: PairRule = PairRule {
    prefix: b"[[size",
    opener: |source, at, _| inline_head(bracket_head(source, at, b"[[size")),
    closer: |source, at| literal(source, at, b"[[/size]]"),
    replace: mask_pair,
    nests: true,
};

pub(super) fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

pub(super) fn skip_whitespace(source: &[u8], mut at: usize) -> usize {
    while source.get(at).copied().is_some_and(is_space) {
        at += 1;
    }
    at
}

pub(super) fn literal(source: &[u8], at: usize, needle: &[u8]) -> Option<usize> {
    source
        .get(at..at + needle.len())
        .is_some_and(|text| text.eq_ignore_ascii_case(needle))
        .then_some(at + needle.len())
}

pub(super) fn find(source: &[u8], at: usize, needle: &[u8]) -> Option<usize> {
    let (&first, rest) = needle.split_first()?;
    let mut cursor = at;
    loop {
        let window = source.get(cursor..)?;
        let found = if first.is_ascii_alphabetic() {
            memchr::memchr2(
                first.to_ascii_lowercase(),
                first.to_ascii_uppercase(),
                window,
            )
        } else {
            memchr::memchr(first, window)
        }?;
        let pos = cursor + found;
        if source
            .get(pos + 1..pos + 1 + rest.len())
            .is_some_and(|tail| tail.eq_ignore_ascii_case(rest))
        {
            return Some(pos);
        }
        cursor = pos + 1;
    }
}

pub(super) fn inline_head(end: Option<usize>) -> Option<HeadEnd> {
    end.map(|end| HeadEnd {
        brackets: end,
        body: end,
    })
}

pub(super) fn line_head(source: &[u8], brackets: usize) -> Option<HeadEnd> {
    line_end_after(source, brackets).map(|body| HeadEnd { brackets, body })
}

pub(super) fn line_end_after(source: &[u8], mut at: usize) -> Option<usize> {
    while source.get(at) == Some(&b' ') {
        at += 1;
    }
    match source.get(at) {
        Some(b'\n') => Some(at + 1),
        None => Some(at),
        Some(_) => None,
    }
}

pub(super) fn div_name_end(source: &[u8], at: usize) -> Option<usize> {
    let name = literal(source, at, b"[[div")?;
    Some(name + usize::from(source.get(name) == Some(&b'_')))
}

pub(super) fn line_heads(source: &[u8]) -> Vec<HeadEnd> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(close) = find(source, at, b"]]") {
        found.extend(line_head(source, close + 2));
        at = close + 1;
    }
    found
}

pub(super) fn div_opener(
    source: &[u8],
    at: usize,
    line_heads: &[HeadEnd],
) -> Option<HeadEnd> {
    let name = div_name_end(source, at)?;
    if !source.get(name).copied().is_some_and(is_space) {
        return line_head(source, literal(source, name, b"]]")?);
    }
    let next = line_heads.partition_point(|end| end.brackets < name + 3);
    line_heads.get(next).copied()
}

pub(super) fn bracket_head(source: &[u8], at: usize, name: &[u8]) -> Option<usize> {
    let name = literal(source, at, name)?;
    if source.get(name).copied().is_some_and(is_space) {
        let close = name + source[name..].iter().position(|&byte| byte == b']')?;
        return literal(source, close, b"]]");
    }
    literal(source, name, b"]]")
}

pub(super) fn scored_head(source: &[u8], at: usize, name: &[u8]) -> Option<usize> {
    let end = literal(source, at, name)?;
    if source.get(end) == Some(&b'_') {
        let mut scored = name.to_vec();
        scored.push(b'_');
        return bracket_head(source, at, &scored);
    }
    bracket_head(source, at, name)
}

pub(super) struct Scan<'s> {
    source: &'s [u8],
    rule: &'s PairRule,
    line_heads: Vec<HeadEnd>,
    blocks: HashMap<usize, Option<Pair>>,
    closers: HashMap<usize, Option<Range<usize>>>,
}

#[derive(Clone)]
pub(super) struct Pair {
    pub(super) head: Range<usize>,
    pub(super) brackets: usize,
    pub(super) closer: Range<usize>,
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

pub(super) fn replace_pairs(source: &mut [u8], rule: &PairRule) -> Vec<Pair> {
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

pub(super) fn mask_pair(source: &mut [u8], pair: &Pair) {
    source[pair.head.clone()].fill(MASK);
    source[pair.closer.clone()].fill(MASK);
}

pub(super) fn mask_scored_edges(source: &mut [u8], pair: &Pair) {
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
pub(super) fn replace_inline(source: &mut [u8], pair: &Pair) {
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
pub(super) fn replace_div(source: &mut [u8], pair: &Pair) {
    let scored = source[pair.head.start + DIV.prefix.len()] == b'_';
    mask_pair(source, pair);
    if scored {
        mask_scored_edges(source, pair);
    } else {
        source[pair.head.end - 1] = b'\n';
        source[pair.closer.start] = b'\n';
    }
}

#[cfg(test)]
mod tests {
    use super::find;

    #[test]
    fn find_matches_alphabetic_needle_in_either_case() {
        assert_eq!(find(b"xxAbC", 0, b"abc"), Some(2));
        assert_eq!(find(b"aXaBc", 0, b"ABC"), Some(2));
        assert_eq!(find(b"xyz", 0, b"abc"), None);
    }
}
