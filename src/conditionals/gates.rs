/*
 * conditionals/gates.rs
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

use super::{ComposedSource, ConditionalPolicy};
use crate::preproc::{LiteralRegionIndex, merge_sorted_ranges};
use regex::Regex;
use std::{ops::Range, sync::LazyLock};

pub(crate) fn collect_closed_module_ranges(
    source: &str,
    base: &LiteralRegionIndex,
    out: &mut Vec<Range<usize>>,
    rate_is_opaque: bool,
) {
    let bytes = source.as_bytes();
    let mut openers: Vec<(usize, usize)> = Vec::new();
    let mut line_start = 0usize;
    while line_start < source.len() {
        let line_end = source[line_start..]
            .find('\n')
            .map_or(source.len(), |rel| line_start + rel);
        if !base.contains(line_start) {
            if bytes
                .get(line_start..line_start + 11)
                .is_some_and(|slice| slice.eq_ignore_ascii_case(b"[[/module]]"))
            {
                if let Some(&(opener_start, body_start)) = openers.last()
                    && line_start > body_start
                    && !source[body_start..line_start].trim().is_empty()
                {
                    openers.pop();
                    out.push(opener_start..line_start + 11);
                }
            } else if bytes
                .get(line_start..line_start + 8)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"[[module"))
                && bytes.get(line_start + 8).is_some_and(|b| {
                    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
                })
                && let Some((name, head_end)) = find_module_head(source, line_start)
                && (rate_is_opaque || !name.eq_ignore_ascii_case("rate"))
                && let Some(body_start) = module_head_newline_end(bytes, head_end)
            {
                openers.push((line_start, body_start));
                line_start = body_start;
                continue;
            }
        }
        line_start = if line_end < source.len() {
            line_end + 1
        } else {
            source.len()
        };
    }
}

pub(crate) fn find_module_head(source: &str, opener: usize) -> Option<(&str, usize)> {
    let bytes = source.as_bytes();
    let mut cursor = opener + 8;
    let ws_start = cursor;
    while cursor < bytes.len()
        && matches!(bytes[cursor], b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
    {
        cursor += 1;
    }
    if cursor == ws_start {
        return None;
    }
    let name_start = cursor;
    while cursor < bytes.len()
        && (bytes[cursor].is_ascii_alphanumeric()
            || matches!(bytes[cursor], b'_' | b'-' | b'/'))
    {
        cursor += 1;
    }
    if cursor == name_start {
        return None;
    }
    let name = &source[name_start..cursor];
    if bytes.get(cursor..cursor + 2) == Some(b"]]" as &[u8]) {
        return Some((name, cursor + 2));
    }
    if !bytes
        .get(cursor)
        .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c))
    {
        return None;
    }
    let rel_close = source[cursor..].find("]]")?;
    Some((name, cursor + rel_close + 2))
}

fn module_head_newline_end(bytes: &[u8], mut after_close: usize) -> Option<usize> {
    while after_close < bytes.len() && bytes[after_close] == b' ' {
        after_close += 1;
    }
    if bytes.get(after_close) == Some(&b'\n') {
        Some(after_close + 1)
    } else {
        None
    }
}

static GATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[\[(?i-u:(?P<close>/)?if(?P<kind>tags|category))")
        .expect("conditional boundary")
});

#[derive(Debug)]
pub(crate) struct GateHeadIndex(Vec<usize>);

impl GateHeadIndex {
    pub(crate) fn new(source: &str) -> Self {
        Self(
            source
                .bytes()
                .enumerate()
                .filter_map(|(offset, byte)| (byte == b']').then_some(offset))
                .collect(),
        )
    }

    pub(crate) fn opener(
        &self,
        source: &str,
        after_name: usize,
    ) -> Option<(Range<usize>, usize)> {
        let bytes = source.as_bytes();
        if bytes.get(after_name..after_name + 2) == Some(b"]]".as_slice()) {
            return Some((after_name..after_name, after_name + 2));
        }
        if !bytes.get(after_name).is_some_and(|byte| {
            matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
        }) {
            return None;
        }
        let index = self.0.partition_point(|&position| position <= after_name);
        let end = *self.0.get(index)?;
        (bytes.get(end..end + 2) == Some(b"]]".as_slice()))
            .then_some((after_name..end, end + 2))
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Kind {
    Tags,
    Category,
}

struct GateToken {
    range: Range<usize>,
    spec: Range<usize>,
    kind: Kind,
    close: bool,
}

impl GateToken {
    fn is_authored(&self, source: &ComposedSource) -> bool {
        if self.spec.is_empty() {
            source.authored_syntax(self.range.clone())
        } else {
            source.authored_syntax(self.range.start..self.spec.start + 1)
                && source.authored_syntax(self.spec.end..self.range.end)
        }
    }
}

fn gate_tokens<'a>(
    text: &'a str,
    syntax: &str,
    accept: impl Fn(&GateToken) -> bool + 'a,
) -> impl Iterator<Item = GateToken> + 'a {
    let base = LiteralRegionIndex::for_parser_functions(syntax);
    let mut opaque = base.ranges().to_vec();
    collect_closed_module_ranges(syntax, &base, &mut opaque, false);
    let opaque = merge_sorted_ranges(opaque);
    let heads = GateHeadIndex::new(text);
    let mut previous_head_end = 0;
    GATE.captures_iter(text).filter_map(move |captures| {
        let matched = captures.get_match();
        let start = matched.start();
        if start < previous_head_end {
            return None;
        }
        let region = opaque.partition_point(|region| region.end <= start);
        if opaque
            .get(region)
            .is_some_and(|region| region.start <= start)
        {
            return None;
        }
        let close = captures.name("close").is_some();
        let after_name = matched.end();
        let (spec, end) = if close {
            if !text[after_name..].starts_with("]]") {
                return None;
            }
            (after_name..after_name, after_name + 2)
        } else {
            heads.opener(text, after_name)?
        };
        let kind = if captures["kind"].eq_ignore_ascii_case("tags") {
            Kind::Tags
        } else {
            Kind::Category
        };
        let token = GateToken {
            range: start..end,
            spec,
            kind,
            close,
        };
        if !accept(&token) {
            return None;
        }
        previous_head_end = end;
        Some(token)
    })
}

pub(super) fn mask_rejected_boundaries(source: &ComposedSource, syntax: &mut String) {
    if !GATE.is_match(source.text()) {
        return;
    }
    let literal_syntax = source.literal_syntax();
    let rejected: Vec<_> =
        gate_tokens(&literal_syntax, syntax, |token| !token.is_authored(source))
            .map(|token| token.range)
            .collect();
    for range in rejected {
        syntax.replace_range(range.clone(), &"\x01".repeat(range.len()));
    }
}

struct Boundary {
    range: Range<usize>,
    kind: Kind,
    close: bool,
    active: bool,
    head: Head,
}

#[derive(Clone, Copy)]
enum Head {
    Body,
    Div(usize),
    Exhibit,
}

fn category_conditions_match(spec: &str, category: &str) -> bool {
    let mut present = None;
    let mut seen = false;
    for token in spec
        .split(|character: char| character == ',' || character.is_whitespace())
        .filter(|token| !token.is_empty())
    {
        seen = true;
        if let Some(name) = token.strip_prefix('-') {
            if name.is_empty() || name.eq_ignore_ascii_case(category) {
                return false;
            }
        } else {
            let name = token.strip_prefix('+').unwrap_or(token);
            if name.is_empty() {
                return false;
            }
            present =
                Some(present.unwrap_or(false) || name.eq_ignore_ascii_case(category));
        }
    }
    seen && present.unwrap_or(true)
}

pub(super) fn resolve(
    source: &ComposedSource,
    policy: ConditionalPolicy<'_>,
) -> ComposedSource {
    let syntax = source.syntax();
    if !GATE.is_match(&syntax) {
        return source.clone();
    }
    let mut boundaries = Vec::new();
    let mut stack = Vec::<usize>::new();
    let mut last_nested_close = None;
    let mut output = ComposedSource::default();
    let mut cursor = 0;
    let mut seams = Vec::new();
    let mut heads = HeadScanner::default();

    for GateToken {
        range,
        spec,
        kind,
        close,
    } in gate_tokens(&syntax, &syntax, |token| token.is_authored(source))
    {
        let active = stack.is_empty()
            && !close
            && !policy.preview_omit_branches
            && match kind {
                Kind::Tags => ConditionalPolicy::tag_conditions_match(
                    &source.text()[spec],
                    policy.tags,
                ),
                Kind::Category => policy.category.is_some_and(|category| {
                    category_conditions_match(&source.text()[spec], category)
                }),
            };
        let head = if !close && stack.is_empty() {
            heads.at(&syntax, range.start)
        } else {
            Head::Body
        };
        let index = boundaries.len();
        boundaries.push(Boundary {
            range,
            kind,
            close,
            active,
            head,
        });
        if !close {
            stack.push(index);
            continue;
        }
        let Some(&open) = stack.last().filter(|&&open| boundaries[open].kind == kind)
        else {
            if stack.is_empty() && !policy.defer_unmatched_boundaries {
                let range = boundaries[index].range.clone();
                output.copy(source, cursor..range.start);
                output.copy_literal(source, range.clone());
                cursor = range.end;
            }
            continue;
        };
        stack.pop();
        if stack.is_empty() {
            emit_gate(
                source,
                &boundaries[open..=index],
                &mut output,
                &mut cursor,
                &mut seams,
            );
            boundaries.clear();
            last_nested_close = None;
        } else {
            last_nested_close = Some(index);
        }
    }

    if !policy.defer_unmatched_boundaries
        && let Some(&root) = stack.first()
    {
        if let Some(index) = last_nested_close
            && boundaries[root].kind == boundaries[index].kind
            && matches!(boundaries[root].head, Head::Body)
        {
            emit_gate(
                source,
                &boundaries[root..=index],
                &mut output,
                &mut cursor,
                &mut seams,
            );
        }
        let first = boundaries.partition_point(|boundary| boundary.range.start < cursor);
        cursor =
            emit_literal_boundaries(source, &boundaries[first..], &mut output, cursor);
    }
    output.copy(source, cursor..source.text().len());
    hold_whitespace_lines(output, seams)
}

fn emit_gate(
    source: &ComposedSource,
    boundaries: &[Boundary],
    output: &mut ComposedSource,
    cursor: &mut usize,
    seams: &mut Vec<usize>,
) {
    let (open, rest) = boundaries.split_first().expect("gate opener");
    let (close, nested) = rest.split_last().expect("gate closer");
    debug_assert!(close.close);
    let mut next = close.range.end;
    if matches!(open.head, Head::Exhibit)
        || (matches!(open.head, Head::Div(_))
            && source.text()[open.range.end..close.range.start].contains('\n'))
    {
        emit_literal_boundaries(source, boundaries, output, *cursor);
    } else {
        let end = match open.head {
            Head::Div(head_end) if !open.active => head_end,
            _ => open.range.start,
        };
        output.copy(source, *cursor..end);
        seams.push(output.text().len());
        if open.active {
            let body_end =
                emit_literal_boundaries(source, nested, output, open.range.end);
            output.copy(source, body_end..close.range.start);
        }
        seams.push(output.text().len());
        if matches!(open.head, Head::Div(_)) && !open.active {
            let tail = &source.text()[next..];
            let continuation = if tail.starts_with("]]") {
                2
            } else {
                usize::from(tail.starts_with([' ', '\t']))
            };
            if continuation != 0 && source.authored_syntax(next..next + continuation) {
                output.copy_joined(source, next..next + continuation);
                next += continuation;
            }
        }
    }
    *cursor = next;
}

fn emit_literal_boundaries(
    source: &ComposedSource,
    boundaries: &[Boundary],
    output: &mut ComposedSource,
    mut cursor: usize,
) -> usize {
    for boundary in boundaries {
        output.copy(source, cursor..boundary.range.start);
        output.copy_literal(source, boundary.range.clone());
        cursor = boundary.range.end;
    }
    cursor
}

#[derive(Default)]
struct HeadScanner {
    cursor: usize,
    start: usize,
}

impl HeadScanner {
    fn at(&mut self, syntax: &str, gate: usize) -> Head {
        while self.cursor < gate {
            let tail = &syntax.as_bytes()[self.cursor..gate];
            if tail.starts_with(b"[[") {
                self.start = self.cursor + 2;
                self.cursor += 2;
            } else if tail.starts_with(b"]]") || tail[0] == b'\n' {
                self.start = 0;
                self.cursor += if tail[0] == b'\n' { 1 } else { 2 };
            } else {
                self.cursor += 1;
            }
        }
        if self.start == 0 {
            return Head::Body;
        }
        let before = &syntax[self.start..gate];
        let name = before.trim_end_matches([' ', '\t']);
        if name.is_empty() {
            Head::Body
        } else if before.len() > name.len()
            && (name.eq_ignore_ascii_case("div") || name.eq_ignore_ascii_case("div_"))
        {
            Head::Div(self.start + name.len())
        } else {
            Head::Exhibit
        }
    }
}

fn hold_whitespace_lines(source: ComposedSource, seams: Vec<usize>) -> ComposedSource {
    if seams.is_empty() {
        return source;
    }
    let mut output = ComposedSource::default();
    let mut cursor = 0;
    let mut start = 0;
    let mut seams = seams.into_iter().peekable();
    for line in source.text().split_inclusive('\n') {
        let content = line.strip_suffix('\n').unwrap_or(line);
        let end = start + content.len();
        let affected = seams.next_if(|seam| *seam <= end).is_some();
        while seams.next_if(|seam| *seam <= end).is_some() {}
        if affected
            && !content.is_empty()
            && content.bytes().all(|byte| matches!(byte, b' ' | b'\t'))
        {
            output.copy(&source, cursor..start);
            output.pad("\0");
            cursor = end;
        }
        start += line.len();
    }
    output.copy(&source, cursor..source.text().len());
    output
}

#[cfg(test)]
mod tests;
