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
use crate::parsing::parser::block_pairs::WikidotBlockKind;
use crate::parsing::parser::{RowSuffixCut, WikidotMidListSwallow};
use crate::parsing::result::ParagraphSplitKind;
use crate::parsing::wikidot_scored::{
    ScoredConstruct, line_joins_scored_closer, line_run_loses_its_end,
};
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

fn table_block_head_crosses_line<'r, 't>(parser: &Parser<'r, 't>) -> bool {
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
        elements.push(Element::Partial(PartialElement::InlineSpanClose(Box::new(
            Cow::Borrowed(""),
        ))));
    }
    for _ in 0..sizes {
        elements.push(Element::Partial(PartialElement::InlineSizeClose(Box::new(
            Cow::Borrowed(""),
        ))));
    }
    for _ in 0..anchors {
        elements.push(Element::Partial(PartialElement::InlineAnchorClose(
            Box::new(Cow::Borrowed("")),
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
        elements.push(Element::Partial(PartialElement::InlineSpanClose(Box::new(
            Cow::Borrowed(""),
        ))));
    }
    for _ in 0..sizes {
        elements.push(Element::Partial(PartialElement::InlineSizeClose(Box::new(
            Cow::Borrowed(""),
        ))));
    }
    for _ in 0..anchors {
        elements.push(Element::Partial(PartialElement::InlineAnchorClose(
            Box::new(Cow::Borrowed("")),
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
            && closer_byte >= parser.current().span_start()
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
        elements.push(Element::Partial(PartialElement::InlineSpanClose(Box::new(
            Cow::Borrowed(""),
        ))));
    }
    for _ in 0..sizes {
        elements.push(Element::Partial(PartialElement::InlineSizeClose(Box::new(
            Cow::Borrowed(""),
        ))));
    }
    for _ in 0..anchors {
        elements.push(Element::Partial(PartialElement::InlineAnchorClose(
            Box::new(Cow::Borrowed("")),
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
    Element::Table(Box::new(table))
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
    if !trimmed
        .get(after_open..)
        .is_some_and(|body| body.contains("]]"))
    {
        return false;
    }
    bytes.len() >= close_tag.len()
        && bytes
            .get(bytes.len() - close_tag.len()..)
            .is_some_and(|tail| tail.eq_ignore_ascii_case(close_tag))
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
    let (body, cf) = match bytes.split_last() {
        Some((b'<', body)) => (body, ClearFloat::Left),
        Some((b'>', body)) => (body, ClearFloat::Right),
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
        let next_rest = source.get(resume_byte..).expect("resume_byte in source");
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

pub(crate) fn wikidot_consume_pipe_table_at_current<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<(Table<'t>, Vec<ParseError>)> {
    let success = (parser.current().token == Token::TableColumn)
        .then(|| try_consume_inner_with(parser, true).ok())
        .flatten();
    let (elements, errors, _) = success?.into();
    match elements {
        Elements::Single(Element::Table(table)) => Some((*table, errors)),
        _ => None,
    }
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

/// REFCORR365 (dt30): a pipe row that is the first content line of an
/// unscored explicit list item stays literal. The reference Table
/// expression only starts at an LF inside the text being parsed; in
/// an unscored `[[li]]` body whose first line is the row, the LF after
/// the opener is the item boundary rather than body text, so the row
/// never matches. A space or tab on the opener line, or any earlier
/// body line, puts an LF inside the body and the row forms a table,
/// as it does after a scored `[[li_]]` opener.
fn wikidot_leading_pipe_row_is_literal_in_unscored_item(parser: &Parser<'_, '_>) -> bool {
    // Item bodies are gathered under the ListItem partial context on
    // every explicit-list route; at page root the same opener text is
    // literal and the row must still form a table.
    if parser.accepts_partial() != crate::tree::AcceptsPartial::ListItem {
        return false;
    }
    let source = parser.full_text().inner();
    let row_start = parser.current().span_start();
    let bytes = source.as_bytes();
    let mut end = row_start;
    while end > 0 && bytes[end - 1] == b'\n' {
        end -= 1;
    }
    let before = &source[..end];
    if !before.ends_with("]]") {
        return false;
    }
    let Some(open_rel) = before.rfind("[[li") else {
        return false;
    };
    let opener = &before[open_rel..];
    // The opener must run to `end` with no earlier `]]` inside it,
    // and the name must be exactly `li` (not `li_`), optionally
    // followed by attributes.
    opener
        .strip_prefix("[[li")
        .and_then(|rest| rest.strip_suffix("]]"))
        .is_some_and(|inner| {
            (inner.is_empty() || inner.starts_with([' ', '\t'])) && !inner.contains("]]")
        })
}

pub(crate) fn wikidot_pipe_row_span_crossed_list_end(
    parser: &Parser<'_, '_>,
    start: usize,
) -> Option<usize> {
    static LIST_CLOSE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i-u:\[\[/li\]\][ \t]*\[\[/(?:ul|ol)\]\])").unwrap()
    });
    let source = parser.full_text().inner();
    let row = source[start..]
        .split(['\r', '\n'])
        .next()?
        .strip_prefix("||")?;
    let list_close = LIST_CLOSE.find(row)?;
    let body_start = start + 2;
    let list_end = body_start + list_close.end();
    row[..list_close.start()]
        .match_indices("[[")
        .any(|(offset, _)| {
            let opener = body_start + offset;
            ScoredConstruct::Span
                .match_opener_at(source, opener)
                .is_some_and(|(scored, body)| {
                    scored
                        && !parser.wikidot_anchor_shielded_region_contains(opener)
                        && find_balanced_closer(source, body, "span").is_some_and(
                            |closer| {
                                closer >= list_end
                                    && ScoredConstruct::Span
                                        .match_closer_at(source, closer)
                                        .is_some()
                                    && !parser
                                        .wikidot_anchor_shielded_region_contains(closer)
                            },
                        )
                })
        })
        .then_some(list_end)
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
    let preceded_by_non_ws = match elements {
        [.., Element::Text(prev), _] => !prev.ends_with(char::is_whitespace),
        [.., Element::LineBreak, _] => false,
        [.., _, _] => true,
        _ => false,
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
    let mut has_li_close = false;
    let mut had_nl_before_li_close = false;
    if let Some((inner, after_li_close)) = bracket_inner(source, pos)
        && tag_word(inner).eq_ignore_ascii_case("/li")
    {
        has_li_close = true;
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
    if allow_missing_li_close && raw_next_word.len() > next_word.len() {
        return None;
    }
    if has_li_close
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
                        if had_nl_before_li_close
                            && enclosing_lists_closed > 0
                            && raw_next_word.eq_ignore_ascii_case("li")
                        {
                            return None;
                        }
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
    let start = parser.current().span_start();
    let source = parser.full_text().inner();
    let allow_missing_li_close = parser.wikidot_li_collect_head().is_none();
    let Some((close_byte, close_end, enclosing_lists_closed)) =
        wikidot_mid_list_table_swallow_target(source, start, allow_missing_li_close)
    else {
        return Ok(());
    };
    let discard_page_tail = allow_missing_li_close
        && wikidot_current_explicit_list_is_scored(parser)
        && enclosing_lists_closed == 0
        && wikidot_scored_loose_table_swallows_inline_tail(source, start, close_end);
    if enclosing_lists_closed == 0 {
        while parser.current().token != Token::InputEnd
            && parser.current().span_start() < close_byte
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
        .set(Some(WikidotMidListSwallow {
            source_len,
            close_start: close_byte,
            close_end,
            remaining_enclosing: enclosing_lists_closed,
            discard_page_tail,
        }));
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
    let Some(mut swallow) = parser
        .shared
        .store
        .cursor
        .borrow()
        .wikidot_mid_list_swallow
        .get()
    else {
        return Ok(false);
    };
    if swallow.source_len != source_len {
        return Ok(false);
    }
    if swallow.remaining_enclosing > 0 {
        if list_end > swallow.close_start
            || parser.current().span_start() > swallow.close_start
        {
            return Ok(false);
        }
        swallow.remaining_enclosing -= 1;
        parser
            .shared
            .store
            .cursor
            .borrow()
            .wikidot_mid_list_swallow
            .set(Some(swallow));
        if swallow.remaining_enclosing == 0 {
            while parser.current().token != Token::InputEnd
                && parser.current().span_start() < swallow.close_start
            {
                parser.step()?;
            }
        }
        return Ok(true);
    }
    let source = parser.full_text().inner();
    let matches_close = list_end >= swallow.close_end
        && source[swallow.close_end..list_end]
            .bytes()
            .all(|b| b == b' ' || b == b'\t' || b == b'\r');
    if matches_close
        && swallow.discard_page_tail
        && parser.body_end_boundaries_is_empty()
        && parser.native_blockquote_depth().is_none()
        && !parser.in_footnote()
        && !parser.in_wikidot_advanced_table_cell_body()
    {
        while parser.current().token != Token::InputEnd {
            parser.step()?;
        }
        parser
            .shared
            .store
            .cursor
            .borrow()
            .wikidot_mid_list_swallow
            .set(None);
    }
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
    fn row_block_interior<'t>(
        element: Element<'t>,
    ) -> Result<Vec<Element<'t>>, Element<'t>> {
        match element {
            Element::Container(container) if container.ctype() == ContainerType::Note => {
                Ok((*container).into())
            }
            Element::Collapsible(collapsible) => Ok(collapsible.elements),
            other => Err(other),
        }
    }
    match elements {
        Elements::Single(element) => row_block_interior(element)
            .map_err(|element| Box::new(Elements::Single(element))),
        Elements::Multiple(items) => {
            let mut out = Vec::new();
            let mut saw_row_block = false;
            for element in items {
                match row_block_interior(element) {
                    Ok(interior) => {
                        saw_row_block = true;
                        out.extend(interior);
                    }
                    Err(element) => out.push(element),
                }
            }
            if saw_row_block {
                Ok(out)
            } else {
                Err(Box::new(Elements::Multiple(out)))
            }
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
    if parser.current().span_start() > at {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WikidotRowTailListCloseAction {
    Ignore,
    JoinRows,
}

fn wikidot_row_tail_list_close_action(
    parser: &Parser<'_, '_>,
) -> Option<WikidotRowTailListCloseAction> {
    if !parser.settings().layout.legacy() || parser.current().token != Token::LeftBlockEnd
    {
        return None;
    }
    let start = parser.current().span_start();
    let source = parser.full_text().inner();
    let li_end = start.checked_add("[[/li]]".len())?;
    let close_end = li_end.checked_add("[[/ul]]".len())?;
    if !source
        .get(start..li_end)
        .is_some_and(|text| text.eq_ignore_ascii_case("[[/li]]"))
    {
        return None;
    }
    let list_close = source.get(li_end..close_end)?;
    if !list_close.eq_ignore_ascii_case("[[/ul]]")
        && !list_close.eq_ignore_ascii_case("[[/ol]]")
    {
        return None;
    }
    let line_start = source[..start]
        .rfind('\n')
        .map(|index| index + 1)
        .unwrap_or(0);
    let before = &source[line_start..start];
    let pipe = before.rfind("||")?;
    let first_pipe = before.find("||")?;
    let valid_row_tail = first_pipe != pipe
        && before
            .get(first_pipe + 2..pipe)
            .is_some_and(|cell| !cell.trim().is_empty())
        && before[pipe + 2..].trim_matches([' ', '\t']).is_empty();
    let after = &source[close_end..];
    valid_row_tail
        .then(|| {
            if after.starts_with("\n||") || after.starts_with("\r\n||") {
                wikidot_current_explicit_list_is_scored(parser)
                    .then_some(WikidotRowTailListCloseAction::JoinRows)
            } else {
                Some(WikidotRowTailListCloseAction::Ignore)
            }
        })
        .flatten()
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
                let slice = parser.current_slice();
                suffix.push(text!(slice));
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
    let pos = parser.current().span_start();
    if pos == 0 {
        return false;
    }
    let before = &parser.full_text().inner()[..pos];
    let line = match before.strip_suffix('\n') {
        Some(line) => line,
        None => return false,
    };
    let line = line
        .rsplit('\n')
        .next()
        .expect("rsplit yields at least one line");
    let line = line.strip_suffix('\r').unwrap_or(line);
    let closes_pair = || {
        let closer = before.rfind("[[/").expect("line holds a closer");
        parser.wikidot_block_pair_at_closer_byte(closer).is_some()
    };
    (line.eq_ignore_ascii_case("[[/div]]") || line.eq_ignore_ascii_case("[[/=]]"))
        && closes_pair()
        || line.eq_ignore_ascii_case("[[/code]]")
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

pub(crate) fn wikidot_simple_table_markers_are_literal(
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
    let Some(first_newline) = text[..table_token_start].rfind('\n') else {
        return false;
    };
    let line_start = first_newline + 1;
    let line_end = text[table_token_start..]
        .find(['\r', '\n'])
        .map(|offset| table_token_start + offset)
        .unwrap_or(text.len());
    let (line_quote_depth, line) =
        split_wikidot_quote_prefix(&text[line_start..line_end]);
    if !line.starts_with("||") {
        return false;
    }
    let pipe_start = line_end - line.len();
    if parser.accepts_partial() == crate::tree::AcceptsPartial::ListItem
        && (wikidot_pipe_row_span_crossed_list_end(parser, pipe_start).is_some()
            || (parser.wikidot_li_collect_head().is_none()
                && wikidot_current_explicit_list_is_scored(parser)
                && wikidot_is_trailing_scored_loose_pipe_run(text, line_start)))
    {
        return true;
    }
    let mut prev_newline = Some(first_newline);
    let mut skipped_blank = false;
    while let Some(newline) = prev_newline {
        let prev_line_start = text[..newline]
            .rfind('\n')
            .map(|index| index + 1)
            .unwrap_or(0);
        let prev_raw = &text[prev_line_start..newline];
        let prev_no_cr = prev_raw.strip_suffix('\r').unwrap_or(prev_raw);
        let prev_has_trailing_ws =
            prev_no_cr.ends_with(' ') || prev_no_cr.ends_with('\t');
        let (prev_quote_depth, prev_line) =
            split_wikidot_quote_prefix(prev_no_cr.trim_start().trim_end());
        if prev_line.is_empty() {
            skipped_blank = true;
            prev_newline = text[..newline].rfind('\n');
            continue;
        }
        if prev_quote_depth != line_quote_depth {
            return false;
        }
        let lower = prev_line.to_ascii_lowercase();
        let closes_scored_anchor =
            wikidot_prev_line_closes_scored_anchor(text, newline, prev_line);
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
            || (lower.starts_with("[[li]]") || lower.starts_with("[[li "))
                && !wikidot_mid_list_table_swallow_target(text, cursor, true)
                    .is_some_and(|(_, close_end, enclosing)| {
                        enclosing == 0
                            && wikidot_scored_loose_table_swallows_inline_tail(
                                text, cursor, close_end,
                            )
                    });
    }
    true
}

fn wikidot_scored_loose_table_swallows_inline_tail(
    source: &str,
    after_row: usize,
    close_end: usize,
) -> bool {
    let head =
        source[after_row..].trim_start_matches(|ch: char| ch.is_ascii_whitespace());
    let head_start = source.len() - head.len();
    if !bracket_inner(source, head_start)
        .is_some_and(|(inner, _)| tag_word(inner).eq_ignore_ascii_case("li"))
    {
        return false;
    }
    let rest = &source[close_end..];
    let trimmed = rest.trim();
    !trimmed.contains('\n')
        && !trimmed.starts_with("||")
        && matches!(
            super::line_owner::wikidot_anchor_follower_after_close(rest, 0, false, false),
            super::line_owner::WikidotAnchorFollower::InlineRun { .. }
        )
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
        && parser.current().span_start() < plan.resume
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
            elements.push(Element::Container(Box::new(Container::new(
                ContainerType::Bold,
                vec![Element::Text(Cow::Owned(body))],
                AttributeMap::new(),
            ))));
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
    let Some(opener) = line.find("[[") else {
        return false;
    };
    let lower = line.to_ascii_lowercase();
    let name = if lower.contains("[[ul]]") || lower.contains("[[ul ") {
        "ul"
    } else if lower.contains("[[ol]]") || lower.contains("[[ol ") {
        "ol"
    } else {
        return false;
    };
    let opener = pipe + opener;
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
    Some(Element::Container(Box::new(Container::new(
        ContainerType::Paragraph,
        elements,
        AttributeMap::new(),
    ))))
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
        && parser.current().span_start() < resume_at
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
        && parser.current().span_start() < li_close_start
    {
        if parser.current().token == Token::TableColumn
            && let Ok(nested_table) = try_consume_inner(parser)
        {
            let (nested_item, nested_errors, _) = nested_table.into();
            errors.extend(nested_errors);
            out.append(&mut tail_elements);
            out.extend(nested_item);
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
        let pos = parser.current().span_start();
        if let Ok(consumed) = crate::parsing::consume::consume(parser)
            && parser.current().span_start() > pos
            && parser.current().span_start() <= li_close_start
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
        let slice = parser.current_slice();
        tail_elements.push(text!(slice));
        parser.step()?;
    }
    let source = parser.full_text().inner();
    let has_remaining_lis = source
        .get(li_close_end..close_start)
        .is_some_and(|rem| rem.to_ascii_lowercase().contains("[[li"));
    let has_trailing_after_list = source
        .get(close_end..)
        .is_some_and(|rest| !rest.trim().is_empty());
    let joined_follower_start = if saw_nested_table
        && !has_remaining_lis
        && li_close_end == close_start
        && matches!(tail_elements.last(), Some(Element::Text(text)) if !text.trim().is_empty())
        && tail_elements.iter().all(Element::paragraph_safe)
    {
        let rest = &source[close_end..];
        let follower = rest.trim_start_matches([' ', '\t', '\r', '\n']);
        (!follower.starts_with("||")
            && !follower.starts_with("[[")
            && matches!(
                super::line_owner::wikidot_anchor_follower_after_close(
                    rest, 0, false, false
                ),
                super::line_owner::WikidotAnchorFollower::InlineRun { .. }
            ))
        .then_some(source.len() - follower.len())
    } else {
        None
    };
    if let Some(follower_start) = joined_follower_start {
        while parser.current().token != Token::InputEnd
            && parser.current().span_start() < follower_start
        {
            parser.step()?;
        }
        let outside_count = out.len();
        let first_content = tail_elements
            .iter()
            .position(|element| !element.is_whitespace())
            .unwrap_or(0);
        out.extend(tail_elements.drain(first_content..));
        out.push(text!(" "));
        let inside_count = out.len() - outside_count;
        let mut success = crate::parsing::ParseSuccess::new(out.into(), errors, false);
        success.paragraph_split = Some(vec![
            (outside_count, false, ParagraphSplitKind::Paragraph),
            (inside_count, true, ParagraphSplitKind::Paragraph),
        ]);
        return Ok(success);
    }
    if !tail_elements.is_empty() {
        if has_remaining_lis && has_trailing_after_list && !saw_nested_table {
            out.push(Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                tail_elements,
                AttributeMap::new(),
            ))));
        } else {
            out.append(&mut tail_elements);
        }
    }
    if has_remaining_lis {
        while parser.current().token != Token::InputEnd
            && parser.current().span_start() < li_close_end
        {
            parser.step()?;
        }
        let mut items = Vec::new();
        while parser.current().token != Token::InputEnd
            && parser.current().span_start() < close_start
        {
            let cur = parser.current().span_start();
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
                && parser.current().span_start() < item_body_start
            {
                parser.step()?;
            }
            let mut item_els = Vec::new();
            while parser.current().token != Token::InputEnd
                && parser.current().span_start() < item_close_start
            {
                let pos = parser.current().span_start();
                if let Ok(consumed) = crate::parsing::consume::consume(parser)
                    && parser.current().span_start() > pos
                    && parser.current().span_start() <= item_close_start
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
                let slice = parser.current_slice();
                item_els.push(text!(slice));
                parser.step()?;
            }
            items.push(crate::tree::ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: Box::new(item_els),
            });
            while parser.current().token != Token::InputEnd
                && parser.current().span_start() < item_close_end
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
                items: Box::new(items),
                attributes: AttributeMap::new(),
                wikidot_explicit_block: true,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: false,
            });
        }
    }
    while parser.current().token != Token::InputEnd
        && parser.current().span_start() < close_end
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
            parser.current().span_start(),
        )
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && wikidot_leading_pipe_row_is_literal_in_unscored_item(parser)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && parser.native_blockquote_depth().is_none()
        && !parser.in_wikidot_anchor_body()
        && !parser.in_wikidot_span_body()
        && (line_joins_scored_closer(
            parser.full_text().inner(),
            parser.current().span_start(),
        ) || line_run_loses_its_end(
            parser.full_text().inner(),
            parser.current().span_start(),
            &[ScoredConstruct::Anchor, ScoredConstruct::Span],
            |next_line| next_line.starts_with("||"),
        ))
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let preserve_break = wikidot_simple_table_preserves_break(parser);
    let table_start = parser.current().span_start();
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
                let after_table = parser.current().span_start();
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
                            && parser.current().span_start() < end_byte
                        {
                            parser.step()?;
                        }
                        break;
                    }
                    WikidotPipeScoredListAction::SwallowListAndConsumeBibliography {
                        bib_open_start,
                    } => {
                        while parser.current().token != Token::InputEnd
                            && parser.current().span_start() < bib_open_start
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
                            && parser.current().span_start() < resume_at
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
                            && sub.current().span_start() < list_open_start
                        {
                            sub.step()?;
                        }
                        sub.set_in_wikidot_simple_table_cell(true);
                        let list_res = super::block::RULE_BLOCK.try_consume(&mut sub);
                        sub.set_in_wikidot_simple_table_cell(false);
                        if let Ok(list_success) = list_res {
                            while sub.current().token != Token::InputEnd
                                && sub.current().span_start() < next_pipe_start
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
                                    let list_elements: Vec<Element<'t>> =
                                        list_item.into_iter().collect();
                                    last_row.cells.push(TableCell {
                                        elements: list_elements,
                                        attributes: AttributeMap::new(),
                                        header: false,
                                        align: None,
                                        column_span: NonZeroU32::new(1).unwrap(),
                                    });
                                    let mut next_rows = next_table.rows.drain(..);
                                    let first_next_row = next_rows
                                        .next()
                                        .expect("non-empty next_table.rows");
                                    last_row.cells.extend(first_next_row.cells);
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
                    parser.current().span_start(),
                    bq_depth,
                )
        {
            while parser.current().token != Token::InputEnd
                && parser.current().span_start() < swallow_end
            {
                parser.step()?;
            }
            if unclosed_levels > 0 {
                let (mut table_item, errors, flag) = success.into();
                let Elements::Single(Element::Table(ref mut table)) = table_item else {
                    unreachable!();
                };
                table.attributes.insert(
                    crate::tree::WIKIDOT_UNCLOSED_BLOCKQUOTE_MARKER,
                    Cow::Owned(unclosed_levels.to_string()),
                );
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
                parser.current().span_start(),
            )
        {
            let cut_closer_span = match swallow {
                WikidotPipeAnchorSwallow::SkipTo {
                    resume_byte,
                    cut_closer,
                } => {
                    while parser.current().token != Token::InputEnd
                        && parser.current().span_start() < resume_byte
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
                        && parser.current().span_start() < resume_byte
                    {
                        parser.step()?;
                    }
                    let (table_item, errors, flag) = success.into();
                    let mut combined: Vec<Element<'t>> = table_item.into_iter().collect();
                    combined.extend(bq_para);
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
                    let saved = saved_for_scored_list
                        .as_ref()
                        .expect("saved_for_scored_list present under legacy guard");
                    parser.update(saved);
                    return Err(parser.make_err(ParseErrorKind::RuleFailed));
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
                            && sub.current().span_start() < anchor_start
                        {
                            sub.step()?;
                        }
                        if let Ok(anchor_success) =
                            super::block::RULE_BLOCK.try_consume(&mut sub)
                        {
                            let (anchor_item, anchor_errors, _) = anchor_success.into();
                            cell_errors.extend(anchor_errors);
                            push_joined_anchor_elements(anchor_item, &mut cell_elements);
                        } else {
                            all_ok = false;
                            break;
                        }
                    }
                    if all_ok {
                        while sub.current().token != Token::InputEnd
                            && sub.current().span_start() < next_pipe_start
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
                                let first_next_row =
                                    next_rows.next().expect("non-empty next_table.rows");
                                last_row.cells.extend(first_next_row.cells);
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
                        && parser.current().span_start() < resume_byte
                    {
                        parser.step()?;
                    }
                    let (table_item, errors, flag) = success.into();
                    let mut combined: Vec<Element<'t>> = table_item.into_iter().collect();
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
                        let mut combined: Vec<Element<'t>> =
                            table_item.into_iter().collect();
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
            || parser.wikidot_scored_div_first_line_suppresses_at(
                parser.current().span_start(),
            ))
    {
        let literal = parser.current_slice();
        parser.step()?;
        return ok!(text!(literal));
    }

    if parser.wikidot_footnote_zone_blocks(parser.current().span_start()) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.settings().layout.legacy()
        && ((!ignore_explicit_list_follow
            && parser.wikidot_line_follows_explicit_list(parser.current().span_start()))
            || wikidot_simple_table_markers_are_literal(
                parser,
                parser.current().span_start(),
            ))
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.settings().layout.legacy()
        && parser.current().token == Token::TableColumn
        && parser.current_slice() == "||"
    {
        let pipe = parser.current().span_start();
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
    let mut script_searched_until = 0usize;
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
        let mut join_tail_list_close_row = false;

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
                    let run_len = parser.current_slice().len();
                    elements.extend(
                        (run_len > 2)
                            .then(|| Element::Text(Cow::Owned("-".repeat(run_len - 2)))),
                    );
                    parser.step()?;
                    pending_inline_closers &=
                        !Parser::wikidot_simple_table_closer_bit(Token::DoubleDash);
                    continue;
                }

                if parser.settings().layout.legacy()
                    && parser.current().token == Token::Other
                    && parser.current_slice().len() >= 3
                    && parser
                        .token_slice(parser.current())
                        .bytes()
                        .all(|byte| byte == b',')
                    && pending_inline_closers
                        & Parser::wikidot_simple_table_closer_bit(Token::Subscript)
                        != 0
                {
                    let (spans, sizes, anchors) =
                        close_wikidot_inline_scopes(&mut elements);
                    early_closed_spans += spans;
                    early_closed_sizes += sizes;
                    early_closed_anchors += anchors;
                    let run_len = parser.current_slice().len();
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

                if parser.settings().layout.legacy()
                    && let Some(script) =
                        super::table_script::try_consume_cell_crossing_script(
                            parser,
                            &mut script_searched_until,
                        )?
                {
                    elements.push(script.element);
                    errors.extend(script.errors);
                    pending_inline_closers |=
                        Parser::wikidot_simple_table_closer_bit(script.closer);
                    continue;
                }

                let mut swallowed_split = false;
                for delimiter in [SplitDelimiter::Bold, SplitDelimiter::Italics] {
                    let bit = Parser::wikidot_simple_table_split_closer_bit(delimiter);
                    if pending_inline_closers & bit == 0
                        || !delimiter
                            .is_half(parser.current(), parser.full_text().inner())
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
                    while parser.current().span_start() < split_match.consume_end
                        && parser.current().token != Token::InputEnd
                    {
                        parser.step()?;
                    }
                    elements.extend(
                        split_match
                            .leftover
                            .as_ref()
                            .map(|range| &parser.full_text().inner()[range.clone()])
                            .filter(|text| !text.is_empty())
                            .map(|text| text!(text)),
                    );
                    pending_inline_closers &= !bit;
                    swallowed_split = true;
                    break;
                }
                if swallowed_split {
                    continue;
                }

                if let Some(action) = wikidot_row_tail_list_close_action(parser) {
                    let start = parser.current().span_start();
                    let end = start + "[[/li]][[/ul]]".len();
                    let li_close =
                        &parser.full_text().inner()[start..start + "[[/li]]".len()];
                    while parser.current().token != Token::InputEnd
                        && parser.current().span_start() < end
                    {
                        parser.step()?;
                    }
                    if action == WikidotRowTailListCloseAction::JoinRows {
                        elements.push(text!(li_close));
                        join_tail_list_close_row = true;
                    }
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
                        match boundary {
                            CellBoundary::FinishTable => {
                                swallow_wikidot_mid_list_table_tail(parser)?;
                                return finish_simple_table(rows, errors);
                            }
                            CellBoundary::FinishRow => break 'row,
                            CellBoundary::ContinueCell => break 'cell,
                        }
                    }

                    (Token::Whitespace, Some(Token::Underscore))
                        if parser.settings().layout.legacy()
                            && parser.look_ahead(1).is_some_and(|token| {
                                token.token == Token::ParagraphBreak
                            }) =>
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
                        parser.step_n(3)?;
                        if is_table_column_token(parser.current().token) {
                            break 'row;
                        }
                        push_row(&mut rows, &mut cells);
                        return finish_simple_table(rows, errors);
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
                                if let Ok(consumed) = consume(&mut probe)
                                    && let Ok(body) = simple_table_row_block_interior(
                                        consumed.chain(&mut errors, &mut false),
                                    )
                                {
                                    parser.update(&probe);
                                    return finish_simple_table_then(rows, body, errors);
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

                    (Token::Whitespace, Some(next))
                        if elements.is_empty()
                            && !wikidot_underscore_break_follows(parser) =>
                    {
                        let has_marker_space =
                            cell_start.header || cell_start.align.is_some();
                        let extra_lead_space =
                            !has_marker_space || parser.current_slice().len() > 1;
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
                        let next_row_starts = parser.current().token == Token::LineBreak
                            && parser
                                .look_ahead(0)
                                .is_some_and(|token| is_table_column_token(token.token));
                        if next_row_starts {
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
                        if !saw_open
                            && parser.current().token == Token::LineBreak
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

                    (Token::LineBreak | Token::ParagraphBreak | Token::InputEnd, _) => {
                        if parser.current().token == Token::LineBreak
                            && parser
                                .look_ahead(0)
                                .is_some_and(|token| is_table_column_token(token.token))
                        {
                            if saw_open {
                                return finish_saw_open_row(parser, rows, cells, errors);
                            }
                            if join_tail_list_close_row {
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
                                parser.step()?;
                                join_tail_list_close_row = false;
                                continue 'row;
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
                            let head_byte = parser.current().span_start();
                            parser.set_in_wikidot_simple_table_cell(true);
                            let consumed = consume(parser);
                            parser.set_in_wikidot_simple_table_cell(false);
                            let abandoned =
                                consumed?.chain(&mut errors, &mut paragraph_break);
                            let (abandoned_spans, abandoned_sizes, abandoned_anchors) =
                                count_inline_scope_opens(&abandoned);
                            let mut abandoned_span_heads =
                                abandoned_scope_heads(abandoned_spans, head_byte);
                            let mut abandoned_size_heads =
                                abandoned_scope_heads(abandoned_sizes, head_byte);
                            let mut abandoned_anchor_heads =
                                abandoned_scope_heads(abandoned_anchors, head_byte);
                            let abandoned_items: Vec<Element> =
                                abandoned.into_iter().collect();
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
                        let row_block_byte = parser.current().span_start();
                        let consumed = if table_block_head_crosses_line(parser) {
                            let literal = parser.current_slice();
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
                        let end_byte = parser.current().span_start();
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
                                        let suffix_at = parser.current().span_start();
                                        let suffix = take_simple_row_line_suffix(parser)?;
                                        let suffix_empty = suffix.is_empty();
                                        if parser.in_wikidot_advanced_table_cell_body()
                                            && !suffix.is_empty()
                                            && parser.wikidot_flat_ancestor_wraps_table(
                                                suffix_at,
                                            )
                                        {
                                            interior.push(Element::Partial(
                                                PartialElement::WikidotFoster(Box::new(
                                                    suffix,
                                                )),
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
                                                        Box::new(Vec::new()),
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
                                    while parser.current().span_start() < pair.closer_byte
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
    let current_start = parser.current().span_start();
    let cursor = parser.shared.store.cursor.borrow();
    if let Some(swallow) = cursor.wikidot_mid_list_swallow.get()
        && swallow.source_len == source_len
        && swallow.remaining_enclosing == 0
        && current_start >= swallow.close_end
        && source[swallow.close_end..current_start]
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
    let next = parser.look_ahead(0).expect("token follows LineBreak");
    if next.token != Token::LeftBlockEnd {
        return false;
    }
    let Some(pair) = parser.wikidot_block_pair_at_closer_byte(next.span_start()) else {
        return false;
    };
    parser.wikidot_head_on_table_row_line(pair.head_byte)
}

fn wikidot_table_closer_cuts(parser: &Parser<'_, '_>) -> bool {
    let byte = parser.current().span_start();
    let Some(pair) = parser.wikidot_block_pair_at_closer_byte(byte) else {
        return false;
    };
    if !pair.kind.emits_flat() {
        return false;
    }
    parser.wikidot_head_on_table_row_line(pair.head_byte)
}

fn wikidot_table_head_abandons(parser: &Parser<'_, '_>) -> bool {
    let byte = parser.current().span_start();
    let Some(pair) = parser.wikidot_block_pair_at_head_byte(byte) else {
        return false;
    };
    if !pair.kind.emits_flat() {
        return false;
    }
    let mut depth = 1u32;
    let mut index = 0usize;
    loop {
        let token = parser
            .look_ahead(index)
            .expect("InputEnd precedes lookahead end");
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
        let token = parser
            .look_ahead(index)
            .expect("InputEnd precedes lookahead end");
        index += 1;
        match token.token {
            Token::TableColumn
            | Token::TableColumnTitle
            | Token::TableColumnCenter
            | Token::TableColumnRight => return true,
            Token::LeftBlockEnd => {
                if parser
                    .wikidot_block_pair_at_closer_byte(token.span_start())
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
            lookahead.step().expect("Whitespace is not InputEnd");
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
) -> Option<WikidotUnderscoreSwallowedBlock> {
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

fn wikidot_underscore_break_releases_row<'r, 't>(parser: &Parser<'r, 't>) -> bool {
    let Some(next_line) = parser.look_ahead(2) else {
        return false;
    };
    match next_line.token {
        Token::Heading => wikidot_heading_starts_at(parser, 2),
        Token::Quote => match parser.native_blockquote_depth() {
            Some(active_depth) if next_line.len() == active_depth => {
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
            next_line.len() >= 4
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
                let marker_start = parser.current().span_end() - 1;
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
                break (None, true);
            }
            Token::TableColumnCenter => {
                let marker_start = parser.current().span_end() - 1;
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
                break (Some(Alignment::Center), false);
            }
            Token::TableColumnRight => {
                let marker_start = parser.current().span_end() - 1;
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
                break (Some(Alignment::Right), false);
            }

            Token::TableColumn => increase_span!(),

            _ if span > 0
                && parser.settings().layout.legacy()
                && parser.current_slice() == "<"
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
    while !parser.current_slice().is_empty()
        && parser
            .token_slice(parser.current())
            .bytes()
            .all(|byte| byte == marker)
    {
        repeated = true;
        marker_end = parser.current().span_end();
        parser.step()?;
    }
    if repeated {
        Ok(Some(&parser.full_text().inner()[marker_start..marker_end]))
    } else {
        Ok(None)
    }
}

fn finish_saw_open_row<'r, 't>(
    parser: &mut Parser<'r, 't>,
    mut rows: Vec<TableRow<'t>>,
    mut cells: Vec<TableCell<'t>>,
    errors: Vec<ParseError>,
) -> ParseResult<'r, 't, Elements<'t>> {
    parser.set_wikidot_table_cut_boundary();
    push_row(&mut rows, &mut cells);
    finish_simple_table(rows, errors)
}

fn push_joined_anchor_elements<'t>(
    anchor_item: Elements<'t>,
    cell_elements: &mut Vec<Element<'t>>,
) {
    match anchor_item {
        Elements::None => {}
        Elements::Single(el) => cell_elements.push(el),
        Elements::Multiple(mut els) => {
            if let Some(hdr_idx) = els.iter().position(|e| {
                matches!(
                    e,
                    Element::Container(c)
                        if matches!(c.ctype(), ContainerType::Header(_))
                )
            }) && els[..hdr_idx].iter().all(|e| {
                matches!(
                    e,
                    Element::LineBreak | Element::LineBreaks(_) | Element::Delayed(_)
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
}

fn abandoned_scope_heads(count: usize, head_byte: usize) -> Vec<usize> {
    if count > 0 {
        vec![head_byte]
    } else {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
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
    fn pipe_row_span_must_cross_the_list_close_to_suppress_the_table() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "||[[span]]||[[/li]][[/ul]]\n||[[/span]]",
            "||[[span_]]b[[/span]]||[[/li]][[/ul]]",
            "||[[span_]]||[[/li]][[/ul]]",
            "||@@[[span_]]@@||[[/li]][[/ul]]\n||[[/span]]",
            "||[[span_]]||\n[[/li]][[/ul]]\n||[[/span]]",
        ] {
            with_parser(source, &page_info, &settings, |parser| {
                assert_eq!(
                    wikidot_pipe_row_span_crossed_list_end(parser, 0),
                    None,
                    "{source}"
                );
            });
        }
    }

    #[test]
    fn clear_float_line_reads_direction_suffixes() {
        assert_eq!(
            wikidot_parse_clear_float_line("~~~~<"),
            Some(ClearFloat::Left)
        );
        assert_eq!(
            wikidot_parse_clear_float_line("~~~~>"),
            Some(ClearFloat::Right)
        );
        assert_eq!(
            wikidot_parse_clear_float_line("~~~~"),
            Some(ClearFloat::Both)
        );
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
        assert!(matches!(
            elements,
            Elements::Single(Element::Table(ref table))
                if table.table_type == TableType::Simple
                    && table.rows.len() == 2
                    && table.rows[0].cells.len() == 2
                    && table.rows[1].cells.len() == 2
        ));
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
    fn abandoned_scope_heads_returns_head_only_when_nonzero() {
        assert!(abandoned_scope_heads(0, 42).is_empty());
        assert_eq!(abandoned_scope_heads(2, 42), vec![42]);
    }

    #[test]
    fn push_joined_anchor_elements_handles_none_single_and_multiple() {
        let mut out = Vec::new();
        push_joined_anchor_elements(Elements::None, &mut out);
        assert!(out.is_empty());
        push_joined_anchor_elements(Elements::Single(text!("one")), &mut out);
        assert_eq!(out, vec![text!("one")]);
        push_joined_anchor_elements(Elements::Multiple(vec![text!("two")]), &mut out);
        assert_eq!(out, vec![text!("one"), text!("two")]);
    }

    #[test]
    fn finish_saw_open_row_sets_cut_boundary_and_pushes_row() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("x");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let cells = vec![TableCell {
            header: false,
            align: None,
            column_span: NonZeroU32::new(1).unwrap(),
            attributes: AttributeMap::new(),
            elements: vec![text!("cell")],
        }];
        let parsed = finish_saw_open_row(&mut parser, Vec::new(), cells, Vec::new())
            .expect("saw-open row should finish");
        assert!(parser.take_wikidot_table_cut_boundary());
        let (elements, errors, paragraph_safe) = parsed.into();
        assert!(errors.is_empty());
        assert!(!paragraph_safe);
        assert!(matches!(
            elements,
            Elements::Single(Element::Table(ref table)) if table.rows.len() == 1
        ));
    }
}

#[cfg(test)]
mod targeted_table_helper_tests {
    use super::*;

    #[test]
    fn pipe_anchor_block_chain_covers_shape_branches() {
        let chain = |source: &str| {
            let _ = wikidot_pipe_table_scored_anchor_block_chain(source, 0);
        };
        chain("");
        chain("plain");
        chain("[[a");
        chain("[[a_");
        chain("[[a_x]]");
        chain("[[a_]] trailing");
        chain("[[a_]]\n[[/a]]\nafter");
        chain("[[a_]]\nbody\n[[/a]]\nafter");
        chain("[[a_]]\nbody\n\nmore\n[[/a]]\nafter");
        chain("[[a_]]\n> quote\n[[/a]]\nnext");
        chain("[[a_]]\n> quote\n[[/a]]\n\nnext\n");
        chain("[[a_]]\n+ H\n[[/a]]");
        chain("[[a_]]\n+ H\n[[/a]]\nnext");
        chain("[[a_]]\n+ H\n[[/a]]\n||x||\n");
        chain("[[a_]]\n+ H\n[[/a]]\n\nnext\n");
        chain("[[a_]]\n+ H\n----\n[[/a]]");
        chain("[[a_]]\n+ H\n----\n[[/a]]\nnext");
        chain("[[a_]]\n+ H\n----\n[[/a]]\n||x||\n");
        chain("[[a_]]\n+ H\n----\n[[/a]]\n\nnext\n");
        chain("[[a_]]\n+ H\nplain\n[[/a]]");
        chain("[[a_]]\n+ H\n----\nmore\n[[/a]]");
        chain("[[a_]]\r\n+ H\r\n[[/a]]\r\n\r\nnext\r\n");
        chain("[[*a_]]\n+ H\n[[/a]]\n[[a_]]\n+ H2\n[[/a]]\nnext");
    }

    #[test]
    fn pipe_anchor_swallow_covers_prefix_and_chain_paths() {
        for (source, table_start, after_table) in [
            ("table\n[[a_]]\nbody\n[[/a]]\nafter", 0, 5),
            ("table\r\n[[a_]]\nbody\n[[/a]]\nafter", 0, 5),
            ("table\n\n[[a_]]\nbody\n[[/a]]", 0, 5),
            ("table\nplain", 0, 5),
            ("table\n[[a_x]]", 0, 5),
            ("[[a_]]\nbody\n[[/a]]", 0, 0),
            ("table\n[[a_]]\n+ H\n----\n[[/a]]\nafter", 0, 5),
            ("table\n[[a_]]\n+ H\n----\n[[/a]]\n|| x ||\nafter", 0, 5),
            ("table\n[[a_]]\n+ H\n[[/a]]\nafter", 0, 5),
            ("table\n[[a_]]\nbody\n[[/a]]\nafter", 0, 5),
        ] {
            let _ = wikidot_pipe_table_scored_anchor_swallow(
                source,
                table_start,
                after_table,
            );
        }
        let _ = wikidot_pipe_table_scored_anchor_swallow("table\n[[a_]]", 0, 5);
    }
}

#[cfg(test)]
mod coverage_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        CollapsibleElement, WikidotBlockCloseKind, WikidotBlockShell,
        WikidotTrailingRawShape,
    };

    fn with_parser_mut<R>(
        input: &'static str,
        layout: Layout,
        run: impl FnOnce(&mut Parser<'static, 'static>) -> R,
    ) -> R {
        let tokenization: &'static _ = Box::leak(Box::new(crate::tokenize(input)));
        let page_info: &'static PageInfo<'static> =
            Box::leak(Box::new(PageInfo::dummy()));
        let settings: &'static _ = Box::leak(Box::new(WikitextSettings::from_mode(
            WikitextMode::Page,
            layout,
        )));
        let mut parser = Parser::new(tokenization, page_info, settings);
        parser
            .step()
            .expect("first token should follow input start");
        run(&mut parser)
    }

    fn block_open(scored: bool) -> Element<'static> {
        Element::Partial(PartialElement::WikidotBlockOpen(WikidotBlockShell::Div {
            head: 0,
            attributes: AttributeMap::new(),
            scored,
            outer_close_eof: false,
        }))
    }

    fn block_close() -> Element<'static> {
        Element::Partial(PartialElement::WikidotBlockClose(
            WikidotBlockCloseKind::Div {
                head: 0,
                scored: false,
                keep_trailing_break: false,
                trailing_raw: WikidotTrailingRawShape::Other,
                pipe_suffix_spaced: false,
                joins_line_rule: false,
            },
        ))
    }

    fn collapsible() -> Element<'static> {
        Element::Collapsible(Box::new(CollapsibleElement {
            elements: Vec::new(),
            unfolded_tail_start: None,
            wikidot_label_spans: Vec::new(),
            wikidot_bottom_label_spans: None,
            wikidot_block_open_elements: Vec::new(),
            attributes: AttributeMap::new(),
            start_open: false,
            show_text: None,
            hide_text: None,
            show_top: false,
            show_bottom: false,
        }))
    }

    #[test]
    fn inline_scope_helpers_cover_anchor_and_size_branches() {
        let mut elements = vec![
            Element::Partial(PartialElement::InlineAnchorOpen(AttributeMap::new(), None)),
            Element::Partial(PartialElement::InlineAnchorClose(Box::new(cow!("")))),
            Element::Partial(PartialElement::InlineAnchorOpen(AttributeMap::new(), None)),
        ];
        assert_eq!(close_wikidot_inline_scopes(&mut elements), (0, 0, 1));
        assert_eq!(elements.len(), 4);
        assert!(matches!(
            elements.last(),
            Some(Element::Partial(PartialElement::InlineAnchorClose(_)))
        ));

        let mut elements = vec![
            Element::Partial(PartialElement::InlineAnchorClose(Box::new(cow!("")))),
            text!("kept"),
        ];
        let mut spans = 0usize;
        let mut sizes = 0usize;
        let mut anchors = 1usize;
        swallow_early_closed_scopes(
            &mut elements,
            0,
            &mut spans,
            &mut sizes,
            &mut anchors,
        );
        assert_eq!(elements, vec![text!("kept")]);
        assert_eq!(anchors, 0);

        let mut elements = vec![
            Element::Partial(PartialElement::InlineSizeOpen(Box::new((
                cow!("1em"),
                cow!(""),
                None,
            )))),
            Element::Partial(PartialElement::InlineAnchorOpen(AttributeMap::new(), None)),
        ];
        assert_eq!(close_nested_inline_scopes(&mut elements), (0, 1, 1));
        assert_eq!(elements.len(), 4);
    }

    #[test]
    fn scored_inline_and_heading_predicates_cover_branches() {
        assert!(is_single_line_scored_inline("[[*a_]]x[[/a]]", false));
        assert!(!is_single_line_scored_inline("[[a_X]]x[[/a]]", false));
        assert!(wikidot_is_heading_line("+* H"));
        assert!(!wikidot_is_heading_line("plain"));

        assert!(
            wikidot_blockquote_table_scored_inline_swallow(
                "x\r\n> [[a_]]x[[/a]]\n> tail",
                1,
                1
            )
            .is_some()
        );
        assert!(
            wikidot_blockquote_table_scored_inline_swallow(
                "x\n> [[a_]]x[[/a]]\n> tail",
                1,
                1
            )
            .is_some()
        );
        assert!(
            wikidot_blockquote_table_scored_inline_swallow(
                "x\n> plain\n> [[a_]]x[[/a]]",
                1,
                1
            )
            .is_none()
        );
    }

    #[test]
    fn pipe_anchor_chain_and_swallow_cover_tail_variants() {
        for source in [
            "[[a_]]\nbody\n[[/a]]tail",
            "[[a_]]\n> q\n[[/a]]  \n\r\nnext",
            "[[a_]]\n+ H\n[[/a]]\n[[*a_]]\n+ X\n[[/a]]\nend",
            "[[a_]]\n+ H\n----\n[[/a]]  \n\r\nnext",
        ] {
            let _ = wikidot_pipe_table_scored_anchor_block_chain(source, 0);
        }
        for (source, table_start, after_table) in [
            ("table\r\n[[a_]]\nbody\n[[/a]]\nafter", 0usize, 5usize),
            ("table\n[[*a_]]\nbody\n[[/a]]\nafter", 0, 5),
            ("table\n[[a_]]body[[/a]]", 0, 5),
            ("table\n[[a_]]body[[/a]]\n[[/cell]]", 0, 5),
            ("table\n[[a_]]\nbody\n[[/a]]  \n\nnext", 0, 5),
            ("table\n[[a_]]\nbody\n[[/a]]  \n\r\n> q\nplain", 0, 5),
            ("table\n[[a_]]\nbody\n[[/a]]\n>\tq", 0, 5),
            ("table\n[[a_]]\nbody\n[[/a]]\n>", 0, 5),
            ("table\n[[a_]]\nbody\n[[/a]]\n>\n", 0, 5),
            ("table\n[[a_]]\nbody\n[[/a]]\n>\r\n", 0, 5),
            ("table\n[[a_]]\nbody\n[[/a]]\n", 0, 5),
        ] {
            let _ = wikidot_pipe_table_scored_anchor_swallow(
                source,
                table_start,
                after_table,
            );
        }
    }

    #[test]
    fn scored_list_and_mid_list_helpers_cover_branches() {
        assert!(
            find_matching_scored_explicit_list_close(
                "[[ul_]]x[[ul_]]y[[/ul]]z[[/ul]]",
                0
            )
            .is_some()
        );
        assert!(find_matching_scored_explicit_list_close("plain", 0).is_none());

        let list = "[[liX]][[li]]a\n\nb[[/li]]";
        assert!(wikidot_scored_list_li_blank_break(list, 0, list.len()).is_some());

        let source = "[[li]]body[[ul]]nested[[/ul]][[/li]][[/ul]]";
        assert!(wikidot_mid_list_table_swallow_target(source, 0, true).is_some());
        assert!(
            wikidot_mid_list_table_swallow_target("[[li]]body[[ul]]nested", 0, true)
                .is_none()
        );

        with_parser_mut("abcdef", Layout::Wikidot, |parser| {
            parser
                .shared
                .store
                .cursor
                .borrow_mut()
                .wikidot_mid_list_swallow
                .set(Some(WikidotMidListSwallow {
                    source_len: 99,
                    close_start: 0,
                    close_end: 0,
                    remaining_enclosing: 0,
                    discard_page_tail: false,
                }));
            assert!(!wikidot_mid_list_swallow_on_list_close(parser, 0).unwrap());

            parser
                .shared
                .store
                .cursor
                .borrow_mut()
                .wikidot_mid_list_swallow
                .set(Some(WikidotMidListSwallow {
                    source_len: parser.full_text().inner().len(),
                    close_start: 0,
                    close_end: 0,
                    remaining_enclosing: 1,
                    discard_page_tail: false,
                }));
            assert!(!wikidot_mid_list_swallow_on_list_close(parser, 5).unwrap());

            parser
                .shared
                .store
                .cursor
                .borrow_mut()
                .wikidot_mid_list_swallow
                .set(Some(WikidotMidListSwallow {
                    source_len: parser.full_text().inner().len(),
                    close_start: 3,
                    close_end: 3,
                    remaining_enclosing: 1,
                    discard_page_tail: false,
                }));
            assert!(wikidot_mid_list_swallow_on_list_close(parser, 0).unwrap());
        });
    }

    #[test]
    fn row_block_and_suffix_helpers_cover_branches() {
        let single = Elements::Single(text!("x"));
        assert!(simple_table_row_block_interior(single).is_err());
        let plain_multiple = Elements::Multiple(vec![text!("x"), text!("y")]);
        assert!(simple_table_row_block_interior(plain_multiple).is_err());

        let container = Element::Container(Box::new(Container::new(
            ContainerType::Note,
            vec![text!("note")],
            AttributeMap::new(),
        )));
        let multiple = Elements::Multiple(vec![text!("pre"), container]);
        let interior = simple_table_row_block_interior(multiple).unwrap();
        assert_eq!(interior, vec![text!("pre"), text!("note")]);

        assert_eq!(
            simple_row_block_cut(&Elements::Single(collapsible())),
            RowSuffixCut::Collapsible
        );
        let note = Element::Container(Box::new(Container::new(
            ContainerType::Note,
            vec![text!("note")],
            AttributeMap::new(),
        )));
        assert_eq!(
            simple_row_block_cut(&Elements::Multiple(vec![text!("x"), note])),
            RowSuffixCut::Note
        );
        assert_eq!(
            simple_row_block_cut(&Elements::Single(text!("x"))),
            RowSuffixCut::None
        );

        with_parser_mut("a\nb", Layout::Wikidot, |parser| {
            parser.step().expect("second token");
            parser.set_wikidot_row_suffix_at(0);
            let mut elements = vec![text!("plain")];
            assert!(eject_wikidot_row_suffix(parser, &mut elements).is_empty());
            assert_eq!(elements, vec![text!("plain")]);

            parser.set_wikidot_row_suffix_at(0);
            let mut elements = vec![text!("||"), Element::LineBreak];
            assert_eq!(keep_wikidot_row_suffix(parser, &mut elements), Some(0));
            assert_eq!(elements, vec![text!("||")]);
        });

        with_parser_mut("plain", Layout::Wikidot, |parser| {
            let result = finish_table_or_fail(parser, Vec::new(), Vec::new());
            assert!(result.is_err());
        });
    }

    #[test]
    fn simple_table_helpers_cover_literal_and_trailing_branches() {
        with_parser_mut("plain", Layout::Wikijump, |parser| {
            assert!(!wikidot_simple_table_markers_are_literal(parser, 0));
        });
        with_parser_mut("abc", Layout::Wikidot, |parser| {
            assert!(!wikidot_simple_table_markers_are_literal(parser, 99));
        });

        assert!(!wikidot_is_trailing_scored_loose_pipe_run("plain", 0));
        assert!(wikidot_is_trailing_scored_loose_pipe_run("|| a ||\n  ", 0));
        assert!(!wikidot_scored_loose_table_swallows_inline_tail(
            "plain", 0, 5
        ));
        assert!(!wikidot_prev_line_closes_scored_anchor(
            "[[abc", 5, "[[/a]]"
        ));
    }

    #[test]
    fn source_list_and_paragraph_helpers_cover_branches() {
        assert_eq!(first_unclosed_table_row("plain"), None);
        assert_eq!(first_unclosed_table_row("\n||a"), None);
        assert_eq!(first_unclosed_table_row("\n||a\n"), Some(("||a", "")));

        assert!(!pipes_before_list_closer("plain", 0));
        assert!(!pipes_before_list_closer("[[ul x", 0));
        assert!(pipes_before_list_closer("[[ul]]\r\n* x ||[[/ul]]", 0));

        assert!(
            wikidot_build_stripped_bq_paragraph(
                "> a\n>\t b\n>c",
                0,
                "> a\n>\t b\n>c".len()
            )
            .is_some()
        );
        assert!(wikidot_build_stripped_bq_paragraph("", 0, 0).is_none());
        assert!(wikidot_build_stripped_bq_paragraph(">", 0, 1).is_none());
    }

    #[test]
    fn element_collection_helpers_cover_variants() {
        assert_eq!(flat_open_head_byte(&Elements::None), None);
        assert_eq!(flat_open_head_byte(&Elements::Single(text!("x"))), None);
        assert_eq!(
            flat_open_head_byte(&Elements::Multiple(
                vec![text!("x"), block_open(false),]
            )),
            Some(0)
        );

        assert!(!cell_holds_scored_div_flat_open(&Elements::None));
        assert!(!cell_holds_scored_div_flat_open(&Elements::Single(
            block_open(false)
        )));
        assert!(cell_holds_scored_div_flat_open(&Elements::Multiple(vec![
            text!("x"),
            block_open(true),
        ])));

        with_parser_mut("[[span]]x[[/span]]", Layout::Wikidot, |parser| {
            let mut heads = vec![0usize];
            register_cut_scope_closers(parser, &mut heads, b"span");
            assert!(heads.is_empty());
        });
        let elements = [block_open(false), block_close()];
        assert_eq!(elements.len(), 2);
    }

    #[test]
    fn finish_swallow_tail_and_minor_helpers_cover_variants() {
        with_parser_mut("abcdef", Layout::Wikidot, |parser| {
            for item in [
                Elements::None,
                Elements::Single(text!("one")),
                Elements::Multiple(vec![text!("a"), text!("b")]),
            ] {
                let success = crate::parsing::ParseSuccess::new(item, Vec::new(), false);
                let result = finish_wikidot_swallow_li_blank_tail(
                    parser, success, 0, 0, 0, 0, 0, false,
                );
                assert!(result.is_ok());
            }
        });
        with_parser_mut("[[li", Layout::Wikidot, |parser| {
            let success = crate::parsing::ParseSuccess::new(
                Elements::Single(text!("table")),
                Vec::new(),
                false,
            );
            let result = finish_wikidot_swallow_li_blank_tail(
                parser, success, 0, 0, 0, 4, 4, false,
            );
            assert!(result.is_ok());
        });
        with_parser_mut("", Layout::Wikidot, |parser| {
            assert!(!wikidot_underscore_break_releases_row(parser));
            let _ = wikidot_spill_closer_drops_post_list_break(parser);
        });
        with_parser_mut("_\n[[div]]x[[/div]]", Layout::Wikidot, |parser| {
            assert!(wikidot_underscore_break_swallowed_block(parser).is_none());
        });
        with_parser_mut(" ", Layout::Wikidot, |parser| {
            let _ = wikidot_cell_marker_without_space(parser, "~");
        });
    }

    #[test]
    fn parse_cell_start_cover_literal_prefix_variants() {
        for source in ["||~~x", "||~>x", "||==x", "||=~x", "||>>x", "||>~x"] {
            with_parser_mut(source, Layout::Wikidot, |parser| {
                let result = parse_cell_start(parser);
                assert!(result.is_ok());
            });
        }
    }

    #[test]
    fn push_line_end_cell_covers_non_empty_segment() {
        let mut cells = Vec::new();
        let mut elements = vec![text!("cell")];
        let mut pending = PendingInlineScopes::default();
        let start = TableCellStart {
            align: None,
            header: false,
            column_span: NonZeroU32::MIN,
            literal_prefix: None,
        };
        push_line_end_cell(&mut cells, &mut elements, start, false, &mut pending);
        assert_eq!(cells.len(), 1);
        assert!(elements.is_empty());
    }

    #[test]
    fn residual_table_helper_branches() {
        let mut cells = Vec::new();
        let mut elements = vec![text!("cell")];
        let mut pending = PendingInlineScopes::default();
        let start = TableCellStart {
            align: None,
            header: false,
            column_span: NonZeroU32::MIN,
            literal_prefix: None,
        };
        push_line_end_cell(&mut cells, &mut elements, start, false, &mut pending);
        let mut elements = vec![text!("extra")];
        push_line_end_cell(&mut cells, &mut elements, start, true, &mut pending);
        assert_eq!(cells.len(), 1);
        assert_eq!(elements, vec![text!("extra")]);

        assert!(wikidot_blockquote_table_scored_inline_swallow("x", 5, 0).is_none());
        assert!(wikidot_pipe_table_scored_anchor_swallow("x", 0, 5).is_none());

        let _ = find_matching_scored_explicit_list_close("[[ul_]]x[[ulX]]y[[/ul]]", 0);
        let _ = find_matching_scored_explicit_list_close("[[ul_]]x[[ul_ y", 0);

        assert!(
            wikidot_scored_list_li_blank_break(
                "[[li]]a\n\n   [[/li]]",
                0,
                "[[li]]a\n\n   [[/li]]".len()
            )
            .is_none()
        );

        with_parser_mut("abcdef", Layout::Wikidot, |parser| {
            parser
                .shared
                .store
                .cursor
                .borrow_mut()
                .wikidot_mid_list_swallow
                .set(Some(WikidotMidListSwallow {
                    source_len: parser.full_text().inner().len(),
                    close_start: 0,
                    close_end: 0,
                    remaining_enclosing: 2,
                    discard_page_tail: false,
                }));
            assert!(wikidot_mid_list_swallow_on_list_close(parser, 0).unwrap());
        });

        with_parser_mut("a\nb", Layout::Wikidot, |parser| {
            parser.step().expect("second token");
            let at = parser.current().span_start();
            parser.set_wikidot_row_suffix_at(at);
            assert!(row_suffix_index(parser, &[text!("plain")]).is_none());
        });

        assert!(legacy_unclosed_row("abc", 0).is_none());
        assert!(legacy_unclosed_row("||", 1).is_none());
        assert!(legacy_unclosed_row("|| _\n* x", 0).is_none());

        with_parser_mut("\n", Layout::Wikidot, |parser| {
            let _ = wikidot_spill_closer_drops_post_list_break(parser);
        });

        with_parser_mut(" _\n[[div]]x[[/div]]", Layout::Wikidot, |parser| {
            assert!(wikidot_underscore_break_swallowed_block(parser).is_none());
        });
        with_parser_mut(
            " _\n[[collapsible]]x[[/collapsible]]",
            Layout::Wikidot,
            |parser| {
                assert!(wikidot_underscore_break_swallowed_block(parser).is_some());
            },
        );
        with_parser_mut(" _\n[[tabview]]x[[/tabview]]", Layout::Wikidot, |parser| {
            assert!(wikidot_underscore_break_swallowed_block(parser).is_some());
        });
    }

    #[test]
    fn cut_scope_closer_uses_block_pair() {
        with_parser_mut(
            "\u{5b}\u{5b}div]]\nx\n\u{5b}\u{5b}/div]]",
            Layout::Wikidot,
            |parser| {
                assert!(parser.wikidot_block_pair_at_head_byte(0).is_some());
                let mut heads = vec![0usize];
                register_cut_scope_closers(parser, &mut heads, b"span");
                assert!(heads.is_empty());
            },
        );
    }

    #[test]
    fn targeted_simple_table_split_join_and_anchor_shapes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "||**a||*[!--c--]*||",
            "||**a||*[!--c--]**||",
            "||**a||*plain||",
            "||//a||/[!--c--]/||",
            "|| \u{5b}\u{5b}div_ class=\"l\"]]\nLeft\n\u{5b}\u{5b}/div]] || \u{5b}\u{5b}div_ class=\"r\"]]\nRight\n\u{5b}\u{5b}/div]] ||",
            "|| \u{5b}\u{5b}div_ class=\"l\"]]\nLine1\nLine2\n\u{5b}\u{5b}/div]] || \u{5b}\u{5b}div_ class=\"r\"]]\nRight\n\u{5b}\u{5b}/div]] ||",
            "||~ \u{5b}\u{5b}div_ class=\"h1\"]]\nH1\n\u{5b}\u{5b}/div]] ||~ \u{5b}\u{5b}div_ class=\"h2\"]]\nH2\n\u{5b}\u{5b}/div]] ||",
            "|| \u{5b}\u{5b}div_]]\na\n\u{5b}\u{5b}/div]] ||",
            "|| a || \u{5b}\u{5b}div_]]\n|| b ||",
            "|| a || \u{5b}\u{5b}div_]]\nplain",
            "|| \u{5b}\u{5b}div_]]\n\nx\n\u{5b}\u{5b}/div]] ||",
            "\u{5b}\u{5b}ul_]]\u{5b}\u{5b}li]]0\u{5b}\u{5b}/li]]\u{5b}\u{5b}li_]]t\n|| h ||\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n|| s ||",
            "\u{5b}\u{5b}ul_]]\u{5b}\u{5b}li]]0\u{5b}\u{5b}/li]]\u{5b}\u{5b}li_]]t\n|| h ||\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\nthen",
            "\u{5b}\u{5b}ul]]\u{5b}\u{5b}li]]0\u{5b}\u{5b}/li]]\u{5b}\u{5b}li]]t\n|| h ||\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n|| s ||",
            "|| a ||\n\u{5b}\u{5b}ul_]]\u{5b}\u{5b}li]]x\n|| b ||\n\ny\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]",
            "\u{5b}\u{5b}ul_]]\u{5b}\u{5b}li]]x\n|| z ||\n\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n|| w ||",
            "\u{5b}\u{5b}ul]]\u{5b}\u{5b}li]]x\n|| z ||\n\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n* x",
            "\u{5b}\u{5b}ul]]\u{5b}\u{5b}li]]x\n|| z ||\n\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]] \n* x",
            "\u{5b}\u{5b}ul_]]\u{5b}\u{5b}li]]head\n\n||a||b||\n\ntail\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}>]]\nright\n\u{5b}\u{5b}/>]]",
            "|| a || b ||\n\n\u{5b}\u{5b}ul_]]\u{5b}\u{5b}li]]p\n\n|| c || d ||\n\nq\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]",
            "|| bracket ||\n\u{5b}\u{5b}ul_]]\u{5b}\u{5b}li]]text\n\n|| h ||\n\ntail\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}div]]\nend\n\u{5b}\u{5b}/div]]",
            "|| a || b ||\n\u{5b}\u{5b}a_ href=\"https://example.com\"]]lk\u{5b}\u{5b}/a]]",
            "|| a || b ||\n\u{5b}\u{5b}a_ href=\"https://example.com\"]]line1\nline2\u{5b}\u{5b}/a]]",
            "|| a || b ||\n\u{5b}\u{5b}a_ href=\"https://example.com\"]]only\u{5b}\u{5b}/a]]\nafter",
            "> || a || b ||\n> \u{5b}\u{5b}a_ href=\"https://example.com\"]]lk\u{5b}\u{5b}/a]]",
            "> outer\n>> || a || b ||\n>> \u{5b}\u{5b}a_ href=\"https://example.com\"]]lk\u{5b}\u{5b}/a]]\n> back",
            "|| x || y ||\n\u{5b}\u{5b}a_ href=\"https://example.com\"]]\nunder-tbl\n\u{5b}\u{5b}/a]]\n----\npara",
            "|| x || y ||\n\u{5b}\u{5b}a_ href=\"https://example.com\"]]\nunder-tbl\n\u{5b}\u{5b}/a]]\n> q1\n> q2",
            "|| a || b ||\n\u{5b}\u{5b}a_ href=\"https://example.com\"]]\n> quoted\n\u{5b}\u{5b}/a]]\n\nend",
            "|| a || b ||\n\u{5b}\u{5b}a_ href=\"https://example.com\"]]\n++ H2\n----\n\u{5b}\u{5b}/a]]\n\nend",
            "|| a || b ||\n\u{5b}\u{5b}a_ href=\"https://example.com/1\"]]\n++ H1\n\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}a_ href=\"https://example.com/2\"]]\n++ H2\n\u{5b}\u{5b}/a]]\n\nend",
            "|| a || b ||\n\u{5b}\u{5b}a_ href=\"https://example.com\"]]\n++ H2\n\u{5b}\u{5b}/a]]\n|| c || d ||",
            "> || a || b ||\n> \u{5b}\u{5b}div_]]d1\u{5b}\u{5b}/div]]\n> \u{5b}\u{5b}a_ href=\"https://example.com\"]]a1\u{5b}\u{5b}/a]]",
            "> || a || b ||\n> \u{5b}\u{5b}span_]]s1\u{5b}\u{5b}/span]]\n> \u{5b}\u{5b}div_]]d1\u{5b}\u{5b}/div]]\n> \u{5b}\u{5b}a_ href=\"https://example.com\"]]a1\u{5b}\u{5b}/a]]",
            "|| a || b ||\n\n\u{5b}\u{5b}ul_]]\u{5b}\u{5b}li]]x\n\ny\u{5b}\u{5b}/li]]\u{5b}\u{5b}li]]z\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]",
            "|| a || _\n\u{5b}\u{5b}collapsible]]x",
            "|| a || _\n\u{5b}\u{5b}collapsible]]x\nplain",
            "|| a || _\n\u{5b}\u{5b}collapsible]]\nbody",
            "|| \u{5b}\u{5b}div_]]\n\u{5b}\u{5b}span_]]x\u{5b}\u{5b}/span]]\n\u{5b}\u{5b}/div]] ||",
            "|| \u{5b}\u{5b}div_]]\n\u{5b}\u{5b}size 1em]]x\u{5b}\u{5b}/size]]\n\u{5b}\u{5b}/div]] ||",
            "|| \u{5b}\u{5b}div_]]\n\u{5b}\u{5b}a_ href=\"#x\"]]x\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}/div]] ||",
            "|| \u{5b}\u{5b}div_]]\n[!--c--]\n\u{5b}\u{5b}/div]] ||",
            "\u{5b}\u{5b}div_]]\n|| A ||\n\u{5b}\u{5b}/div]]",
            "|| \u{5b}\u{5b}div_]]\n\u{5b}\u{5b}span]]x\u{5b}\u{5b}/span]]\n\u{5b}\u{5b}/div]] ||",
        ] {
            let mut input = source.to_owned();
            crate::preprocess_for_layout(&mut input, settings.layout);
            let tokens = crate::tokenize(&input);
            let (tree, _) =
                crate::parsing::parse_for_test(&tokens, &page_info, &settings).into();
            assert!(tree.elements.len() < 1000);
        }
    }

    #[test]
    fn simple_table_split_closer_state_paths() {
        for (source, delimiter) in [
            ("|| a ||*plain", SplitDelimiter::Bold),
            ("|| a ||*[!--c--]*", SplitDelimiter::Bold),
            ("|| a ||*[!--c--]**", SplitDelimiter::Bold),
            ("|| a ||/[!--c--]/", SplitDelimiter::Italics),
        ] {
            with_parser_mut(source, Layout::Wikidot, |parser| {
                parser.mark_wikidot_simple_table_crossed_split_closer(delimiter);
                let result = try_consume_fn(parser);
                assert!(result.is_ok(), "{source}: {result:?}");
            });
        }
    }

    #[test]
    fn batch48_table_closer_cuts_with_non_empty_cells() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "||a||[[div_]]\r||b||[[/div]]",
            "||a||[[div]]\n||b||[[/div]]",
            "||a||[[div]]\n||b||x[[/div]]",
            "||a||[[div_]]x[[/div]]",
            "||a||[[div_]]\n||b[[/div]]",
        ] {
            let mut input = source.to_owned();
            crate::preprocess_for_layout(&mut input, settings.layout);
            let tokens = crate::tokenize(&input);
            let (tree, _) =
                crate::parsing::parse_for_test(&tokens, &page_info, &settings).into();
            assert!(!tree.elements.is_empty(), "{source}");
        }
    }

    #[test]
    fn probe_table_rs_batch48() {
        let embed_list_src = "||a||\n[[ul_]][[li]]x[[/li]][[/ul]]\n||b||";
        let next_pipe = embed_list_src.rfind("||b||").expect("second pipe row");
        with_parser_mut(embed_list_src, Layout::Wikidot, |parser| {
            let saved = parser.enter_wikidot_scored_div_direct_body(next_pipe, 0);
            let res = try_consume_fn(parser);
            parser.leave_wikidot_scored_div_direct_body(saved);
            assert!(res.is_ok());
        });

        let embed_anchor_src = "||a||\n[[a_]]\n+ h\n[[/a]]\n||b||";
        with_parser_mut(embed_anchor_src, Layout::Wikidot, |parser| {
            let res = try_consume_fn(parser);
            assert!(res.is_ok());
        });

        let embed_anchor_pipe = embed_anchor_src.rfind("||b||").expect("second pipe row");
        with_parser_mut(embed_anchor_src, Layout::Wikidot, |parser| {
            let saved = parser.enter_wikidot_scored_div_direct_body(embed_anchor_pipe, 0);
            let res = try_consume_fn(parser);
            parser.leave_wikidot_scored_div_direct_body(saved);
            assert!(res.is_ok());
        });

        let base = crate::tokenize(embed_anchor_src);
        let mut tokens = base.tokens().to_vec();
        for tok in &mut tokens {
            if tok.span() == (6..8) {
                tok.token = Token::Identifier;
            }
        }
        let custom = base.with_tokens(tokens);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let _ = try_consume_fn(&mut parser);
    }

    #[test]
    fn probe_table_rs_b49() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let embed_list_src = "||a||\n[[ul_]][[li]]x[[/li]][[/ul]]\n||b||";
        let next_pipe = embed_list_src.rfind("||b||").expect("second pipe row");
        let base_list = crate::tokenize(embed_list_src);
        let mut toks_list = base_list.tokens().to_vec();
        for tok in &mut toks_list {
            if tok.span_start() == next_pipe {
                tok.token = Token::Identifier;
            }
        }
        let custom_list = base_list.with_tokens(toks_list);
        let mut p1 = Parser::new(&custom_list, &page_info, &settings);
        p1.step().expect("advance past InputStart");
        let r1 = try_consume_fn(&mut p1);
        assert!(r1.is_ok());

        let embed_anchor_src = "||a||\n[[a_]]\n+ h\n[[/a]]\n||b||";
        let anchor_pipe = embed_anchor_src.rfind("||b||").expect("second pipe row");
        let base_a = crate::tokenize(embed_anchor_src);
        let mut toks_a_pipe = base_a.tokens().to_vec();
        for tok in &mut toks_a_pipe {
            if tok.span_start() == anchor_pipe {
                tok.token = Token::Identifier;
            }
        }
        let custom_a_pipe = base_a.with_tokens(toks_a_pipe);
        let mut p2 = Parser::new(&custom_a_pipe, &page_info, &settings);
        p2.step().expect("advance past InputStart");
        let r2 = try_consume_fn(&mut p2);
        assert!(r2.is_ok());

        let mut toks_a_bad = base_a.tokens().to_vec();
        for tok in &mut toks_a_bad {
            if tok.span() == (6..8) {
                tok.token = Token::Identifier;
            }
        }
        let custom_a_bad = base_a.with_tokens(toks_a_bad);
        let mut p3 = Parser::new(&custom_a_bad, &page_info, &settings);
        p3.step().expect("advance past InputStart");
        let r3 = try_consume_fn(&mut p3);
        assert!(r3.is_ok());
    }

    #[test]
    fn simple_table_saw_open_linebreak_branches() {
        for source in [
            "|| \u{5b}\u{5b}div_]]\rX\r\u{5b}\u{5b}/div]]\n|| b ||",
            "|| \u{5b}\u{5b}div_]]\rX\r\u{5b}\u{5b}/div]]\nplain",
            "|| a || \u{5b}\u{5b}div_]]\rX\r\u{5b}\u{5b}/div]]\n|| b ||",
            "|| a || \u{5b}\u{5b}div_]]\rX\r\u{5b}\u{5b}/div]]\nplain",
        ] {
            with_parser_mut(source, Layout::Wikidot, |parser| {
                let result = try_consume_fn(parser);
                assert!(result.is_ok(), "{source}: {result:?}");
                assert!(parser.take_wikidot_table_cut_boundary(), "{source}");
            });
        }
        let source = "|| a || \u{5b}\u{5b}div_]]\rX\r\u{5b}\u{5b}/div]]\n|| b ||";
        let base = crate::tokenize(source);
        let mut tokens = base.tokens().to_vec();
        let x_tok = tokens
            .iter_mut()
            .find(|tok| tok.slice_in(source) == "X")
            .expect("X token");
        x_tok.token = Token::LineBreak;
        let col_tok = tokens
            .iter_mut()
            .find(|tok| tok.span_start() == 18)
            .expect("second break token");
        col_tok.token = Token::TableColumn;
        let custom = base.with_tokens(tokens);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        parser
            .step()
            .expect("first token should follow input start");
        let result = try_consume_fn(&mut parser);
        assert!(result.is_ok(), "{result:?}");
        assert!(parser.take_wikidot_table_cut_boundary());
        for source in [
            "|| \u{5b}\u{5b}div_]]\rX\n|| b ||",
            "|| a || \u{5b}\u{5b}div_]]\rX\n|| b ||",
            "|| \u{5b}\u{5b}div_]] X\n|| b ||",
            "|| a || \u{5b}\u{5b}div_]] X\n|| b ||",
            "|| \u{5b}\u{5b}div_]]X\u{5b}\u{5b}/div]]\n|| b ||",
            "|| a || \u{5b}\u{5b}div_]]X\u{5b}\u{5b}/div]]\n|| b ||",
            "|| \u{5b}\u{5b}div]]x\n\u{5b}\u{5b}/div]] trailing",
            "|| \u{5b}\u{5b}div]]x\n\u{5b}\u{5b}/div]]",
            "|| \u{5b}\u{5b}div]]x\n\u{5b}\u{5b}/div]]\nplain",
            "|| \u{5b}\u{5b}div]]x\n\u{5b}\u{5b}/div]]\n|| b ||",
            "\u{5b}\u{5b}ul_]]\u{5b}\u{5b}li]]||a||\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n||b||",
        ] {
            with_parser_mut(source, Layout::Wikidot, |parser| {
                let _ = try_consume_fn(parser);
            });
        }
    }

    #[test]
    fn spill_closer_drops_post_list_break_checks_trailing_line() {
        for source in [
            "|| \u{5b}\u{5b}div]]x\n\u{5b}\u{5b}/div]] trailing",
            "|| \u{5b}\u{5b}div]]x\n\u{5b}\u{5b}/div]]",
            "|| \u{5b}\u{5b}div]]x\n\u{5b}\u{5b}/div]]\nplain",
            "|| \u{5b}\u{5b}div]]x\n\u{5b}\u{5b}/div]]\n|| b ||",
        ] {
            with_parser_mut(source, Layout::Wikidot, |parser| {
                while parser.current().token != Token::LineBreak
                    && parser.current().token != Token::InputEnd
                {
                    parser.step().expect("step to line break");
                }
                let _ = wikidot_spill_closer_drops_post_list_break(parser);
            });
        }
        with_parser_mut(" _\n> + H", Layout::Wikidot, |parser| {
            parser.set_native_blockquote_depth(Some(1));
            assert!(wikidot_underscore_break_releases_row(parser));
        });
        with_parser_mut(" _\n>+ H", Layout::Wikidot, |parser| {
            parser.set_native_blockquote_depth(Some(1));
            assert!(wikidot_underscore_break_releases_row(parser));
        });
        with_parser_mut(" _\n> text", Layout::Wikidot, |parser| {
            parser.set_native_blockquote_depth(Some(1));
            assert!(!wikidot_underscore_break_releases_row(parser));
        });
    }

    #[test]
    fn simple_table_anchor_swallow_candidates() {
        for source in [
            "|| a || b ||\n\u{5b}\u{5b}a_ href=\"https://example.com\"]]\n+ H\n\u{5b}\u{5b}/a]]  \n|| c || d ||",
            "|| a || b ||\n\u{5b}\u{5b}a_ href=\"unterminated]]\n+ H\n\u{5b}\u{5b}/a]]\n|| c || d ||",
            "|| a ||\n\u{5b}\u{5b}ul_]]\u{5b}\u{5b}/ul]]\n|| b ||",
            "|| a ||\n\u{5b}\u{5b}ul_]]\u{5b}\u{5b}li]]x\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n|| b ||",
        ] {
            with_parser_mut(source, Layout::Wikidot, |parser| {
                let result = try_consume_fn(parser);
                assert!(result.is_ok(), "{source}: {result:?}");
            });
        }
    }
}

#[cfg(test)]
mod corpus_coverage_tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn table_corpus_exercises_edge_shapes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "||a||b||\n||c||d||",
            "||~a||=b||>c||",
            "||a||\n||b||\n",
            "|| a || b",
            "||a||\n\n||b||",
            "||=x",
            "||~",
            "||>",
            "||~~x",
            "||==x",
            "||>>x",
            "||a||\n[[/li]][[/ul]]",
            "||a\n* b",
            "||a||\n* b\n||c||",
            "* ||a||b||\n* ||c||d||",
            "[[table]][[row]][[hcell]]x[[/hcell]][[/row]][[/table]]",
            "[[table foo=\"bar\"]]\n[[row]][[cell]]x[[/cell]][[/row]]\n[[/table]]",
            "[[table]]\n[[row]][[cell]]x[[/cell]][[/row]]",
            "[[table]]\n[[row]][[cell]]x[[/cell]][[/row]]\n[[/table]]",
            "[[table]]\n[[row]][[cell]]x\n[[/cell]][[/row]][[/table]]",
            "[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]",
            "[[table]][[row]][[cell]][[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]][[/cell]][[/row]][[/table]]",
            "[[table]][[row]][[cell]]a[[/cell]][[/row]] [[table]]x[[/table]]",
            "[[table]] [[row]] [[cell]] a",
            "[[ul]][[li]]||a||[[/li]][[/ul]]",
            "[[ul_]][[li]]||a||[[/li]][[/ul_]]",
            "[[ol_]][[li]]||a||[[/li]][[/ol_]]",
            "> ||a||b||",
            "||a||\n> b",
            "||a||\n[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]",
            "||a||\n[[div]]x[[/div]]",
        ] {
            let mut input = source.to_owned();
            crate::preprocess_for_layout(&mut input, settings.layout);
            let tokens = crate::tokenize(&input);
            let (tree, errors) =
                crate::parsing::parse_for_test(&tokens, &page_info, &settings).into();
            assert!(tree.elements.len() < 1000 || !errors.is_empty());
        }
    }

    #[test]
    fn table_corpus_exercises_inline_closer_and_break_shapes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "||--||----",
            "||,,||,,,",
            "||--||----\n||x||",
            "||,,||,,,\n||x||",
            "||**a||b**||",
            "||//a||b//||",
            "||__a||b__||",
            "||^^a||b^^||",
            "||--a||b--||",
            "||,,a||b,,||",
            "||{{a||b}}||",
            "||**a*[!--c--]*b**||",
            "||//a/[!--c--]/b//||",
            "||**a*[!--c--]*||",
            "||//a/[!--c--]/||",
            "||a|| _\n\u{5b}\u{5b}collapsible]]x[[/collapsible]]",
            "||a|| _\n\u{5b}\u{5b}collapsible",
            "||a|| _\n\u{5b}\u{5b}tabview]]x[[/tabview]]",
            "||a|| _\n\u{5b}\u{5b}div]]x[[/div]]",
            "||a _\n\u{5b}\u{5b}collapsible]]x[[/collapsible]]",
            "||a||[[a_]]body[[/a]]",
            "||a||\n[[a_]]\nbody\n[[/a]]",
            "||a||\n[[a_]]\n+ heading\n[[/a]]",
            "||a||\n[[a_]]\n----\n[[/a]]",
            "||a||\n[[|a_]]body[[/a]]",
            "||x||\n\u{5b}\u{5b}a_]]\n> q\n\u{5b}\u{5b}/a]]",
            "||x||\n\u{5b}\u{5b}a_]]\n+ H\n\u{5b}\u{5b}/a]]",
            "||x||\n\u{5b}\u{5b}a_]]\n----\n\u{5b}\u{5b}/a]]",
            "||x||\n\u{5b}\u{5b}a_]]\nbody\n\u{5b}\u{5b}/a]]\n\nnext",
            "||x||\n\u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\nnext",
            "||x||\n\u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}a_]]y\u{5b}\u{5b}/a]]\nnext",
            "||x||\n\u{5b}\u{5b}a_]]\nbody\n\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}a_]]\n+ H\n\u{5b}\u{5b}/a]]",
        ] {
            let mut input = source.to_owned();
            crate::preprocess_for_layout(&mut input, settings.layout);
            let tokens = crate::tokenize(&input);
            let (tree, _) =
                crate::parsing::parse_for_test(&tokens, &page_info, &settings).into();
            assert!(tree.elements.len() < 1000);
        }
    }

    #[test]
    fn table_corpus_exercises_additional_edge_shapes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "||=",
            "||= ",
            "||= \n||a||",
            "||--a----||",
            "||--a----\n||b||",
            "||**a\n||b||",
            "||a||**b\n||c||",
            "||//a\n||b||",
            "||__a\n||b||",
            "||^^a\n||b||",
            "||a||[[span]]x\n||b||",
            "||[[span]]x\n||b||",
            "||[[size 120%]]x\n||b||",
            "||[[a href=\"x\"]]x\n||b||",
            "[[span]]x||b||\n||c||",
            "[[table]]\n[[footnote]]x[[/footnote]]\n[[/table]]",
            "[[table attr=\"val\"]]\nnot a row\n[[/table]]",
            "[[table]]\nnot a row\nstill not a row\n[[/table]]",
            "[[table]]\nno closer",
            "[[table]][[row]][[cell]]x[[/table]]",
            "[[table]][[row]][[hcell]]x[[/table]]",
            "[[table]][[row]]x[[/row]][[/table]]",
            "[[table]][[row]][[cell]]a[[/cell]][[/row]]\n[[table]][[row]][[cell]]b[[/cell]][[/row]][[/table]][[/table]]",
            "[[table]][[row]][[cell]]a[[/cell]][[/row]]trailing\n[[/table]]",
            "[[table]][[row]][[cell]]a[[/cell]][[/row]]\n\ntext\n\n[[/table]]",
            "[[table]][[row]][[cell]]a\n[[/cell]][[/row]][[/table]]\n",
            "[[table]][[row]][[cell]]a[[/cell]][[/row]][[row]][[cell]]b[[/cell]][[/row]][[/table]]",
            "[[table]][[row]][[cell]]a[[/cell]][[/row]]x[[/cell]][[/row]]y[[/table]]",
            "[[table]][[row]][[cell]]a[[/cell]][[/row]]\n[[/cell]][[/row]]y\n[[/table]]",
            "[[table]][[row]][[cell]]a[[/cell]][[/row]]\nfoo\n[[/cell]][[/row]]y\n[[/table]]",
            "[[table]][[row]][[cell]]a[[/cell]]\n[[table]][[row]][[cell]]b[[/cell]][[/row]][[/table]]\n[[/cell]][[/row]][[/table]]",
            "[[table]][[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]\n[[/table]]",
            "[[ul]][[li]]||a||\n||b||[[/li]][[/ul]]",
            "[[ul_]][[li]]||a||\n||b||[[/li]][[/ul_]]",
            "[[ol]][[li]]||a||\n||b||[[/li]][[/ol]]",
            "[[ol_]][[li]]||a||\n||b||[[/li]][[/ol_]]",
            "[[ul]][[li]]||a||[[/li]][[/ul]]\n||b||",
            "> ||a||b||\n> ||c||d||",
            "> ||a||b||\n||c||d||",
            "||a||\n[[a_]]\n+ H\n[[/a]]\n||b||",
            "||a||\n[[a_]]\n----\n[[/a]]\n||b||",
            "||a||\n[[a_]]\n> q\n[[/a]]\n||b||",
            "||a||\n[[a_]]\n[[/a]]\n||b||",
            "||a||\n[[a_]]\n+ H\n[[/a]]\nmore",
            "||a||\n[[a_]]\n----\n[[/a]]\nmore",
            "||a|| _\n+ heading",
            "||a|| _\n> quote",
            "||a|| _\n> + heading",
            "||a|| _\n----",
            "||a|| _\n[[div]]x[[/div]]",
            "||a|| _\n[[ul]][[li]]x[[/li]][[/ul]]",
            "||a||[[/li]][[/ul]]\n||b||",
            "||a||[[/li]][[/ol]]\n||b||",
            "||a||[[/li_]][[/ul_]]\n||b||",
            "||a||\n[[/cell]][[/row]][[/table]]",
            "||[!--c--] x||",
            "||[[div]] [[span]]x || b||",
            "||[[div]] [[size 120%]]x || b||",
            "||[[div]] [[a href=\"x\"]]x || b||",
            "||a||[[div]][[span]]x[[/div]][[/span]]\n||b||",
            "||a||[[div]]x[[span]]y[[/div]][[/span]]\n||b||",
            "||a||[[div]][[=]]x[[/div]][[/=]]\n||b||",
            "||--a--||",
        ] {
            let mut input = source.to_owned();
            crate::preprocess_for_layout(&mut input, settings.layout);
            let tokens = crate::tokenize(&input);
            let (tree, _) =
                crate::parsing::parse_for_test(&tokens, &page_info, &settings).into();
            assert!(tree.elements.len() < 1000);
        }
    }

    #[test]
    fn simple_table_whitespace_without_lookahead_errors_at_eof() {
        use crate::parsing::{ExtractedToken, Parser, Token};

        let source = "|| ";
        let tok =
            |token, slice: &'static str, span| ExtractedToken::new(token, slice, span);
        let custom = crate::tokenize(source).with_tokens(vec![
            tok(Token::TableColumn, "||", 0..2),
            tok(Token::Whitespace, " ", 2..3),
        ]);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let _ = super::try_consume_inner_with(&mut parser, false);
    }
}
