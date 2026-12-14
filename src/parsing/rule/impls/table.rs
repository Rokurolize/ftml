/*
 * parsing/rule/impls/table.rs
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

use super::block::blocks::BLOCK_TABLE;
use super::prelude::*;
use crate::parsing::collect::{
    SegmentCtx, TokenWindow, is_table_column_token, split_delimiter_end,
};
use crate::parsing::parser::RowSuffixCut;
use crate::parsing::parser::block_pairs::WikidotBlockKind;
use crate::tree::{
    Alignment, AttributeMap, ClearFloat, Container, ContainerType, PartialElement, Table,
    TableCell, TableRow, TableType, WikidotBlockShell,
};
use regex::Regex;
use std::borrow::Cow;
use std::mem;
use std::num::NonZeroU32;
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy)]
struct TableCellStart<'t> {
    align: Option<Alignment>,
    header: bool,
    column_span: NonZeroU32,
    literal_prefix: Option<&'t str>,
}

fn table_block_head_crosses_line<'r: 't, 't>(parser: &Parser<'r, 't>) -> bool {
    if parser.current().token != Token::LeftBlock {
        return false;
    }
    let mut probe = parser.clone();
    let Ok(crate::parsing::rule::impls::block::BlockHeadName {
        name,
        had_segment: segment,
        ..
    }) = probe.get_block_name(false)
    else {
        return false;
    };
    if !name.eq_ignore_ascii_case("table")
        || !probe.head_word_is_actionable(
            &name,
            matches!(name, Cow::Borrowed(_)),
            segment,
        )
    {
        return false;
    }
    !parser.has_body_end_block_on_line(&BLOCK_TABLE)
}

pub const RULE_TABLE: Rule = Rule {
    name: "table",
    position: LineRequirement::StartOfLine,
    try_consume_fn,
};

fn take_row<'t>(cells: &mut Vec<TableCell<'t>>) -> TableRow<'t> {
    TableRow {
        cells: mem::take(cells),
        attributes: AttributeMap::new(),
    }
}

fn push_row<'t>(rows: &mut Vec<TableRow<'t>>, cells: &mut Vec<TableCell<'t>>) {
    let row = take_row(cells);
    rows.push(row);
}

fn take_cell<'t>(
    elements: &mut Vec<Element<'t>>,
    cell_start: TableCellStart<'t>,
) -> TableCell<'t> {
    let elements = mem::take(elements);
    let attributes = AttributeMap::new();
    TableCell {
        elements,
        header: cell_start.header,
        column_span: cell_start.column_span,
        align: cell_start.align,
        attributes,
    }
}

fn push_cell<'t>(
    cells: &mut Vec<TableCell<'t>>,
    elements: &mut Vec<Element<'t>>,
    cell_start: TableCellStart<'t>,
    pending_scopes: &mut PendingInlineScopes,
) {
    clip_wikidot_inline_scopes_at_cell_boundary(elements, pending_scopes);
    let mut cell = take_cell(elements, cell_start);
    if pending_scopes.edge_lead {
        cell.attributes.insert(
            crate::tree::WIKIDOT_CELL_EDGE_LEAD_MARKER,
            Cow::Borrowed(""),
        );
        pending_scopes.edge_lead = false;
    }
    cells.push(cell);
}

fn push_line_end_cell<'t>(
    cells: &mut Vec<TableCell<'t>>,
    elements: &mut Vec<Element<'t>>,
    cell_start: TableCellStart<'t>,
    empty_segment: bool,
    pending_scopes: &mut PendingInlineScopes,
) {
    if empty_segment {
        if cells.is_empty() {
            push_cell(
                cells,
                elements,
                TableCellStart {
                    column_span: NonZeroU32::new(1).unwrap(),
                    ..cell_start
                },
                pending_scopes,
            );
        }
    } else {
        push_cell(cells, elements, cell_start, pending_scopes);
    }
}

#[derive(Debug, Default)]
struct PendingInlineScopes {
    spans: usize,
    sizes: usize,
    anchors: usize,
    edge_lead: bool,
}

fn clip_wikidot_inline_scopes_at_cell_boundary<'t>(
    elements: &mut Vec<Element<'t>>,
    pending: &mut PendingInlineScopes,
) {
    let mut spans = 0usize;
    let mut sizes = 0usize;
    let mut anchors = 0usize;
    elements.retain(|element| match element {
        Element::Partial(PartialElement::InlineSpanOpen(..)) => {
            spans += 1;
            true
        }
        Element::Partial(PartialElement::InlineSpanClose(_)) if pending.spans > 0 => {
            pending.spans -= 1;
            false
        }
        Element::Partial(PartialElement::InlineSpanClose(_)) if spans > 0 => {
            spans -= 1;
            true
        }
        Element::Partial(PartialElement::InlineSizeOpen(..)) => {
            sizes += 1;
            true
        }
        Element::Partial(PartialElement::InlineSizeClose(_)) if pending.sizes > 0 => {
            pending.sizes -= 1;
            false
        }
        Element::Partial(PartialElement::InlineSizeClose(_)) if sizes > 0 => {
            sizes -= 1;
            true
        }
        Element::Partial(PartialElement::InlineAnchorOpen(..)) => {
            anchors += 1;
            true
        }
        Element::Partial(PartialElement::InlineAnchorClose(_)) if pending.anchors > 0 => {
            pending.anchors -= 1;
            false
        }
        Element::Partial(PartialElement::InlineAnchorClose(_)) if anchors > 0 => {
            anchors -= 1;
            true
        }
        _ => true,
    });
    for _ in 0..spans {
        elements.push(Element::Partial(PartialElement::InlineSpanClose(
            Cow::Borrowed(""),
        )));
    }
    for _ in 0..sizes {
        elements.push(Element::Partial(PartialElement::InlineSizeClose(
            Cow::Borrowed(""),
        )));
    }
    for _ in 0..anchors {
        elements.push(Element::Partial(PartialElement::InlineAnchorClose(
            Cow::Borrowed(""),
        )));
    }
    pending.spans += spans;
    pending.sizes += sizes;
    pending.anchors += anchors;
    let mut nested_spans = 0usize;
    let mut nested_sizes = 0usize;
    let mut nested_anchors = 0usize;
    for element in elements.iter_mut() {
        if let Element::Container(container) = element {
            let (spans, sizes, anchors) =
                close_nested_inline_scopes(container.elements_mut());
            nested_spans += spans;
            nested_sizes += sizes;
            nested_anchors += anchors;
        }
    }
    pending.spans += nested_spans;
    pending.sizes += nested_sizes;
    pending.anchors += nested_anchors;
}

fn close_wikidot_inline_scopes<'t>(
    elements: &mut Vec<Element<'t>>,
) -> (usize, usize, usize) {
    let mut spans = 0usize;
    let mut sizes = 0usize;
    let mut anchors = 0usize;
    for element in elements.iter() {
        match element {
            Element::Partial(PartialElement::InlineSpanOpen(..)) => spans += 1,
            Element::Partial(PartialElement::InlineSpanClose(_)) => {
                spans = spans.saturating_sub(1)
            }
            Element::Partial(PartialElement::InlineSizeOpen(..)) => sizes += 1,
            Element::Partial(PartialElement::InlineSizeClose(_)) => {
                sizes = sizes.saturating_sub(1)
            }
            Element::Partial(PartialElement::InlineAnchorOpen(..)) => anchors += 1,
            Element::Partial(PartialElement::InlineAnchorClose(_)) => {
                anchors = anchors.saturating_sub(1)
            }
            _ => {}
        }
    }
    for _ in 0..spans {
        elements.push(Element::Partial(PartialElement::InlineSpanClose(
            Cow::Borrowed(""),
        )));
    }
    for _ in 0..sizes {
        elements.push(Element::Partial(PartialElement::InlineSizeClose(
            Cow::Borrowed(""),
        )));
    }
    for _ in 0..anchors {
        elements.push(Element::Partial(PartialElement::InlineAnchorClose(
            Cow::Borrowed(""),
        )));
    }
    (spans, sizes, anchors)
}

fn count_inline_scope_opens(elements: &Elements<'_>) -> (usize, usize, usize) {
    let mut counts = (0usize, 0usize, 0usize);
    let mut add = |element: &Element| match element {
        Element::Partial(PartialElement::InlineSpanOpen(..)) => counts.0 += 1,
        Element::Partial(PartialElement::InlineSizeOpen(..)) => counts.1 += 1,
        Element::Partial(PartialElement::InlineAnchorOpen(..)) => counts.2 += 1,
        _ => {}
    };
    match elements {
        Elements::None => {}
        Elements::Single(element) => add(element),
        Elements::Multiple(items) => items.iter().for_each(&mut add),
    }
    counts
}

fn wikidot_flat_tag_at(source: &str, index: usize, name: &[u8]) -> Option<bool> {
    let bytes = source.as_bytes();
    let rest = bytes.get(index..)?;
    let has = |pat: &[u8]| {
        rest.len() >= pat.len() && rest[..pat.len()].eq_ignore_ascii_case(pat)
    };
    if has(b"[[/")
        && rest
            .get(3..3 + name.len())
            .is_some_and(|part| part.eq_ignore_ascii_case(name))
    {
        let after = 3 + name.len();
        if rest.get(after..after + 2).is_some_and(|tail| tail == b"]]")
            || rest
                .get(after..after + 3)
                .is_some_and(|tail| tail == b"_]]")
        {
            return Some(false);
        }
        return None;
    }
    if has(b"[[") {
        let mut offset = 2;
        if rest.get(offset) == Some(&b'*') {
            offset += 1;
        }
        if rest
            .get(offset..offset + name.len())
            .is_some_and(|part| part.eq_ignore_ascii_case(name))
        {
            return match rest.get(offset + name.len()) {
                Some(b']' | b' ' | b'\t' | b'\n' | b'_') => Some(true),
                _ => None,
            };
        }
    }
    None
}

fn wikidot_flat_scope_closer_byte(
    source: &str,
    head_byte: usize,
    name: &[u8],
) -> Option<usize> {
    let mut depth = 0usize;
    let mut index = head_byte;
    while index < source.len() {
        if source.as_bytes()[index] == b'[' {
            match wikidot_flat_tag_at(source, index, name) {
                Some(true) => depth += 1,
                Some(false) => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        return Some(index);
                    }
                }
                None => {}
            }
        }
        index += 1;
    }
    None
}

fn register_cut_scope_closers(parser: &mut Parser, heads: &mut Vec<usize>, name: &[u8]) {
    for head in heads.drain(..) {
        let closer_byte = parser
            .wikidot_block_pair_at_head_byte(head)
            .map(|pair| pair.closer_byte)
            .or_else(|| {
                wikidot_flat_scope_closer_byte(parser.full_text().inner(), head, name)
            });
        if let Some(closer_byte) = closer_byte
            && closer_byte >= parser.current().span.start
        {
            parser.push_wikidot_cut_scope_closer(closer_byte);
        }
    }
}

fn rollback_discarded_cell_scopes(
    parser: &mut Parser,
    elements: &[Element],
    span_heads: &mut Vec<usize>,
    size_heads: &mut Vec<usize>,
    anchor_heads: &mut Vec<usize>,
) {
    if parser.settings().layout.legacy() {
        let mut span_stack: Vec<bool> = Vec::new();
        let mut sizes = 0usize;
        let mut anchors = 0usize;
        for element in elements {
            match element {
                Element::Partial(PartialElement::InlineSpanOpen(attributes, ..)) => {
                    span_stack
                        .push(attributes.get().contains_key("data-ftml-score-span"));
                }
                Element::Partial(PartialElement::InlineSpanClose(_)) => {
                    span_stack.pop();
                }
                Element::Partial(PartialElement::InlineSizeOpen(..)) => sizes += 1,
                Element::Partial(PartialElement::InlineSizeClose(_)) => {
                    sizes = sizes.saturating_sub(1);
                }
                Element::Partial(PartialElement::InlineAnchorOpen(..)) => anchors += 1,
                Element::Partial(PartialElement::InlineAnchorClose(_)) => {
                    anchors = anchors.saturating_sub(1);
                }
                _ => {}
            }
        }
        for scored in span_stack {
            parser.leave_wikidot_span_body(scored);
        }
        for _ in 0..sizes {
            parser.leave_wikidot_size_body();
        }
        for _ in 0..anchors {
            parser.leave_wikidot_anchor_body();
        }
        register_cut_scope_closers(parser, span_heads, b"span");
        register_cut_scope_closers(parser, size_heads, b"size");
        register_cut_scope_closers(parser, anchor_heads, b"a");
    } else {
        span_heads.clear();
        size_heads.clear();
        anchor_heads.clear();
    }
}

fn swallow_early_closed_scopes<'t>(
    elements: &mut Vec<Element<'t>>,
    start: usize,
    spans: &mut usize,
    sizes: &mut usize,
    anchors: &mut usize,
) {
    let mut index = start;
    while index < elements.len() {
        let drop = match &elements[index] {
            Element::Partial(PartialElement::InlineSpanClose(_)) if *spans > 0 => {
                *spans -= 1;
                true
            }
            Element::Partial(PartialElement::InlineSizeClose(_)) if *sizes > 0 => {
                *sizes -= 1;
                true
            }
            Element::Partial(PartialElement::InlineAnchorClose(_)) if *anchors > 0 => {
                *anchors -= 1;
                true
            }
            _ => false,
        };
        if drop {
            elements.remove(index);
        } else {
            index += 1;
        }
    }
}

fn close_nested_inline_scopes<'t>(
    elements: &mut Vec<Element<'t>>,
) -> (usize, usize, usize) {
    let mut closed_spans = 0usize;
    let mut closed_sizes = 0usize;
    let mut closed_anchors = 0usize;
    for element in elements.iter_mut() {
        if let Element::Container(container) = element {
            let (spans, sizes, anchors) =
                close_nested_inline_scopes(container.elements_mut());
            closed_spans += spans;
            closed_sizes += sizes;
            closed_anchors += anchors;
        }
    }
    let mut spans = 0usize;
    let mut sizes = 0usize;
    let mut anchors = 0usize;
    for element in elements.iter() {
        match element {
            Element::Partial(PartialElement::InlineSpanOpen(..)) => spans += 1,
            Element::Partial(PartialElement::InlineSpanClose(_)) => {
                spans = spans.saturating_sub(1)
            }
            Element::Partial(PartialElement::InlineSizeOpen(..)) => sizes += 1,
            Element::Partial(PartialElement::InlineSizeClose(_)) => {
                sizes = sizes.saturating_sub(1)
            }
            Element::Partial(PartialElement::InlineAnchorOpen(..)) => anchors += 1,
            Element::Partial(PartialElement::InlineAnchorClose(_)) => {
                anchors = anchors.saturating_sub(1)
            }
            _ => {}
        }
    }
    for _ in 0..spans {
        elements.push(Element::Partial(PartialElement::InlineSpanClose(
            Cow::Borrowed(""),
        )));
    }
    for _ in 0..sizes {
        elements.push(Element::Partial(PartialElement::InlineSizeClose(
            Cow::Borrowed(""),
        )));
    }
    for _ in 0..anchors {
        elements.push(Element::Partial(PartialElement::InlineAnchorClose(
            Cow::Borrowed(""),
        )));
    }
    (
        closed_spans + spans,
        closed_sizes + sizes,
        closed_anchors + anchors,
    )
}

fn append_cell_elements<'t>(all_elements: &mut Vec<Element<'t>>, elements: Elements<'t>) {
    match elements {
        Elements::None => {}
        Elements::Single(element) => all_elements.push(element),
        Elements::Multiple(mut elements) => {
            if all_elements.is_empty() {
                *all_elements = elements;
            } else {
                all_elements.append(&mut elements);
            }
        }
    }
}

fn simple_table<'t>(rows: Vec<TableRow<'t>>) -> Element<'t> {
    let attributes = AttributeMap::new();
    let table_type = TableType::Simple;
    let table = Table {
        rows,
        attributes,
        table_type,
    };
    Element::Table(table)
}

enum CellBoundary {
    FinishTable,
    FinishRow,
    ContinueCell,
}

struct CellState<'a, 't> {
    rows: &'a mut Vec<TableRow<'t>>,
    cells: &'a mut Vec<TableCell<'t>>,
    elements: &'a mut Vec<Element<'t>>,
    pending_scopes: &'a mut PendingInlineScopes,
}

impl<'a, 't> CellState<'a, 't> {
    fn new(
        rows: &'a mut Vec<TableRow<'t>>,
        cells: &'a mut Vec<TableCell<'t>>,
        elements: &'a mut Vec<Element<'t>>,
        pending_scopes: &'a mut PendingInlineScopes,
    ) -> Self {
        Self {
            rows,
            cells,
            elements,
            pending_scopes,
        }
    }
}

fn split_native_quote_line(line: &str) -> (usize, &str) {
    let depth = line.bytes().take_while(|&b| b == b'>').count();
    if depth == 0 {
        return (0, line);
    }
    let rest = &line[depth..];
    match rest.as_bytes().first() {
        None => (depth, ""),
        Some(b' ' | b'\t') => (depth, &rest[1..]),
        _ => (0, line),
    }
}

fn is_single_line_scored_inline(body: &str, allow_div: bool) -> bool {
    let trimmed = body.trim_end_matches([' ', '\t']);
    let bytes = trimmed.as_bytes();
    let (after_open, close_tag): (usize, &[u8]) = if bytes.len() >= 5
        && bytes[..5].eq_ignore_ascii_case(b"[[*a_")
    {
        (5, b"[[/a]]")
    } else if bytes.len() >= 4 && bytes[..4].eq_ignore_ascii_case(b"[[a_") {
        (4, b"[[/a]]")
    } else if bytes.len() >= 7 && bytes[..7].eq_ignore_ascii_case(b"[[span_") {
        (7, b"[[/span]]")
    } else if allow_div && bytes.len() >= 6 && bytes[..6].eq_ignore_ascii_case(b"[[div_")
    {
        (6, b"[[/div]]")
    } else {
        return false;
    };
    if !matches!(bytes.get(after_open), Some(b']' | b' ' | b'\t')) {
        return false;
    }
    if !trimmed[after_open..].contains("]]") {
        return false;
    }
    bytes.len() >= close_tag.len()
        && bytes[bytes.len() - close_tag.len()..].eq_ignore_ascii_case(close_tag)
}

fn wikidot_blockquote_table_scored_inline_swallow(
    source: &str,
    after_table: usize,
    depth: usize,
) -> Option<(usize, usize)> {
    let mut cursor = after_table;
    if let Some(rest) = source.get(cursor..) {
        if rest.starts_with("\r\n") {
            cursor += 2;
        } else if rest.starts_with('\n') {
            cursor += 1;
        }
    }
    let next_line = |pos: usize| -> Option<(&str, usize, usize)> {
        if pos >= source.len() {
            return None;
        }
        let rest = &source[pos..];
        let rel_nl = rest.find('\n');
        let line_end = rel_nl.map_or(source.len(), |off| pos + off);
        let next_pos = rel_nl.map_or(source.len(), |off| pos + off + 1);
        let line = source[pos..line_end].trim_end_matches('\r');
        Some((line, line_end, next_pos))
    };

    // Skip any empty quote lines at the active depth before the scored inline.
    while let Some((line, _line_end, next_pos)) = next_line(cursor) {
        let (d, body) = split_native_quote_line(line);
        if d == depth && body.trim().is_empty() {
            cursor = next_pos;
            continue;
        }
        break;
    }

    let (first_line, first_end, mut next_pos) = next_line(cursor)?;
    let (first_d, first_body) = split_native_quote_line(first_line);
    if first_d != depth || !is_single_line_scored_inline(first_body, false) {
        return None;
    }

    let mut last_swallow_end = first_end;
    let mut saw_plain_tail = false;
    let mut next_depth = 0usize;

    while let Some((line, line_end, after_line)) = next_line(next_pos) {
        let (d, body) = split_native_quote_line(line);
        if d > depth {
            return None;
        }
        if d < depth {
            next_depth = d;
            break;
        }
        if body.trim().is_empty() || is_single_line_scored_inline(body, true) {
            if saw_plain_tail {
                return None;
            }
            last_swallow_end = line_end;
            next_pos = after_line;
            continue;
        }
        if saw_plain_tail {
            return None;
        }
        saw_plain_tail = true;
        last_swallow_end = line_end;
        next_pos = after_line;
    }

    let unclosed_levels = if saw_plain_tail {
        0
    } else {
        depth.saturating_sub(next_depth)
    };
    Some((last_swallow_end, unclosed_levels))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WikidotPipeAnchorVoid {
    Hr,
    ClearFloat(ClearFloat),
}

enum WikidotPipeAnchorSwallow {
    SkipTo {
        resume_byte: usize,
        cut_closer: Option<usize>,
    },
    StripBlockquote {
        bq_start: usize,
        bq_end: usize,
        resume_byte: usize,
        trailing_text: Option<(usize, usize)>,
    },
    RejectTableEof,
    EmbedAnchorsAndJoinPipeRow {
        anchor_starts: Vec<usize>,
        next_pipe_start: usize,
    },
    SwallowHeadingEmitVoid {
        void_kind: WikidotPipeAnchorVoid,
        resume_byte: usize,
        trailing_text: Option<(usize, usize)>,
    },
}

fn wikidot_parse_clear_float_line(line: &str) -> Option<ClearFloat> {
    let trimmed = line.trim_matches([' ', '\t', '\r']);
    if trimmed.len() < 4 {
        return None;
    }
    let bytes = trimmed.as_bytes();
    let (body, cf) = match bytes.last().copied() {
        Some(b'<') => (&bytes[..bytes.len() - 1], ClearFloat::Left),
        Some(b'>') => (&bytes[..bytes.len() - 1], ClearFloat::Right),
        _ => (bytes, ClearFloat::Both),
    };
    if body.len() >= 4 && body.iter().all(|&b| b == b'~') {
        Some(cf)
    } else {
        None
    }
}

fn wikidot_is_hr_line(line: &str) -> bool {
    let trimmed = line.trim_matches([' ', '\t', '\r']);
    trimmed.len() >= 4 && trimmed.bytes().all(|b| b == b'-')
}

fn wikidot_is_heading_line(line: &str) -> bool {
    let trimmed = line.trim_end_matches('\r');
    let bytes = trimmed.as_bytes();
    let mut plus = 0usize;
    while plus < bytes.len() && bytes[plus] == b'+' {
        plus += 1;
    }
    if !(1..=6).contains(&plus) {
        return false;
    }
    let mut idx = plus;
    if bytes.get(idx) == Some(&b'*') {
        idx += 1;
    }
    matches!(bytes.get(idx), Some(b' ' | b'\t'))
        && !trimmed[idx..].trim_matches([' ', '\t']).is_empty()
}

fn wikidot_is_blockquote_line(line: &str) -> bool {
    let trimmed = line.trim_end_matches('\r');
    trimmed == ">" || trimmed.starts_with("> ") || trimmed.starts_with(">\t")
}

#[inline(never)]
fn wikidot_pipe_table_scored_anchor_block_chain(
    source: &str,
    first_anchor_start: usize,
) -> Option<WikidotPipeAnchorSwallow> {
    let mut pos = first_anchor_start;
    let mut anchor_starts: Vec<usize> = Vec::new();
    let mut heading_void_end: Option<(WikidotPipeAnchorVoid, usize)> = None;

    loop {
        let rest = source.get(pos..)?;
        let bytes = rest.as_bytes();
        let after_open = if bytes.len() >= 5 && bytes[..5].eq_ignore_ascii_case(b"[[*a_")
        {
            5
        } else if bytes.len() >= 4 && bytes[..4].eq_ignore_ascii_case(b"[[a_") {
            4
        } else {
            break;
        };
        if !matches!(bytes.get(after_open), Some(b']' | b' ' | b'\t')) {
            break;
        }
        let line_len = rest.find('\n').unwrap_or(rest.len());
        let line = &rest[..line_len];
        let head_close_rel = line[after_open..].find("]]")?;
        let head_end = pos + after_open + head_close_rel + 2;
        let line_end = pos + line_len;
        if !source
            .get(head_end..line_end)
            .is_some_and(|t| t.trim_matches([' ', '\t', '\r']).is_empty())
        {
            return None;
        }
        let closer_byte = wikidot_flat_scope_closer_byte(source, pos, b"a")?;
        if closer_byte <= line_end {
            return None;
        }
        let after_close = closer_byte + "[[/a]]".len();
        let close_rest = source.get(after_close..).unwrap_or("");
        let close_line_len = close_rest.find('\n').unwrap_or(close_rest.len());
        if !close_rest[..close_line_len]
            .trim_matches([' ', '\t', '\r'])
            .is_empty()
        {
            return None;
        }
        let body_start = line_end + 1;
        if body_start > closer_byte {
            return None;
        }
        let body_slice = &source[body_start..closer_byte];
        let body_raw = body_slice.strip_suffix('\n').unwrap_or(body_slice);
        let body_raw = body_raw.strip_suffix('\r').unwrap_or(body_raw);
        if body_raw.is_empty() {
            return None;
        }
        let body_lines: Vec<&str> = body_raw
            .split('\n')
            .map(|l| l.trim_end_matches('\r'))
            .collect();
        if body_lines.iter().any(|l| l.trim().is_empty()) {
            return None;
        }

        if body_lines.len() == 1 {
            let b0 = body_lines[0];
            if anchor_starts.is_empty() && wikidot_is_blockquote_line(b0) {
                let bq_start = body_start;
                let bq_end = closer_byte;
                let tail = source.get(after_close..).unwrap_or("");
                let mut idx = 0usize;
                let tbytes = tail.as_bytes();
                while idx < tbytes.len() && matches!(tbytes[idx], b' ' | b'\t' | b'\r') {
                    idx += 1;
                }
                let mut nls = 0usize;
                while nls < 2 && idx < tbytes.len() && tbytes[idx] == b'\n' {
                    idx += 1;
                    nls += 1;
                    if idx < tbytes.len() && tbytes[idx] == b'\r' {
                        idx += 1;
                    }
                }
                let next_start = after_close + idx;
                if nls >= 2 && next_start < source.len() {
                    let next_rest = &source[next_start..];
                    let next_len = next_rest.find('\n').unwrap_or(next_rest.len());
                    let next_end = next_start + next_len;
                    let mut after_next = next_end;
                    while after_next < source.len()
                        && matches!(source.as_bytes()[after_next], b'\r' | b'\n')
                    {
                        after_next += 1;
                    }
                    return Some(WikidotPipeAnchorSwallow::StripBlockquote {
                        bq_start,
                        bq_end,
                        resume_byte: after_next,
                        trailing_text: Some((next_start, next_end)),
                    });
                }
                return Some(WikidotPipeAnchorSwallow::StripBlockquote {
                    bq_start,
                    bq_end,
                    resume_byte: after_close + close_line_len,
                    trailing_text: None,
                });
            }
            let is_single_block = wikidot_is_heading_line(b0)
                || wikidot_is_hr_line(b0)
                || wikidot_parse_clear_float_line(b0).is_some();
            if !is_single_block {
                return None;
            }
            anchor_starts.push(pos);
            let close_line_end = after_close + close_line_len;
            if close_line_end >= source.len() {
                pos = close_line_end;
                break;
            }
            let next_pos = close_line_end + 1;
            let next_rest = source.get(next_pos..).unwrap_or("");
            let nbytes = next_rest.as_bytes();
            let has_next_anchor = (nbytes.len() >= 5
                && nbytes[..5].eq_ignore_ascii_case(b"[[*a_")
                && matches!(nbytes.get(5), Some(b']' | b' ' | b'\t')))
                || (nbytes.len() >= 4
                    && nbytes[..4].eq_ignore_ascii_case(b"[[a_")
                    && matches!(nbytes.get(4), Some(b']' | b' ' | b'\t')));
            if has_next_anchor {
                pos = next_pos;
                continue;
            }
            pos = after_close;
            break;
        } else if body_lines.len() == 2 && wikidot_is_heading_line(body_lines[0]) {
            let void_kind = if wikidot_is_hr_line(body_lines[1]) {
                WikidotPipeAnchorVoid::Hr
            } else {
                let cf = wikidot_parse_clear_float_line(body_lines[1])?;
                WikidotPipeAnchorVoid::ClearFloat(cf)
            };
            heading_void_end = Some((void_kind, after_close));
            break;
        } else {
            return None;
        }
    }

    if let Some((void_kind, after_close)) = heading_void_end {
        let tail = source.get(after_close..).unwrap_or("");
        let mut idx = 0usize;
        let tbytes = tail.as_bytes();
        while idx < tbytes.len() && matches!(tbytes[idx], b' ' | b'\t' | b'\r') {
            idx += 1;
        }
        let mut nls = 0usize;
        while nls < 2 && idx < tbytes.len() && tbytes[idx] == b'\n' {
            idx += 1;
            nls += 1;
            if idx < tbytes.len() && tbytes[idx] == b'\r' {
                idx += 1;
            }
        }
        let next_start = after_close + idx;
        if next_start >= source.len() || source[next_start..].trim().is_empty() {
            return Some(WikidotPipeAnchorSwallow::SwallowHeadingEmitVoid {
                void_kind,
                resume_byte: source.len(),
                trailing_text: None,
            });
        }
        let next_rest = &source[next_start..];
        let next_len = next_rest.find('\n').unwrap_or(next_rest.len());
        let next_end = next_start + next_len;
        let mut after_next = next_end;
        while after_next < source.len()
            && matches!(source.as_bytes()[after_next], b'\r' | b'\n')
        {
            after_next += 1;
        }
        let is_pipe_line = next_rest.starts_with("||");
        if (nls == 1 && is_pipe_line) || nls >= 2 {
            return Some(WikidotPipeAnchorSwallow::SwallowHeadingEmitVoid {
                void_kind,
                resume_byte: after_next,
                trailing_text: Some((next_start, next_end)),
            });
        }
        return Some(WikidotPipeAnchorSwallow::SwallowHeadingEmitVoid {
            void_kind,
            resume_byte: next_start,
            trailing_text: None,
        });
    }

    if anchor_starts.is_empty() {
        return None;
    }

    let tail = source.get(pos..).unwrap_or("");
    let mut idx = 0usize;
    let tbytes = tail.as_bytes();
    while idx < tbytes.len() && matches!(tbytes[idx], b' ' | b'\t' | b'\r') {
        idx += 1;
    }
    let mut nls = 0usize;
    while nls < 2 && idx < tbytes.len() && tbytes[idx] == b'\n' {
        idx += 1;
        nls += 1;
        if idx < tbytes.len() && tbytes[idx] == b'\r' {
            idx += 1;
        }
    }
    let next_start = pos + idx;
    if next_start >= source.len() || source[next_start..].trim().is_empty() {
        return Some(WikidotPipeAnchorSwallow::RejectTableEof);
    }
    let next_rest = &source[next_start..];
    if nls == 1 && next_rest.starts_with("||") {
        return Some(WikidotPipeAnchorSwallow::EmbedAnchorsAndJoinPipeRow {
            anchor_starts,
            next_pipe_start: next_start,
        });
    }
    if nls >= 2 {
        let next_len = next_rest.find('\n').unwrap_or(next_rest.len());
        let mut after_next = next_start + next_len;
        while after_next < source.len()
            && matches!(source.as_bytes()[after_next], b'\r' | b'\n')
        {
            after_next += 1;
        }
        return Some(WikidotPipeAnchorSwallow::SkipTo {
            resume_byte: after_next,
            cut_closer: None,
        });
    }
    None
}

#[inline(never)]
fn wikidot_pipe_table_scored_anchor_swallow(
    source: &str,
    table_start: usize,
    after_table: usize,
) -> Option<WikidotPipeAnchorSwallow> {
    let mut anchor_start = after_table;
    if let Some(rest) = source.get(anchor_start..) {
        if rest.starts_with("\r\n") {
            anchor_start += 2;
        } else if rest.starts_with('\n') {
            anchor_start += 1;
        }
    }
    let between = source.get(table_start..anchor_start)?;
    if !between.ends_with('\n')
        || between.ends_with("\n\n")
        || between.ends_with("\r\n\r\n")
    {
        return None;
    }
    let rest = source.get(anchor_start..)?;
    let bytes = rest.as_bytes();
    let after_open = if bytes.len() >= 5 && bytes[..5].eq_ignore_ascii_case(b"[[*a_") {
        5
    } else if bytes.len() >= 4 && bytes[..4].eq_ignore_ascii_case(b"[[a_") {
        4
    } else {
        return None;
    };
    if !matches!(bytes.get(after_open), Some(b']' | b' ' | b'\t')) {
        return None;
    }
    if let Some(chain_action) =
        wikidot_pipe_table_scored_anchor_block_chain(source, anchor_start)
    {
        return Some(chain_action);
    }
    let line_len = rest.find('\n').unwrap_or(rest.len());
    let line = &rest[..line_len];
    let head_close_rel = line[after_open..].find("]]")?;
    let head_end = anchor_start + after_open + head_close_rel + 2;
    let closer_byte = wikidot_flat_scope_closer_byte(source, anchor_start, b"a")?;
    let line_end = anchor_start + line_len;
    let mut resume_byte = if line_end < source.len() {
        line_end + 1
    } else {
        line_end
    };
    if closer_byte < line_end {
        // Single-line scored anchor `[[a_ ...]]lk[[/a]]` right before `[[/cell]]`/`[[/hcell]]`:
        // PHP Table swallows the joined cell closer line too.
        if let Some(next_rest) = source.get(resume_byte..) {
            let next_len = next_rest.find('\n').unwrap_or(next_rest.len());
            let next_trimmed = next_rest[..next_len].trim_matches([' ', '\t', '\r']);
            if next_trimmed.eq_ignore_ascii_case("[[/cell]]")
                || next_trimmed.eq_ignore_ascii_case("[[/hcell]]")
            {
                let after_cell = resume_byte + next_len;
                resume_byte = if after_cell < source.len() {
                    after_cell + 1
                } else {
                    after_cell
                };
            }
        }
        return Some(WikidotPipeAnchorSwallow::SkipTo {
            resume_byte,
            cut_closer: None,
        });
    }
    // Multi-line scored anchor where opener is alone on its line and body has no
    // internal newlines (e.g. `[[a_ ...]]\nunder-tbl\n[[/a]]`): PHP strips the
    // newlines around the scored opener/closer, joining the anchor and the next
    // line onto the pipe-table line.
    let head_tail_empty = source
        .get(head_end..line_end)
        .is_some_and(|t| t.trim_matches([' ', '\t', '\r']).is_empty());
    let body_single_line = source
        .get(resume_byte..closer_byte)
        .map(|b| b.trim_matches(['\r', '\n']))
        .is_some_and(|b| !b.is_empty() && !b.contains('\n'));
    if head_tail_empty && body_single_line {
        let after_close = closer_byte + "[[/a]]".len();
        let tail = source.get(after_close..).unwrap_or("");
        let mut idx = 0usize;
        let tbytes = tail.as_bytes();
        while idx < tbytes.len() && matches!(tbytes[idx], b' ' | b'\t' | b'\r') {
            idx += 1;
        }
        let mut nls = 0usize;
        while nls < 2 && idx < tbytes.len() && tbytes[idx] == b'\n' {
            idx += 1;
            nls += 1;
            if idx < tbytes.len() && tbytes[idx] == b'\r' {
                idx += 1;
            }
        }
        let next_start = after_close + idx;
        if nls > 0 && next_start < source.len() {
            let next_rest = &source[next_start..];
            let is_bq_line = next_rest.starts_with("> ")
                || next_rest.starts_with(">\t")
                || next_rest == ">"
                || next_rest.starts_with(">\n")
                || next_rest.starts_with(">\r\n");
            if is_bq_line {
                let mut cur = next_start;
                while cur < source.len() {
                    let rem = &source[cur..];
                    if !(rem.starts_with("> ")
                        || rem.starts_with(">\t")
                        || rem == ">"
                        || rem.starts_with(">\n")
                        || rem.starts_with(">\r\n"))
                    {
                        break;
                    }
                    let ll = rem.find('\n').unwrap_or(rem.len());
                    cur += if cur + ll < source.len() { ll + 1 } else { ll };
                }
                return Some(WikidotPipeAnchorSwallow::StripBlockquote {
                    bq_start: next_start,
                    bq_end: cur,
                    resume_byte: cur,
                    trailing_text: None,
                });
            }
            let next_len = next_rest.find('\n').unwrap_or(next_rest.len());
            let mut after_next = next_start + next_len;
            while after_next < source.len()
                && matches!(source.as_bytes()[after_next], b'\r' | b'\n')
            {
                after_next += 1;
            }
            return Some(WikidotPipeAnchorSwallow::SkipTo {
                resume_byte: after_next,
                cut_closer: None,
            });
        }
        return Some(WikidotPipeAnchorSwallow::SkipTo {
            resume_byte: source.len(),
            cut_closer: None,
        });
    }
    Some(WikidotPipeAnchorSwallow::SkipTo {
        resume_byte,
        cut_closer: Some(closer_byte),
    })
}

fn finish_simple_table<'r, 't>(
    rows: Vec<TableRow<'t>>,
    errors: Vec<ParseError>,
) -> ParseResult<'r, 't, Elements<'t>> {
    let table = simple_table(rows);
    ok!(false; table, errors)
}

enum WikidotPipeScoredListAction {
    RejectTableEof,
    SwallowWholeListAndLine(usize),
    SwallowListAndConsumeBibliography {
        bib_open_start: usize,
    },
    SwallowPrefixUntil {
        resume_at: usize,
        close_start: usize,
        close_end: usize,
    },
    SwallowLiBlankTail {
        resume_at: usize,
        li_close_start: usize,
        li_close_end: usize,
        close_start: usize,
        close_end: usize,
        ordered: bool,
    },
    EmbedListAndJoinPipeRow {
        list_open_start: usize,
        next_pipe_start: usize,
    },
}

fn find_matching_scored_explicit_list_close(
    source: &str,
    open_start: usize,
) -> Option<(usize, usize, usize)> {
    let rest = source.get(open_start..)?;
    let after_open = rest.strip_prefix("[[")?;
    let name_trimmed = after_open.trim_start_matches([' ', '\t']);
    let name_len = name_trimmed
        .bytes()
        .take_while(|b| b.is_ascii_alphabetic() || *b == b'_')
        .count();
    let name = &name_trimmed[..name_len];
    let base = name.strip_suffix('_')?;
    let kind = if base.eq_ignore_ascii_case("ul") {
        "ul"
    } else if base.eq_ignore_ascii_case("ol") {
        "ol"
    } else {
        return None;
    };
    let head_close_rel = after_open.find("]]")?;
    let body_start = open_start + 2 + head_close_rel + 2;
    let lower = source.to_ascii_lowercase();
    let open_prefix_a = format!("[[{kind}");
    let close_tag = format!("[[/{kind}]]");
    let mut depth = 1usize;
    let mut pos = body_start;
    while let Some(rel) = lower[pos..].find("[[") {
        let idx = pos + rel;
        let slice = &lower[idx..];
        if slice.starts_with(&close_tag) {
            depth -= 1;
            if depth == 0 {
                return Some((body_start, idx, idx + close_tag.len()));
            }
            pos = idx + close_tag.len();
            continue;
        }
        if slice.starts_with(&open_prefix_a) {
            let next_byte = slice.as_bytes().get(open_prefix_a.len()).copied();
            if matches!(next_byte, Some(b']' | b' ' | b'\t' | b'_'))
                && slice.find("]]").is_some()
            {
                depth += 1;
            }
        }
        pos = idx + 2;
    }
    None
}

fn wikidot_scored_list_math_loose_break(
    source: &str,
    body_start: usize,
    close_start: usize,
) -> Option<usize> {
    let body = source.get(body_start..close_start)?;
    let lower = body.to_ascii_lowercase();
    let mut search = 0usize;
    while let Some(rel) = lower[search..].find("[[/li]]") {
        let li_close_start = search + rel;
        let li_close_end = li_close_start + "[[/li]]".len();
        let before = body[..li_close_start].trim_end_matches([' ', '\t', '\r', '\n']);
        if before.to_ascii_lowercase().ends_with("[[/math]]") {
            let after = &body[li_close_end..];
            let after_nl = after.trim_start_matches([' ', '\t', '\r']);
            if let Some(after_first_nl) = after_nl.strip_prefix('\n') {
                let tail = after_first_nl.trim_start_matches([' ', '\t', '\r', '\n']);
                let tail_lower = tail.to_ascii_lowercase();
                if !tail.is_empty()
                    && !tail_lower.starts_with("[[li]]")
                    && !tail_lower.starts_with("[[li ")
                    && (tail_lower.contains("[[code") || tail.contains("\n\n"))
                {
                    let resume_rel = body.len() - tail.len();
                    return Some(body_start + resume_rel);
                }
            }
        }
        search = li_close_end;
    }
    None
}

fn wikidot_scored_list_li_blank_break(
    source: &str,
    body_start: usize,
    close_start: usize,
) -> Option<(usize, usize, usize)> {
    let body = source.get(body_start..close_start)?;
    let lower = body.to_ascii_lowercase();
    let mut search = 0usize;
    while let Some(rel) = lower[search..].find("[[li") {
        let li_open = search + rel;
        let after_name = lower.as_bytes().get(li_open + 4).copied();
        if !matches!(after_name, Some(b']' | b' ' | b'\t' | b'_')) {
            search = li_open + 4;
            continue;
        }
        let Some(head_end_rel) = lower[li_open..].find("]]") else {
            break;
        };
        let li_body_start = li_open + head_end_rel + 2;
        let Some(li_close_rel) = lower[li_body_start..].find("[[/li]]") else {
            break;
        };
        let li_close_start = li_body_start + li_close_rel;
        let li_close_end = li_close_start + "[[/li]]".len();
        let li_body = &body[li_body_start..li_close_start];
        if let Some(blank_rel) = li_body.find("\n\n") {
            let after_blank = &li_body[blank_rel + 2..];
            let trimmed = after_blank.trim_start_matches(['\r', '\n']);
            if !trimmed.trim().is_empty() {
                let resume_rel = li_close_start - trimmed.len();
                return Some((
                    body_start + resume_rel,
                    body_start + li_close_start,
                    body_start + li_close_end,
                ));
            }
        }
        search = li_close_end;
    }
    None
}

fn wikidot_pipe_table_scored_explicit_list(
    source: &str,
    table_start: usize,
    after_table: usize,
) -> Option<WikidotPipeScoredListAction> {
    let after_slice = source.get(after_table..)?;
    let ws_len = after_slice
        .bytes()
        .take_while(|b| matches!(*b, b' ' | b'\t' | b'\r' | b'\n'))
        .count();
    let list_open_start = after_table + ws_len;
    if !source[table_start..list_open_start].contains('\n') {
        return None;
    }
    let (body_start, close_start, close_end) =
        find_matching_scored_explicit_list_close(source, list_open_start)?;
    if let Some(resume_at) =
        wikidot_scored_list_math_loose_break(source, body_start, close_start)
    {
        return Some(WikidotPipeScoredListAction::SwallowPrefixUntil {
            resume_at,
            close_start,
            close_end,
        });
    }
    if let Some((resume_at, li_close_start, li_close_end)) =
        wikidot_scored_list_li_blank_break(source, body_start, close_start)
    {
        let ordered = source
            .get(list_open_start..list_open_start + 4)
            .is_some_and(|head| head.eq_ignore_ascii_case("[[ol"));
        return Some(WikidotPipeScoredListAction::SwallowLiBlankTail {
            resume_at,
            li_close_start,
            li_close_end,
            close_start,
            close_end,
            ordered,
        });
    }
    let rest = source.get(close_end..).unwrap_or("");
    if rest.trim().is_empty() {
        return Some(WikidotPipeScoredListAction::RejectTableEof);
    }
    let lead_ws = rest
        .bytes()
        .take_while(|b| matches!(*b, b' ' | b'\t' | b'\r' | b'\n'))
        .count();
    let after_lead = &rest[lead_ws..];
    if after_lead.starts_with("||") {
        return Some(WikidotPipeScoredListAction::EmbedListAndJoinPipeRow {
            list_open_start,
            next_pipe_start: close_end + lead_ws,
        });
    }
    let after_lead_lower = after_lead.to_ascii_lowercase();
    if after_lead_lower.starts_with("[[bibliography]]")
        || after_lead_lower.starts_with("[[bibliography ")
    {
        return Some(
            WikidotPipeScoredListAction::SwallowListAndConsumeBibliography {
                bib_open_start: close_end + lead_ws,
            },
        );
    }
    let line_len = after_lead.find('\n').unwrap_or(after_lead.len());
    Some(WikidotPipeScoredListAction::SwallowWholeListAndLine(
        close_end + lead_ws + line_len,
    ))
}

pub(crate) fn set_wikidot_scored_list_literal_pipe_byte(
    parser: &Parser<'_, '_>,
    source_len: usize,
    byte: usize,
) {
    parser
        .shared
        .store
        .cursor
        .borrow()
        .wikidot_scored_list_literal_pipe_byte
        .set(Some((source_len, byte)));
}

fn take_wikidot_scored_list_literal_pipe_byte(
    parser: &Parser<'_, '_>,
    source_len: usize,
    byte: usize,
) -> bool {
    let cursor = parser.shared.store.cursor.borrow();
    match cursor.wikidot_scored_list_literal_pipe_byte.get() {
        Some((saved_len, saved_byte))
            if saved_len == source_len && saved_byte == byte =>
        {
            cursor.wikidot_scored_list_literal_pipe_byte.set(None);
            true
        }
        _ => false,
    }
}

pub(crate) fn push_wikidot_explicit_list_scored(parser: &Parser<'_, '_>, scored: bool) {
    parser
        .shared
        .store
        .cursor
        .borrow_mut()
        .wikidot_explicit_list_scored_stack
        .push(scored);
}

pub(crate) fn pop_wikidot_explicit_list_scored(
    shared: &crate::parsing::parser::ParserShared<'_>,
) {
    shared
        .store
        .cursor
        .borrow_mut()
        .wikidot_explicit_list_scored_stack
        .pop();
}

pub(crate) fn wikidot_current_explicit_list_is_scored(parser: &Parser<'_, '_>) -> bool {
    parser
        .shared
        .store
        .cursor
        .borrow()
        .wikidot_explicit_list_scored_stack
        .last()
        .copied()
        .unwrap_or(false)
}

fn guard_wikidot_cell_trailing_inline_delimiter<'t>(elements: &mut [Element<'t>]) {
    let preceded_by_non_ws = elements.len() >= 2
        && match &elements[elements.len() - 2] {
            Element::Text(prev) => !prev.ends_with(char::is_whitespace),
            Element::LineBreak => false,
            _ => true,
        };
    if preceded_by_non_ws {
        return;
    }
    let Some(Element::Text(text)) = elements.last_mut() else {
        return;
    };
    match text.as_ref() {
        "**" => *text = Cow::Borrowed("**\u{1}"),
        "//" => *text = Cow::Borrowed("//\u{1}"),
        "__" => *text = Cow::Borrowed("__\u{1}"),
        "^^" => *text = Cow::Borrowed("^^\u{1}"),
        ",," => *text = Cow::Borrowed(",,\u{1}"),
        "--" => *text = Cow::Borrowed("\u{2014}"),
        s if s.len() >= 3 && s.bytes().all(|byte| byte == b'-') => {
            let mut converted = "\u{2014}".repeat(s.len() / 2);
            if s.len() % 2 == 1 {
                converted.push('-');
            }
            *text = Cow::Owned(converted);
        }
        _ => {}
    }
}

fn wikidot_mid_list_table_swallow_target(
    source: &str,
    start: usize,
    allow_missing_li_close: bool,
) -> Option<(usize, usize, usize)> {
    let bytes = source.as_bytes();
    let skip_ws = |mut idx: usize| {
        while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
            idx += 1;
        }
        idx
    };
    let mut pos = skip_ws(start);
    let mut had_nl_before_li_close = false;
    if let Some((inner, after_li_close)) = bracket_inner(source, pos)
        && tag_word(inner).eq_ignore_ascii_case("/li")
    {
        had_nl_before_li_close =
            source[..start].ends_with('\n') || source[start..pos].contains('\n');
        pos = skip_ws(after_li_close);
    } else if !allow_missing_li_close {
        return None;
    }
    let mut enclosing_lists_closed = 0usize;
    while let Some((inner, end)) = bracket_inner(source, pos) {
        let word = tag_word(inner);
        if word.eq_ignore_ascii_case("/ul") || word.eq_ignore_ascii_case("/ol") {
            enclosing_lists_closed += 1;
            pos = skip_ws(end);
        } else if word.eq_ignore_ascii_case("/li") {
            pos = skip_ws(end);
        } else {
            break;
        }
    }
    let (inner, after_next_li) = bracket_inner(source, pos)?;
    let raw_next_word = tag_word(inner);
    let next_word = raw_next_word.trim_end_matches('_');
    if !next_word.eq_ignore_ascii_case("li") {
        return None;
    }
    if !allow_missing_li_close
        && had_nl_before_li_close
        && enclosing_lists_closed == 0
        && raw_next_word.eq_ignore_ascii_case("li")
    {
        return None;
    }
    // Scan balanced [[ul]]/[[ol]] ... [[/ul]]/[[/ol]] to find the closing
    // tag of the list that owns this sibling [[li]].
    let mut depth = 1usize;
    let mut scan = after_next_li;
    while scan < bytes.len() {
        if let Some((inner, end)) = bracket_inner(source, scan) {
            let word = tag_word(inner);
            let closing = word.starts_with('/');
            let base = word.trim_start_matches('/').trim_end_matches('_');
            if base.eq_ignore_ascii_case("ul") || base.eq_ignore_ascii_case("ol") {
                if closing {
                    depth -= 1;
                    if depth == 0 {
                        return Some((scan, end, enclosing_lists_closed));
                    }
                } else {
                    depth += 1;
                }
            }
            scan = end;
            continue;
        }
        scan += utf8_len(bytes[scan]);
    }
    None
}

fn swallow_wikidot_mid_list_table_tail(
    parser: &mut Parser<'_, '_>,
) -> Result<(), ParseError> {
    if !parser.settings().layout.legacy()
        || parser.accepts_partial() != crate::tree::AcceptsPartial::ListItem
    {
        return Ok(());
    }
    let start = parser.current().span.start;
    let source = parser.full_text().inner();
    let allow_missing_li_close = parser.wikidot_li_collect_head().is_none();
    let Some((close_byte, close_end, enclosing_lists_closed)) =
        wikidot_mid_list_table_swallow_target(source, start, allow_missing_li_close)
    else {
        return Ok(());
    };
    if enclosing_lists_closed == 0 {
        while parser.current().token != Token::InputEnd
            && parser.current().span.start < close_byte
        {
            parser.step()?;
        }
    }
    let source_len = parser.full_text().inner().len();
    parser
        .shared
        .store
        .cursor
        .borrow()
        .wikidot_mid_list_swallow
        .set(Some((
            source_len,
            close_byte,
            close_end,
            enclosing_lists_closed,
        )));
    Ok(())
}

pub(crate) fn wikidot_mid_list_swallow_on_list_close(
    parser: &mut Parser<'_, '_>,
    list_end: usize,
) -> Result<bool, ParseError> {
    if !parser.settings().layout.legacy() || parser.discarding_hidden_body() {
        return Ok(false);
    }
    let source_len = parser.full_text().inner().len();
    let Some((saved_len, close_byte, close_end, mut remaining_enclosing)) = parser
        .shared
        .store
        .cursor
        .borrow()
        .wikidot_mid_list_swallow
        .get()
    else {
        return Ok(false);
    };
    if saved_len != source_len {
        return Ok(false);
    }
    if remaining_enclosing > 0 {
        if list_end > close_byte || parser.current().span.start > close_byte {
            return Ok(false);
        }
        remaining_enclosing -= 1;
        parser
            .shared
            .store
            .cursor
            .borrow()
            .wikidot_mid_list_swallow
            .set(Some((
                saved_len,
                close_byte,
                close_end,
                remaining_enclosing,
            )));
        if remaining_enclosing == 0 {
            while parser.current().token != Token::InputEnd
                && parser.current().span.start < close_byte
            {
                parser.step()?;
            }
        }
        return Ok(true);
    }
    let source = parser.full_text().inner();
    let matches_close = list_end >= close_end
        && source[close_end..list_end]
            .bytes()
            .all(|b| b == b' ' || b == b'\t' || b == b'\r');
    Ok(matches_close)
}

fn finish_simple_table_then<'r, 't>(
    rows: Vec<TableRow<'t>>,
    interior: Vec<Element<'t>>,
    errors: Vec<ParseError>,
) -> ParseResult<'r, 't, Elements<'t>> {
    let table = simple_table(rows);
    if interior.is_empty() {
        return ok!(false; table, errors);
    }
    let mut elements = Vec::with_capacity(interior.len() + 1);
    elements.push(table);
    elements.extend(interior);
    ok!(false; Elements::Multiple(elements), errors)
}

fn simple_table_row_block_interior<'t>(
    elements: Elements<'t>,
) -> Result<Vec<Element<'t>>, Box<Elements<'t>>> {
    fn is_row_block(element: &Element<'_>) -> bool {
        match element {
            Element::Container(container) => container.ctype() == ContainerType::Note,
            Element::Collapsible(_) => true,
            _ => false,
        }
    }
    fn interior<'t>(element: Element<'t>) -> Vec<Element<'t>> {
        match element {
            Element::Container(container) => container.into(),
            Element::Collapsible(collapsible) => collapsible.elements,
            other => vec![other],
        }
    }
    match elements {
        Elements::Single(element) if is_row_block(&element) => Ok(interior(element)),
        Elements::Multiple(items) if items.iter().any(is_row_block) => {
            let mut out = Vec::new();
            for element in items {
                if is_row_block(&element) {
                    out.extend(interior(element));
                } else {
                    out.push(element);
                }
            }
            Ok(out)
        }
        other => Err(Box::new(other)),
    }
}

fn is_collapsible_row_block(element: &Element<'_>) -> bool {
    matches!(element, Element::Collapsible { .. })
}

fn is_note_row_block(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Container(container) if container.ctype() == ContainerType::Note
    )
}

fn simple_row_block_cut(elements: &Elements<'_>) -> RowSuffixCut {
    match elements {
        Elements::Single(element) if is_collapsible_row_block(element) => {
            RowSuffixCut::Collapsible
        }
        Elements::Single(element) if is_note_row_block(element) => RowSuffixCut::Note,
        Elements::Multiple(items) => {
            if items.iter().any(is_collapsible_row_block) {
                RowSuffixCut::Collapsible
            } else if items.iter().any(is_note_row_block) {
                RowSuffixCut::Note
            } else {
                RowSuffixCut::None
            }
        }
        _ => RowSuffixCut::None,
    }
}

pub(crate) fn eject_wikidot_row_cut_marker<'t>(
    elements: &mut Vec<Element<'t>>,
) -> Option<Vec<Element<'t>>> {
    let index = elements.iter().position(|element| {
        matches!(
            element,
            Element::Partial(PartialElement::WikidotFoster(foster)) if foster.is_empty()
        )
    })?;
    elements.remove(index);
    Some(elements.split_off(index))
}

fn element_is_row_suffix(element: &Element<'_>) -> bool {
    matches!(element, Element::Text(text) if text.as_ref() == "||")
}

pub(crate) fn wikidot_row_suffix_start_index(elements: &[Element<'_>]) -> Option<usize> {
    if let Some(close) = elements.iter().rposition(|element| {
        matches!(
            element,
            Element::Partial(PartialElement::WikidotBlockClose(_))
        )
    }) {
        let start = close + 1;
        if start < elements.len() {
            return Some(start);
        }
    }
    let last = elements.iter().rposition(element_is_row_suffix)?;
    let mut start = last;
    while start > 0 && element_is_row_suffix(&elements[start - 1]) {
        start -= 1;
    }
    Some(start)
}

fn row_suffix_index<'r, 't>(
    parser: &mut Parser<'r, 't>,
    elements: &[Element<'t>],
) -> Option<usize> {
    let at = parser.wikidot_row_suffix_at()?;
    if let Some(index) = wikidot_row_suffix_start_index(elements) {
        return Some(index);
    }
    if parser.current().span.start > at {
        parser.clear_wikidot_row_suffix_at();
    }
    None
}

pub(crate) fn eject_wikidot_row_suffix<'r, 't>(
    parser: &mut Parser<'r, 't>,
    elements: &mut Vec<Element<'t>>,
) -> Vec<Element<'t>> {
    let Some(index) = row_suffix_index(parser, elements) else {
        return Vec::new();
    };
    if matches!(elements.last(), Some(Element::LineBreak)) {
        elements.pop();
    }
    elements.split_off(index)
}

pub(crate) fn keep_wikidot_row_suffix<'r, 't>(
    parser: &mut Parser<'r, 't>,
    elements: &mut Vec<Element<'t>>,
) -> Option<usize> {
    let index = row_suffix_index(parser, elements)?;
    if matches!(elements.last(), Some(Element::LineBreak)) {
        elements.pop();
    }
    parser.clear_wikidot_row_suffix_at();
    Some(index)
}

fn take_simple_row_line_suffix<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<Vec<Element<'t>>, ParseError> {
    let mut suffix = Vec::new();
    loop {
        match parser.current().token {
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => break,
            Token::LeftBlock | Token::LeftBlockStar | Token::LeftBlockEnd => break,
            _ => {
                let slice = parser.current().slice;
                if !slice.is_empty() {
                    suffix.push(text!(slice));
                }
                parser.step()?;
            }
        }
    }
    Ok(suffix)
}

fn block_opens_on_simple_row(source: &str, opener_byte: usize, end_byte: usize) -> bool {
    if opener_byte >= end_byte || opener_byte > source.len() {
        return false;
    }
    let line_start = source[..opener_byte]
        .rfind('\n')
        .map(|index| index + 1)
        .unwrap_or(0);
    source[line_start..opener_byte].contains("||")
        && source[opener_byte..end_byte.min(source.len())].contains('\n')
}

fn finish_table_or_fail<'r, 't>(
    parser: &mut Parser<'r, 't>,
    rows: Vec<TableRow<'t>>,
    errors: Vec<ParseError>,
) -> ParseResult<'r, 't, Elements<'t>> {
    let has_rows = !rows.is_empty();
    if has_rows {
        swallow_wikidot_mid_list_table_tail(parser)?;
        finish_simple_table(rows, errors)
    } else {
        Err(parser.make_err(ParseErrorKind::RuleFailed))
    }
}

fn finish_cell_and_table<'r, 't>(
    parser: &mut Parser<'r, 't>,
    state: &mut CellState<'_, 't>,
    cell_start: TableCellStart<'t>,
    steps: usize,
) -> Result<CellBoundary, ParseError> {
    push_cell(
        state.cells,
        state.elements,
        cell_start,
        state.pending_scopes,
    );
    push_row(state.rows, state.cells);
    parser.step_n(steps)?;
    let boundary = CellBoundary::FinishTable;
    Ok(boundary)
}

fn finish_cell_and_row<'r, 't>(
    parser: &mut Parser<'r, 't>,
    state: &mut CellState<'_, 't>,
    cell_start: TableCellStart<'t>,
    steps: usize,
) -> Result<CellBoundary, ParseError> {
    push_cell(
        state.cells,
        state.elements,
        cell_start,
        state.pending_scopes,
    );
    parser.step_n(steps)?;
    let boundary = CellBoundary::FinishRow;
    Ok(boundary)
}

fn cell_boundary<'r, 't>(
    parser: &mut Parser<'r, 't>,
    state: &mut CellState<'_, 't>,
    cell_start: TableCellStart<'t>,
    next: Token,
) -> Result<CellBoundary, ParseError> {
    match next {
        Token::ParagraphBreak | Token::InputEnd => {
            finish_cell_and_table(parser, state, cell_start, 1)
        }
        Token::LineBreak => finish_cell_and_row(parser, state, cell_start, 2),
        Token::Whitespace => match parser.look_ahead(1).map(|t| t.token) {
            Some(Token::ParagraphBreak) | Some(Token::InputEnd) | None => {
                finish_cell_and_table(parser, state, cell_start, 2)
            }
            Some(Token::LineBreak) => finish_cell_and_row(parser, state, cell_start, 3),
            _ => Ok(CellBoundary::ContinueCell),
        },
        _ => Ok(CellBoundary::ContinueCell),
    }
}

/// Wikidot keeps a single line break before a simple (unbracketed) table when
/// that break directly follows a div, code or align closer. The align closer
/// covers a collapsible whose content closed early (`[[/=]]`): live ends the
/// content div, emits the closer line's break, and only then starts the table
/// in the unfolded tail. In every other setting (start of input, blank line,
/// quote or paragraph content) the break is dropped or absorbed by the
/// surrounding paragraph. Reports whether the
/// table at the current position is in the break-preserving setting.
fn wikidot_simple_table_preserves_break(parser: &Parser<'_, '_>) -> bool {
    if !parser.settings().layout.legacy() {
        return false;
    }
    let pos = parser.current().span.start;
    if pos == 0 {
        return false;
    }
    let before = &parser.full_text().inner()[..pos];
    let line = match before.strip_suffix('\n') {
        Some(line) => line,
        None => return false,
    };
    let line = match line.rsplit('\n').next() {
        Some(line) => line,
        None => return false,
    };
    let line = line.strip_suffix('\r').unwrap_or(line);
    line.eq_ignore_ascii_case("[[/div]]")
        || line.eq_ignore_ascii_case("[[/code]]")
        || line.eq_ignore_ascii_case("[[/=]]")
        || line.eq_ignore_ascii_case("[[/tabview]]")
        || line.eq_ignore_ascii_case("[[/tabs]]")
        || (parser.accepts_partial() == crate::tree::AcceptsPartial::ListItem
            && parser.wikidot_li_collect_head().is_none()
            && parser.native_blockquote_depth().is_none()
            && !line.trim().is_empty())
}

fn split_wikidot_quote_prefix(line: &str) -> (usize, &str) {
    let mut depth = 0usize;
    let mut rest = line;
    loop {
        let trimmed = rest.trim_start_matches([' ', '\t']);
        let Some(tail) = trimmed.strip_prefix('>') else {
            return (depth, trimmed);
        };
        depth += 1;
        rest = tail;
    }
}

pub(crate) fn wikidot_simple_table_markers_literal_on_line_after_explicit_li(
    parser: &Parser<'_, '_>,
    table_token_start: usize,
) -> bool {
    if !parser.settings().layout.legacy() {
        return false;
    }
    let text = parser.full_text().inner();
    if table_token_start > text.len() {
        return false;
    }
    let line_start = text[..table_token_start]
        .rfind('\n')
        .map(|index| index + 1)
        .unwrap_or(0);
    if line_start == 0 {
        return false;
    }
    let line_end = text[table_token_start..]
        .find(['\r', '\n'])
        .map(|offset| table_token_start + offset)
        .unwrap_or(text.len());
    let (line_quote_depth, line) =
        split_wikidot_quote_prefix(&text[line_start..line_end]);
    if !line.starts_with("||") {
        return false;
    }
    if parser.accepts_partial() == crate::tree::AcceptsPartial::ListItem
        && parser.wikidot_li_collect_head().is_none()
        && wikidot_current_explicit_list_is_scored(parser)
        && wikidot_is_trailing_scored_loose_pipe_run(text, line_start)
    {
        return true;
    }
    let mut cursor = line_start;
    let mut skipped_blank = false;
    while cursor > 0 {
        let prev_nl = cursor - 1;
        if text.as_bytes()[prev_nl] != b'\n' {
            return false;
        }
        let prev_line_start = text[..prev_nl]
            .rfind('\n')
            .map(|index| index + 1)
            .unwrap_or(0);
        let prev_raw = &text[prev_line_start..prev_nl];
        let prev_no_cr = prev_raw.strip_suffix('\r').unwrap_or(prev_raw);
        let prev_has_trailing_ws =
            prev_no_cr.ends_with(' ') || prev_no_cr.ends_with('\t');
        let (prev_quote_depth, prev_line) =
            split_wikidot_quote_prefix(prev_no_cr.trim_start().trim_end());
        if prev_line.is_empty() {
            skipped_blank = true;
            cursor = prev_line_start;
            continue;
        }
        if prev_quote_depth != line_quote_depth {
            return false;
        }
        let lower = prev_line.to_ascii_lowercase();
        let closes_scored_anchor =
            wikidot_prev_line_closes_scored_anchor(text, prev_nl, prev_line);
        if closes_scored_anchor
            && !skipped_blank
            && !prev_has_trailing_ws
            && line_quote_depth > 0
            && parser.native_blockquote_depth().is_some()
        {
            return true;
        }
        let explicit_marker = (!prev_has_trailing_ws
            && is_wikidot_explicit_list_opener_line(&lower))
            || closes_scored_anchor;
        return explicit_marker
            && parser.accepts_partial() == crate::tree::AcceptsPartial::ListItem;
    }
    false
}

fn wikidot_is_trailing_scored_loose_pipe_run(text: &str, line_start: usize) -> bool {
    let mut cursor = line_start;
    let mut saw_pipe_row = false;
    while cursor < text.len() {
        let line_end = text[cursor..]
            .find('\n')
            .map(|offset| cursor + offset)
            .unwrap_or(text.len());
        let raw = text[cursor..line_end]
            .strip_suffix('\r')
            .unwrap_or(&text[cursor..line_end]);
        let (_, stripped) = split_wikidot_quote_prefix(raw.trim_start());
        if stripped.starts_with("||") {
            saw_pipe_row = true;
            cursor = if line_end < text.len() {
                line_end + 1
            } else {
                text.len()
            };
            continue;
        }
        break;
    }
    if !saw_pipe_row {
        return false;
    }
    while cursor < text.len() {
        let line_end = text[cursor..]
            .find('\n')
            .map(|offset| cursor + offset)
            .unwrap_or(text.len());
        let raw = text[cursor..line_end]
            .strip_suffix('\r')
            .unwrap_or(&text[cursor..line_end]);
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            cursor = if line_end < text.len() {
                line_end + 1
            } else {
                text.len()
            };
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        return lower.starts_with("[[/ul]]")
            || lower.starts_with("[[/ol]]")
            || lower.starts_with("[[ul]]")
            || lower.starts_with("[[ul_]]")
            || lower.starts_with("[[ul ")
            || lower.starts_with("[[ul_ ")
            || lower.starts_with("[[ol]]")
            || lower.starts_with("[[ol_]]")
            || lower.starts_with("[[ol ")
            || lower.starts_with("[[ol_ ")
            || lower.starts_with("[[li]]")
            || lower.starts_with("[[li ");
    }
    true
}

fn wikidot_prev_line_closes_scored_anchor(
    text: &str,
    prev_nl: usize,
    prev_line: &str,
) -> bool {
    if !prev_line.to_ascii_lowercase().ends_with("[[/a]]") {
        return false;
    }
    let before_lower = text[..prev_nl].to_ascii_lowercase();
    let search_start = before_lower.rfind("[[li").unwrap_or(0);
    let window = &before_lower[search_start..];
    let mut pos = window.len();
    while let Some(idx) = window[..pos].rfind("[[a") {
        match window.as_bytes().get(idx + 3) {
            Some(b'_') => {
                return matches!(
                    window.as_bytes().get(idx + 4),
                    Some(b']' | b' ' | b'\t' | b'\r' | b'\n')
                );
            }
            Some(b']' | b' ' | b'\t' | b'\r' | b'\n') => return false,
            _ => pos = idx,
        }
    }
    false
}

fn is_wikidot_explicit_list_opener_line(lower: &str) -> bool {
    for (tag, allow_score) in [("[[li", false), ("[[ul", true), ("[[ol", true)] {
        if let Some(rest) = lower.strip_prefix(tag) {
            let rest = if allow_score {
                rest.strip_prefix('_').unwrap_or(rest)
            } else {
                rest
            };
            if rest == "]]" || rest.starts_with([' ', '\t']) {
                return true;
            }
        }
    }
    false
}

struct UnclosedRow {
    resume: usize,
    swallow: Vec<usize>,
}

fn finish_discarded_unclosed_row<'r, 't>(
    parser: &mut Parser<'r, 't>,
    plan: UnclosedRow,
) -> ParseResult<'r, 't, Elements<'t>> {
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < plan.resume
    {
        parser.step()?;
    }
    for closer in plan.swallow {
        parser.push_wikidot_discarded_row_closer(closer);
    }
    let cell = TableCell {
        elements: Vec::new(),
        header: false,
        column_span: NonZeroU32::new(1).unwrap(),
        align: None,
        attributes: AttributeMap::new(),
    };
    let row = TableRow {
        cells: vec![cell],
        attributes: AttributeMap::new(),
    };
    finish_simple_table(vec![row], Vec::new())
}

fn try_glued_source_list_row<'r, 't>(
    parser: &mut Parser<'r, 't>,
    pipe: usize,
) -> Result<Option<crate::parsing::ParseSuccess<'r, 't, Elements<'t>>>, ParseError> {
    let source = parser.full_text().inner();
    let Some((cells, tail)) = glued_source_list_cells(source, pipe) else {
        return Ok(None);
    };
    while parser.current().token != Token::InputEnd {
        parser.step()?;
    }
    let mut row_cells = Vec::with_capacity(cells.len());
    for (span, text) in cells {
        let mut elements = Vec::new();
        if !text.is_empty() {
            elements.push(Element::Text(Cow::Owned(text)));
        }
        row_cells.push(TableCell {
            elements,
            header: false,
            column_span: NonZeroU32::new(span).unwrap_or(NonZeroU32::new(1).unwrap()),
            align: None,
            attributes: AttributeMap::new(),
        });
    }
    let table = simple_table(vec![TableRow {
        cells: row_cells,
        attributes: AttributeMap::new(),
    }]);
    let mut elements = vec![table];
    elements.extend(strong_tail_elements(&tail));
    Ok(Some(crate::parsing::ParseSuccess::new(
        Elements::Multiple(elements),
        Vec::new(),
        false,
    )))
}

fn strong_tail_elements(tail: &str) -> Vec<Element<'static>> {
    let mut elements = Vec::new();
    let bytes = tail.as_bytes();
    let mut index = 0;
    let mut plain = String::new();
    while index < bytes.len() {
        if bytes[index] == b'*'
            && bytes.get(index + 1) == Some(&b'*')
            && let Some(close) = tail[index + 2..].find("**")
        {
            if !plain.is_empty() {
                elements.push(Element::Text(Cow::Owned(mem::take(&mut plain))));
            }
            let body = tail[index + 2..index + 2 + close].to_string();
            elements.push(Element::Container(Container::new(
                ContainerType::Bold,
                vec![Element::Text(Cow::Owned(body))],
                AttributeMap::new(),
            )));
            index += 2 + close + 2;
            continue;
        }
        let ch = tail[index..].chars().next().unwrap();
        plain.push(ch);
        index += ch.len_utf8();
    }
    if !plain.is_empty() {
        elements.push(Element::Text(Cow::Owned(plain)));
    }
    elements
}

fn glued_source_list_cells(
    source: &str,
    pipe: usize,
) -> Option<(Vec<(u32, String)>, String)> {
    if !explicit_list_on_pipe_line(source, pipe)
        || !pipes_before_list_closer(source, pipe)
    {
        return None;
    }
    let mut text = String::from("\n");
    text.push_str(&source[pipe..]);
    text.push_str("\n\n");
    text = apply_span(&text);
    text = apply_div(&text);
    text = apply_collapsible(&text);
    text = apply_bullet_list(&text);
    text = apply_ullist(&text);
    let (row, rest) = first_unclosed_table_row(&text)?;
    let parts: Vec<&str> = row.split("||").collect();
    if parts.len() < 2 {
        return None;
    }
    let last = parts.len() - 1;
    let mut span = 1u32;
    let mut cells = Vec::new();
    for part in parts.iter().take(last).skip(1) {
        if part.is_empty() {
            span += 1;
            continue;
        }
        cells.push((span, visible_cell(part)));
        span = 1;
    }
    if cells.is_empty() {
        return None;
    }
    Some((cells, visible_tail(rest)))
}

fn first_unclosed_table_row(text: &str) -> Option<(&str, &str)> {
    if !text.starts_with("\n||") {
        return None;
    }
    let bytes = text.as_bytes();
    let mut index = 1;
    while index < bytes.len() {
        if bytes[index] == b'\n' && !text[index + 1..].starts_with("||") {
            return Some((&text[1..index], &text[index + 1..]));
        }
        index += 1;
    }
    None
}

fn explicit_list_on_pipe_line(source: &str, pipe: usize) -> bool {
    let line_end = source[pipe..]
        .find(['\n', '\r'])
        .map(|offset| pipe + offset)
        .unwrap_or(source.len());
    let line = &source[pipe..line_end];
    let lower = line.to_ascii_lowercase();
    lower.contains("[[ul]]")
        || lower.contains("[[ol]]")
        || lower.contains("[[ul ")
        || lower.contains("[[ol ")
}

fn pipes_before_list_closer(source: &str, pipe: usize) -> bool {
    let line_end = source[pipe..]
        .find(['\n', '\r'])
        .map(|offset| pipe + offset)
        .unwrap_or(source.len());
    let line = &source[pipe..line_end];
    let lower = line.to_ascii_lowercase();
    let name = if lower.contains("[[ul]]") || lower.contains("[[ul ") {
        "ul"
    } else if lower.contains("[[ol]]") || lower.contains("[[ol ") {
        "ol"
    } else {
        return false;
    };
    let Some(opener) = line.find("[[").map(|offset| pipe + offset) else {
        return false;
    };
    let Some(opener_end) = source[opener..]
        .find("]]")
        .map(|offset| opener + offset + 2)
    else {
        return false;
    };
    let Some(closer) = find_balanced_closer(source, opener_end, name) else {
        return false;
    };
    let mut index = line_end;
    if index < source.len() && source.as_bytes()[index] == b'\r' {
        index += 1;
    }
    if index < source.len() && source.as_bytes()[index] == b'\n' {
        index += 1;
    }
    while index < closer {
        if source_list_line(source, index) && source[index..closer].contains("||") {
            let line_end = source[index..]
                .find('\n')
                .map(|offset| index + offset)
                .unwrap_or(source.len());
            if source[index..line_end.min(closer)].contains("||") {
                return true;
            }
        }
        if !source_list_line(source, index) {
            return false;
        }
        match source[index..].find('\n') {
            Some(offset) => index += offset + 1,
            None => return false,
        }
    }
    false
}

fn visible_cell(raw: &str) -> String {
    strip_brackets(&strip_marks(raw)).trim().to_string()
}

fn visible_tail(raw: &str) -> String {
    strip_brackets(&strip_marks(raw))
        .chars()
        .filter(|character| *character != '\n' && *character != '\r')
        .collect()
}

fn strip_marks(text: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for character in text.chars() {
        if character == '\u{E000}' {
            inside = !inside;
            continue;
        }
        if !inside {
            out.push(character);
        }
    }
    out
}

fn strip_brackets(text: &str) -> String {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[[^\]]*\]\]").unwrap());
    RE.replace_all(text, "").into_owned()
}

fn marked(kind: &str) -> String {
    format!("\u{E000}{kind}\u{E000}")
}

fn repeat_until_stable(text: &str, step: impl Fn(&str) -> String) -> String {
    let mut current = text.to_string();
    loop {
        let next = step(&current);
        if next == current {
            return current;
        }
        current = next;
    }
}

fn apply_span(text: &str) -> String {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?s)([ \t\n]*)\[\[span(_?)(\s[^\]]*)?\]\](.*?)\[\[/span\]\]([ \t\n]*)",
        )
        .unwrap()
    });
    repeat_until_stable(text, |current| {
        RE.replacen(current, 1, |caps: &regex::Captures| {
            format!(
                "{}{}{}{}{}",
                caps.get(1).map(|m| m.as_str()).unwrap_or(""),
                marked("S"),
                caps.get(4).map(|m| m.as_str()).unwrap_or(""),
                marked("/S"),
                caps.get(5).map(|m| m.as_str()).unwrap_or(""),
            )
        })
        .into_owned()
    })
}

fn apply_div(text: &str) -> String {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?s)(\n)?\[\[div(_?)(\s.*?)?\]\] *\n(.*?)\[\[/div\]\] *").unwrap()
    });
    repeat_until_stable(text, |current| {
        RE.replacen(current, 1, |caps: &regex::Captures| {
            let pre = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            format!(
                "{pre}{pre}{}\n\n{}\n\n{}",
                marked("D"),
                caps.get(4).map(|m| m.as_str()).unwrap_or(""),
                marked("/D"),
            )
        })
        .into_owned()
    })
}

fn apply_collapsible(text: &str) -> String {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?s)(\n)?\[\[collapsible(\s.*?)?\]\](.*?)\[\[/collapsible\]\] *")
            .unwrap()
    });
    repeat_until_stable(text, |current| {
        RE.replacen(current, 1, |caps: &regex::Captures| {
            let pre = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            format!(
                "{pre}{pre}{}\n\n{}\n\n{}",
                marked("C"),
                caps.get(3).map(|m| m.as_str()).unwrap_or(""),
                marked("/C"),
            )
        })
        .into_owned()
    })
}

fn apply_bullet_list(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        if list_item_text(lines[index]).is_some() {
            let mut items = Vec::new();
            while index < lines.len() {
                if let Some(item) = list_item_text(lines[index]) {
                    items.push(item);
                    index += 1;
                    continue;
                }
                break;
            }
            out.push(format!(
                "{}{}{}",
                marked("L"),
                items.join(&marked("I")),
                marked("/L")
            ));
        } else {
            out.push(lines[index].to_string());
            index += 1;
        }
    }
    out.join("\n")
}

fn list_item_text(line: &str) -> Option<&str> {
    let trimmed = line.trim_start_matches(' ');
    trimmed
        .strip_prefix("* ")
        .or_else(|| trimmed.strip_prefix("# "))
}

fn apply_ullist(text: &str) -> String {
    static UL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?si)\[\[ul(\s[^\]]*)?\]\]\s*(.*?)\[\[/ul\]\]\n?").unwrap()
    });
    static OL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?si)\[\[ol(\s[^\]]*)?\]\]\s*(.*?)\[\[/ol\]\]\n?").unwrap()
    });
    let step = |current: &str, re: &Regex| -> String {
        re.replacen(current, 1, |caps: &regex::Captures| {
            format!(
                "{}{}{}",
                marked("U"),
                caps.get(2).map(|group| group.as_str()).unwrap_or(""),
                marked("/U"),
            )
        })
        .into_owned()
    };
    let with_ul = repeat_until_stable(text, |current| step(current, &UL));
    repeat_until_stable(&with_ul, |current| step(current, &OL))
}

fn legacy_unclosed_row(text: &str, pipe: usize) -> Option<UnclosedRow> {
    let bytes = text.as_bytes();
    if pipe.checked_add(2).is_none_or(|end| end > bytes.len())
        || &bytes[pipe..pipe + 2] != b"||"
    {
        return None;
    }
    let mut index = pipe + 2;
    let mut pending_closers = Vec::new();
    let mut saw_explicit_list = false;
    while index < bytes.len() {
        if let Some(next) = skip_score_div(text, index) {
            index = next;
            continue;
        }
        if let Some(next) = eat_ullist_opener(text, index, &mut pending_closers) {
            saw_explicit_list = true;
            index = next;
            continue;
        }
        if let Some(next) = eat_ullist_closer(text, index) {
            index = next;
            continue;
        }
        if source_list_line(text, index) {
            if !saw_explicit_list {
                return None;
            }
            let end = end_of_source_list(text, index);
            if text[index..end].contains("||") {
                return None;
            }
            if unclosed_run_closed_directly(text, end) {
                return None;
            }
            return Some(unclosed_plan(end, &pending_closers));
        }
        if let Some((closer, next)) = plain_span_opener(text, index) {
            pending_closers.push(closer);
            index = next;
            continue;
        }
        if let Some(block) = cutting_block(text, index) {
            if !saw_explicit_list {
                return None;
            }
            pending_closers.push(block.closer);
            return Some(unclosed_plan(block.body, &pending_closers));
        }
        if bytes[index] == b'|' && bytes.get(index + 1) == Some(&b'|') {
            return None;
        }
        if bytes[index] == b'\n' {
            if index >= 2 && bytes[index - 2] == b' ' && bytes[index - 1] == b'_' {
                index += 1;
                continue;
            }
            if !saw_explicit_list {
                return None;
            }
            let after = index + 1;
            if text[after..].starts_with("||") {
                return None;
            }
            return Some(unclosed_plan(after, &pending_closers));
        }
        index += utf8_len(bytes[index]);
    }
    None
}

fn unclosed_run_closed_directly(text: &str, end: usize) -> bool {
    let line_end = text[end..]
        .find('\n')
        .map_or(text.len(), |offset| end + offset);
    let line = text[end..line_end].trim_matches([' ', '\t', '\r']);
    let lower = line.to_ascii_lowercase();
    lower.starts_with("[[/ul]]") || lower.starts_with("[[/ol]]")
}

fn unclosed_plan(resume: usize, closers: &[usize]) -> UnclosedRow {
    UnclosedRow {
        resume,
        swallow: closers
            .iter()
            .copied()
            .filter(|closer| *closer >= resume)
            .collect(),
    }
}

struct CuttingBlock {
    body: usize,
    closer: usize,
}

fn utf8_len(byte: u8) -> usize {
    if byte < 0x80 {
        1
    } else if byte < 0xE0 {
        2
    } else if byte < 0xF0 {
        3
    } else {
        4
    }
}

fn bracket_inner(text: &str, index: usize) -> Option<(&str, usize)> {
    let bytes = text.as_bytes();
    if index + 4 > bytes.len() || bytes[index] != b'[' || bytes[index + 1] != b'[' {
        return None;
    }
    let close = text[index + 2..].find("]]")?;
    let inner = &text[index + 2..index + 2 + close];
    if inner.contains('\n') {
        return None;
    }
    Some((inner, index + 2 + close + 2))
}

fn tag_word(inner: &str) -> &str {
    inner.split_whitespace().next().unwrap_or(inner)
}

fn find_balanced_closer(text: &str, from: usize, name: &str) -> Option<usize> {
    let mut depth = 1u32;
    let mut index = from;
    while index < text.len() {
        if let Some((inner, end)) = bracket_inner(text, index) {
            let word = tag_word(inner);
            let closing = word.starts_with('/');
            let base = word.trim_start_matches('/').trim_end_matches('_');
            if base.eq_ignore_ascii_case(name) {
                if closing {
                    depth -= 1;
                    if depth == 0 {
                        return Some(index);
                    }
                } else {
                    depth += 1;
                }
            }
            index = end;
            continue;
        }
        index += utf8_len(text.as_bytes()[index]);
    }
    None
}

fn eat_ullist_opener(
    text: &str,
    index: usize,
    pending: &mut Vec<usize>,
) -> Option<usize> {
    let (inner, end) = bracket_inner(text, index)?;
    let word = tag_word(inner);
    if word.starts_with('/') {
        return None;
    }
    let base = word.trim_end_matches('_');
    if !matches!(base.to_ascii_lowercase().as_str(), "ul" | "ol" | "li") {
        return None;
    }
    let closer = find_balanced_closer(text, end, base)?;
    pending.push(closer);
    let bytes = text.as_bytes();
    let mut next = end;
    while next < bytes.len() && bytes[next].is_ascii_whitespace() {
        next += 1;
    }
    Some(next)
}

fn eat_ullist_closer(text: &str, index: usize) -> Option<usize> {
    let (inner, end) = bracket_inner(text, index)?;
    let word = tag_word(inner);
    let base = word.trim_start_matches('/');
    if !word.starts_with('/') {
        return None;
    }
    let bytes = text.as_bytes();
    match base.to_ascii_lowercase().as_str() {
        "li" => {
            let mut next = end;
            while next < bytes.len() && bytes[next].is_ascii_whitespace() {
                next += 1;
            }
            Some(next)
        }
        "ul" | "ol" => {
            let next = if bytes.get(end) == Some(&b'\n') {
                end + 1
            } else {
                end
            };
            Some(next)
        }
        _ => None,
    }
}

fn plain_span_opener(text: &str, index: usize) -> Option<(usize, usize)> {
    let (inner, end) = bracket_inner(text, index)?;
    let word = tag_word(inner);
    if !word.eq_ignore_ascii_case("span") {
        return None;
    }
    let closer = find_balanced_closer(text, end, "span")?;
    Some((closer, end))
}

fn skip_score_div(text: &str, index: usize) -> Option<usize> {
    let (inner, end) = bracket_inner(text, index)?;
    let word = tag_word(inner);
    if !word.eq_ignore_ascii_case("div_") {
        return None;
    }
    let closer = find_balanced_closer(text, end, "div")?;
    let (_, after) = bracket_inner(text, closer)?;
    let bytes = text.as_bytes();
    let mut next = after;
    while next < bytes.len() && bytes[next] == b' ' {
        next += 1;
    }
    Some(next)
}

fn cutting_block(text: &str, index: usize) -> Option<CuttingBlock> {
    let (inner, end) = bracket_inner(text, index)?;
    let word = tag_word(inner);
    if word.starts_with('/') || word.eq_ignore_ascii_case("div_") {
        return None;
    }
    let bytes = text.as_bytes();
    if word.eq_ignore_ascii_case("div") {
        let mut cursor = end;
        while bytes.get(cursor) == Some(&b' ') {
            cursor += 1;
        }
        if bytes.get(cursor) != Some(&b'\n') {
            return None;
        }
        let closer = find_balanced_closer(text, end, "div")?;
        return Some(CuttingBlock {
            body: cursor + 1,
            closer,
        });
    }
    if word.eq_ignore_ascii_case("collapsible") {
        let closer = find_balanced_closer(text, end, "collapsible")?;
        return Some(CuttingBlock { body: end, closer });
    }
    if word.eq_ignore_ascii_case("note") {
        if bytes.get(end) != Some(&b'\n') {
            return None;
        }
        let closer = find_balanced_closer(text, end, "note")?;
        return Some(CuttingBlock {
            body: end + 1,
            closer,
        });
    }
    None
}

fn source_list_line(text: &str, index: usize) -> bool {
    if index > 0 && text.as_bytes().get(index - 1) != Some(&b'\n') {
        return false;
    }
    let bytes = text.as_bytes();
    let mut cursor = index;
    while bytes.get(cursor) == Some(&b' ') {
        cursor += 1;
    }
    matches!(
        (bytes.get(cursor), bytes.get(cursor + 1)),
        (Some(b'*') | Some(b'#'), Some(b' '))
    )
}

fn end_of_source_list(text: &str, mut index: usize) -> usize {
    while source_list_line(text, index) {
        match text[index..].find('\n') {
            Some(offset) => index += offset + 1,
            None => return text.len(),
        }
    }
    index
}

#[inline(never)]
fn wikidot_build_stripped_bq_paragraph<'t>(
    source: &'t str,
    bq_start: usize,
    bq_end: usize,
) -> Option<Element<'t>> {
    let slice = source.get(bq_start..bq_end)?;
    let mut elements = Vec::new();
    for line in slice.lines() {
        let content = line
            .strip_prefix("> ")
            .or_else(|| line.strip_prefix(">\t"))
            .or_else(|| line.strip_prefix('>'))
            .unwrap_or(line);
        if !elements.is_empty() {
            elements.push(Element::LineBreak);
        }
        if !content.is_empty() {
            elements.push(text!(content));
        }
    }
    if elements.is_empty() {
        return None;
    }
    Some(Element::Container(Container::new(
        ContainerType::Paragraph,
        elements,
        AttributeMap::new(),
    )))
}

#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn finish_wikidot_swallow_li_blank_tail<'r, 't>(
    parser: &mut Parser<'r, 't>,
    success: crate::parsing::ParseSuccess<'r, 't, Elements<'t>>,
    resume_at: usize,
    li_close_start: usize,
    li_close_end: usize,
    close_start: usize,
    close_end: usize,
    ordered: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < resume_at
    {
        parser.step()?;
    }
    let (table_item, mut errors, _) = success.into();
    let mut out = Vec::new();
    match table_item {
        Elements::None => {}
        Elements::Single(el) => out.push(el),
        Elements::Multiple(els) => out.extend(els),
    }
    let mut tail_elements = Vec::new();
    let mut saw_nested_table = false;
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < li_close_start
    {
        if parser.current().token == Token::TableColumn
            && let Ok(nested_table) = try_consume_inner(parser)
        {
            let (nested_item, nested_errors, _) = nested_table.into();
            errors.extend(nested_errors);
            out.append(&mut tail_elements);
            match nested_item {
                Elements::None => {}
                Elements::Single(el) => out.push(el),
                Elements::Multiple(els) => out.extend(els),
            }
            saw_nested_table = true;
            continue;
        }
        if parser.current().token == Token::ParagraphBreak {
            parser.step()?;
            continue;
        }
        if parser.current().token == Token::LineBreak {
            tail_elements.push(Element::LineBreak);
            parser.step()?;
            continue;
        }
        let pos = parser.current().span.start;
        if let Ok(consumed) = crate::parsing::consume::consume(parser)
            && parser.current().span.start > pos
            && parser.current().span.start <= li_close_start
        {
            let (item, item_errors, _) = consumed.into();
            errors.extend(item_errors);
            match item {
                Elements::None => {}
                Elements::Single(el) => tail_elements.push(el),
                Elements::Multiple(els) => tail_elements.extend(els),
            }
            continue;
        }
        let slice = parser.current().slice;
        if !slice.is_empty() {
            tail_elements.push(text!(slice));
        }
        parser.step()?;
    }
    let source = parser.full_text().inner();
    let has_remaining_lis = source
        .get(li_close_end..close_start)
        .is_some_and(|rem| rem.to_ascii_lowercase().contains("[[li"));
    let has_trailing_after_list = source
        .get(close_end..)
        .is_some_and(|rest| !rest.trim().is_empty());
    if !tail_elements.is_empty() {
        if has_remaining_lis && has_trailing_after_list && !saw_nested_table {
            out.push(Element::Container(Container::new(
                ContainerType::Paragraph,
                tail_elements,
                AttributeMap::new(),
            )));
        } else {
            out.append(&mut tail_elements);
        }
    }
    if has_remaining_lis {
        while parser.current().token != Token::InputEnd
            && parser.current().span.start < li_close_end
        {
            parser.step()?;
        }
        let mut items = Vec::new();
        while parser.current().token != Token::InputEnd
            && parser.current().span.start < close_start
        {
            let cur = parser.current().span.start;
            let rem = source.get(cur..close_start).unwrap_or("");
            let rem_lower = rem.to_ascii_lowercase();
            let Some(rel_open) = rem_lower.find("[[li") else {
                break;
            };
            let Some(rel_head_end) = rem_lower[rel_open..].find("]]") else {
                break;
            };
            let item_body_start = cur + rel_open + rel_head_end + 2;
            let Some(rel_close) =
                rem_lower[rel_open + rel_head_end + 2..].find("[[/li]]")
            else {
                break;
            };
            let item_close_start = item_body_start + rel_close;
            let item_close_end = item_close_start + "[[/li]]".len();
            while parser.current().token != Token::InputEnd
                && parser.current().span.start < item_body_start
            {
                parser.step()?;
            }
            let mut item_els = Vec::new();
            while parser.current().token != Token::InputEnd
                && parser.current().span.start < item_close_start
            {
                let pos = parser.current().span.start;
                if let Ok(consumed) = crate::parsing::consume::consume(parser)
                    && parser.current().span.start > pos
                    && parser.current().span.start <= item_close_start
                {
                    let (item, item_errors, _) = consumed.into();
                    errors.extend(item_errors);
                    match item {
                        Elements::None => {}
                        Elements::Single(el) => item_els.push(el),
                        Elements::Multiple(els) => item_els.extend(els),
                    }
                    continue;
                }
                let slice = parser.current().slice;
                if !slice.is_empty() {
                    item_els.push(text!(slice));
                }
                parser.step()?;
            }
            items.push(crate::tree::ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: item_els,
            });
            while parser.current().token != Token::InputEnd
                && parser.current().span.start < item_close_end
            {
                parser.step()?;
            }
        }
        if !items.is_empty() {
            out.push(Element::List {
                ltype: if ordered {
                    crate::tree::ListType::Numbered
                } else {
                    crate::tree::ListType::Bullet
                },
                items,
                attributes: AttributeMap::new(),
                wikidot_explicit_block: true,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: false,
            });
        }
    }
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < close_end
    {
        parser.step()?;
    }
    ok!(false; out, errors)
}

fn try_consume_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    if parser.settings().layout.legacy()
        && take_wikidot_scored_list_literal_pipe_byte(
            parser,
            parser.full_text().inner().len(),
            parser.current().span.start,
        )
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let preserve_break = wikidot_simple_table_preserves_break(parser);
    let table_start = parser.current().span.start;
    let saved_for_scored_list = if parser.settings().layout.legacy()
        && parser.native_blockquote_depth().is_none()
        && parser.accepts_partial() != crate::tree::AcceptsPartial::ListItem
    {
        Some(parser.clone())
    } else {
        None
    };
    let mut success = try_consume_inner(parser)?;
    if matches!(success.item, Elements::Single(Element::Table(_))) {
        if let Some(ref saved) = saved_for_scored_list {
            let mut current_table_start = table_start;
            let mut joined_any = false;
            loop {
                let source = parser.full_text().inner();
                let after_table = parser.current().span.start;
                let Some(action) = wikidot_pipe_table_scored_explicit_list(
                    source,
                    current_table_start,
                    after_table,
                ) else {
                    break;
                };
                match action {
                    WikidotPipeScoredListAction::RejectTableEof => {
                        if !joined_any {
                            parser.update(saved);
                            return Err(parser.make_err(ParseErrorKind::RuleFailed));
                        }
                        break;
                    }
                    WikidotPipeScoredListAction::SwallowWholeListAndLine(end_byte) => {
                        while parser.current().token != Token::InputEnd
                            && parser.current().span.start < end_byte
                        {
                            parser.step()?;
                        }
                        break;
                    }
                    WikidotPipeScoredListAction::SwallowListAndConsumeBibliography {
                        bib_open_start,
                    } => {
                        while parser.current().token != Token::InputEnd
                            && parser.current().span.start < bib_open_start
                        {
                            parser.step()?;
                        }
                        let _ = super::block::RULE_BLOCK.try_consume(parser);
                        break;
                    }
                    WikidotPipeScoredListAction::SwallowPrefixUntil {
                        resume_at,
                        close_start,
                        close_end,
                    } => {
                        let source_len = source.len();
                        while parser.current().token != Token::InputEnd
                            && parser.current().span.start < resume_at
                        {
                            parser.step()?;
                        }
                        crate::parsing::paragraph::set_wikidot_pipe_swallowed_list_close(
                            parser,
                            source_len,
                            close_start,
                            close_end,
                        );
                        break;
                    }
                    WikidotPipeScoredListAction::SwallowLiBlankTail {
                        resume_at,
                        li_close_start,
                        li_close_end,
                        close_start,
                        close_end,
                        ordered,
                    } => {
                        return finish_wikidot_swallow_li_blank_tail(
                            parser,
                            success,
                            resume_at,
                            li_close_start,
                            li_close_end,
                            close_start,
                            close_end,
                            ordered,
                        );
                    }
                    WikidotPipeScoredListAction::EmbedListAndJoinPipeRow {
                        list_open_start,
                        next_pipe_start,
                    } => {
                        let mut sub = parser.clone();
                        while sub.current().token != Token::InputEnd
                            && sub.current().span.start < list_open_start
                        {
                            sub.step()?;
                        }
                        sub.set_in_wikidot_simple_table_cell(true);
                        let list_res = super::block::RULE_BLOCK.try_consume(&mut sub);
                        sub.set_in_wikidot_simple_table_cell(false);
                        if let Ok(list_success) = list_res {
                            while sub.current().token != Token::InputEnd
                                && sub.current().span.start < next_pipe_start
                            {
                                sub.step()?;
                            }
                            if let Ok(next_table_success) =
                                try_consume_inner_with(&mut sub, true)
                            {
                                let (mut table_item, mut errors, _) = success.into();
                                let (list_item, list_errors, _) = list_success.into();
                                let (next_item, next_errors, _) =
                                    next_table_success.into();
                                errors.extend(list_errors);
                                errors.extend(next_errors);
                                if let Elements::Single(Element::Table(ref mut table)) =
                                    table_item
                                    && let Elements::Single(Element::Table(
                                        mut next_table,
                                    )) = next_item
                                    && let Some(last_row) = table.rows.last_mut()
                                    && !next_table.rows.is_empty()
                                {
                                    let list_elements: Vec<Element<'t>> = match list_item
                                    {
                                        Elements::None => Vec::new(),
                                        Elements::Single(el) => vec![el],
                                        Elements::Multiple(els) => els,
                                    };
                                    last_row.cells.push(TableCell {
                                        elements: list_elements,
                                        attributes: AttributeMap::new(),
                                        header: false,
                                        align: None,
                                        column_span: NonZeroU32::new(1).unwrap(),
                                    });
                                    let mut next_rows = next_table.rows.drain(..);
                                    if let Some(first_next_row) = next_rows.next() {
                                        last_row.cells.extend(first_next_row.cells);
                                    }
                                    table.rows.extend(next_rows);
                                    parser.update(&sub);
                                    success = crate::parsing::ParseSuccess::new(
                                        table_item, errors, false,
                                    );
                                    current_table_start = next_pipe_start;
                                    joined_any = true;
                                    continue;
                                }
                                return ok!(false; table_item, errors);
                            }
                        }
                        break;
                    }
                }
            }
            if joined_any {
                let (table_item, errors, _) = success.into();
                return ok!(false; table_item, errors);
            }
        }
        if parser.settings().layout.legacy()
            && let Some(bq_depth) = parser.native_blockquote_depth()
            && parser.accepts_partial() != crate::tree::AcceptsPartial::ListItem
            && let Some((swallow_end, unclosed_levels)) =
                wikidot_blockquote_table_scored_inline_swallow(
                    parser.full_text().inner(),
                    parser.current().span.start,
                    bq_depth,
                )
        {
            while parser.current().token != Token::InputEnd
                && parser.current().span.start < swallow_end
            {
                parser.step()?;
            }
            if unclosed_levels > 0 {
                let (mut table_item, errors, flag) = success.into();
                if let Elements::Single(Element::Table(ref mut table)) = table_item {
                    table.attributes.insert(
                        crate::tree::WIKIDOT_UNCLOSED_BLOCKQUOTE_MARKER,
                        Cow::Owned(unclosed_levels.to_string()),
                    );
                }
                success = crate::parsing::ParseSuccess::new(table_item, errors, flag);
            }
        }
        if parser.settings().layout.legacy()
            && parser.native_blockquote_depth().is_none()
            && parser.accepts_partial() != crate::tree::AcceptsPartial::ListItem
            && parser.current().token != Token::ParagraphBreak
            && let Some(swallow) = wikidot_pipe_table_scored_anchor_swallow(
                parser.full_text().inner(),
                table_start,
                parser.current().span.start,
            )
        {
            let cut_closer_span = match swallow {
                WikidotPipeAnchorSwallow::SkipTo {
                    resume_byte,
                    cut_closer,
                } => {
                    while parser.current().token != Token::InputEnd
                        && parser.current().span.start < resume_byte
                    {
                        parser.step()?;
                    }
                    cut_closer.map(|c| (resume_byte, c))
                }
                WikidotPipeAnchorSwallow::StripBlockquote {
                    bq_start,
                    bq_end,
                    resume_byte,
                    trailing_text,
                } => {
                    let full = parser.full_text().inner();
                    let bq_para =
                        wikidot_build_stripped_bq_paragraph(full, bq_start, bq_end);
                    let trailing_str = trailing_text.and_then(|(s, e)| full.get(s..e));
                    while parser.current().token != Token::InputEnd
                        && parser.current().span.start < resume_byte
                    {
                        parser.step()?;
                    }
                    let (table_item, errors, flag) = success.into();
                    let mut combined = match table_item {
                        Elements::None => Vec::new(),
                        Elements::Single(el) => vec![el],
                        Elements::Multiple(els) => els,
                    };
                    if let Some(para) = bq_para {
                        combined.push(para);
                    }
                    if let Some(txt) = trailing_str {
                        combined.push(Element::Text(Cow::Borrowed(txt)));
                    }
                    success = crate::parsing::ParseSuccess::new(
                        Elements::Multiple(combined),
                        errors,
                        flag,
                    );
                    None
                }
                WikidotPipeAnchorSwallow::RejectTableEof => {
                    if let Some(ref saved) = saved_for_scored_list {
                        parser.update(saved);
                        return Err(parser.make_err(ParseErrorKind::RuleFailed));
                    }
                    None
                }
                WikidotPipeAnchorSwallow::EmbedAnchorsAndJoinPipeRow {
                    anchor_starts,
                    next_pipe_start,
                } => {
                    let mut sub = parser.clone();
                    let mut cell_elements: Vec<Element<'t>> = Vec::new();
                    let mut cell_errors: Vec<ParseError> = Vec::new();
                    let mut all_ok = true;
                    for anchor_start in anchor_starts {
                        while sub.current().token != Token::InputEnd
                            && sub.current().span.start < anchor_start
                        {
                            sub.step()?;
                        }
                        if let Ok(anchor_success) =
                            super::block::RULE_BLOCK.try_consume(&mut sub)
                        {
                            let (anchor_item, anchor_errors, _) = anchor_success.into();
                            cell_errors.extend(anchor_errors);
                            match anchor_item {
                                Elements::None => {}
                                Elements::Single(el) => cell_elements.push(el),
                                Elements::Multiple(mut els) => {
                                    // Inside a joined pipe-table cell, a scored anchor wrapping a
                                    // heading already places the anchor inside the heading; drop
                                    // the redundant empty leading `<a></a>` before `Element::Header`.
                                    if let Some(hdr_idx) = els.iter().position(|e| {
                                        matches!(
                                            e,
                                            Element::Container(c)
                                                if matches!(c.ctype(), ContainerType::Header(_))
                                        )
                                    }) && els[..hdr_idx].iter().all(|e| {
                                        matches!(
                                            e,
                                            Element::LineBreak
                                                | Element::LineBreaks(_)
                                                | Element::Delayed(_)
                                        ) || matches!(e, Element::Text(t) if t.trim().is_empty())
                                            || matches!(
                                                e,
                                                Element::Anchor { elements, .. } if elements.is_empty()
                                            )
                                    }) {
                                        els.drain(..hdr_idx);
                                    }
                                    cell_elements.extend(els);
                                }
                            }
                        } else {
                            all_ok = false;
                            break;
                        }
                    }
                    if all_ok {
                        while sub.current().token != Token::InputEnd
                            && sub.current().span.start < next_pipe_start
                        {
                            sub.step()?;
                        }
                        if let Ok(next_table_success) =
                            try_consume_inner_with(&mut sub, true)
                        {
                            let (mut table_item, mut errors, flag) = success.into();
                            let (next_item, next_errors, _) = next_table_success.into();
                            errors.extend(cell_errors);
                            errors.extend(next_errors);
                            if let Elements::Single(Element::Table(ref mut table)) =
                                table_item
                                && let Elements::Single(Element::Table(mut next_table)) =
                                    next_item
                                && let Some(last_row) = table.rows.last_mut()
                                && !next_table.rows.is_empty()
                            {
                                last_row.cells.push(TableCell {
                                    elements: cell_elements,
                                    attributes: AttributeMap::new(),
                                    header: false,
                                    align: None,
                                    column_span: NonZeroU32::new(1).unwrap(),
                                });
                                let mut next_rows = next_table.rows.drain(..);
                                if let Some(first_next_row) = next_rows.next() {
                                    last_row.cells.extend(first_next_row.cells);
                                }
                                table.rows.extend(next_rows);
                                parser.update(&sub);
                            }
                            success = crate::parsing::ParseSuccess::new(
                                table_item, errors, flag,
                            );
                        }
                    }
                    None
                }
                WikidotPipeAnchorSwallow::SwallowHeadingEmitVoid {
                    void_kind,
                    resume_byte,
                    trailing_text,
                } => {
                    let full = parser.full_text().inner();
                    let trailing_str = trailing_text.and_then(|(s, e)| full.get(s..e));
                    while parser.current().token != Token::InputEnd
                        && parser.current().span.start < resume_byte
                    {
                        parser.step()?;
                    }
                    let (table_item, errors, flag) = success.into();
                    let mut combined = match table_item {
                        Elements::None => Vec::new(),
                        Elements::Single(el) => vec![el],
                        Elements::Multiple(els) => els,
                    };
                    match void_kind {
                        WikidotPipeAnchorVoid::Hr => {
                            combined.push(Element::HorizontalRule)
                        }
                        WikidotPipeAnchorVoid::ClearFloat(cf) => {
                            combined.push(Element::ClearFloat(cf));
                        }
                    }
                    if let Some(txt) = trailing_str {
                        combined.push(Element::Text(Cow::Borrowed(txt)));
                    }
                    success = crate::parsing::ParseSuccess::new(
                        Elements::Multiple(combined),
                        errors,
                        flag,
                    );
                    None
                }
            };
            if let Some((resume_byte, closer_byte)) = cut_closer_span {
                parser.push_wikidot_cut_scope_closer(closer_byte);
                let tail_has_no_blank = parser
                    .full_text()
                    .inner()
                    .get(resume_byte..closer_byte)
                    .is_some_and(|s| !s.contains("\n\n") && !s.contains("\r\n\r\n"));
                if tail_has_no_blank
                    && !matches!(
                        parser.current().token,
                        Token::ParagraphBreak | Token::InputEnd
                    )
                    && let Ok(tail_res) = crate::parsing::collect::collect_consume_before(
                        parser,
                        RULE_TABLE,
                        &[
                            ParseCondition::current(Token::ParagraphBreak),
                            ParseCondition::current(Token::InputEnd),
                        ],
                        &[],
                        None,
                    )
                {
                    let ((tail_elements, _), tail_errors, _) = tail_res.into();
                    if !tail_elements.is_empty() {
                        let (table_item, mut errors, flag) = success.into();
                        let mut combined = match table_item {
                            Elements::None => Vec::new(),
                            Elements::Single(el) => vec![el],
                            Elements::Multiple(els) => els,
                        };
                        combined.extend(tail_elements);
                        errors.extend(tail_errors);
                        success = crate::parsing::ParseSuccess::new(
                            Elements::Multiple(combined),
                            errors,
                            flag,
                        );
                    }
                }
            }
        }
        swallow_wikidot_mid_list_table_tail(parser)?;
        if parser.accepts_partial() == crate::tree::AcceptsPartial::ListItem
            && parser.native_blockquote_depth().is_none()
            && parser.current().token == Token::ParagraphBreak
        {
            parser.step()?;
        }
    }
    if !preserve_break {
        return Ok(success);
    }
    Ok(success.map(|elements| match elements {
        Elements::Single(table @ Element::Table(_)) => {
            Elements::Multiple(vec![Element::LineBreak, table])
        }
        elements => elements,
    }))
}

fn try_consume_inner<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    try_consume_inner_with(parser, false)
}

fn try_consume_inner_with<'r, 't>(
    parser: &mut Parser<'r, 't>,
    ignore_explicit_list_follow: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    if parser.settings().layout.legacy()
        && (parser.in_wikidot_scored_span_body()
            || parser
                .wikidot_scored_div_first_line_suppresses_at(parser.current().span.start))
    {
        let literal = parser.current().slice;
        parser.step()?;
        return ok!(text!(literal));
    }

    if parser.wikidot_footnote_zone_blocks(parser.current().span.start) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.settings().layout.legacy()
        && ((!ignore_explicit_list_follow
            && parser.wikidot_line_follows_explicit_list(parser.current().span.start))
            || wikidot_simple_table_markers_literal_on_line_after_explicit_li(
                parser,
                parser.current().span.start,
            ))
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.settings().layout.legacy()
        && parser.current().token == Token::TableColumn
        && parser.current().slice == "||"
    {
        let pipe = parser.current().span.start;
        if let Some(plan) = legacy_unclosed_row(parser.full_text().inner(), pipe) {
            return finish_discarded_unclosed_row(parser, plan);
        }
        if let Some(success) = try_glued_source_list_row(parser, pipe)? {
            return Ok(success);
        }
    }

    let mut rows = Vec::new();
    let mut errors = Vec::new();
    let mut paragraph_break = false;
    let mut pending_inline_closers = 0u16;
    let mut pending_inline_scopes = PendingInlineScopes::default();
    parser.clear_wikidot_table_cut_boundary();

    loop {
        if !rows.is_empty() && parser.native_blockquote_depth().is_some() {
            if parser.in_quote_body() {
                let mut probe = parser.clone();
                if matches!(
                    probe.prepare_quote_body_line()?,
                    crate::parsing::parser::QuoteBodyLineStatus::Prepared
                ) && is_table_column_token(probe.current().token)
                {
                    parser.update(&probe);
                } else {
                    return finish_simple_table(rows, errors);
                }
            } else {
                return finish_simple_table(rows, errors);
            }
        }
        let mut cells = Vec::new();
        let mut saw_open = false;

        'row: loop {
            let mut elements = Vec::new();
            let mut span_open_heads: Vec<usize> = Vec::new();
            let mut size_open_heads: Vec<usize> = Vec::new();
            let mut anchor_open_heads: Vec<usize> = Vec::new();
            let mut early_closed_spans = 0usize;
            let mut early_closed_sizes = 0usize;
            let mut early_closed_anchors = 0usize;
            let cell_start = match parse_cell_start(parser)? {
                Some(cell_start) => cell_start,
                None => return finish_table_or_fail(parser, rows, errors),
            };
            if let Some(prefix) = cell_start.literal_prefix {
                elements.push(text!(prefix));
            }

            'cell: loop {
                if parser.settings().layout.legacy()
                    && parser.current().token == Token::TripleDash
                    && pending_inline_closers
                        & Parser::wikidot_simple_table_closer_bit(Token::DoubleDash)
                        != 0
                {
                    let (spans, sizes, anchors) =
                        close_wikidot_inline_scopes(&mut elements);
                    early_closed_spans += spans;
                    early_closed_sizes += sizes;
                    early_closed_anchors += anchors;
                    let run_len = parser.current().slice.len();
                    if run_len > 2 {
                        elements.push(Element::Text(Cow::Owned("-".repeat(run_len - 2))));
                    }
                    parser.step()?;
                    pending_inline_closers &=
                        !Parser::wikidot_simple_table_closer_bit(Token::DoubleDash);
                    continue;
                }

                if parser.settings().layout.legacy()
                    && parser.current().token == Token::Other
                    && parser.current().slice.len() >= 3
                    && parser.current().slice.bytes().all(|byte| byte == b',')
                    && pending_inline_closers
                        & Parser::wikidot_simple_table_closer_bit(Token::Subscript)
                        != 0
                {
                    let (spans, sizes, anchors) =
                        close_wikidot_inline_scopes(&mut elements);
                    early_closed_spans += spans;
                    early_closed_sizes += sizes;
                    early_closed_anchors += anchors;
                    let run_len = parser.current().slice.len();
                    elements.push(Element::Text(Cow::Owned(",".repeat(run_len - 2))));
                    parser.step()?;
                    pending_inline_closers &=
                        !Parser::wikidot_simple_table_closer_bit(Token::Subscript);
                    continue;
                }

                let current_closer =
                    Parser::wikidot_simple_table_closer_bit(parser.current().token);
                if pending_inline_closers & current_closer != 0 {
                    if parser.settings().layout.legacy()
                        && parser.current().token == Token::Subscript
                        && elements.is_empty()
                        && pending_inline_scopes.edge_lead
                    {
                        elements.push(Element::Text(Cow::Borrowed(",,")));
                        parser.step()?;
                        continue;
                    }
                    let (spans, sizes, anchors) =
                        close_wikidot_inline_scopes(&mut elements);
                    early_closed_spans += spans;
                    early_closed_sizes += sizes;
                    early_closed_anchors += anchors;
                    parser.step()?;
                    pending_inline_closers &= !current_closer;
                    continue;
                }

                let mut swallowed_split = false;
                for delimiter in [SplitDelimiter::Bold, SplitDelimiter::Italics] {
                    let bit = Parser::wikidot_simple_table_split_closer_bit(delimiter);
                    if pending_inline_closers & bit == 0
                        || !delimiter.is_half(parser.current())
                    {
                        continue;
                    }
                    let Some(split_match) = split_delimiter_end(
                        TokenWindow::at(parser),
                        SegmentCtx::from_parser(parser),
                        delimiter,
                    ) else {
                        continue;
                    };
                    let (spans, sizes, anchors) =
                        close_wikidot_inline_scopes(&mut elements);
                    early_closed_spans += spans;
                    early_closed_sizes += sizes;
                    early_closed_anchors += anchors;
                    while parser.current().span.start < split_match.consume_end
                        && parser.current().token != Token::InputEnd
                    {
                        parser.step()?;
                    }
                    if let Some(leftover) = &split_match.leftover {
                        let text = &parser.full_text().inner()[leftover.clone()];
                        if !text.is_empty() {
                            elements.push(text!(text));
                        }
                    }
                    pending_inline_closers &= !bit;
                    swallowed_split = true;
                    break;
                }
                if swallowed_split {
                    continue;
                }

                if !parser.discarding_hidden_body() && parser.at_body_end_boundary() {
                    rollback_discarded_cell_scopes(
                        parser,
                        &elements,
                        &mut span_open_heads,
                        &mut size_open_heads,
                        &mut anchor_open_heads,
                    );
                    if cells.is_empty() {
                        elements.clear();
                        push_cell(
                            &mut cells,
                            &mut elements,
                            TableCellStart {
                                align: None,
                                header: false,
                                column_span: NonZeroU32::new(1).unwrap(),
                                literal_prefix: None,
                            },
                            &mut pending_inline_scopes,
                        );
                    }
                    push_row(&mut rows, &mut cells);
                    swallow_wikidot_mid_list_table_tail(parser)?;
                    return finish_simple_table(rows, errors);
                }

                match parser.next_two_tokens() {
                    (current, Some(next)) if is_table_column_token(current) => {
                        let (r, c, e) = (&mut rows, &mut cells, &mut elements);
                        let p = std::convert::identity(&mut *parser);
                        let mut state =
                            CellState::new(r, c, e, &mut pending_inline_scopes);
                        let boundary = cell_boundary(p, &mut state, cell_start, next)?;
                        let (finish_row, finish_cell) = match boundary {
                            CellBoundary::FinishTable => {
                                swallow_wikidot_mid_list_table_tail(parser)?;
                                return finish_simple_table(rows, errors);
                            }
                            CellBoundary::FinishRow => (true, false),
                            CellBoundary::ContinueCell => (false, true),
                        };
                        match (finish_row, finish_cell) {
                            (true, _) => break 'row std::convert::identity(()),
                            (_, true) => break 'cell std::convert::identity(()),
                            _ => unreachable!("cell boundary must finish row or cell"),
                        }
                    }

                    (Token::Whitespace, Some(Token::Underscore))
                        if (!elements.is_empty() || !cells.is_empty())
                            && parser.settings().layout.legacy()
                            && wikidot_underscore_break_follows(parser)
                            && wikidot_underscore_break_releases_row(parser) =>
                    {
                        rollback_discarded_cell_scopes(
                            parser,
                            &elements,
                            &mut span_open_heads,
                            &mut size_open_heads,
                            &mut anchor_open_heads,
                        );
                        elements.clear();
                        if cells.is_empty() {
                            let empty_cell_start = TableCellStart {
                                align: None,
                                header: false,
                                column_span: NonZeroU32::new(1).unwrap(),
                                literal_prefix: None,
                            };
                            push_cell(
                                &mut cells,
                                &mut elements,
                                empty_cell_start,
                                &mut pending_inline_scopes,
                            );
                        }
                        push_row(&mut rows, &mut cells);
                        parser.step_n(3)?;
                        return finish_simple_table(rows, errors);
                    }

                    (Token::Whitespace, Some(Token::Underscore))
                        if elements.is_empty()
                            && !cells.is_empty()
                            && parser.settings().layout.legacy()
                            && wikidot_underscore_break_follows(parser)
                            && let Some(block_kind) =
                                wikidot_underscore_break_swallowed_block(parser) =>
                    {
                        push_row(&mut rows, &mut cells);
                        parser.step_n(3)?;
                        match block_kind {
                            WikidotUnderscoreSwallowedBlock::Collapsible => {
                                let mut probe = parser.clone();
                                if let Ok(consumed) = consume(&mut probe) {
                                    let mut dummy_pb = false;
                                    let items =
                                        consumed.chain(&mut errors, &mut dummy_pb);
                                    if let Ok(body) =
                                        simple_table_row_block_interior(items)
                                    {
                                        parser.update(&probe);
                                        return finish_simple_table_then(
                                            rows, body, errors,
                                        );
                                    }
                                }
                                while !matches!(
                                    parser.current().token,
                                    Token::LineBreak
                                        | Token::ParagraphBreak
                                        | Token::InputEnd
                                ) {
                                    parser.step()?;
                                }
                                if parser.current().token == Token::LineBreak {
                                    parser.step()?;
                                }
                                return finish_simple_table(rows, errors);
                            }
                            WikidotUnderscoreSwallowedBlock::TabView => {
                                while !matches!(
                                    parser.current().token,
                                    Token::LineBreak
                                        | Token::ParagraphBreak
                                        | Token::InputEnd
                                ) {
                                    parser.step()?;
                                }
                                if parser.current().token == Token::LineBreak {
                                    parser.step()?;
                                }
                                return finish_simple_table(rows, errors);
                            }
                        }
                    }

                    (Token::Whitespace, Some(Token::Underscore))
                        if elements.is_empty()
                            && !cells.is_empty()
                            && parser.settings().layout.legacy()
                            && wikidot_underscore_break_joins_row(parser) =>
                    {
                        parser.step_n(3)?;
                        if is_table_column_token(parser.current().token) {
                            break 'row std::convert::identity(());
                        }
                        push_row(&mut rows, &mut cells);
                        return finish_simple_table(rows, errors);
                    }

                    (Token::Whitespace, Some(next))
                        if elements.is_empty()
                            && !wikidot_underscore_break_follows(parser) =>
                    {
                        let has_marker_space =
                            cell_start.header || cell_start.align.is_some();
                        let extra_lead_space =
                            !has_marker_space || parser.current().slice.len() > 1;
                        if extra_lead_space
                            && (matches!(next, Token::DoubleDash | Token::Subscript)
                                || (parser.settings().layout.legacy()
                                    && matches!(
                                        next,
                                        Token::Bold
                                            | Token::Italics
                                            | Token::Underline
                                            | Token::Superscript
                                    )))
                        {
                            pending_inline_scopes.edge_lead = true;
                        }
                        parser.step()?;
                    }

                    (Token::Whitespace, _)
                        if elements.is_empty()
                            && !wikidot_underscore_break_follows(parser) =>
                    {
                        parser.step()?;
                    }

                    (Token::Whitespace, Some(next)) if is_table_column_token(next) => {
                        if parser.settings().layout.legacy() {
                            guard_wikidot_cell_trailing_inline_delimiter(&mut elements);
                        }
                        parser.step()?;
                    }

                    (Token::LineBreak | Token::ParagraphBreak, _)
                        if elements.is_empty()
                            && parser.settings().layout.legacy()
                            && !cells.is_empty() =>
                    {
                        if parser.current().token == Token::LineBreak
                            && parser
                                .look_ahead(0)
                                .is_some_and(|token| is_table_column_token(token.token))
                        {
                            parser.step()?;
                            break 'row;
                        }
                        push_row(&mut rows, &mut cells);
                        return finish_simple_table(rows, errors);
                    }

                    (Token::LineBreak, _) if elements.is_empty() => {
                        push_line_end_cell(
                            &mut cells,
                            &mut elements,
                            cell_start,
                            parser.settings().layout.legacy(),
                            &mut pending_inline_scopes,
                        );
                        parser.step()?;
                        break 'row;
                    }

                    (Token::ParagraphBreak, _) if elements.is_empty() => {
                        push_line_end_cell(
                            &mut cells,
                            &mut elements,
                            cell_start,
                            parser.settings().layout.legacy(),
                            &mut pending_inline_scopes,
                        );
                        push_row(&mut rows, &mut cells);
                        parser.step()?;
                        return finish_simple_table(rows, errors);
                    }

                    (Token::InputEnd, _) if elements.is_empty() => {
                        if parser.settings().layout.legacy() && !cells.is_empty() {
                            push_row(&mut rows, &mut cells);
                            return finish_simple_table(rows, errors);
                        }
                        push_line_end_cell(
                            &mut cells,
                            &mut elements,
                            cell_start,
                            parser.settings().layout.legacy(),
                            &mut pending_inline_scopes,
                        );
                        push_row(&mut rows, &mut cells);
                        return finish_simple_table(rows, errors);
                    }

                    (Token::LineBreak | Token::ParagraphBreak | Token::InputEnd, _)
                        if cells.is_empty() =>
                    {
                        if parser.current().token == Token::LineBreak
                            && parser
                                .look_ahead(0)
                                .is_some_and(|token| is_table_column_token(token.token))
                        {
                            if saw_open {
                                parser.set_wikidot_table_cut_boundary();
                                rollback_discarded_cell_scopes(
                                    parser,
                                    &elements,
                                    &mut span_open_heads,
                                    &mut size_open_heads,
                                    &mut anchor_open_heads,
                                );
                                elements.clear();
                                let empty_cell_start = TableCellStart {
                                    align: None,
                                    header: false,
                                    column_span: NonZeroU32::new(1).unwrap(),
                                    literal_prefix: None,
                                };
                                push_cell(
                                    &mut cells,
                                    &mut elements,
                                    empty_cell_start,
                                    &mut pending_inline_scopes,
                                );
                                push_row(&mut rows, &mut cells);
                                return finish_simple_table(rows, errors);
                            }
                            rollback_discarded_cell_scopes(
                                parser,
                                &elements,
                                &mut span_open_heads,
                                &mut size_open_heads,
                                &mut anchor_open_heads,
                            );
                            elements.clear();
                            let empty_cell_start = TableCellStart {
                                align: None,
                                header: false,
                                column_span: NonZeroU32::new(1).unwrap(),
                                literal_prefix: None,
                            };
                            push_cell(
                                &mut cells,
                                &mut elements,
                                empty_cell_start,
                                &mut pending_inline_scopes,
                            );
                            parser.step()?;
                            break 'row;
                        }
                        if saw_open {
                            parser.set_wikidot_table_cut_boundary();
                        }
                        rollback_discarded_cell_scopes(
                            parser,
                            &elements,
                            &mut span_open_heads,
                            &mut size_open_heads,
                            &mut anchor_open_heads,
                        );
                        elements.clear();
                        let empty_cell_start = TableCellStart {
                            align: None,
                            header: false,
                            column_span: NonZeroU32::new(1).unwrap(),
                            literal_prefix: None,
                        };
                        push_cell(
                            &mut cells,
                            &mut elements,
                            empty_cell_start,
                            &mut pending_inline_scopes,
                        );
                        push_row(&mut rows, &mut cells);
                        return finish_simple_table(rows, errors);
                    }

                    (Token::LineBreak | Token::ParagraphBreak | Token::InputEnd, _) => {
                        if !cells.is_empty() {
                            if parser.current().token == Token::LineBreak
                                && parser.look_ahead(0).is_some_and(|token| {
                                    is_table_column_token(token.token)
                                })
                            {
                                if saw_open {
                                    parser.set_wikidot_table_cut_boundary();
                                    push_row(&mut rows, &mut cells);
                                    return finish_simple_table(rows, errors);
                                }
                                parser.step()?;
                                break 'row;
                            }
                            if saw_open {
                                parser.set_wikidot_table_cut_boundary();
                            }
                            rollback_discarded_cell_scopes(
                                parser,
                                &elements,
                                &mut span_open_heads,
                                &mut size_open_heads,
                                &mut anchor_open_heads,
                            );
                            push_row(&mut rows, &mut cells);
                            return finish_simple_table(rows, errors);
                        }
                        return finish_table_or_fail(parser, rows, errors);
                    }

                    _ => {
                        let wikidot = parser.settings().layout.legacy();
                        if wikidot
                            && parser.current().token == Token::LeftBlockEnd
                            && wikidot_table_closer_cuts(parser)
                        {
                            rollback_discarded_cell_scopes(
                                parser,
                                &elements,
                                &mut span_open_heads,
                                &mut size_open_heads,
                                &mut anchor_open_heads,
                            );
                            if cells.is_empty() {
                                elements.clear();
                                let empty_cell_start = TableCellStart {
                                    align: None,
                                    header: false,
                                    column_span: NonZeroU32::new(1).unwrap(),
                                    literal_prefix: None,
                                };
                                push_cell(
                                    &mut cells,
                                    &mut elements,
                                    empty_cell_start,
                                    &mut pending_inline_scopes,
                                );
                            }
                            push_row(&mut rows, &mut cells);
                            parser.set_wikidot_table_cut_boundary();
                            return finish_simple_table(rows, errors);
                        }
                        if wikidot
                            && parser.current().token == Token::LeftBlock
                            && wikidot_table_head_abandons(parser)
                        {
                            let head_byte = parser.current().span.start;
                            parser.set_in_wikidot_simple_table_cell(true);
                            let consumed = consume(parser);
                            parser.set_in_wikidot_simple_table_cell(false);
                            let abandoned =
                                consumed?.chain(&mut errors, &mut paragraph_break);
                            let (abandoned_spans, abandoned_sizes, abandoned_anchors) =
                                count_inline_scope_opens(&abandoned);
                            let mut abandoned_span_heads = if abandoned_spans > 0 {
                                vec![head_byte]
                            } else {
                                Vec::new()
                            };
                            let mut abandoned_size_heads = if abandoned_sizes > 0 {
                                vec![head_byte]
                            } else {
                                Vec::new()
                            };
                            let mut abandoned_anchor_heads = if abandoned_anchors > 0 {
                                vec![head_byte]
                            } else {
                                Vec::new()
                            };
                            let abandoned_items: Vec<Element> = match abandoned {
                                Elements::None => Vec::new(),
                                Elements::Single(element) => vec![element],
                                Elements::Multiple(items) => items,
                            };
                            rollback_discarded_cell_scopes(
                                parser,
                                &abandoned_items,
                                &mut abandoned_span_heads,
                                &mut abandoned_size_heads,
                                &mut abandoned_anchor_heads,
                            );
                            rollback_discarded_cell_scopes(
                                parser,
                                &elements,
                                &mut span_open_heads,
                                &mut size_open_heads,
                                &mut anchor_open_heads,
                            );
                            elements.clear();
                            if cells.is_empty() {
                                let empty_cell_start = TableCellStart {
                                    align: None,
                                    header: false,
                                    column_span: NonZeroU32::new(1).unwrap(),
                                    literal_prefix: None,
                                };
                                push_cell(
                                    &mut cells,
                                    &mut elements,
                                    empty_cell_start,
                                    &mut pending_inline_scopes,
                                );
                            }
                            push_row(&mut rows, &mut cells);
                            parser.set_wikidot_table_cut_boundary();
                            return finish_simple_table(rows, errors);
                        }
                        let comment = parser.current().token == Token::LeftComment;
                        let row_block_byte = parser.current().span.start;
                        let consumed = if table_block_head_crosses_line(parser) {
                            let literal = parser.current().slice;
                            parser.step()?;
                            ok!(text!(literal))
                        } else {
                            if wikidot {
                                parser.set_in_wikidot_simple_table_cell(true);
                            }
                            let consumed = consume(parser);
                            if wikidot {
                                parser.set_in_wikidot_simple_table_cell(false);
                            }
                            consumed
                        };
                        let consumed = consumed?;
                        if wikidot {
                            pending_inline_closers |=
                                parser.take_wikidot_simple_table_crossed_closers();
                        }
                        let new_items = consumed.chain(&mut errors, &mut paragraph_break);
                        let end_byte = parser.current().span.start;
                        let new_items = if wikidot
                            && block_opens_on_simple_row(
                                parser.full_text().inner(),
                                row_block_byte,
                                end_byte,
                            ) {
                            let row_cut = simple_row_block_cut(&new_items);
                            match simple_table_row_block_interior(new_items) {
                                Ok(mut interior) => {
                                    parser.set_wikidot_render_interior_row_cut(row_cut);
                                    if !parser.in_wikidot_span_body() {
                                        let suffix_at = parser.current().span.start;
                                        let suffix = take_simple_row_line_suffix(parser)?;
                                        let suffix_empty = suffix.is_empty();
                                        if parser.in_wikidot_advanced_table_cell_body()
                                            && !suffix.is_empty()
                                            && parser.wikidot_flat_ancestor_wraps_table(
                                                suffix_at,
                                            )
                                        {
                                            interior.push(Element::Partial(
                                                PartialElement::WikidotFoster(suffix),
                                            ));
                                        } else {
                                            if !suffix_empty {
                                                let mut suffix = suffix;
                                                let glued = suffix
                                                    .iter()
                                                    .position(|element| {
                                                        !matches!(
                                                            element,
                                                            Element::Text(
                                                                prefix
                                                            ) if prefix
                                                                .trim_matches([
                                                                    ' ',
                                                                    '\t',
                                                                ])
                                                                .is_empty()
                                                        )
                                                    })
                                                    .unwrap_or(suffix.len());
                                                interior.extend(suffix.drain(glued..));
                                            }
                                            if interior.iter().any(element_is_row_suffix)
                                            {
                                                parser
                                                    .set_wikidot_row_suffix_at(suffix_at);
                                                parser
                                                    .set_wikidot_row_suffix_cut(row_cut);
                                            } else if row_cut == RowSuffixCut::Collapsible
                                                && suffix_empty
                                            {
                                                interior.push(Element::Partial(
                                                    PartialElement::WikidotFoster(
                                                        Vec::new(),
                                                    ),
                                                ));
                                            }
                                        }
                                    }
                                    rollback_discarded_cell_scopes(
                                        parser,
                                        &elements,
                                        &mut span_open_heads,
                                        &mut size_open_heads,
                                        &mut anchor_open_heads,
                                    );
                                    elements.clear();
                                    let mut hoist_cell = cell_start;
                                    hoist_cell.column_span = NonZeroU32::new(1).unwrap();
                                    push_cell(
                                        &mut cells,
                                        &mut elements,
                                        hoist_cell,
                                        &mut pending_inline_scopes,
                                    );
                                    push_row(&mut rows, &mut cells);
                                    parser.set_wikidot_table_cut_boundary();
                                    return finish_simple_table_then(
                                        rows, interior, errors,
                                    );
                                }
                                Err(items) => *items,
                            }
                        } else {
                            new_items
                        };
                        if wikidot && !saw_open && cell_holds_flat_open(&new_items) {
                            saw_open = true;
                            // L8.5: a cross-line pipe-head pair renders its
                            // interior as normal siblings. Finish the prefix
                            // row now (the parser sits right after the head)
                            // so the head-line suffix and body parse outside
                            // the table. Same-line pairs keep legacy flow.
                            if let Some(head_byte) = flat_open_head_byte(&new_items)
                                && let Some(pair) =
                                    parser.wikidot_block_pair_at_head_byte(head_byte)
                                && pair.head_byte < pair.closer_byte
                                && parser.full_text().inner()
                                    [pair.head_byte..pair.closer_byte]
                                    .contains('\n')
                            {
                                if cells.is_empty() {
                                    rollback_discarded_cell_scopes(
                                        parser,
                                        &elements,
                                        &mut span_open_heads,
                                        &mut size_open_heads,
                                        &mut anchor_open_heads,
                                    );
                                    elements.clear();
                                    let empty_cell_start = TableCellStart {
                                        align: None,
                                        header: false,
                                        column_span: NonZeroU32::new(1).unwrap(),
                                        literal_prefix: None,
                                    };
                                    push_cell(
                                        &mut cells,
                                        &mut elements,
                                        empty_cell_start,
                                        &mut pending_inline_scopes,
                                    );
                                }
                                push_row(&mut rows, &mut cells);
                                if cell_holds_scored_div_flat_open(&new_items) {
                                    while parser.current().span.start < pair.closer_byte
                                        && !matches!(
                                            parser.current().token,
                                            Token::LineBreak
                                                | Token::ParagraphBreak
                                                | Token::InputEnd
                                        )
                                    {
                                        parser.step()?;
                                    }
                                }
                                if parser.current().token == Token::LineBreak {
                                    parser.step()?;
                                }
                                parser.set_wikidot_table_cut_boundary();
                                // A div opened on this row line ends the
                                // enclosing div's gather at the row block's
                                // closer; live then silently consumes the next
                                // excess bare `[[/div]]` rather than
                                // literalising it.
                                if pair.kind == WikidotBlockKind::Div
                                    && parser.in_wikidot_div_body()
                                    && !parser.discarding_hidden_body()
                                {
                                    parser.set_wikidot_row_absorb_div_close(true);
                                }
                                return finish_simple_table(rows, errors);
                            }
                        }

                        if comment
                            && comment_left_nothing(&new_items)
                            && matches!(
                                parser.current().token,
                                Token::Whitespace
                                    | Token::TableColumn
                                    | Token::TableColumnTitle
                                    | Token::TableColumnCenter
                                    | Token::TableColumnRight
                                    | Token::LineBreak
                                    | Token::ParagraphBreak
                                    | Token::InputEnd
                            )
                        {
                            crate::parsing::inline_scope::trim_one_trailing_text_space(
                                &mut elements,
                            );
                        }

                        if wikidot {
                            let (span_opens, size_opens, anchor_opens) =
                                count_inline_scope_opens(&new_items);
                            for _ in 0..span_opens {
                                span_open_heads.push(row_block_byte);
                            }
                            for _ in 0..size_opens {
                                size_open_heads.push(row_block_byte);
                            }
                            for _ in 0..anchor_opens {
                                anchor_open_heads.push(row_block_byte);
                            }
                        }
                        let elements_before = elements.len();
                        append_cell_elements(&mut elements, new_items);
                        swallow_early_closed_scopes(
                            &mut elements,
                            elements_before,
                            &mut early_closed_spans,
                            &mut early_closed_sizes,
                            &mut early_closed_anchors,
                        );
                    }
                }
            }

            push_cell(
                &mut cells,
                &mut elements,
                cell_start,
                &mut pending_inline_scopes,
            );
        }

        push_row(&mut rows, &mut cells);
    }
}

pub(crate) fn wikidot_spill_closer_drops_post_list_break(
    parser: &Parser<'_, '_>,
) -> bool {
    if !parser.settings().layout.legacy() || parser.discarding_hidden_body() {
        return false;
    }
    let source = parser.full_text().inner();
    let source_len = source.len();
    let current_start = parser.current().span.start;
    let cursor = parser.shared.store.cursor.borrow();
    if let Some((saved_len, _, close_end, remaining_enclosing)) =
        cursor.wikidot_mid_list_swallow.get()
        && saved_len == source_len
        && remaining_enclosing == 0
        && current_start >= close_end
        && source[close_end..current_start]
            .bytes()
            .all(|b| b == b' ' || b == b'\t' || b == b'\r')
    {
        cursor.wikidot_mid_list_swallow.set(None);
        return true;
    }
    drop(cursor);
    if parser.current().token != Token::LineBreak {
        return false;
    }
    let Some(next) = parser.look_ahead(0) else {
        return false;
    };
    if next.token != Token::LeftBlockEnd {
        return false;
    }
    let Some(pair) = parser.wikidot_block_pair_at_closer_byte(next.span.start) else {
        return false;
    };
    if !parser.wikidot_head_on_table_row_line(pair.head_byte) {
        return false;
    }
    let source = parser.full_text().inner();
    let line_end = source[next.span.end..]
        .find('\n')
        .map_or(source.len(), |offset| next.span.end + offset);
    if !source[next.span.end..line_end]
        .trim_matches([' ', '\t', '\r'])
        .is_empty()
    {
        return true;
    }
    if line_end >= source.len() {
        return true;
    }
    let after = line_end + 1;
    let after_end = source[after..]
        .find('\n')
        .map_or(source.len(), |offset| after + offset);
    !source[after..after_end]
        .trim_start_matches([' ', '\t', '\r'])
        .starts_with("||")
}

fn wikidot_table_closer_cuts(parser: &Parser<'_, '_>) -> bool {
    let byte = parser.current().span.start;
    let Some(pair) = parser.wikidot_block_pair_at_closer_byte(byte) else {
        return false;
    };
    if !pair.kind.emits_flat() {
        return false;
    }
    parser.wikidot_head_on_table_row_line(pair.head_byte)
}

fn wikidot_table_head_abandons(parser: &Parser<'_, '_>) -> bool {
    let byte = parser.current().span.start;
    let Some(pair) = parser.wikidot_block_pair_at_head_byte(byte) else {
        return false;
    };
    if !pair.kind.emits_flat() {
        return false;
    }
    let mut depth = 1u32;
    let mut index = 0usize;
    loop {
        let Some(token) = parser.look_ahead(index) else {
            return false;
        };
        index += 1;
        match token.token {
            Token::LeftBlock | Token::LeftBlockEnd => depth += 1,
            Token::RightBlock => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    break;
                }
            }
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => return false,
            _ => {}
        }
    }
    loop {
        let Some(token) = parser.look_ahead(index) else {
            return false;
        };
        index += 1;
        match token.token {
            Token::TableColumn
            | Token::TableColumnTitle
            | Token::TableColumnCenter
            | Token::TableColumnRight => return true,
            Token::LeftBlockEnd => {
                if parser
                    .wikidot_block_pair_at_closer_byte(token.span.start)
                    .is_some()
                {
                    return true;
                }
            }
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => return false,
            _ => {}
        }
    }
}

fn flat_open_head_byte(elements: &Elements<'_>) -> Option<usize> {
    let head = |element: &Element| match element {
        Element::Partial(PartialElement::WikidotBlockOpen(shell)) => {
            Some(shell.head_byte())
        }
        _ => None,
    };
    match elements {
        Elements::None => None,
        Elements::Single(element) => head(element),
        Elements::Multiple(items) => items.iter().find_map(head),
    }
}

fn cell_holds_flat_open(elements: &Elements<'_>) -> bool {
    let holds = |element: &Element| {
        matches!(
            element,
            Element::Partial(PartialElement::WikidotBlockOpen(_))
        )
    };
    match elements {
        Elements::None => false,
        Elements::Single(element) => holds(element),
        Elements::Multiple(items) => items.iter().any(holds),
    }
}

fn cell_holds_scored_div_flat_open(elements: &Elements<'_>) -> bool {
    let holds = |element: &Element| {
        matches!(
            element,
            Element::Partial(PartialElement::WikidotBlockOpen(WikidotBlockShell::Div {
                scored: true,
                ..
            }))
        )
    };
    match elements {
        Elements::None => false,
        Elements::Single(element) => holds(element),
        Elements::Multiple(items) => items.iter().any(holds),
    }
}

fn comment_left_nothing(elements: &Elements<'_>) -> bool {
    match elements {
        Elements::None => true,
        Elements::Single(Element::Delayed(delayed)) => delayed.is_empty_suppression(),
        _ => false,
    }
}

/// Decide whether a `||=` / `||~` / `||>` marker applies.
///
/// Live Wikidot only treats the marker as an alignment or header marker when
/// a space or tab follows it. At the end of a line (or input) the marker is
/// dead and the cell is plain and empty; glued to other text the marker
/// character itself is literal text and the cell is plain. Returns `None`
/// when a space follows (existing handling applies), `Some(None)` for the
/// dead end-of-line marker, and `Some(Some(marker))` for the glued marker.
fn wikidot_cell_marker_without_space<'t>(
    parser: &Parser<'_, 't>,
    marker: &'t str,
) -> Option<Option<&'t str>> {
    if matches!(parser.current().token, Token::Whitespace) {
        let mut lookahead = parser.clone();
        while lookahead.current().token == Token::Whitespace {
            if lookahead.step().is_err() {
                break;
            }
        }
        if matches!(
            lookahead.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        ) {
            return Some(None);
        }
        return None;
    }
    if matches!(
        parser.current().token,
        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
    ) {
        return Some(None);
    }
    Some(Some(marker))
}

fn wikidot_underscore_break_joins_row(parser: &Parser<'_, '_>) -> bool {
    parser
        .look_ahead(1)
        .is_some_and(|token| token.token == Token::ParagraphBreak)
}

fn wikidot_underscore_break_follows(parser: &Parser<'_, '_>) -> bool {
    parser.settings().layout.legacy()
        && parser
            .look_ahead(0)
            .is_some_and(|token| token.token == Token::Underscore)
        && parser
            .look_ahead(1)
            .is_some_and(|token| token.token == Token::LineBreak)
}

/// Decide whether the line after an underscore break starts a block that
/// live Wikidot releases from an unterminated simple-table row.
///
/// A quote qualifies unless it stays at the active native-blockquote depth
/// without starting a real heading. A heading only qualifies when the plus
/// signs are followed by whitespace or the line ends; plus-led plain text
/// such as `+13 more` is ordinary cell content that the continuation joins
/// into the cell instead.
enum WikidotUnderscoreSwallowedBlock {
    Collapsible,
    TabView,
}

fn wikidot_underscore_break_swallowed_block<'r, 't>(
    parser: &Parser<'r, 't>,
) -> Option<WikidotUnderscoreSwallowedBlock>
where
    'r: 't,
{
    let next_line = parser.look_ahead(2)?;
    if next_line.token != Token::LeftBlock {
        return None;
    }
    let mut probe = parser.clone();
    probe.step_n(3).ok()?;
    let head = probe.get_block_name(false).ok()?;
    if head.name.eq_ignore_ascii_case("collapsible") {
        Some(WikidotUnderscoreSwallowedBlock::Collapsible)
    } else if head.name.eq_ignore_ascii_case("tabview") {
        Some(WikidotUnderscoreSwallowedBlock::TabView)
    } else {
        None
    }
}

fn wikidot_underscore_break_releases_row<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    let Some(next_line) = parser.look_ahead(2) else {
        return false;
    };
    match next_line.token {
        Token::Heading => wikidot_heading_starts_at(parser, 2),
        Token::Quote => match parser.native_blockquote_depth() {
            Some(active_depth) if next_line.slice.len() == active_depth => {
                let mut offset = 3;
                if parser
                    .look_ahead(offset)
                    .is_some_and(|token| token.token == Token::Whitespace)
                {
                    offset += 1;
                }
                wikidot_heading_starts_at(parser, offset)
            }
            _ => true,
        },
        Token::TripleDash => {
            next_line.slice.len() >= 4
                && parser.look_ahead(3).is_some_and(|token| {
                    matches!(
                        token.token,
                        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                    )
                })
        }
        Token::ClearFloatLeft | Token::ClearFloatRight | Token::ClearFloatBoth => {
            parser.look_ahead(3).is_some_and(|token| {
                matches!(
                    token.token,
                    Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                )
            })
        }
        Token::LeftBlock => {
            let mut probe = parser.clone();
            probe.step_n(3).is_ok()
                && probe.get_block_name(false).is_ok_and(|head| {
                    head.name.eq_ignore_ascii_case("code")
                        || head.name.eq_ignore_ascii_case("math")
                        || head.name.eq_ignore_ascii_case("html")
                        || head.name.eq_ignore_ascii_case("embed")
                        || head.name.eq_ignore_ascii_case("iframe")
                        || head.name.eq_ignore_ascii_case("toc")
                        || head.name.eq_ignore_ascii_case("f<toc")
                        || head.name.eq_ignore_ascii_case("f>toc")
                        || head.name.eq_ignore_ascii_case("bibliography")
                })
        }
        _ => false,
    }
}

fn wikidot_heading_starts_at(parser: &Parser<'_, '_>, offset: usize) -> bool {
    parser
        .look_ahead(offset)
        .is_some_and(|token| token.token == Token::Heading)
        && parser.look_ahead(offset + 1).is_some_and(|token| {
            matches!(
                token.token,
                Token::Whitespace
                    | Token::LineBreak
                    | Token::ParagraphBreak
                    | Token::InputEnd
            )
        })
}

fn parse_cell_start<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<Option<TableCellStart<'t>>, ParseError> {
    let mut span = 0;
    let mut literal_prefix = None;

    macro_rules! increase_span {
        () => {{
            span += 1;
            parser.step()?;
        }};
    }

    let (align, header) = loop {
        match parser.current().token {
            Token::TableColumnTitle => {
                let marker_start = parser.current().span.end - 1;
                increase_span!();
                if parser.settings().layout.legacy()
                    && let Some(plain) = wikidot_cell_marker_without_space(parser, "~")
                {
                    if plain.is_some() {
                        literal_prefix = Some(
                            take_repeated_cell_marker(parser, marker_start, b'~')?
                                .unwrap_or("~"),
                        );
                    }
                    break (None, false);
                }
                if parser.settings().layout.legacy()
                    && let Some(prefix) =
                        take_repeated_cell_marker(parser, marker_start, b'~')?
                {
                    literal_prefix = Some(prefix);
                    break (None, false);
                }
                if parser.settings().layout.legacy()
                    && matches!(parser.current().slice, ">" | "=")
                {
                    literal_prefix = Some("~");
                    break (None, false);
                }
                break (None, true);
            }
            Token::TableColumnCenter => {
                let marker_start = parser.current().span.end - 1;
                increase_span!();
                if parser.settings().layout.legacy()
                    && let Some(plain) = wikidot_cell_marker_without_space(parser, "=")
                {
                    if plain.is_some() {
                        literal_prefix = Some(
                            take_repeated_cell_marker(parser, marker_start, b'=')?
                                .unwrap_or("="),
                        );
                    }
                    break (None, false);
                }
                if parser.settings().layout.legacy()
                    && let Some(prefix) =
                        take_repeated_cell_marker(parser, marker_start, b'=')?
                {
                    literal_prefix = Some(prefix);
                    break (None, false);
                }
                if parser.settings().layout.legacy() && parser.current().slice == "~" {
                    literal_prefix = Some("=");
                    break (None, false);
                }
                break (Some(Alignment::Center), false);
            }
            Token::TableColumnRight => {
                let marker_start = parser.current().span.end - 1;
                increase_span!();
                if parser.settings().layout.legacy()
                    && let Some(plain) = wikidot_cell_marker_without_space(parser, ">")
                {
                    if plain.is_some() {
                        literal_prefix = Some(
                            take_repeated_cell_marker(parser, marker_start, b'>')?
                                .unwrap_or(">"),
                        );
                    }
                    break (None, false);
                }
                if parser.settings().layout.legacy() && parser.current().slice == "~" {
                    literal_prefix = Some(">");
                    break (None, false);
                }
                break (Some(Alignment::Right), false);
            }

            Token::TableColumn => increase_span!(),

            _ if span > 0
                && parser.settings().layout.legacy()
                && parser.current().slice == "<"
                && {
                    let mut lookahead = parser.clone();
                    lookahead.step().is_ok()
                        && lookahead.current().token == Token::Whitespace
                } =>
            {
                parser.step()?;
                break (Some(Alignment::Left), false);
            }
            _ if span > 0 => break (None, false),

            _ => return Ok(None),
        }
    };

    if parser.settings().layout.legacy()
        && span > 1
        && parser.current().token == Token::InputEnd
    {
        span = 1;
    }
    let column_span =
        NonZeroU32::new(span).expect("Cell start exited without column span");

    Ok(Some(TableCellStart {
        align,
        header,
        column_span,
        literal_prefix,
    }))
}

fn take_repeated_cell_marker<'r, 't>(
    parser: &mut Parser<'r, 't>,
    marker_start: usize,
    marker: u8,
) -> Result<Option<&'t str>, ParseError> {
    let mut marker_end = marker_start + 1;
    let mut repeated = false;
    while !parser.current().slice.is_empty()
        && parser.current().slice.bytes().all(|byte| byte == marker)
    {
        repeated = true;
        marker_end = parser.current().span.end;
        parser.step()?;
    }
    if repeated {
        Ok(Some(&parser.full_text().inner()[marker_start..marker_end]))
    } else {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn with_parser<R>(
        input: &str,
        page_info: &PageInfo<'_>,
        settings: &WikitextSettings,
        run: impl FnOnce(&mut Parser<'_, '_>) -> R,
    ) -> R {
        let tokenization = crate::tokenize(input);
        let mut parser = Parser::new(&tokenization, page_info, settings);
        parser
            .step()
            .expect("first token should follow input start");
        parser.set_rule(RULE_TABLE);
        run(&mut parser)
    }

    #[test]
    fn table_cell_start_parses_alignment_headers_and_colspan() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        with_parser("|||| body", &page_info, &settings, |parser| {
            let start = parse_cell_start(parser)
                .expect("cell start should parse")
                .expect("colspan should produce a cell start");
            assert_eq!(start.align, None);
            assert!(!start.header);
            assert_eq!(start.column_span.get(), 2);
        });

        with_parser("||~ body", &page_info, &settings, |parser| {
            let start = parse_cell_start(parser)
                .expect("header cell start should parse")
                .expect("header should produce a cell start");
            assert!(start.header);
            assert_eq!(start.align, None);
            assert_eq!(start.column_span.get(), 1);
        });

        with_parser("||= body", &page_info, &settings, |parser| {
            let start = parse_cell_start(parser)
                .expect("center cell start should parse")
                .expect("center marker should produce a cell start");
            assert_eq!(start.align, Some(Alignment::Center));
            assert!(!start.header);
        });

        with_parser("||> body", &page_info, &settings, |parser| {
            let start = parse_cell_start(parser)
                .expect("right cell start should parse")
                .expect("right marker should produce a cell start");
            assert_eq!(start.align, Some(Alignment::Right));
            assert!(!start.header);
        });

        with_parser("plain", &page_info, &settings, |parser| {
            assert!(
                parse_cell_start(parser)
                    .expect("invalid start is not a parser error")
                    .is_none()
            );
        });
    }

    #[test]
    fn table_cell_boundary_updates_rows_and_cells() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let cell_start = TableCellStart {
            align: None,
            header: false,
            column_span: NonZeroU32::new(1).unwrap(),
            literal_prefix: None,
        };

        with_parser("||", &page_info, &settings, |parser| {
            let mut rows = Vec::new();
            let mut cells = Vec::new();
            let mut elements = Vec::new();
            let mut pending_scopes = PendingInlineScopes::default();
            let mut state =
                CellState::new(&mut rows, &mut cells, &mut elements, &mut pending_scopes);
            let boundary = cell_boundary(parser, &mut state, cell_start, Token::InputEnd)
                .expect("input end should finish table");
            assert!(matches!(boundary, CellBoundary::FinishTable));
            assert_eq!(state.rows.len(), 1);
            assert!(state.cells.is_empty());
        });

        with_parser("||\n||", &page_info, &settings, |parser| {
            let mut rows = Vec::new();
            let mut cells = Vec::new();
            let mut elements = Vec::new();
            let mut pending_scopes = PendingInlineScopes::default();
            let mut state =
                CellState::new(&mut rows, &mut cells, &mut elements, &mut pending_scopes);
            let boundary =
                cell_boundary(parser, &mut state, cell_start, Token::LineBreak)
                    .expect("line break should finish row");
            assert!(matches!(boundary, CellBoundary::FinishRow));
            assert!(state.rows.is_empty());
            assert_eq!(state.cells.len(), 1);
        });

        with_parser("|| next", &page_info, &settings, |parser| {
            let mut rows = Vec::new();
            let mut cells = Vec::new();
            let mut elements = Vec::new();
            let mut pending_scopes = PendingInlineScopes::default();
            let mut state =
                CellState::new(&mut rows, &mut cells, &mut elements, &mut pending_scopes);
            let boundary =
                cell_boundary(parser, &mut state, cell_start, Token::Whitespace)
                    .expect("ordinary whitespace should continue cell");
            assert!(matches!(boundary, CellBoundary::ContinueCell));
            assert!(state.rows.is_empty());
            assert!(state.cells.is_empty());
        });
    }

    #[test]
    fn simple_table_consume_loop_finishes_rows_and_cells() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let tokenization = crate::tokenize("|| A || B ||\n|| C || D ||");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser
            .step()
            .expect("first token should follow input start");
        parser.set_rule(RULE_TABLE);

        let parsed = try_consume_fn(&mut parser).expect("simple table should parse");
        let (elements, errors, paragraph_safe) = parsed.into();

        assert!(errors.is_empty(), "{errors:?}");
        assert!(!paragraph_safe);
        let Elements::Single(Element::Table(table)) = elements else {
            panic!("expected one simple table, got {elements:?}");
        };
        assert_eq!(table.table_type, TableType::Simple);
        assert_eq!(table.rows.len(), 2);
        assert_eq!(table.rows[0].cells.len(), 2);
        assert_eq!(table.rows[1].cells.len(), 2);
    }

    #[test]
    fn wikidot_explicit_li_body_keeps_simple_table_syntax_literal() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = concat!(
            "[[div]]\n",
            "[[note]]\n",
            "[[table]]\n",
            "[[row]]\n",
            "[[cell]]\n",
            "[[ul]]\n",
            "[[li]]\n",
            "||c||\n",
            "[[/li]]\n",
            "[[/ul]]\n",
            "[[/cell]]\n",
            "[[/row]]\n",
            "[[/table]]\n",
            "[[/note]]\n",
            "[[/div]]",
        );
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(
            html.contains("||c||"),
            "expected literal cell markers, got {html:?}",
        );
        assert!(
            !html.contains("wiki-content-table"),
            "simple table must not form inside explicit [[li]] line-owned body: {html}",
        );
    }

    #[test]
    fn wikidot_empty_simple_table_rows_render_empty_cells() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for (source, expected_rows) in [("||", 1), ("||\n||", 2)] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;

            assert!(errors.is_empty(), "{source:?}: {errors:#?}");
            assert_eq!(html.matches("<tr>").count(), expected_rows, "{html}");
            assert_eq!(html.matches("<td></td>").count(), expected_rows, "{html}");
        }
    }

    #[test]
    fn discarded_row_footnote_break_stays_outside_the_paragraph() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = concat!(
            "||[[ul]]\n",
            "[[li]]\n",
            "[[div]]\n",
            "n[[footnote]]x[[/footnote]]\n",
            "[[/div]]\n",
            "[[/li]]\n",
            "[[/ul]]||\n",
            "[[footnoteblock]]",
        );
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(
            html.contains("</sup></p><br />\n||"),
            "break and row marker stay outside the footnote paragraph: {html}",
        );
        assert!(
            !html.contains("</sup><br />"),
            "break must not stay inside the footnote paragraph: {html}",
        );
        let ordinary = "n[[footnote]]x[[/footnote]]\ny\n[[footnoteblock]]";
        let tokenization = crate::tokenize(ordinary);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(
            html.contains("</sup><br />\ny</p>"),
            "an ordinary footnote newline stays inside the paragraph: {html}",
        );
    }

    #[test]
    fn wikidot_unclosed_simple_table_rows_render_one_empty_cell() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for source in [
            "|| next",
            "||> body",
            "|| Missing end",
            "||= body",
            "||~ body",
            "|||| body",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;

            assert!(errors.is_empty(), "{source:?}: {errors:#?}");
            assert_eq!(
                html,
                "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n</tr>\n</table>",
                "{source:?}",
            );
        }
    }

    #[test]
    fn wikidot_header_table_after_underscore_break_pair_forms() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = " _\np\n _\n\n||~ H ||\n|| a ||";
        let mut text = source.to_owned();
        crate::preprocess_for_layout(&mut text, Layout::Wikidot);
        let tokenization = crate::tokenize(&text);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            concat!(
                "<br />\np<br />\n<br />\n<br />\n",
                "<table class=\"wiki-content-table\">\n",
                "<tr>\n<th>H</th>\n</tr>\n",
                "<tr>\n<td>a</td>\n</tr>\n",
                "</table>",
            ),
        );
    }

    #[test]
    fn wikidot_simple_table_underscore_break_plus_text_joins_cell() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        // Plus-led plain text after an underscore break is cell content, not
        // a heading: the continuation joins the cell and the row completes.
        // Live pin: https://sandbox-for-codex.wikidot.com/ftml-mw02-t3-table-cont-20261208-151600-aa5e232f rev 1548882833
        for (source, expected) in [
            (
                "||~ A ||~ B ||\n|| X _\n+13 more || Y ||",
                concat!(
                    "<table class=\"wiki-content-table\">\n",
                    "<tr>\n<th>A</th>\n<th>B</th>\n</tr>\n",
                    "<tr>\n<td>X<br />\n+13 more</td>\n<td>Y</td>\n</tr>\n",
                    "</table>",
                ),
            ),
            (
                "||~ A ||~ B ||\n|| X || Y _\n+7 more || Z ||",
                concat!(
                    "<table class=\"wiki-content-table\">\n",
                    "<tr>\n<th>A</th>\n<th>B</th>\n</tr>\n",
                    "<tr>\n<td>X</td>\n<td>Y<br />\n+7 more</td>\n<td>Z</td>\n</tr>\n",
                    "</table>",
                ),
            ),
            (
                "||~ A ||~ B ||\n|| X _\n+13 more\n|| Y ||",
                concat!(
                    "<table class=\"wiki-content-table\">\n",
                    "<tr>\n<th>A</th>\n<th>B</th>\n</tr>\n",
                    "<tr>\n<td></td>\n</tr>\n",
                    "<tr>\n<td>Y</td>\n</tr>\n",
                    "</table>",
                ),
            ),
        ] {
            let mut text = source.to_owned();
            crate::preprocess_for_layout(&mut text, Layout::Wikidot);
            let tokenization = crate::tokenize(&text);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;

            assert!(errors.is_empty(), "{source:?}: {errors:#?}");
            assert_eq!(html, expected, "{source:?}");
        }

        // A real heading (plus signs followed by a space) is still released
        // from the unterminated row.
        let source = "|| a || b _\n+ H";
        let mut text = source.to_owned();
        crate::preprocess_for_layout(&mut text, Layout::Wikidot);
        let tokenization = crate::tokenize(&text);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            concat!(
                "<table class=\"wiki-content-table\">\n",
                "<tr>\n<td>a</td>\n</tr>\n",
                "</table><h1 id=\"toc0\"><span>H</span></h1>",
            ),
        );
    }

    #[test]
    fn wikidot_simple_table_left_alignment_marker_sets_inline_style() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("||< left ||");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            "<table class=\"wiki-content-table\">\n<tr>\n<td style=\"text-align: left;\">left</td>\n</tr>\n</table>",
        );
    }

    #[test]
    fn wikidot_simple_table_less_than_word_remains_cell_text() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("||<div>||");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            "<table class=\"wiki-content-table\">\n<tr>\n<td>&lt;div&gt;</td>\n</tr>\n</table>",
        );
    }

    #[test]
    fn wikidot_combined_header_alignment_markers_remain_cell_text() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = concat!(
            "||~> header right ||\n",
            "||~= header center ||\n",
            "||>~ right header ||\n",
            "||=~ center header ||",
        );
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            concat!(
                "<table class=\"wiki-content-table\">\n",
                "<tr>\n<td>~&gt; header right</td>\n</tr>\n",
                "<tr>\n<td>~= header center</td>\n</tr>\n",
                "<tr>\n<td>&gt;~ right header</td>\n</tr>\n",
                "<tr>\n<td>=~ center header</td>\n</tr>\n",
                "</table>",
            ),
        );
    }

    #[test]
    fn wikidot_discards_incomplete_trailing_simple_cells() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for (source, expected) in [
            ("|| Another || missing end", "Another"),
            ("|| durian ||||", "durian"),
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;

            assert!(errors.is_empty(), "{source:?}: {errors:#?}");
            assert_eq!(
                html,
                format!(
                    "<table class=\"wiki-content-table\">\n<tr>\n<td>{expected}</td>\n</tr>\n</table>"
                ),
                "{source:?}",
            );
        }
    }

    #[test]
    fn table_cell_elements_adopt_first_multiple_result() {
        let mut all_elements = Vec::new();
        append_cell_elements(
            &mut all_elements,
            Elements::Multiple(vec![text!("a"), text!("b")]),
        );
        let capacity = all_elements.capacity();

        append_cell_elements(&mut all_elements, Elements::Single(text!("c")));

        assert_eq!(all_elements, vec![text!("a"), text!("b"), text!("c")]);
        assert!(all_elements.capacity() >= capacity);
    }

    #[test]
    fn wikidot_simple_table_inside_quoted_container_keeps_multiple_rows() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "> [[div]]\n> || a ||\n> || b ||\n> [[/div]]",
            "> [[collapsible]]\n> || a ||\n> || b ||\n> [[/collapsible]]",
            "> [[tabview]]\n> [[tab T]]\n> || a ||\n> || b ||\n> [[/tab]]\n> [[/tabview]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert!(errors.is_empty(), "{source:?}: {errors:#?}");
            assert_eq!(
                html.matches("<table class=\"wiki-content-table\">").count(),
                1,
                "{source:?}: {html}",
            );
            assert_eq!(html.matches("<tr>").count(), 2, "{source:?}: {html}");
        }
    }

    #[test]
    fn wikidot_quoted_simple_table_underscore_continuation_respects_quote_depth() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for (source, expected) in [
            (
                "> || a _\n> b || c ||",
                "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a<br />\nb</td>\n<td>c</td>\n</tr>\n</table></blockquote>",
            ),
            (
                "> || a _\n> + Heading",
                "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td></td>\n</tr>\n</table><h1 id=\"toc0\"><span>Heading</span></h1></blockquote>",
            ),
            (
                "> || a _\n>> b || c ||",
                "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td></td>\n</tr>\n</table><blockquote><p>b || c ||</p></blockquote></blockquote>",
            ),
            (
                ">> || a _\n> b || c ||",
                "<blockquote><blockquote><table class=\"wiki-content-table\">\n<tr>\n<td></td>\n</tr>\n</table></blockquote><p>b || c ||</p></blockquote>",
            ),
            (
                "|| a _\n> b",
                "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n</tr>\n</table><blockquote><p>b</p></blockquote>",
            ),
        ] {
            let mut preprocessed = source.to_owned();
            crate::preprocess_for_layout(&mut preprocessed, settings.layout);
            let tokenization = crate::tokenize(&preprocessed);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert_eq!(html, expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_simple_table_edge_lead_and_trail_inline_delimiters() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let mut preprocessed = source.to_owned();
            crate::preprocess_for_layout(&mut preprocessed, settings.layout);
            let tokenization = crate::tokenize(&preprocessed);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let cases = [
            // refcorr125 #197
            (
                "i197-table-edge-lead-inline-delims",
                "|| **a || **b ||\n|| //a || //b ||\n|| __a || __b ||\n|| ^^a || ^^b ||\n|| --a || --b ||\n|| ,,a || ,,b ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>**a</td>\n<td>**b</td>\n</tr>\n<tr>\n<td>//a</td>\n<td>//b</td>\n</tr>\n<tr>\n<td>__a</td>\n<td>__b</td>\n</tr>\n<tr>\n<td>^^a</td>\n<td>^^b</td>\n</tr>\n<tr>\n<td>&#8212;a</td>\n<td>&#8212;b</td>\n</tr>\n<tr>\n<td>,,a</td>\n<td>,,b</td>\n</tr>\n</table>",
            ),
            (
                "i197-ctrl-table-closed-inline-per-cell",
                "|| **a** || **b** ||\n|| //a// || //b// ||\n|| __a__ || __b__ ||\n|| ^^a^^ || ^^b^^ ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td><strong>a</strong></td>\n<td><strong>b</strong></td>\n</tr>\n<tr>\n<td><em>a</em></td>\n<td><em>b</em></td>\n</tr>\n<tr>\n<td><span style=\"text-decoration: underline;\">a</span></td>\n<td><span style=\"text-decoration: underline;\">b</span></td>\n</tr>\n<tr>\n<td><sup>a</sup></td>\n<td><sup>b</sup></td>\n</tr>\n</table>",
            ),
            // refcorr131 #220
            (
                "i220-dash-3",
                "|| -- || --- ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>&#8212;</td>\n<td>&#8212;-</td>\n</tr>\n</table>",
            ),
            (
                "i220-dash-4",
                "|| -- || ---- ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>&#8212;</td>\n<td>&#8212;&#8212;</td>\n</tr>\n</table>",
            ),
            (
                "i220-sub-3",
                "|| ,, || ,,, ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>,,</td>\n<td>,,,</td>\n</tr>\n</table>",
            ),
            (
                "i220-sub-4",
                "|| ,, || ,,,, ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>,,</td>\n<td></td>\n</tr>\n</table>",
            ),
            (
                "i220-dash-a",
                "|| -- || a-- ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>&#8212;</td>\n<td>a&#8212;</td>\n</tr>\n</table>",
            ),
            (
                "i220-sub-a",
                "|| ,, || a,, ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>,,</td>\n<td>a,,</td>\n</tr>\n</table>",
            ),
            (
                "i220-strong-a",
                "|| ** || a** ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>**</td>\n<td>a**</td>\n</tr>\n</table>",
            ),
            (
                "i220-em-a",
                "|| // || a// ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>//</td>\n<td>a//</td>\n</tr>\n</table>",
            ),
            (
                "i220-ul-a",
                "|| __ || a__ ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>__</td>\n<td>a__</td>\n</tr>\n</table>",
            ),
            (
                "i220-sup-a",
                "|| ^^ || a^^ ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>^^</td>\n<td>a^^</td>\n</tr>\n</table>",
            ),
            // refcorr131 #220 controls
            (
                "i220-ctrl-notrail-dash-3",
                "|| --|| --- ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n<td>-</td>\n</tr>\n</table>",
            ),
            (
                "i220-ctrl-notrail-dash-a",
                "|| --|| a-- ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n<td>a</td>\n</tr>\n</table>",
            ),
            (
                "i220-ctrl-notrail-sub-3",
                "|| ,,|| ,,, ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n<td>,</td>\n</tr>\n</table>",
            ),
            (
                "i220-ctrl-notrail-sub-a",
                "|| ,,|| a,, ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n<td>a</td>\n</tr>\n</table>",
            ),
            (
                "i220-ctrl-local-strike",
                "|| --a-- || b ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td><span style=\"text-decoration: line-through;\">a</span></td>\n<td>b</td>\n</tr>\n</table>",
            ),
            // refcorr44::f1cellraw F1G: leading-space cell-edge `,,` cannot close pending subscript
            (
                "refcorr44-f1cellraw-f1g",
                "|| @@,,x''@@ || ,,x'' || \n|| @@,,y''@@ || ,,y,, || ",
                "<table class=\"wiki-content-table\">\n<tr>\n<td><span style=\"white-space: pre-wrap;\">,,x''</span></td>\n<td><sub>x''</sub></td>\n</tr>\n<tr>\n<td><span style=\"white-space: pre-wrap;\">,,y''</span></td>\n<td>,,y</td>\n</tr>\n</table>",
            ),
            // refcorr131 #221 & refcorr144 #221 controls
            (
                "i221-table-mid-li",
                "[[ul]]\n[[li]]|| a || b ||[[/li]]\n[[li]]lead\n|| c || d ||[[/li]]\n[[li]]after[[/li]]\n[[/ul]]",
                "<ul>\n<li>|| a || b ||</li>\n<li>lead<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>c</td>\n<td>d</td>\n</tr>\n</table>\n",
            ),
            (
                "ctrl-nested-outer-mid-li",
                "[[ul]]\n[[li]]outer1\n[[ul]]\n[[li]]inner\n|| 1 || 2 ||\n[[/li]]\n[[/ul]]\n[[/li]]\n[[li]]outer2[[/li]]\n[[/ul]]",
                "<ul>\n<li>outer1<br />\n\n<ul>\n<li>inner<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>1</td>\n<td>2</td>\n</tr>\n</table>\n\n\n",
            ),
            (
                "i221-ctrl-p13-end-li",
                "[[div class=\"case-p13\"]]\n[[ul]]\n[[li]]\n|| A || B ||\n|| C || D ||\n[[/li]]\n[[/ul]]\n[[/div]]",
                "<div class=\"case-p13\"><ul>\n<li>|| A || B ||<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>C</td>\n<td>D</td>\n</tr>\n</table></li>\n</ul></div>",
            ),
            // refcorr161 #321, #324, #325
            (
                "i321-live-witness-ul-li_-pipe-table-li",
                "[[ul]]\n[[li_]]\n||a||b||\n[[li]]c[[/li]]\n[[/ul]]",
                "<ul>\n<li style=\"list-style: none\">[[li_]]<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n",
            ),
            (
                "i324-live-witness-ul_-li_-multiline-pipe-closeli",
                "[[ul_]]\n[[li]]\na\n[[/li]]\n\n[[li_]] ||x||y||\n||a||b||\n||c|| [[/li]]\n\n[[li]] d[[/li]]\n[[/ul]]",
                "<ul>\n<li>a<br />\n[[li_]] ||x||y||<br />\n||a||b||<br />\n||c|| [[/li]]</li>\n<li>d</li>\n</ul>",
            ),
            (
                "ctrl-i324-live-unscored-ul-li_-multiline-pipe",
                "[[ul]]\n[[li]]\na\n[[/li]]\n\n[[li_]] ||x||y||\n||a||b||\n||c|| [[/li]]\n\n[[li]] d[[/li]]\n[[/ul]]",
                "<ul>\n<li>a<br />\n[[li_]] ||x||y||<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n<tr>\n<td>c</td>\n</tr>\n</table>\n",
            ),
            (
                "i325-live-var-ol-li-plain-pipe-table-tail",
                "[[ol]]\n[[li]] \n||a||b||\ny\n[[/li]]\n[[/ol]]",
                "<ol>\n<li><br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>y<br /></li>\n</ol><br />\n",
            ),
            (
                "i444-two-scored-divs-pipe-row",
                "|| [[div_ class=\"l\"]]\nLeft\n[[/div]] || [[div_ class=\"r\"]]\nRight\n[[/div]] ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td><div class=\"l\">Left</div></td>\n<td><div class=\"r\">Right</div></td>\n</tr>\n</table>",
            ),
            (
                "i444-three-scored-divs-pipe-row",
                "|| [[div_ class=\"a\"]]\nA\n[[/div]] || [[div_ class=\"b\"]]\nB\n[[/div]] || [[div_ class=\"c\"]]\nC\n[[/div]] ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td><div class=\"a\">A</div></td>\n<td><div class=\"b\">B</div></td>\n<td><div class=\"c\">C</div></td>\n</tr>\n</table>",
            ),
            (
                "i444-two-rows-scored-divs",
                "|| [[div_ class=\"r1c1\"]]\nR1C1\n[[/div]] || [[div_ class=\"r1c2\"]]\nR1C2\n[[/div]] ||\n|| [[div_ class=\"r2c1\"]]\nR2C1\n[[/div]] || [[div_ class=\"r2c2\"]]\nR2C2\n[[/div]] ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td><div class=\"r1c1\">R1C1</div></td>\n<td><div class=\"r1c2\">R1C2</div></td>\n</tr>\n<tr>\n<td><div class=\"r2c1\">R2C1</div></td>\n<td><div class=\"r2c2\">R2C2</div></td>\n</tr>\n</table>",
            ),
            (
                "i444-header-and-scored-divs",
                "||~ [[div_ class=\"h1\"]]\nH1\n[[/div]] ||~ [[div_ class=\"h2\"]]\nH2\n[[/div]] ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<th><div class=\"h1\">H1</div></th>\n<th><div class=\"h2\">H2</div></th>\n</tr>\n</table>",
            ),
            (
                "i444-ctrl-multiline-first-scored-div",
                "|| [[div_ class=\"l\"]]\nLine1\nLine2\n[[/div]] || [[div_ class=\"r\"]]\nRight\n[[/div]] ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n</tr>\n</table>\nLine2 ||\n<div class=\"r\">Right</div>\n||",
            ),
            (
                "i444-ctrl-nontable-line-scored-divs",
                "foo [[div_ class=\"l\"]]\nLeft\n[[/div]] || [[div_ class=\"r\"]]\nRight\n[[/div]] ||",
                "foo\n<div class=\"l\">Left</div>\n||\n<div class=\"r\">Right</div>\n||",
            ),
        ];

        let mut failures = Vec::new();
        for (name, source, expected) in cases {
            let actual = render(source);
            if actual != expected {
                failures.push(format!(
                    "CASE {name}:\n  expected: {expected:?}\n  actual:   {actual:?}"
                ));
            }
        }
        assert!(failures.is_empty(), "\n{}", failures.join("\n"));
    }

    #[test]
    fn wikidot_simple_table_trailing_underscore_releases_pre_newline_blocks() {
        fn render(source: &str) -> String {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut source = source.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        }
        for (source, expected) in [
            (
                "|| a || _\n[[code]]\nx\n[[/code]] _\n5",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><div class=\"code\">\n<pre><code>x</code></pre></div>\n<br />\n5",
            ),
            (
                "|| a || _\n+ Heading",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><h1 id=\"toc0\"><span>Heading</span></h1>",
            ),
            (
                "|| a || _\n> quote",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><blockquote><p>quote</p></blockquote>",
            ),
            (
                "|| a || _\n----",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><hr>",
            ),
            (
                "|| a || _\n~~~~",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><div style=\"clear:both; height: 0px; font-size: 1px\"></div>",
            ),
            (
                "|| a || junk _\n[[code]]\nx\n[[/code]]",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><div class=\"code\">\n<pre><code>x</code></pre></div>",
            ),
            (
                "|| a || _\n[[math]]\nx\n[[/math]]",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x \\end{equation}</div>",
            ),
        ] {
            assert_eq!(render(source), expected, "{source}");
        }
    }

    #[test]
    fn wikidot_simple_table_header_single_space_and_underscore_collapsible_tabview() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let mut preprocessed = source.to_owned();
            crate::preprocess_for_layout(&mut preprocessed, settings.layout);
            let tokenization = crate::tokenize(&preprocessed);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        for (source, expected) in [
            (
                "||~ --- ||~ --a-- ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<th><span style=\"text-decoration: line-through;\">-</span></th>\n<th>a&#8212;</th>\n</tr>\n</table>",
            ),
            (
                "||~  --- ||~  --a-- ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<th><span style=\"text-decoration: line-through;\">-</span></th>\n<th>&#8212;a</th>\n</tr>\n</table>",
            ),
            (
                "|| a || _\n[[collapsible]]\nbody\n[[/collapsible]]",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><p>body</p>",
            ),
            (
                "|| a || _\n[[collapsible]]body[[/collapsible]]",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><p>body</p>",
            ),
            (
                "|| a || _\n[[tabview]]\n[[tab T1]]\nbody\n[[/tab]]\n[[/tabview]]",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><p>[[tab T1]]<br />\nbody<br />\n[[/tab]]<br />\n[[/tabview]]</p>",
            ),
        ] {
            assert_eq!(render(source), expected, "{source}");
        }
    }

    #[test]
    fn wikidot_blockquote_pipe_table_scored_inline_swallow() {
        fn render(source: &str) -> String {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut source = source.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        }
        for (source, expected) in [
            (
                "> || a || b ||\n> [[a_ href=\"https://example.com\"]]lk[[/a]]",
                "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
            ),
            (
                "> outer\n>> || a || b ||\n>> [[a_ href=\"https://example.com\"]]lk[[/a]]",
                "<blockquote><p>outer</p><blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
            ),
            (
                "> outer\n>> || a || b ||\n>> [[a_ href=\"https://example.com\"]]lk[[/a]]\n> back",
                "<blockquote><p>outer</p><blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p>back</p></blockquote>",
            ),
            (
                "> || a || b ||\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n> \n> \n> after_sp",
                "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table></blockquote>",
            ),
        ] {
            assert_eq!(render(source), expected, "{source}");
        }
    }

    #[test]
    fn wikidot_pipe_table_swallows_immediate_scored_anchor_line() {
        fn render(source: &str) -> String {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut source = source.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        }
        for (source, expected) in [
            (
                "|| a || b ||\n[[a_ href=\"https://example.com\"]]line1\nline2[[/a]]",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\nline2",
            ),
            (
                "|| a || b ||\n[[a_ href=\"https://example.com\"]]only[[/a]]\nafter",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p>after</p>",
            ),
            (
                "|| a || b ||\n\n[[a_ href=\"https://example.com\"]]kept[[/a]]",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><a href=\"https://example.com\">kept</a>",
            ),
            (
                "|| a || b ||\n[[a href=\"https://example.com\"]]unscored[[/a]]",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p><a href=\"https://example.com\">unscored</a></p>",
            ),
        ] {
            assert_eq!(render(source), expected, "{source}");
        }
    }

    #[test]
    fn wikidot_underscore_break_releases_toc_and_bibliography() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let mut text = source.to_string();
            crate::preprocess_for_layout(&mut text, settings.layout);
            let tokenization = crate::tokenize(&text);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };
        let toc_out = render("|| a || b || _\n[[toc]]");
        assert!(
            toc_out.contains("</table>") && toc_out.contains("id=\"toc\""),
            "toc should be released after table row underscore break: {toc_out}"
        );
        let bib_out =
            render("|| a || b || _\n[[bibliography]]\n: k : v\n[[/bibliography]]");
        assert!(
            bib_out.contains("</table>") && bib_out.contains("class=\"bibitems\""),
            "bibliography should be released after table row underscore break: {bib_out}"
        );
    }

    #[test]
    fn wikidot_simple_table_after_tabview_keeps_break() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut text =
            "[[tabview]]\n[[tab T]]\nx\n[[/tab]]\n[[/tabview]]\n|| c || d ||".to_string();
        crate::preprocess_for_layout(&mut text, settings.layout);
        let tokenization = crate::tokenize(&text);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(
            html.contains("<br />\n<table class=\"wiki-content-table\">"),
            "table after tabview closer should keep line break: {html}"
        );
    }

    #[test]
    fn wikidot_pipe_table_multiline_scored_anchor_and_scored_list_blank_tail() {
        let render = |source: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut text = source.to_owned();
            crate::preprocess_for_layout(&mut text, settings.layout);
            let tokenization = crate::tokenize(&text);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };
        assert_eq!(
            render(
                "|| x || y ||\n[[a_ href=\"https://example.com\"]]\nunder-tbl\n[[/a]]\n----\npara"
            ),
            "<table class=\"wiki-content-table\">\n<tr>\n<td>x</td>\n<td>y</td>\n</tr>\n</table><p>para</p>"
        );
        assert_eq!(
            render(
                "|| x || y ||\n[[a_ href=\"https://example.com\"]]\nunder-tbl\n[[/a]]\n> q1\n> q2"
            ),
            "<table class=\"wiki-content-table\">\n<tr>\n<td>x</td>\n<td>y</td>\n</tr>\n</table><p>q1<br />\nq2</p>"
        );
        assert_eq!(
            render("|| a || b ||\n\n[[ul_]][[li]]x\n\ny[[/li]][[li]]z[[/li]][[/ul]]"),
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\ny<ul>\n<li>z</li>\n</ul>"
        );
        assert_eq!(
            render("|| a || b ||\n\n[[ul_]][[li]]p\n\n|| c || d ||\n\nq[[/li]][[/ul]]"),
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><table class=\"wiki-content-table\">\n<tr>\n<td>c</td>\n<td>d</td>\n</tr>\n</table>\nq"
        );
    }

    #[test]
    fn wikidot_pipe_table_scored_anchor_block_chain_interactions() {
        let render = |source: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut text = source.to_owned();
            crate::preprocess_for_layout(&mut text, settings.layout);
            let tokenization = crate::tokenize(&text);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        // Scored anchor wrapping blockquote followed by blank line + plain text
        assert_eq!(
            render(
                "|| a || b ||\n[[a_ href=\"https://example.com\"]]\n> quoted\n[[/a]]\n\nend"
            ),
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p>quoted</p>\nend"
        );

        // Single-block void/heading scored anchor at EOF rejects pipe table
        let eof_hr =
            render("|| a || b ||\n[[a_ href=\"https://example.com\"]]\n----\n[[/a]]");
        assert!(
            eof_hr.starts_with("|| a || b ||<a href=\"https://example.com\"></a>")
                && eof_hr.contains("<hr"),
            "unexpected EOF hr output: {eof_hr}"
        );
        let eof_hd = render(
            "|| a || b ||\n[[a_ href=\"https://example.com\"]]\n++ Subhead\n[[/a]]",
        );
        assert!(
            eof_hd.starts_with("|| a || b || <a href=\"https://example.com\"></a>")
                && eof_hd.contains("Subhead</span></a></h2>"),
            "unexpected EOF heading output: {eof_hd}"
        );

        // Single-block scored anchor chain followed by next pipe row embeds into joined cell
        let join_hd = render(
            "|| a || b ||\n[[a_ href=\"https://example.com\"]]\n++ Subhead\n[[/a]]\n|| c || d ||",
        );
        assert!(
            join_hd.contains("<td><h2")
                && !join_hd.contains("<td><a href=\"https://example.com\"></a><h2")
                && join_hd.contains("<td>c</td>"),
            "unexpected joined heading cell output: {join_hd}"
        );
        let join_chain = render(
            "|| a || b ||\n[[a_ href=\"https://example.com/1\"]]\n----\n[[/a]]\n[[a_ href=\"https://example.com/2\"]]\n++ H2\n[[/a]]\n|| c || d ||",
        );
        assert!(
            join_chain.contains("<td><a href=\"https://example.com/1\"></a><hr")
                && join_chain.contains("<h2")
                && join_chain.contains("<td>c</td>"),
            "unexpected joined chain output: {join_chain}"
        );

        // Heading + void block inside scored anchor swallows heading and emits void + bare tail
        let hd_void_tail = render(
            "|| a || b ||\n[[a_ href=\"https://example.com\"]]\n++ H2\n----\n[[/a]]\n\nend",
        );
        assert!(
            hd_void_tail.contains("</table><hr")
                && hd_void_tail.ends_with("end")
                && !hd_void_tail.contains("<h2"),
            "unexpected heading+void tail output: {hd_void_tail}"
        );
        let hd_void_pipe = render(
            "|| a || b ||\n[[a_ href=\"https://example.com\"]]\n++ H2\n~~~~\n[[/a]]\n|| c || d ||",
        );
        assert!(
            hd_void_pipe.contains("clear:both")
                && hd_void_pipe.ends_with("|| c || d ||")
                && !hd_void_pipe.contains("<h2"),
            "unexpected heading+void pipe output: {hd_void_pipe}"
        );

        // Multi-anchor single-block chain followed by blank line + plain text swallows chain & tail
        assert_eq!(
            render(
                "|| a || b ||\n[[a_ href=\"https://example.com/1\"]]\n++ H1\n[[/a]]\n[[a_ href=\"https://example.com/2\"]]\n++ H2\n[[/a]]\n\nend"
            ),
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>"
        );
    }
}
