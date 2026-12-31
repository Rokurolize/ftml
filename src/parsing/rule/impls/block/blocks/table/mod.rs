/*
 * parsing/rule/impls/block/blocks/table/mod.rs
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

use super::prelude::*;
use super::unwrap_wikidot_paragraph_after_explicit_list;
use crate::parsing::ParserWrap;
use crate::parsing::parser::{WikidotTableRegionScanKey, WikidotTableScanIndex};
use crate::parsing::rule::impls::block::RULE_BLOCK;
use crate::settings::WikitextMode;
use crate::tree::{
    AcceptsPartial, AttributeMap, Container, ContainerType, PartialElement, Table,
    TableCell, TableRow, TableType, WikidotBlockShell,
};
use std::borrow::Cow;
use std::num::NonZeroU32;

mod cell_splice;
mod post_table;

#[cfg(test)]
mod tests;

use self::cell_splice::*;
use self::post_table::*;

pub const BLOCK_TABLE: BlockRule = BlockRule {
    kind: BlockKind::Table,
    name: "block-table",
    accepts_names: &["table"],
    accepts_star: false,
    accepts_score: false,
    accepts_newlines_outside_body: true,
    parse_fn: parse_table,
};

pub const BLOCK_TABLE_ROW: BlockRule = BlockRule {
    kind: BlockKind::TableRow,
    name: "block-table-row",
    accepts_names: &["row"],
    accepts_star: false,
    accepts_score: false,
    accepts_newlines_outside_body: true,
    parse_fn: parse_row,
};

pub const BLOCK_TABLE_CELL_REGULAR: BlockRule = BlockRule {
    kind: BlockKind::TableCellRegular,
    name: "block-table-cell-regular",
    accepts_names: &["cell"],
    accepts_star: false,
    accepts_score: false,
    accepts_newlines_outside_body: true,
    parse_fn: parse_cell_regular,
};

pub const BLOCK_TABLE_CELL_HEADER: BlockRule = BlockRule {
    kind: BlockKind::TableCellHeader,
    name: "block-table-cell-header",
    accepts_names: &["hcell"],
    accepts_star: false,
    accepts_score: false,
    accepts_newlines_outside_body: true,
    parse_fn: parse_cell_header,
};

const BLOCK_TABLE_CELL_BODY: BlockRule = BlockRule {
    kind: BlockKind::TableCellBody,
    name: "block-table-cell-body",
    accepts_names: &["hcell", "cell"],
    accepts_star: false,
    accepts_score: false,
    accepts_newlines_outside_body: true,
    parse_fn: parse_cell_header,
};

#[derive(Debug)]
struct ParsedBlock<'t> {
    elements: Vec<Element<'t>>,
    attributes: AttributeMap<'t>,
    errors: Vec<ParseError>,
    has_arguments: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AdvancedTableElement {
    Table,
    Row,
    Cell,
}

impl AdvancedTableElement {
    fn accepts_attribute(self, key: &str, authored_value: &str) -> bool {
        if authored_value.is_empty() && !key.starts_with("data-") {
            return false;
        }
        if key.starts_with("data-") {
            return true;
        }

        match self {
            AdvancedTableElement::Cell => matches!(
                key,
                "id" | "class"
                    | "style"
                    | "role"
                    | "type"
                    | "colspan"
                    | "rowspan"
                    | "background"
            ),
            AdvancedTableElement::Table | AdvancedTableElement::Row => {
                matches!(key, "id" | "class" | "style" | "role" | "type")
            }
        }
    }
}

fn parse_block<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
    (block_rule, description): (&BlockRule, &str),
    attribute_owner: AdvancedTableElement,
) -> Result<ParsedBlock<'t>, ParseError>
where
    'r: 't,
    ParsedBlock<'t>: 't,
{
    debug!("Parsing {description} block (name '{name}', in-head {in_head})");
    assert!(!flag_star, "{description} block doesn't allow star flag");
    assert!(!flag_score, "{description} block doesn't allow score flag");
    assert_block_name(block_rule, name);

    if parser.settings().layout.legacy()
        && matches!(
            attribute_owner,
            AdvancedTableElement::Row | AdvancedTableElement::Cell
        )
    {
        parser.clear_wikidot_borrowed_table_closers();
    }

    if parser.settings().layout.legacy()
        && in_head
        && std::iter::once(parser.current())
            .chain(parser.remaining())
            .take_while(|token| {
                !matches!(token.token, Token::RightBlock | Token::InputEnd)
            })
            .any(|token| {
                matches!(
                    token.token,
                    Token::GeneratedPageLink
                        | Token::GeneratedTagLinks
                        | Token::RuntimeText
                )
            })
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let (arguments, body_start) =
        parser.get_head_map_with_body_start_wikidot(block_rule, in_head)?;
    let has_arguments = arguments.has_source();
    let attributes = if parser.settings().layout.legacy() {
        arguments.to_attribute_map_without_bare_where(parser.settings(), |key, value| {
            attribute_owner.accepts_attribute(key, value)
        })
    } else {
        arguments.to_attribute_map(parser.settings())
    };

    let as_paragraphs = parser.settings().layout.legacy()
        && attribute_owner == AdvancedTableElement::Cell;
    let advanced_cell_body = parser.settings().layout.legacy()
        && attribute_owner == AdvancedTableElement::Cell;
    let body = {
        let prev_in_cell_body = parser.in_wikidot_advanced_table_cell_body();
        let _cell_depth_guard =
            advanced_cell_body.then(|| WikidotTableCellDepthGuard::enter(parser));
        if advanced_cell_body {
            parser.set_in_wikidot_advanced_table_cell_body(true);
            parser.arm_wikidot_advanced_cell_paragraph();
            if parser.current().token == Token::Equals {
                parser.mark_virtual_start_of_line();
            }
        }
        let body = parser.get_body_elements_with_context(
            block_rule,
            as_paragraphs,
            body_start,
            None,
        );
        if advanced_cell_body {
            parser.set_in_wikidot_advanced_table_cell_body(prev_in_cell_body);
            parser.clear_wikidot_advanced_cell_paragraph();
        }
        body
    }?;
    let (elements, errors, _) = body.into();

    let parsed = ParsedBlock {
        elements,
        attributes,
        errors,
        has_arguments,
    };
    Ok(parsed)
}

#[derive(Clone, Copy)]
enum TableSpanKind {
    Row,
    Cell,
}

struct TableSpanFrameGuard<'t> {
    shared: std::rc::Rc<crate::parsing::parser::ParserShared<'t>>,
    kind: TableSpanKind,
    finished: bool,
}

impl<'t> TableSpanFrameGuard<'t> {
    fn push(parser: &Parser<'_, 't>, kind: TableSpanKind) -> Self {
        let mut cursor = parser.shared.store.cursor.borrow_mut();
        match kind {
            TableSpanKind::Row => cursor.active_row_spans.push(Vec::new()),
            TableSpanKind::Cell => cursor.active_cell_spans.push(Vec::new()),
        }
        Self {
            shared: std::rc::Rc::clone(&parser.shared),
            kind,
            finished: false,
        }
    }

    fn finish(mut self) -> Vec<(usize, usize)> {
        self.finished = true;
        let mut cursor = self.shared.store.cursor.borrow_mut();
        match self.kind {
            TableSpanKind::Row => cursor.active_row_spans.pop().unwrap_or_default(),
            TableSpanKind::Cell => cursor.active_cell_spans.pop().unwrap_or_default(),
        }
    }
}

impl Drop for TableSpanFrameGuard<'_> {
    fn drop(&mut self) {
        if !self.finished {
            let mut cursor = self.shared.store.cursor.borrow_mut();
            match self.kind {
                TableSpanKind::Row => {
                    cursor.active_row_spans.pop();
                }
                TableSpanKind::Cell => {
                    cursor.active_cell_spans.pop();
                }
            }
        }
    }
}

fn record_active_span(
    parser: &Parser<'_, '_>,
    kind: TableSpanKind,
    span: (usize, usize),
) {
    let mut cursor = parser.shared.store.cursor.borrow_mut();
    let frames = match kind {
        TableSpanKind::Row => &mut cursor.active_row_spans,
        TableSpanKind::Cell => &mut cursor.active_cell_spans,
    };
    if let Some(top) = frames.last_mut() {
        top.push(span);
    }
}

const WIKIDOT_ROW_TRIM_CHARS: &[char] = &[' ', '\t', '\n', '\r', '\0', '\x0B'];

struct WikidotTableCellDepthGuard<'t>(
    std::rc::Rc<crate::parsing::parser::ParserShared<'t>>,
);

impl<'t> WikidotTableCellDepthGuard<'t> {
    fn enter(parser: &Parser<'_, 't>) -> Self {
        let cursor = parser.shared.store.cursor.borrow();
        cursor
            .wikidot_table_cell_depth
            .set(cursor.wikidot_table_cell_depth.get() + 1);
        Self(std::rc::Rc::clone(&parser.shared))
    }
}

impl Drop for WikidotTableCellDepthGuard<'_> {
    fn drop(&mut self) {
        let cursor = self.0.store.cursor.borrow();
        cursor
            .wikidot_table_cell_depth
            .set(cursor.wikidot_table_cell_depth.get().saturating_sub(1));
    }
}

fn wikidot_table_cell_depth(parser: &Parser<'_, '_>) -> usize {
    parser
        .shared
        .store
        .cursor
        .borrow()
        .wikidot_table_cell_depth
        .get()
}

type ExtractedTableRows<'t> = (Vec<TableRow<'t>>, Vec<Cow<'t, str>>, Vec<Element<'t>>);

#[derive(Default)]
struct TableRowPlacement<'t> {
    ejected: Vec<Element<'t>>,
    breaks: Vec<(usize, Vec<Element<'t>>)>,
}

type ExtractedTableCells<'t> = (Vec<TableCell<'t>>, Vec<Cow<'t, str>>, Vec<Element<'t>>);

fn wikidot_gap_ends_with_cell_row_close(gap: &str) -> bool {
    let trimmed = gap.trim_end_matches(WIKIDOT_ROW_TRIM_CHARS);
    let Some(row_start) = trimmed.len().checked_sub("[[/row]]".len()) else {
        return false;
    };
    if !trimmed
        .get(row_start..)
        .is_some_and(|suffix| suffix.eq_ignore_ascii_case("[[/row]]"))
    {
        return false;
    }
    let before_row = trimmed
        .get(..row_start)
        .unwrap_or("")
        .trim_end_matches(WIKIDOT_ROW_TRIM_CHARS);
    let ends_ci = |text: &str, needle: &str| {
        text.len()
            .checked_sub(needle.len())
            .and_then(|start| text.get(start..))
            .is_some_and(|suffix| suffix.eq_ignore_ascii_case(needle))
    };
    ends_ci(before_row, "[[/cell]]") || ends_ci(before_row, "[[/hcell]]")
}

fn straddle_text_run_only(elements: &[Element<'_>]) -> bool {
    elements
        .iter()
        .all(|element| matches!(element, Element::Text(_) | Element::LineBreak))
}

fn straddle_closer_run_only(elements: &[Element<'_>]) -> bool {
    elements
        .iter()
        .all(|element| matches!(element, Element::Text(_)))
        && {
            let mut text = String::new();
            for element in elements {
                text.push_str(
                    &straddle_tail_text(element).expect("closer elements are text"),
                );
            }
            text.chars()
                .filter(|character| !character.is_whitespace())
                .collect::<String>()
                .eq_ignore_ascii_case("[[/cell]][[/row]]")
        }
}

fn supported_straddle_table_split(elements: &[Element<'_>]) -> Option<Table<'static>> {
    let (table_pos, table) =
        elements
            .iter()
            .enumerate()
            .find_map(|(pos, element)| match element {
                Element::Table(table) if straddle_table_shape_ok(table) => {
                    Some((pos, table))
                }
                _ => None,
            })?;
    (straddle_text_run_only(&elements[..table_pos])
        && straddle_closer_run_only(&elements[table_pos + 1..]))
    .then(|| table.as_ref().to_owned())
}

fn straddle_row_split_region(
    parser: &Parser<'_, '_>,
    row_spans: &[(usize, usize)],
    row_count: usize,
    table_source_span: Option<(usize, usize)>,
) -> Option<(String, String)> {
    let source = parser.full_text().inner();
    table_source_span.and_then(|(_, table_end)| {
        let start = row_spans.get(row_count.saturating_sub(1))?.1;
        let end = row_spans
            .get(row_count)
            .map(|span| span.0)
            .unwrap_or(table_end);
        let slice = source.get(start..end)?;
        split_gap_at_table_opener(slice)
            .map(|(foster_text, opener)| (foster_text.to_owned(), opener.to_owned()))
    })
}

fn extract_table_rows<'r, 't>(
    parser: &Parser<'r, 't>,
    elements: Vec<Element<'t>>,
    row_spans: &[(usize, usize)],
    table_source_span: Option<(usize, usize)>,
    mut placement: Option<&mut TableRowPlacement<'t>>,
) -> Result<ExtractedTableRows<'t>, ParseError> {
    let legacy = parser.settings().layout.legacy();
    let mut rows = Vec::new();
    let mut residuals = Vec::new();
    let mut foster = Vec::new();
    let mut post_table_ejected = placement
        .as_deref_mut()
        .map(|placement| &mut placement.ejected);
    let mut breaks = Vec::new();
    let mut foster_has_splice = false;
    let mut foster_has_inter_row = false;
    let mut post_row_foster_start = 0usize;
    let mut straddle_tail: Vec<Element<'t>> = Vec::new();
    let mut pending_nested_row_closes = 0usize;
    let mut after_seam = false;
    let mut split_ejected_rows: Vec<TableRow<'t>> = Vec::new();

    for element in elements {
        let was_seam = after_seam;
        after_seam = false;
        match element {
            Element::Partial(PartialElement::TableRow(row))
                if legacy
                    && pending_nested_row_closes == 0
                    && !straddle_tail.is_empty()
                    && !rows.is_empty()
                    && post_table_ejected.is_some()
                    && supported_straddle_table_split(&straddle_tail).is_some()
                    && straddle_row_split_region(
                        parser,
                        row_spans,
                        rows.len(),
                        table_source_span,
                    )
                    .is_some() =>
            {
                let (foster_text, opener_text) = straddle_row_split_region(
                    parser,
                    row_spans,
                    rows.len(),
                    table_source_span,
                )
                .expect("shape checked in guard");
                let nested = supported_straddle_table_split(&straddle_tail)
                    .expect("shape checked in guard");
                let mangled = mangle_straddle_nested_table(nested, &opener_text);
                straddle_tail.clear();
                foster.extend(text_gap_elements(&foster_text));
                foster_has_inter_row = true;
                post_table_ejected
                    .as_deref_mut()
                    .expect("checked in guard")
                    .push(Element::Table(Box::new(mangled)));
                split_ejected_rows.push(*row);
                post_row_foster_start = foster.len();
            }

            Element::Partial(PartialElement::TableRow(row)) => {
                if pending_nested_row_closes > 0 {
                    let closes = count_leading_row_closers(&straddle_tail);
                    if closes < pending_nested_row_closes {
                        return Err(parser.make_err(ParseErrorKind::TableContainsNonRow));
                    }
                    pending_nested_row_closes = 0;
                }
                if !straddle_tail.is_empty() {
                    if !legacy || rows.is_empty() {
                        return Err(parser.make_err(ParseErrorKind::TableContainsNonRow));
                    }
                    let Some(unclosed_wrappers) =
                        straddle_nested_row_wrappers(&straddle_tail)
                    else {
                        return Err(parser.make_err(ParseErrorKind::TableContainsNonRow));
                    };
                    pending_nested_row_closes = unclosed_wrappers;
                    trim_inter_row_gap(&mut straddle_tail);
                    assert!(!straddle_tail.is_empty());
                    let gap_source = if rows.len() < row_spans.len() {
                        let start = row_spans
                            .get(rows.len().saturating_sub(1))
                            .map(|span| span.1);
                        let end = row_spans.get(rows.len()).map(|span| span.0);
                        start.zip(end).and_then(|(start, end)| {
                            parser.full_text().inner().get(start..end)
                        })
                    } else {
                        None
                    };
                    collapse_wikidot_tableadv_blank_lines(&mut straddle_tail, gap_source);
                    if gap_source.is_some_and(gap_starts_with_blank_line) {
                        straddle_tail.insert(0, Element::LineBreak);
                    }
                    let gap_start = foster.len();
                    foster.append(&mut straddle_tail);
                    foster_has_inter_row = true;
                    append_foster_table_break(
                        &mut foster,
                        &mut breaks,
                        gap_start,
                        rows.len(),
                        gap_source,
                        pending_nested_row_closes,
                        post_table_ejected.is_some(),
                    );
                }
                foster_has_splice = false;
                rows.push(row);
                post_row_foster_start = foster.len();
            }

            Element::Partial(PartialElement::WikidotFoster(_)) => {
                foster.push(element);
                foster_has_splice = true;
            }

            Element::Partial(
                PartialElement::WikidotBlockOpen(_)
                | PartialElement::WikidotBlockClose(_),
            ) => {
                foster.append(&mut straddle_tail);
                foster.push(element);
                foster_has_splice = true;
            }

            Element::Text(text) if is_cell_closer_residual(&text) => {
                residuals.push(text);
            }

            Element::LineBreak if !straddle_tail.is_empty() => {
                straddle_tail.push(element);
            }

            Element::LineBreak if foster_has_splice => {
                foster.push(element);
            }

            Element::LineBreak if was_seam => {
                after_seam = true;
            }

            Element::Text(ref text) if !text.trim().is_empty() => {
                straddle_tail.push(element);
            }

            Element::Text(_) if !straddle_tail.is_empty() => {
                straddle_tail.push(element);
            }

            Element::Container(ref container)
                if container.ctype() == crate::tree::ContainerType::Paragraph =>
            {
                straddle_tail.push(element);
            }

            Element::Delayed(delayed) if delayed.is_suppression_seam() => {
                after_seam = true;
            }

            element if element.is_whitespace() => {}

            element
                if legacy
                    && !rows.is_empty()
                    && (!matches!(element, Element::Partial(_))
                        || matches!(
                            element,
                            Element::Partial(
                                PartialElement::InlineSpanOpen(..)
                                    | PartialElement::InlineSpanClose(_)
                                    | PartialElement::InlineSizeOpen(..)
                                    | PartialElement::InlineSizeClose(_)
                                    | PartialElement::InlineAnchorOpen(..)
                                    | PartialElement::InlineAnchorClose(_)
                                    | PartialElement::InlineFormatOpen(_)
                                    | PartialElement::InlineFormatClose(_)
                                    | PartialElement::InlineColorOpen(..)
                                    | PartialElement::InlineColorClose
                            )
                        )) =>
            {
                straddle_tail.push(element);
            }

            _element => {
                return Err(parser.make_err(ParseErrorKind::TableContainsNonRow));
            }
        }
    }
    if !straddle_tail.is_empty() {
        if pending_nested_row_closes > 0 {
            return Err(parser.make_err(ParseErrorKind::TableContainsNonRow));
        }
        let preceding_source = if legacy {
            row_spans
                .first()
                .zip(row_spans.last())
                .and_then(|(first, last)| parser.full_text().inner().get(first.0..last.1))
                .or(Some(""))
        } else {
            None
        };
        match rescue_straddle_tail(straddle_tail, preceding_source) {
            Ok(fostered) => foster.extend(fostered),
            Err(mut straddle_tail) => {
                if legacy && !rows.is_empty() {
                    let gap_source =
                        table_source_span.and_then(|(_, end)| {
                            let start = row_spans.get(rows.len() - 1)?.1;
                            parser.full_text().inner().get(start..end).map(|slice| {
                                strip_trailing_block_closer(slice, "[[/table]]")
                            })
                        });
                    let table_preceding_source = table_source_span
                        .and_then(|(table_start, _)| {
                            let row_end = row_spans.get(rows.len() - 1)?.1;
                            parser.full_text().inner().get(table_start..row_end)
                        })
                        .or(preceding_source);
                    let gap_start = row_spans
                        .get(rows.len() - 1)
                        .map(|span| span.1)
                        .unwrap_or(0);
                    let gap_preceding_source =
                        parser.full_text().inner().get(..gap_start).unwrap_or("");
                    trim_inter_row_gap(&mut straddle_tail);
                    let mut split_handled = false;
                    if parser.in_wikidot_advanced_table_cell_body()
                        && let Some((surplus_cells, surplus_rows)) =
                            straddle_tail_surplus_closers(&straddle_tail)
                    {
                        residuals.clear();
                        foster.truncate(post_row_foster_start);
                        parser.record_wikidot_borrowed_table_closers(
                            surplus_cells,
                            surplus_rows,
                        );
                        split_handled = true;
                    }
                    if !split_handled
                        && post_table_ejected.is_some()
                        && let Some(gap) = gap_source
                        && let Some(nested) =
                            supported_straddle_table_split(&straddle_tail)
                        && let Some((foster_text, opener_text)) =
                            split_gap_at_table_opener(gap)
                    {
                        let mangled = mangle_straddle_nested_table(nested, opener_text);
                        residuals.clear();
                        foster.truncate(post_row_foster_start);
                        push_wikidot_trailing_gap_lines(
                            foster_text,
                            gap_preceding_source,
                            &mut foster,
                            &mut foster_has_inter_row,
                            None,
                        );
                        post_table_ejected
                            .as_deref_mut()
                            .expect("checked above")
                            .push(Element::Table(Box::new(mangled)));
                        split_handled = true;
                    }
                    if split_handled {
                    } else if let Some(gap) = gap_source
                        && !parser.in_wikidot_advanced_table_cell_body()
                        && post_table_ejected.is_some()
                        && let Some(ejection) =
                            trailing_gap_table_ejection(gap, &straddle_tail)
                    {
                        residuals.clear();
                        foster.truncate(post_row_foster_start);
                        push_wikidot_trailing_gap_lines(
                            &gap[..ejection.head_offset],
                            gap_preceding_source,
                            &mut foster,
                            &mut foster_has_inter_row,
                            None,
                        );
                        let mut table = straddle_tail
                            .into_iter()
                            .find_map(|element| match element {
                                Element::Table(table) => Some(table),
                                _ => None,
                            })
                            .expect(
                                "trailing_gap_table_ejection verified Element::Table",
                            );
                        let respliced = resplice_demoted_row_cells(&mut table.rows);
                        let ejected =
                            post_table_ejected.as_deref_mut().expect("checked above");
                        ejected.push(Element::Table(table));
                        if respliced {
                            if let Some(post_text) = ejection.post_text {
                                push_ejection_post_text(
                                    ejected,
                                    &ejection.post_tail,
                                    post_text,
                                );
                            }
                        } else if ejection.post_text.is_some() {
                            ejected.push(Element::Text(Cow::Owned(ejection.post_tail)));
                        }
                    } else if let Some(gap) = gap_source
                        && !parser.in_wikidot_advanced_table_cell_body()
                        && (is_trailing_cell_row_closers(gap, table_preceding_source)
                            || split_nested_failed_table_trailing_gap(gap).is_some())
                    {
                        residuals.clear();
                        foster.truncate(post_row_foster_start);
                        push_wikidot_trailing_gap_lines(
                            gap,
                            gap_preceding_source,
                            &mut foster,
                            &mut foster_has_inter_row,
                            post_table_ejected.as_deref_mut(),
                        );
                    } else if let Some(gap) = gap_source
                        && parser.in_wikidot_advanced_table_cell_body()
                        && (row_spans.iter().any(|(start, end)| {
                            parser
                                .full_text()
                                .inner()
                                .get(*start..*end)
                                .is_some_and(has_literal_table_opener)
                        }) || table_source_span.is_some_and(|(_, table_end)| {
                            has_enclosing_table_closers_after(
                                parser.full_text().inner(),
                                table_end,
                                wikidot_table_cell_depth(parser),
                            )
                        }))
                        && let Some((pre_gap, post_tail)) =
                            split_nested_failed_table_trailing_gap(gap)
                    {
                        residuals.clear();
                        foster.truncate(post_row_foster_start);
                        push_wikidot_trailing_gap_lines(
                            pre_gap,
                            gap_preceding_source,
                            &mut foster,
                            &mut foster_has_inter_row,
                            None,
                        );
                        push_ejected_closer_tail(
                            post_tail,
                            post_table_ejected.as_deref_mut(),
                        );
                    } else if let Some(gap) = gap_source
                        && let Some((leading_gap, closer_tail)) =
                            split_trailing_text_before_cell_row_closer(gap)
                    {
                        residuals.clear();
                        foster.truncate(post_row_foster_start);
                        let mut leading_elements =
                            extract_leading_elements_before_cell_row_closer(
                                straddle_tail,
                            );
                        collapse_wikidot_tableadv_blank_lines(
                            &mut leading_elements,
                            Some(leading_gap),
                        );
                        if !parser.in_wikidot_advanced_table_cell_body() {
                            if !leading_elements.is_empty() {
                                foster.append(&mut leading_elements);
                                foster.push(Element::LineBreak);
                            }
                            push_wikidot_trailing_gap_lines(
                                closer_tail,
                                parser
                                    .full_text()
                                    .inner()
                                    .get(..gap_start + leading_gap.len())
                                    .unwrap_or(""),
                                &mut foster,
                                &mut foster_has_inter_row,
                                post_table_ejected.as_deref_mut(),
                            );
                        } else {
                            foster_leading_elements_with_newline(
                                &mut leading_elements,
                                &mut foster,
                                &mut foster_has_inter_row,
                            );
                            push_ejected_closer_tail(
                                closer_tail,
                                post_table_ejected.as_deref_mut(),
                            );
                        }
                    } else if !straddle_tail.is_empty()
                        && is_trailing_invalid_row_tail(&straddle_tail)
                    {
                        if !residuals.is_empty() {
                            for (index, residual) in residuals.drain(..).enumerate() {
                                if index > 0 {
                                    foster.push(Element::LineBreak);
                                }
                                foster.push(Element::Text(residual));
                            }
                        }
                        collapse_wikidot_tableadv_blank_lines(
                            &mut straddle_tail,
                            gap_source,
                        );
                        foster.append(&mut straddle_tail);
                        foster_has_inter_row = true;
                    } else if let Some(gap) = gap_source
                        && !parser.in_wikidot_advanced_table_cell_body()
                        && wikidot_gap_ends_with_cell_row_close(gap)
                    {
                        collapse_wikidot_tableadv_blank_lines(
                            &mut straddle_tail,
                            Some(gap),
                        );
                        if gap_starts_with_blank_line(gap) {
                            straddle_tail.insert(0, Element::LineBreak);
                        }
                        foster.append(&mut straddle_tail);
                        foster_has_inter_row = true;
                    } else {
                        return Err(parser.make_err(ParseErrorKind::TableContainsNonRow));
                    }
                } else {
                    return Err(parser.make_err(ParseErrorKind::TableContainsNonRow));
                }
            }
        }
    }
    if pending_nested_row_closes > 0 {
        return Err(parser.make_err(ParseErrorKind::TableContainsNonRow));
    }
    if foster_has_inter_row
        && !foster_has_splice
        && !matches!(foster.last(), None | Some(Element::Text(_)))
        && (breaks.is_empty() || !matches!(foster.last(), Some(Element::LineBreak)))
    {
        foster.push(Element::Text(Cow::Borrowed("\n")));
    }
    if !split_ejected_rows.is_empty()
        && let Some(ejected) = post_table_ejected
    {
        ejected.push(Element::Table(Box::new(Table {
            table_type: TableType::Advanced,
            attributes: AttributeMap::new(),
            rows: split_ejected_rows,
        })));
    }
    if let Some(placement) = placement {
        placement.breaks = breaks;
    }

    Ok((rows.into_iter().map(|r| *r).collect(), residuals, foster))
}

enum TableRegionScanStep {
    Next(WikidotTableRegionScanKey),
    End(usize),
}

fn table_region_scan_step(
    parser: &Parser<'_, '_>,
    index: &WikidotTableScanIndex,
    source: &str,
    (search, mut depth, mut in_cell, mut first_end): WikidotTableRegionScanKey,
) -> TableRegionScanStep {
    let closer = WikidotTableScanIndex::first_at_or_after(&index.table_closers, search);
    let opener = WikidotTableScanIndex::first_at_or_after(&index.table_openers, search);
    let cell_closer = index
        .first_cell_closer_at_or_after(search)
        .map(|(position, _)| position);
    let next = [closer, opener, cell_closer].into_iter().flatten().min();
    let Some(next) = next else {
        return TableRegionScanStep::End(first_end.unwrap_or(source.len()));
    };

    if cell_closer == Some(next) {
        if depth == 0 {
            in_cell = false;
        }
        return TableRegionScanStep::Next((next + 2, depth, in_cell, first_end));
    }
    if opener == Some(next) {
        if let Some(close) = closer
            && next < close
            && table_head_completes(index, next, close)
        {
            depth += 1;
        }
        return TableRegionScanStep::Next((next + 2, depth, in_cell, first_end));
    }
    let at = closer.expect("closer matches minimum next");
    let after = at + "[[/table]]".len();
    if depth == 0 && in_cell {
        return TableRegionScanStep::Next((after, depth, in_cell, first_end));
    }
    let content_of_cell = source[after..].starts_with("||");
    let qualifies = !parser.wikidot_byte_on_list_item_line(at) && !content_of_cell;
    if depth == 0 {
        if qualifies {
            return TableRegionScanStep::End(at);
        }
    } else {
        if qualifies && first_end.is_none() {
            first_end = Some(at);
        }
        depth -= 1;
    }
    TableRegionScanStep::Next((after, depth, in_cell, first_end))
}

fn legacy_table_region_end(parser: &Parser<'_, '_>, from: usize) -> usize {
    let source = parser.full_text().inner();
    let index = parser.wikidot_table_scan_index();
    let initial = (from, 0, true, None);
    if let Some(end) = parser.wikidot_table_region_end(initial) {
        return end;
    }
    let mut path = Vec::new();
    let mut key = initial;
    let end = loop {
        if let Some(end) = parser.wikidot_table_region_end(key) {
            break end;
        }
        path.push(key);
        match table_region_scan_step(parser, &index, source, key) {
            TableRegionScanStep::Next(next) => key = next,
            TableRegionScanStep::End(end) => break end,
        }
    };
    parser.cache_wikidot_table_region_end_states(&path, end);
    end
}

fn table_head_completes(
    index: &WikidotTableScanIndex,
    opener: usize,
    closer: usize,
) -> bool {
    let limit = closer + "[[/table]]".len();
    WikidotTableScanIndex::first_at_or_after(&index.right_brackets, opener)
        .is_some_and(|brackets| brackets + 2 <= limit)
}

fn legacy_some_cell_closer_reaches_row(parser: &Parser<'_, '_>, from: usize) -> bool {
    if let Some(reaches) = parser.wikidot_cell_closer_reaches_row(from) {
        return reaches;
    }
    let reaches = legacy_some_cell_closer_reaches_row_uncached(parser, from)
        || parser
            .wikidot_block_pair_at_head_byte(from)
            .is_some_and(|pair| {
                pair.kind == crate::parsing::parser::block_pairs::WikidotBlockKind::Cell
                    && !cell_closer_on_line_block(parser, pair.closer_byte, from)
                    && !cell_closer_on_native_table_row_line(
                        parser,
                        pair.closer_byte,
                        from,
                    )
            });
    parser.cache_wikidot_cell_closer_reaches_row(from, reaches);
    reaches
}

fn legacy_some_cell_closer_reaches_row_uncached(
    parser: &Parser<'_, '_>,
    from: usize,
) -> bool {
    let source = parser.full_text().inner();
    let index = parser.wikidot_table_scan_index();
    let region_end = legacy_table_region_end(parser, from);
    let mut search = from;
    let mut path = Vec::new();
    let reaches = loop {
        if search >= region_end {
            break false;
        }
        let Some((closer, len)) = index
            .first_cell_closer_at_or_after(search)
            .filter(|(closer, len)| *closer < region_end && *closer + *len <= region_end)
        else {
            break false;
        };
        let key = (closer, region_end);
        if let Some(reaches) = parser.wikidot_cell_row_scan(key) {
            break reaches;
        }
        path.push(key);
        let closer_end = closer + len;
        if cell_closer_on_native_table_row_line(parser, closer, from) {
            search = closer_end;
            continue;
        }
        let Some(row) =
            WikidotTableScanIndex::first_at_or_after(&index.row_closers, closer_end)
                .filter(|row| *row < region_end && *row + "[[/row]]".len() <= region_end)
        else {
            break false;
        };
        let same_line = !source[closer_end..row].contains(['\n', '\r']);
        if !same_line
            && cell_closer_on_line_block(parser, closer, from)
            && cell_opener_before_next_closer(source, closer_end, row, &index)
        {
            break false;
        }
        if gap_is_space_or_quote_or_iftags(parser, closer_end, row) {
            let line_block = cell_closer_on_line_block(parser, closer, from);
            if !line_block || same_line {
                break true;
            }
        }
        search = closer_end;
    };
    parser.cache_wikidot_cell_row_scan_states(&path, reaches);
    reaches
}

fn cell_closer_joined_via_scored_anchor_to_list_or_deflist(
    source: &str,
    byte: usize,
    from: usize,
) -> bool {
    if byte <= from || byte > source.len() {
        return false;
    }
    let prefix = &source[from..byte];
    let Some(nl_before_closer) = prefix.rfind('\n') else {
        return false;
    };
    if !prefix[nl_before_closer + 1..]
        .bytes()
        .all(|b| b == b' ' || b == b'\t')
    {
        return false;
    }
    let before_nl = &prefix[..nl_before_closer];
    let anchor_line_start = before_nl.rfind('\n').map_or(0, |i| i + 1);
    let anchor_line = before_nl[anchor_line_start..].trim_matches([' ', '\t', '\r']);
    let is_scored_anchor_line =
        strip_ascii_prefix_ignore_case(anchor_line, "[[a_").is_some_and(|rest| {
            rest.starts_with("]]")
                || rest.as_bytes().first().is_some_and(u8::is_ascii_whitespace)
        }) && strip_ascii_suffix_ignore_case(anchor_line, "[[/a]]").is_some();
    if !is_scored_anchor_line || anchor_line_start == 0 {
        return false;
    }
    let before_anchor = &before_nl[..anchor_line_start - 1];
    let prev_line_start = before_anchor.rfind('\n').map_or(0, |i| i + 1);
    let prev_line = before_anchor[prev_line_start..].trim_end_matches('\r');
    let trimmed_prev = prev_line.trim_start_matches([' ', '\t']);
    trimmed_prev.starts_with("* ")
        || trimmed_prev.starts_with("# ")
        || (prev_line.starts_with(": ") && prev_line[2..].contains(" : "))
}

fn cell_closer_on_line_block(parser: &Parser<'_, '_>, byte: usize, from: usize) -> bool {
    parser.wikidot_byte_on_list_item_line(byte)
        || (parser.wikidot_byte_in_quote_run(byte)
            && !parser.wikidot_byte_in_quote_run(from))
        || (parser.wikidot_byte_on_heading_line(byte)
            && !parser.wikidot_byte_on_heading_line(from))
        || cell_closer_joined_via_scored_anchor_to_list_or_deflist(
            parser.full_text().inner(),
            byte,
            from,
        )
}

fn cell_closer_on_native_table_row_line(
    parser: &Parser<'_, '_>,
    byte: usize,
    from: usize,
) -> bool {
    if !parser.wikidot_head_on_table_row_line(byte)
        || parser.wikidot_head_on_table_row_line(from)
    {
        return false;
    }
    let source = parser.full_text().inner();
    let line_start = source[..byte].rfind('\n').map_or(0, |index| index + 1);
    let mut prefix = &source[line_start..byte];
    while let Some(rest) = prefix.strip_prefix('>') {
        prefix = rest.trim_start_matches([' ', '\t']);
    }
    prefix
        .strip_prefix("||")
        .is_some_and(|rest| rest.contains("||"))
}

fn cell_opener_before_next_closer(
    source: &str,
    from: usize,
    row: usize,
    index: &WikidotTableScanIndex,
) -> bool {
    let next_closer = index
        .first_cell_closer_at_or_after(from)
        .filter(|(closer, _)| *closer < row)
        .map_or(row, |(closer, _)| closer);
    let window = &source[from..next_closer];
    find_ignore_ascii_case(window, "[[cell").is_some()
        || find_ignore_ascii_case(window, "[[hcell").is_some()
}

fn gap_is_space_or_quote_or_iftags(
    parser: &Parser<'_, '_>,
    start: usize,
    end: usize,
) -> bool {
    let source = parser.full_text().inner();
    let mut pos = start;
    let mut at_line_start = true;
    while pos < end {
        if let Some(elision) = parser.wikidot_iftags_elision_at(pos) {
            if elision.end <= end {
                pos = elision.end;
                at_line_start = false;
                continue;
            }
            return false;
        }
        let rest = &source[pos..end];
        if rest.starts_with("[[") {
            if rest
                .get(..11)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[/iftags]]"))
            {
                pos += 11;
                at_line_start = false;
                continue;
            }
            if let Some(close_off) = rest.find("]]") {
                let inner = rest[2..close_off].trim_start_matches([' ', '\t']);
                if inner
                    .get(..6)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("iftags"))
                    && inner
                        .as_bytes()
                        .get(6)
                        .is_none_or(|b| b.is_ascii_whitespace())
                {
                    pos += close_off + 2;
                    at_line_start = false;
                    continue;
                }
            }
        }
        let ch = rest.chars().next().expect("non-empty rest");
        match ch {
            '\n' | '\r' => {
                pos += 1;
                at_line_start = true;
            }
            '>' if at_line_start => {
                pos += 1;
            }
            c if c.is_whitespace() => {
                pos += c.len_utf8();
                at_line_start = false;
            }
            _ => return false,
        }
    }
    true
}

fn explicit_closer_name<'r: 't, 't>(
    probe: &Parser<'r, 't>,
    end: usize,
) -> Option<String> {
    let mut probe = (*probe).clone();
    loop {
        if probe.current().token == Token::LeftBlockEnd {
            let mut close = probe.clone();
            if let Ok(name) = close.get_end_block() {
                let close_end = close.current().span_start();
                let gap_is_blank = close_end <= end
                    && probe.full_text().inner()[close_end..end]
                        .bytes()
                        .all(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'));
                if gap_is_blank {
                    return Some(name.into_owned());
                }
            }
        }
        if probe.current().token == Token::InputEnd || probe.step().is_err() {
            return None;
        }
    }
}

fn find_ignore_ascii_case(haystack: &str, needle: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() {
        return Some(0);
    }
    h.windows(n.len()).position(|w| {
        w.iter()
            .zip(n.iter())
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
    })
}

/// Whether `source` ends with the close tag `[[/{name}]]]` (the unusual
/// triple-bracket fallback), compared byte-wise without allocating.
fn source_ends_with_close_tag(source: &str, name: &str) -> bool {
    let bytes = source.as_bytes();
    let name = name.as_bytes();
    let total = name.len() + 6;
    let Some(start) = bytes.len().checked_sub(total) else {
        return false;
    };
    let tail = &bytes[start..];
    tail[..3].eq_ignore_ascii_case(b"[[/")
        && tail[3..3 + name.len()].eq_ignore_ascii_case(name)
        && tail[3 + name.len()..].eq_ignore_ascii_case(b"]]]")
}

/// Whether `source` contains the close tag `[[/{name}]]` anywhere, compared
/// byte-wise without allocating the needle.
fn source_contains_close_tag(source: &str, name: &str) -> bool {
    let bytes = source.as_bytes();
    let name = name.as_bytes();
    let mut search = 0;
    while let Some(rel) = find_ignore_ascii_case(&source[search..], "[[/") {
        let name_start = search + rel + 3;
        if bytes.len() - name_start >= name.len() + 2
            && bytes[name_start..name_start + name.len()].eq_ignore_ascii_case(name)
            && bytes[name_start + name.len()..name_start + name.len() + 2]
                .eq_ignore_ascii_case(b"]]")
        {
            return true;
        }
        search += rel + 1;
    }
    false
}

fn has_explicit_closer<'r: 't, 't>(
    probe: &Parser<'r, 't>,
    end: usize,
    accepted: &[&str],
) -> bool {
    if let Some(name) = explicit_closer_name(probe, end) {
        return accepted
            .iter()
            .any(|accepted| name.eq_ignore_ascii_case(accepted));
    }
    let full = probe.full_text().inner();
    let source = &full[..end];
    if accepted
        .iter()
        .any(|name| source_ends_with_close_tag(source, name))
    {
        return true;
    }
    if probe.settings().layout.legacy() && !probe.discarding_hidden_body() {
        const BIB: &str = "[[/bibliography]]";
        if full
            .get(end..end + BIB.len())
            .is_some_and(|slice| slice.eq_ignore_ascii_case(BIB))
            && let Some(tail) = full.get(end + BIB.len()..)
        {
            return accepted
                .iter()
                .any(|name| source_contains_close_tag(tail, name));
        }
    }
    false
}

fn table_opener_start(parser: &Parser<'_, '_>, opener_start: usize) -> Option<usize> {
    if parser.discarding_hidden_body() {
        None
    } else {
        Some(opener_start)
    }
}

fn cached_underclosed_table_error(
    parser: &Parser<'_, '_>,
    rule: &'static str,
    owner_start: Option<usize>,
) -> Option<ParseError> {
    let owner_start = owner_start?;
    if let Some(error) = parser.deterministic_block_failure(rule, owner_start) {
        return Some(error);
    }
    if !parser.settings().layout.legacy() && parser.settings().mode != WikitextMode::Page
    {
        return None;
    }
    if !parser.underclosed_block_failure_cached(rule, owner_start) {
        return None;
    }
    Some(if parser.settings().layout.legacy() {
        parser.make_err(ParseErrorKind::RuleFailed)
    } else {
        parser.make_end_of_input_err()
    })
}

fn cache_table_end_of_input_error(
    parser: &Parser<'_, '_>,
    rule: &'static str,
    owner_start: Option<usize>,
    error: &ParseError,
) {
    if error.kind() == ParseErrorKind::EndOfInput
        && let Some(owner_start) = owner_start
    {
        parser.cache_deterministic_block_failure(rule, owner_start, error);
    }
}

fn legacy_opener_start(parser: &Parser<'_, '_>, opener_start: usize) -> Option<usize> {
    if !parser.settings().layout.legacy() || parser.discarding_hidden_body() {
        return None;
    }

    Some(opener_start)
}

fn legacy_block_name_is_spaced(parser: &Parser<'_, '_>, opener_start: usize) -> bool {
    let Some(opener_start) = legacy_opener_start(parser, opener_start) else {
        return false;
    };
    parser.full_text().inner()[opener_start + 2..]
        .bytes()
        .next()
        .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
}

fn legacy_table_follows_heading_marker(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> bool {
    let Some(opener_start) = legacy_opener_start(parser, opener_start) else {
        return false;
    };
    let source = parser.full_text().inner();
    let line_start = source[..opener_start]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let mut prefix = &source[line_start..opener_start];

    while let Some(rest) = prefix.strip_prefix('>') {
        prefix = rest.trim_start_matches([' ', '\t']);
    }

    let heading_markers = prefix.bytes().take_while(|byte| *byte == b'+').count();
    let heading_spacing = &prefix[heading_markers..];
    (1..=6).contains(&heading_markers)
        && !heading_spacing.is_empty()
        && heading_spacing
            .bytes()
            .all(|byte| matches!(byte, b' ' | b'\t'))
}

fn recover_legacy_attributed_table<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<(Vec<TableRow<'t>>, Vec<ParseError>)>
where
    'r: 't,
{
    let mut scan = parser.clone();
    let mut rows = Vec::new();
    let mut errors = Vec::new();

    loop {
        if scan.current().token == Token::InputEnd {
            return None;
        }

        if !rows.is_empty() && scan.current().token == Token::LeftBlockEnd {
            let mut end = scan.clone();
            if end
                .get_end_block()
                .is_ok_and(|name| name.eq_ignore_ascii_case("table"))
            {
                parser.update(&end);
                return Some((rows, errors));
            }
        } else if scan.current().token == Token::LeftBlock {
            let mut head = scan.clone();
            let is_row = head.get_block_name(false).is_ok_and(
                |crate::parsing::rule::impls::block::BlockHeadName {
                     name,
                     had_segment: segment,
                     ..
                 }| {
                    name.eq_ignore_ascii_case("row")
                        && head.head_word_is_actionable(
                            &name,
                            matches!(name, Cow::Borrowed(_)),
                            segment,
                        )
                },
            );

            if is_row {
                let mut candidate = scan.clone();
                if let Ok(success) = RULE_BLOCK.try_consume(&mut candidate)
                    && let Elements::Single(Element::Partial(PartialElement::TableRow(
                        row,
                    ))) = success.item
                {
                    rows.push(*row);
                    errors.extend(success.errors);
                    scan.update(&candidate);
                    continue;
                }
            }
        }

        scan.step()
            .expect("tokenization always ends with input-end");
    }
}

fn wikidot_table_line_raw_segment_end<'r, 't>(scan: &mut Parser<'r, 't>) -> bool {
    let mut probe = scan.clone();
    if probe.step().is_err() {
        return false;
    }
    loop {
        match probe.current().token {
            Token::Raw => {
                probe.step().expect("Raw is not InputEnd");
                scan.update(&probe);
                return true;
            }
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                return false;
            }
            _ => {
                probe.step().expect("non-InputEnd token");
            }
        }
    }
}

fn wikidot_table_body_end_ahead<'r, 't>(
    parser: &Parser<'r, 't>,
    block_rule: &BlockRule,
) -> bool
where
    'r: 't,
{
    if parser.has_body_end_block(block_rule) {
        return true;
    }
    // The generic body-end scan pairs a `@@` opener with the next `@@`
    // anywhere in the input, so an opener left unclosed on its line inside
    // a cell hides every table closer behind a later `@@` outside the
    // table. Live Wikidot only treats `@@...@@` as raw when it closes on
    // the same line (the same bound the raw rule and the escape pass
    // use), so rescan with that bound before rejecting the table.
    let mut scan = parser.clone();
    let mut first = true;
    loop {
        if block_rule.kind != BlockKind::IfTags
            && scan.skip_discarded_iftags_segment(false)
        {
            first = false;
            continue;
        }
        if scan.current().token == Token::Raw
            && wikidot_table_line_raw_segment_end(&mut scan)
        {
            first = false;
            continue;
        }
        if scan.consume_body_end_block(first, block_rule) {
            return true;
        }
        if scan.current().token == Token::InputEnd {
            return false;
        }
        if scan.at_hard_body_end_boundary() {
            return false;
        }
        scan.step().expect("non-InputEnd token");
        first = false;
    }
}

fn wikidot_single_line_table_closes_on_line(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> bool {
    let rest = &parser.full_text().inner()[opener_start..];
    let line_end = rest.find(['\n', '\r']).unwrap_or(rest.len());
    find_ignore_ascii_case(&rest[..line_end], "[[/table]]").is_some()
}

fn wikidot_remaining_table_closers(source: &str, start: usize, needed: usize) -> bool {
    let mut rest = &source[start..];
    let mut count = 0usize;
    while let Some(pos) = find_ignore_ascii_case(rest, "[[/table]]") {
        count += 1;
        if count >= needed {
            return true;
        }
        rest = &rest[pos + "[[/table]]".len()..];
    }
    false
}

struct FlatTableSuppressGuard<'t> {
    shared: std::rc::Rc<crate::parsing::parser::ParserShared<'t>>,
    prev: Option<(usize, usize)>,
}

impl<'t> FlatTableSuppressGuard<'t> {
    fn push(parser: &Parser<'_, 't>, start: usize, end: usize) -> Self {
        let prev = parser
            .shared
            .store
            .cursor
            .borrow()
            .flat_table_suppress_range
            .replace(Some((start, end)));
        Self {
            shared: std::rc::Rc::clone(&parser.shared),
            prev,
        }
    }
}

impl Drop for FlatTableSuppressGuard<'_> {
    fn drop(&mut self) {
        self.shared
            .store
            .cursor
            .borrow()
            .flat_table_suppress_range
            .set(self.prev);
    }
}

fn wikidot_flat_table_suppresses_nested(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> bool {
    parser
        .shared
        .store
        .cursor
        .borrow()
        .flat_table_suppress_range
        .get()
        .is_some_and(|(start, end)| opener_start >= start && opener_start < end)
}

#[allow(clippy::too_many_arguments)]
fn append_foster_table_break<'t>(
    foster: &mut Vec<Element<'t>>,
    breaks: &mut Vec<(usize, Vec<Element<'t>>)>,
    gap_start: usize,
    row_index: usize,
    gap_source: Option<&str>,
    pending_nested_row_closes: usize,
    has_post_table_ejected: bool,
) {
    if pending_nested_row_closes == 0
        && has_post_table_ejected
        && let Some(split_at) = foster[gap_start..]
            .iter()
            .position(|el| matches!(el, Element::Table(_)))
    {
        let mut mid: Vec<Element<'t>> = foster.drain(gap_start + split_at..).collect();
        if split_at == 0
            && gap_source.is_some_and(|gap| find_table_opener_in_cell(gap) == Some(0))
            && let [
                Element::Table(_),
                Element::LineBreak,
                Element::Text(_),
                tail @ ..,
            ] = mid.as_slice()
            && tail
                .iter()
                .all(|element| matches!(element, Element::Text(_) | Element::LineBreak))
        {
            foster.push(mid.remove(1));
        }
        breaks.push((row_index, mid));
    }
}

fn try_recover_empty_legacy_table_rows<'r, 't>(
    parser: &mut Parser<'r, 't>,
    rows: &mut Vec<TableRow<'t>>,
    errors: &mut Vec<ParseError>,
    has_arguments: bool,
) where
    'r: 't,
{
    if rows.is_empty()
        && has_arguments
        && parser.settings().layout.legacy()
        && let Some((recovered_rows, mut recovered_errors)) =
            recover_legacy_attributed_table(parser)
    {
        *rows = recovered_rows;
        errors.append(&mut recovered_errors);
    }
}

fn try_recover_legacy_table_flat_to_first_close<'r, 't>(
    parser: &mut Parser<'r, 't>,
    probe: &Parser<'r, 't>,
    opener_start: usize,
    in_head: bool,
    source_end: usize,
) -> Option<ParseResult<'r, 't, Elements<'t>>>
where
    'r: 't,
{
    if parser
        .shared
        .store
        .cursor
        .borrow()
        .flat_table_suppress_range
        .get()
        .is_some()
    {
        return None;
    }
    let mut fallback = probe.clone();
    let (arguments, _) = fallback
        .get_head_map_with_body_start_wikidot(&BLOCK_TABLE, in_head)
        .ok()?;
    let attributes = arguments
        .to_attribute_map_without_bare_where(parser.settings(), |key, value| {
            AdvancedTableElement::Table.accepts_attribute(key, value)
        });
    let body_start = fallback.current().span_start();
    let closer_len = "[[/table]]".len();
    let outer_close_start = source_end.checked_sub(closer_len)?;
    if outer_close_start <= body_start {
        return None;
    }
    let full_source = parser.full_text().inner();
    let raw_body = full_source.get(body_start..outer_close_start)?;
    find_ignore_ascii_case(raw_body, "[[table")?;
    let first_close_rel = find_ignore_ascii_case(raw_body, "[[/table]]")?;
    let after_first_close = &raw_body[first_close_rel + closer_len..];
    // Preserve glued `[[/table]][[/table]]` controls (REFCORR85/118).
    if !after_first_close.starts_with('\n')
        && after_first_close
            .trim_matches(WIKIDOT_ROW_TRIM_CHARS)
            .is_empty()
    {
        return None;
    }
    let first_close_start = body_start + first_close_rel;
    let row_spans_guard = TableSpanFrameGuard::push(parser, TableSpanKind::Row);
    let _guard = FlatTableSuppressGuard::push(parser, body_start, first_close_start);
    let mut elements = Vec::new();
    let mut errors = Vec::new();
    while fallback.current().span_start() < first_close_start
        && fallback.current().token != Token::InputEnd
    {
        let before = fallback.current().span_start();
        if fallback.current().token == Token::LeftBlock {
            let mut candidate = fallback.clone();
            let step = {
                let mut wrapped =
                    ParserWrap::new(&mut candidate, AcceptsPartial::TableRow);
                RULE_BLOCK.try_consume(&mut wrapped)
            };
            if let Ok(step) = step
                && candidate.current().span_start() <= first_close_start
            {
                let (step_elements, step_errors, _) = step.into();
                match step_elements {
                    Elements::None => {}
                    Elements::Single(el) => elements.push(el),
                    Elements::Multiple(els) => elements.extend(els),
                }
                errors.extend(step_errors);
                fallback.update(&candidate);
                continue;
            }
        }
        match fallback.current().token {
            Token::LineBreak => elements.push(Element::LineBreak),
            Token::ParagraphBreak => {
                elements.push(Element::LineBreak);
                elements.push(Element::LineBreak);
            }
            _ => elements.push(Element::Text(Cow::Borrowed(fallback.current_slice()))),
        }
        fallback.step().expect("non-InputEnd token");
        if fallback.current().span_start() <= before {
            unreachable!("token span advances in flat table recovery");
        }
    }
    let row_spans = row_spans_guard.finish();
    if fallback.current().span_start() != first_close_start {
        return None;
    }
    let close_name = fallback.get_end_block().ok()?;
    if !close_name.eq_ignore_ascii_case("table") {
        unreachable!("first_close_start points to [[/table]]");
    }
    let flat_source_end = fallback.current().span_start();
    let Ok((mut rows, residuals, foster)) = extract_table_rows(
        &fallback,
        elements,
        &row_spans,
        Some((opener_start, flat_source_end)),
        None,
    ) else {
        return None;
    };
    if rows.is_empty() {
        return None;
    }
    clip_wikidot_table_anchor_scopes(&mut rows);
    let element = Element::Table(Box::new(Table {
        rows,
        attributes,
        table_type: TableType::Advanced,
    }));
    parser.update(&fallback);
    if residuals.is_empty() && foster.is_empty() {
        Some(ok!(false; element, errors))
    } else {
        let mut out = Vec::with_capacity(foster.len() + residuals.len() * 2 + 2);
        out.extend(foster);
        if !residuals.is_empty() {
            out.push(foster_flat_table_residuals(residuals));
        }
        out.push(element);
        Some(ok!(false; out, errors))
    }
}

fn wikidot_table_cell_closer_swallowed_by_pipe_anchor(
    source: &str,
    opener_start: usize,
    source_end: usize,
) -> bool {
    let Some(slice) = source.get(opener_start..source_end) else {
        return false;
    };
    let lower = slice.to_ascii_lowercase();
    let mut search = 0usize;
    while let Some(rel) = lower[search..]
        .find("[[/cell]]")
        .into_iter()
        .chain(lower[search..].find("[[/hcell]]"))
        .min()
    {
        let close_pos = search + rel;
        search = close_pos + 9;
        let before = &slice[..close_pos];
        let Some(before_nl) = before.strip_suffix('\n') else {
            continue;
        };
        let before_nl = before_nl.strip_suffix('\r').unwrap_or(before_nl);
        let anchor_line_start = before_nl.rfind('\n').map_or(0, |i| i + 1);
        let anchor_line = before_nl[anchor_line_start..].trim_matches([' ', '\t', '\r']);
        let anchor_lower = anchor_line.to_ascii_lowercase();
        let is_single_line_scored_anchor = (anchor_lower.starts_with("[[a_")
            || anchor_lower.starts_with("[[*a_"))
            && anchor_lower.ends_with("[[/a]]");
        if !is_single_line_scored_anchor || anchor_line_start == 0 {
            continue;
        }
        let before_anchor = before_nl[..anchor_line_start - 1]
            .strip_suffix('\r')
            .unwrap_or(&before_nl[..anchor_line_start - 1]);
        let prev_line_start = before_anchor.rfind('\n').map_or(0, |i| i + 1);
        let prev_line = before_anchor[prev_line_start..].trim_start_matches([' ', '\t']);
        if prev_line.starts_with("||") {
            let glued_to_scored_prev = prev_line_start > 0 && {
                let before_prev = before_anchor[..prev_line_start - 1]
                    .strip_suffix('\r')
                    .unwrap_or(&before_anchor[..prev_line_start - 1]);
                let prev2_start = before_prev.rfind('\n').map_or(0, |i| i + 1);
                let prev2 = before_prev[prev2_start..]
                    .trim_matches([' ', '\t', '\r'])
                    .to_ascii_lowercase();
                (prev2.starts_with("[[a_")
                    || prev2.starts_with("[[*a_")
                    || prev2.starts_with("[[span_"))
                    && (prev2.ends_with("[[/a]]") || prev2.ends_with("[[/span]]"))
            };
            if !glued_to_scored_prev {
                return true;
            }
        }
    }
    false
}

fn parse_table<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    if parser.settings().layout.legacy()
        && wikidot_flat_table_suppresses_nested(parser, opener_start)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let legacy_single_line =
        parser.settings().layout.legacy() && parser.in_wikidot_single_line_content();
    if legacy_single_line {
        // Multi-line tables starting on a native list-item line stay literal,
        // but a self-contained single-line `[[table]]...[[/table]]` renders
        // inside the item (Text_Wiki_Parse_List runs before Tableadv).
        if !wikidot_single_line_table_closes_on_line(parser, opener_start) {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        parser.set_in_wikidot_single_line_content(false);
        let result =
            parse_table_inner(parser, name, opener_start, flag_star, flag_score, in_head);
        parser.set_in_wikidot_single_line_content(true);
        let result = result?;
        let source_end = parser.current().span_start();
        if parser.full_text().inner()[opener_start..source_end].contains(['\n', '\r']) {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        return Ok(result);
    }
    parse_table_inner(parser, name, opener_start, flag_star, flag_score, in_head)
}

fn consume_legacy_paired_elements_until<'r, 't>(
    parser: &mut Parser<'r, 't>,
    target_close_byte: usize,
) -> Result<(Vec<Element<'t>>, Vec<ParseError>), ParseError>
where
    'r: 't,
{
    let mut elements = Vec::new();
    let mut errors = Vec::new();
    while parser.current().span_start() < target_close_byte
        && parser.current().token != Token::InputEnd
    {
        let before = parser.current().span_start();
        let mut candidate = parser.clone();
        let consume_result = crate::parsing::consume::consume(&mut candidate);
        if let Ok(step) = consume_result
            && candidate.current().span_start() <= target_close_byte
            && candidate.current().span_start() > before
        {
            let (step_elements, step_errors, _) = step.into();
            match step_elements {
                Elements::None => {}
                Elements::Single(el) => elements.push(el),
                Elements::Multiple(els) => elements.extend(els),
            }
            errors.extend(step_errors);
            parser.update(&candidate);
            continue;
        }
        match parser.current().token {
            Token::LineBreak => elements.push(Element::LineBreak),
            Token::ParagraphBreak => {
                elements.push(Element::LineBreak);
                elements.push(Element::LineBreak);
            }
            _ => elements.push(Element::Text(Cow::Borrowed(parser.current_slice()))),
        }
        parser.step()?;
        if parser.current().span_start() <= before {
            unreachable!("token span advances in paired table body");
        }
    }
    Ok((elements, errors))
}

fn parse_legacy_paired_table_body<'r, 't>(
    parser: &mut Parser<'r, 't>,
    opener_start: usize,
    name_len: usize,
    body_start_byte: usize,
    closer_byte: usize,
    in_head: bool,
) -> Result<ParsedBlock<'t>, ParseError>
where
    'r: 't,
{
    let full = parser.full_text().inner();
    let head_start = opener_start + 2 + name_len;
    let is_extended = body_start_byte >= head_start + 2
        && body_start_byte <= full.len()
        && full[head_start..body_start_byte - 2].contains("]]");
    let (attributes, has_arguments) = if is_extended {
        let folded_head = &full[head_start..body_start_byte - 2];
        let attrs =
            parse_wikidot_backtracked_head_attributes(folded_head, parser.settings());
        while parser.current().span_start() < body_start_byte
            && parser.current().token != Token::InputEnd
        {
            parser.step()?;
        }
        (attrs, !folded_head.trim().is_empty())
    } else {
        let (arguments, _) =
            parser.get_head_map_with_body_start_wikidot(&BLOCK_TABLE, in_head)?;
        let has_args = arguments.has_source();
        let attrs = arguments
            .to_attribute_map_without_bare_where(parser.settings(), |key, value| {
                AdvancedTableElement::Table.accepts_attribute(key, value)
            });
        (attrs, has_args)
    };
    let (elements, errors) = consume_legacy_paired_elements_until(parser, closer_byte)?;
    if parser.current().span_start() != closer_byte {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let close_name = parser.get_end_block()?;
    if !close_name.eq_ignore_ascii_case("table") {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    Ok(ParsedBlock {
        elements,
        attributes,
        errors,
        has_arguments,
    })
}

fn parse_table_inner<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    if parser.settings().layout.legacy() && parser.in_wikidot_single_line_content() {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let owner_start = table_opener_start(parser, opener_start);
    if let Some(error) =
        cached_underclosed_table_error(parser, BLOCK_TABLE.name, owner_start)
    {
        return Err(error);
    }
    if legacy_block_name_is_spaced(parser, opener_start)
        || legacy_table_follows_heading_marker(parser, opener_start)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let parser = &mut ParserWrap::new(parser, AcceptsPartial::TableRow);
    let block = (&BLOCK_TABLE, "table block");
    let legacy = parser.settings().layout.legacy();
    let probe = (**parser).clone();
    if legacy && !wikidot_table_body_end_ahead(&probe, &BLOCK_TABLE) {
        if let Some(result) = try_parse_table_with_list_line_close(parser, in_head) {
            return result;
        }
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if legacy {
        let open_depth = parser.shared.store.cursor.borrow().active_row_spans.len();
        if open_depth > 0
            && !wikidot_remaining_table_closers(
                parser.full_text().inner(),
                opener_start,
                open_depth + 1,
            )
        {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
    }
    let paired_table = legacy
        .then(|| parser.wikidot_block_pair_at_head_byte(opener_start))
        .flatten()
        .filter(|pair| {
            pair.kind == crate::parsing::parser::block_pairs::WikidotBlockKind::Table
        });
    if legacy && paired_table.is_none() {
        if parser.in_wikidot_advanced_table_cell_body() {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        let mut memo = crate::parsing::wikidot_scan::TableScanMemo::default();
        if crate::parsing::wikidot_scan::scan_table_block(
            parser.full_text().inner(),
            opener_start,
            &mut memo,
        )
        .is_none()
        {
            if let Some(result) = try_parse_table_with_list_line_close(parser, in_head) {
                return result;
            }
            let kind =
                missing_table_closer_error_kind(parser.full_text().inner(), opener_start);
            return Err(parser.make_err(kind));
        }
    }
    let use_paired_span = paired_table.filter(|pair| {
        let full = parser.full_text().inner();
        let head_start = opener_start + 2 + name.len();
        let has_extended_head = pair.body_start_byte >= head_start + 2
            && pair.body_start_byte <= full.len()
            && full[head_start..pair.body_start_byte - 2].contains("]]");
        let has_intermediate_close = pair.body_start_byte <= pair.closer_byte
            && pair.closer_byte <= full.len()
            && {
                let mut search = pair.body_start_byte;
                let mut found_unpaired = false;
                while search < pair.closer_byte {
                    let Some(rel) = find_ignore_ascii_case(
                        &full[search..pair.closer_byte],
                        "[[/table]]",
                    ) else {
                        break;
                    };
                    let close_pos = search + rel;
                    if parser
                        .wikidot_block_pair_at_closer_byte(close_pos)
                        .is_none()
                        && !parser.wikidot_list_line_table_closer_is_item_text(close_pos)
                    {
                        found_unpaired = true;
                        break;
                    }
                    search = close_pos + "[[/table]]".len();
                }
                found_unpaired
            };
        has_extended_head || has_intermediate_close
    });
    let row_spans_guard =
        legacy.then(|| TableSpanFrameGuard::push(parser, TableSpanKind::Row));
    let parsed = if let Some(pair) = use_paired_span {
        match parse_legacy_paired_table_body(
            parser,
            opener_start,
            name.len(),
            pair.body_start_byte,
            pair.closer_byte,
            in_head,
        ) {
            Ok(parsed) => parsed,
            Err(error) => {
                cache_table_end_of_input_error(
                    parser,
                    BLOCK_TABLE.name,
                    owner_start,
                    &error,
                );
                return Err(error);
            }
        }
    } else {
        match parse_block(
            parser,
            name,
            flag_star,
            flag_score,
            in_head,
            block,
            AdvancedTableElement::Table,
        ) {
            Ok(parsed) => parsed,
            Err(error) => {
                cache_table_end_of_input_error(
                    parser,
                    BLOCK_TABLE.name,
                    owner_start,
                    &error,
                );
                return Err(error);
            }
        }
    };
    let mut source_end = parser.current().span_start();
    if legacy && !has_explicit_closer(&probe, source_end, &["table"]) {
        cache_underclosed_table_failure(parser, BLOCK_TABLE.name, owner_start);
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if legacy
        && let Some(required_depth) = parser.native_blockquote_depth()
        && wikidot_table_span_drops_below_quote_depth(
            parser.full_text().inner(),
            opener_start,
            source_end,
            required_depth,
        )
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    // Live loses the table head's line when the whitespace before a
    // `[[footnote]]` reference is stripped and the reference joins the head
    // line: the head no longer owns a line, so both table markers stay
    // literal text and the reference renders on its own. A body that opens
    // with a footnote reference therefore never forms a legacy table.
    if legacy && table_body_opens_with_footnote(&parsed.elements) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if legacy
        && wikidot_table_cell_closer_swallowed_by_pipe_anchor(
            parser.full_text().inner(),
            opener_start,
            source_end,
        )
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let row_spans = row_spans_guard
        .map(TableSpanFrameGuard::finish)
        .unwrap_or_default();
    if legacy && let Some((_, last_end)) = row_spans.last().copied() {
        let full_text = parser.full_text().inner();
        let cell_depth = wikidot_table_cell_depth(parser);
        let row_has_literal_table = row_spans.iter().any(|(start, end)| {
            full_text
                .get(*start..*end)
                .is_some_and(has_literal_table_opener)
        });
        let pre_close_gap_non_empty = full_text
            .get(last_end..source_end)
            .map(|slice| {
                strip_trailing_block_closer(slice, "[[/table]]")
                    .trim_matches(WIKIDOT_ROW_TRIM_CHARS)
            })
            .is_some_and(|gap| !gap.is_empty());
        if paired_table.is_none()
            && pre_close_gap_non_empty
            && let Some(outer_close_end) =
                match_outer_nested_failed_table_close_end(full_text, source_end)
            && should_expand_nested_failed_table_close(
                parser.in_wikidot_advanced_table_cell_body(),
                row_has_literal_table,
                full_text,
                outer_close_end,
                cell_depth,
            )
        {
            while parser.current().span_start() < outer_close_end
                && parser.current().token != Token::InputEnd
            {
                let _ = parser.step();
            }
            source_end = parser.current().span_start();
        }
    }
    let mut placement = TableRowPlacement::default();
    let (attributes, mut rows, residuals, foster, mut errors) = match extract_table_rows(
        parser,
        parsed.elements,
        &row_spans,
        Some((opener_start, source_end)),
        Some(&mut placement),
    ) {
        Ok((rows, residuals, foster)) => {
            (parsed.attributes, rows, residuals, foster, parsed.errors)
        }
        Err(error) => {
            if legacy
                && let Some(recovered) = try_recover_legacy_table_via_head_backtracking(
                    parser,
                    &probe,
                    opener_start,
                    name.len(),
                    in_head,
                    source_end,
                )
            {
                recovered
            } else {
                if legacy
                    && let Some(result) = try_recover_legacy_table_flat_to_first_close(
                        parser,
                        &probe,
                        opener_start,
                        in_head,
                        source_end,
                    )
                {
                    return result;
                }
                if let Some(owner_start) = owner_start {
                    parser.cache_underclosed_block_failure(BLOCK_TABLE.name, owner_start);
                }
                return Err(error);
            }
        }
    };
    let TableRowPlacement {
        ejected: mut post_table_ejected,
        breaks,
    } = placement;
    try_recover_empty_legacy_table_rows(
        parser,
        &mut rows,
        &mut errors,
        parsed.has_arguments,
    );
    if rows.is_empty() && parser.settings().layout.legacy() {
        cache_underclosed_table_failure(parser, BLOCK_TABLE.name, owner_start);
        return Err(parser.make_err(ParseErrorKind::TableContainsNonRow));
    }
    if legacy {
        clip_wikidot_table_anchor_scopes(&mut rows);
    }

    let table_type = TableType::Advanced;
    let fused_close = parser.wikidot_body_closed_with_fused_close(&BLOCK_TABLE);
    if legacy
        && !fused_close
        && post_table_ejected.is_empty()
        && !parser.in_wikidot_single_line_content()
        && !parser.in_wikidot_simple_table_cell()
        && parser.native_blockquote_depth().is_none()
        && !parser.in_wikidot_div_body()
        && parser.body_end_boundary_depth() == 0
        && let Some((is_ol, is_scored)) = wikidot_table_unclosed_explicit_list_item(
            &parser.full_text().inner()[opener_start..source_end],
        )
        && let Some((paragraph, mut tail_errors)) =
            consume_wikidot_post_table_crossed_explicit_list_tail(
                parser, is_ol, is_scored,
            )
    {
        post_table_ejected.push(paragraph);
        errors.append(&mut tail_errors);
    }
    if legacy
        && !fused_close
        && post_table_ejected.is_empty()
        && !parser.in_wikidot_single_line_content()
        && !parser.in_wikidot_simple_table_cell()
        && parser.native_blockquote_depth().is_none()
        && !parser.in_wikidot_div_body()
        && parser.body_end_boundary_depth() == 0
        && parser.current().token == Token::Whitespace
        && parser
            .look_ahead(0)
            .is_some_and(|next| next.token == Token::LineBreak)
        && parser.look_ahead(1).is_some_and(|next| {
            !matches!(
                next.token,
                Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
            )
        })
        && let Some((paragraph, mut tail_errors)) =
            consume_wikidot_post_table_spaced_paragraph(parser)
    {
        post_table_ejected.push(paragraph);
        errors.append(&mut tail_errors);
    }
    let mut table_elements: Vec<Element<'_>> = Vec::new();
    if breaks.is_empty() {
        table_elements.push(Element::Table(Box::new(Table {
            rows,
            attributes,
            table_type,
        })));
    } else {
        let mut segment_start = 0usize;
        for (row_index, mid) in breaks {
            let segment: Vec<_> = rows.drain(..row_index - segment_start).collect();
            table_elements.push(Element::Table(Box::new(Table {
                rows: segment,
                attributes: attributes.clone(),
                table_type,
            })));
            table_elements.extend(mid);
            segment_start = row_index;
        }
        table_elements.push(Element::Table(Box::new(Table {
            rows,
            attributes,
            table_type,
        })));
    }
    if residuals.is_empty() && foster.is_empty() && post_table_ejected.is_empty() {
        if fused_close {
            table_elements.push(text!("]"));
        }
        if table_elements.len() == 1 {
            let element = table_elements.pop().unwrap();
            ok!(false; element, errors)
        } else {
            ok!(false; Elements::Multiple(table_elements), errors)
        }
    } else {
        let mut elements = Vec::with_capacity(
            foster.len() + residuals.len() * 2 + post_table_ejected.len() + 2,
        );
        elements.extend(foster);
        if !residuals.is_empty() {
            let count = residuals.len();
            let mut fostered = Vec::with_capacity(count * 2 + 1);
            for (index, residual) in residuals.into_iter().enumerate() {
                let had_leading_blank = residual.starts_with('\n');
                let text = residual.trim_start_matches('\n');
                if index > 0 {
                    fostered.push(Element::LineBreak);
                    if had_leading_blank {
                        fostered.push(Element::LineBreak);
                    }
                }
                if index + 1 == count {
                    fostered.push(Element::Text(std::borrow::Cow::Owned(format!(
                        "{}\n",
                        text
                    ))));
                } else if had_leading_blank {
                    fostered
                        .push(Element::Text(std::borrow::Cow::Owned(text.to_owned())));
                } else {
                    fostered.push(Element::Text(residual));
                }
            }
            elements.push(Element::Partial(PartialElement::WikidotFoster(Box::new(fostered))));
        }
        elements.extend(table_elements);
        if fused_close {
            elements.push(text!("]"));
        }
        for ejected in post_table_ejected {
            if matches!(ejected, Element::Table(_))
                && matches!(elements.last(), Some(Element::Table(_)))
            {
                elements.push(Element::Text(Cow::Borrowed("\n")));
            }
            elements.push(ejected);
        }
        ok!(false; Elements::Multiple(elements), errors)
    }
}

fn stripslashes<'t>(value: &'t str) -> Cow<'t, str> {
    if !value.contains('\\') {
        return Cow::Borrowed(value);
    }
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('0') => out.push('\0'),
                Some(next) => out.push(next),
                None => {}
            }
        } else {
            out.push(ch);
        }
    }
    Cow::Owned(out)
}

fn parse_wikidot_backtracked_head_attributes<'t>(
    head: &'t str,
    settings: &WikitextSettings,
) -> AttributeMap<'t> {
    const TRIM_CHARS: &[char] = &[' ', '\t', '\n', '\r', '\0', '\x0B'];
    let trimmed = head.trim_matches(TRIM_CHARS);
    let mut parts = trimmed.split("=\"");
    let mut arguments = Arguments::new_case_sensitive();
    if !trimmed.is_empty() {
        arguments.mark_source_present();
    }
    let first = parts.next().expect("split yields at least one part");
    let mut key = first.trim_matches(TRIM_CHARS);
    for segment in parts {
        let (value, next_key) = match segment.rfind('"') {
            Some(quote) => (
                &segment[..quote],
                segment[quote + 1..].trim_matches(TRIM_CHARS),
            ),
            None => {
                let next_start =
                    segment.chars().next().map_or(segment.len(), char::len_utf8);
                ("", segment[next_start..].trim_matches(TRIM_CHARS))
            }
        };
        if !key.is_empty() {
            arguments.insert(key, stripslashes(value));
        }
        key = next_key;
    }
    arguments.to_attribute_map_without_bare_where(settings, |key, value| {
        AdvancedTableElement::Table.accepts_attribute(key, value)
    })
}

type RecoveredTable<'t> = (
    AttributeMap<'t>,
    Vec<TableRow<'t>>,
    Vec<Cow<'t, str>>,
    Vec<Element<'t>>,
    Vec<ParseError>,
);

/// In legacy Wikidot (`Text_Wiki_Parse_Tableadv`), an opener carrying leading
/// ASCII whitespace (`[[table ...]]`) can backtrack its closing `]]` across
/// one or more invalid leading `[[row]]` blocks up to the `]]` immediately
/// preceding a later valid `[[row]]`, folding the skipped prefix into the table
/// head (and hoisting any valid attributes parsed from it). Rows completed
/// inside the skipped span still join the table, and any non-row remainder of
/// the span is fostered ahead of it. Attributeless `[[table]]` and tables
/// whose trailing row is invalid cannot backtrack and remain literal.
fn try_recover_legacy_table_via_head_backtracking<'r, 't>(
    parser: &mut Parser<'r, 't>,
    probe: &Parser<'r, 't>,
    opener_start: usize,
    name_len: usize,
    in_head: bool,
    table_source_end: usize,
) -> Option<RecoveredTable<'t>>
where
    'r: 't,
{
    let full_source = parser.full_text().inner();
    let head_start = opener_start + 2 + name_len;
    if !full_source
        .as_bytes()
        .get(head_start)
        .is_some_and(u8::is_ascii_whitespace)
    {
        return None;
    }

    // A repeat attempt at the same table in the same context reuses the
    // recorded outcome: a proven failure returns at once, and a recorded
    // successful boundary skips the candidates that already failed instead
    // of reparsing each candidate body again.
    let cached_outcome =
        probe.table_head_backtracking_outcome(opener_start, table_source_end, in_head);
    if let Some(None) = cached_outcome {
        return None;
    }
    let cached_boundary = cached_outcome.flatten();

    let mut scan = probe.clone();
    scan.get_head_map_with_body_start_wikidot(&BLOCK_TABLE, in_head)
        .ok()?;
    let body_start_byte = scan.current().span_start();

    let mut nested_table_depth = 0usize;
    let mut saw_first_row = false;

    while scan.current().span_start() < table_source_end
        && scan.current().token != Token::InputEnd
    {
        if scan.current().token == Token::LeftBlock {
            let mut head = scan.clone();
            if let Ok(crate::parsing::rule::impls::block::BlockHeadName {
                name,
                had_segment,
                ..
            }) = head.get_block_name(false)
                && head.head_word_is_actionable(
                    &name,
                    matches!(name, Cow::Borrowed(_)),
                    had_segment,
                )
            {
                if name.eq_ignore_ascii_case("table") {
                    if saw_first_row {
                        nested_table_depth += 1;
                    }
                } else if nested_table_depth == 0 && name.eq_ignore_ascii_case("row") {
                    let row_start = scan.current().span_start();
                    let leading_is_empty =
                        full_source[body_start_byte..row_start].trim().is_empty();
                    if !saw_first_row && leading_is_empty {
                        saw_first_row = true;
                    } else {
                        let skipped_trimmed = full_source[body_start_byte..row_start]
                            .trim_end_matches(WIKIDOT_ROW_TRIM_CHARS);
                        if !saw_first_row
                            && ((!skipped_trimmed
                                .trim_start_matches(WIKIDOT_ROW_TRIM_CHARS)
                                .starts_with("[[")
                                && find_ignore_ascii_case(skipped_trimmed, "[[table")
                                    .is_none())
                                || !skipped_trimmed.ends_with("]]"))
                        {
                            if cached_boundary.is_none() {
                                probe.cache_table_head_backtracking_outcome(
                                    opener_start,
                                    table_source_end,
                                    in_head,
                                    None,
                                );
                            }
                            return None;
                        }
                        saw_first_row = true;
                        if skipped_trimmed.ends_with("]]")
                            && cached_boundary
                                .is_none_or(|boundary| row_start >= boundary)
                        {
                            let skipped_end = body_start_byte + skipped_trimmed.len();
                            let gap_has_newline = full_source[skipped_end..row_start]
                                .contains(['\n', '\r']);
                            let body_start = if gap_has_newline {
                                crate::parsing::rule::impls::block::BlockBodyStart::NextPhysicalLine
                            } else {
                                crate::parsing::rule::impls::block::BlockBodyStart::Inline
                            };
                            crate::work::record_work(1);
                            let mut candidate = scan.clone();
                            let body_result = {
                                let mut wrapped = ParserWrap::new(
                                    &mut candidate,
                                    AcceptsPartial::TableRow,
                                );
                                wrapped.get_body_elements_with_context(
                                    &BLOCK_TABLE,
                                    false,
                                    body_start,
                                    None,
                                )
                            };
                            if let Ok(body) = body_result
                                && candidate.current().span_start() <= table_source_end
                                && has_explicit_closer(
                                    &scan,
                                    candidate.current().span_start(),
                                    &["table"],
                                )
                            {
                                let (elements, mut errors, _) = body.into();
                                if let Ok((mut rows, residuals, mut foster)) =
                                    extract_table_rows(
                                        &candidate,
                                        elements,
                                        &[],
                                        None,
                                        None,
                                    )
                                    && !rows.is_empty()
                                {
                                    let folded_head =
                                        &full_source[head_start..skipped_end - 2];
                                    let attributes =
                                        parse_wikidot_backtracked_head_attributes(
                                            folded_head,
                                            parser.settings(),
                                        );
                                    let (
                                        mut skipped_rows,
                                        mut skipped_foster,
                                        mut skipped_errors,
                                    ) = recover_head_backtracking_skipped_span(
                                        probe, in_head, row_start,
                                    )
                                    .unwrap_or_default();
                                    errors.append(&mut skipped_errors);
                                    skipped_rows.extend(rows);
                                    skipped_foster.extend(foster);
                                    rows = skipped_rows;
                                    foster = skipped_foster;
                                    probe.cache_table_head_backtracking_outcome(
                                        opener_start,
                                        table_source_end,
                                        in_head,
                                        Some(row_start),
                                    );
                                    parser.update(&candidate);
                                    return Some((
                                        attributes, rows, residuals, foster, errors,
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        } else if scan.current().token == Token::LeftBlockEnd && nested_table_depth > 0 {
            let mut end = scan.clone();
            if end
                .get_end_block()
                .is_ok_and(|name| name.eq_ignore_ascii_case("table"))
            {
                nested_table_depth -= 1;
            }
        }

        scan.step().expect("non-InputEnd scan token");
    }

    if cached_boundary.is_none() {
        probe.cache_table_head_backtracking_outcome(
            opener_start,
            table_source_end,
            in_head,
            None,
        );
    }
    None
}

fn recover_head_backtracking_skipped_span<'r, 't>(
    probe: &Parser<'r, 't>,
    in_head: bool,
    row_start: usize,
) -> Option<(Vec<TableRow<'t>>, Vec<Element<'t>>, Vec<ParseError>)>
where
    'r: 't,
{
    let mut span_parser = probe.clone();
    span_parser
        .get_head_map_with_body_start_wikidot(&BLOCK_TABLE, in_head)
        .ok()?;
    let (elements, errors) = {
        let mut wrapped = ParserWrap::new(&mut span_parser, AcceptsPartial::TableRow);
        consume_legacy_paired_elements_until(&mut wrapped, row_start).ok()?
    };
    let mut rows = Vec::new();
    let mut foster = Vec::new();
    for element in elements {
        match element {
            Element::Partial(PartialElement::TableRow(row)) => rows.push(row),
            Element::Text(text) if text.chars().all(|c| c.is_whitespace()) => {}
            _ => foster.push(element),
        }
    }
    if foster
        .iter()
        .any(|element| matches!(element, Element::Container(_)))
    {
        let mut laid_out = Vec::with_capacity(foster.len() + 2);
        for element in foster {
            match element {
                Element::Container(mut container) => {
                    laid_out.extend(
                        (!matches!(laid_out.last(), Some(Element::LineBreak)))
                            .then_some(Element::LineBreak),
                    );
                    let elements = container.elements_mut();
                    let lead_missing = !elements.is_empty()
                        && !matches!(elements.first(), Some(Element::Text(text)) if text.as_ref() == "\n");
                    let trail_missing = !elements.is_empty()
                        && !matches!(elements.last(), Some(Element::Text(text)) if text.as_ref() == "\n");
                    let mut restored = Vec::with_capacity(elements.len() + 2);
                    restored.extend(lead_missing.then_some(text!("\n")));
                    restored.append(elements);
                    restored.extend(
                        trail_missing
                            .then_some(Element::LiteralText(Cow::Borrowed("\n"))),
                    );
                    *elements = restored;
                    laid_out.push(Element::Container(container));
                    laid_out.push(text!("\n"));
                }
                element => laid_out.push(element),
            }
        }
        foster = laid_out;
    }
    while foster
        .first()
        .is_some_and(|element| matches!(element, Element::LineBreak))
        && (foster.len() == 1 || matches!(foster[1], Element::Text(_)))
    {
        foster.remove(0);
    }
    while foster
        .last()
        .is_some_and(|element| matches!(element, Element::LineBreak))
        && (foster.len() == 1
            || matches!(foster.iter().nth_back(1), Some(Element::Text(_))))
    {
        foster.pop();
    }
    Some((rows.into_iter().map(|r| *r).collect(), foster, errors))
}

fn table_body_opens_with_footnote(elements: &[Element<'_>]) -> bool {
    for element in elements {
        match element {
            Element::LineBreak => continue,
            Element::Text(text) if text.chars().all(char::is_whitespace) => continue,
            Element::Footnote(_) => return true,
            _ => return false,
        }
    }
    false
}

fn wikidot_table_span_drops_below_quote_depth(
    source: &str,
    opener_start: usize,
    source_end: usize,
    required_depth: usize,
) -> bool {
    let Some(span) = source.get(opener_start..source_end) else {
        return false;
    };
    for line in span.lines().skip(1) {
        let trimmed = line.trim_start_matches([' ', '\t']);
        let depth = trimmed.bytes().take_while(|&b| b == b'>').count();
        if depth < required_depth {
            return true;
        }
    }
    false
}

fn try_parse_table_with_list_line_close<'r, 't>(
    parser: &mut Parser<'r, 't>,
    in_head: bool,
) -> Option<ParseResult<'r, 't, Elements<'t>>>
where
    'r: 't,
{
    let mut scan = parser.clone();
    let (table_args, _) = scan
        .get_head_map_with_body_start_wikidot(&BLOCK_TABLE, in_head)
        .ok()?;
    let table_attrs = table_args
        .to_attribute_map_without_bare_where(scan.settings(), |key, value| {
            AdvancedTableElement::Table.accepts_attribute(key, value)
        });

    let mut rows: Vec<TableRow<'t>> = Vec::new();
    let mut errors: Vec<ParseError> = Vec::new();
    let mut last_row_end: Option<usize> = None;

    loop {
        let _ = scan.get_optional_space();
        match scan.current().token {
            Token::LineBreak => {
                scan.step().ok()?;
            }
            Token::LeftBlock => {
                let mut row_probe = scan.clone();
                let Ok(success) = RULE_BLOCK.try_consume(&mut row_probe) else {
                    return None;
                };
                match success.item {
                    Elements::Single(Element::Partial(PartialElement::TableRow(row))) => {
                        rows.push(*row);
                        errors.extend(success.errors);
                        last_row_end = Some(row_probe.current().span_start());
                        scan.update(&row_probe);
                    }
                    _ => return None,
                }
            }
            Token::LeftBlockEnd => {
                let close_start = scan.current().span_start();
                let row_end = last_row_end?;
                if !scan.wikidot_byte_on_list_item_line(close_start) {
                    return None;
                }
                let gap = &scan.full_text().inner()[row_end..close_start];
                if gap.contains(['\n', '\r']) || !gap.chars().all(char::is_whitespace) {
                    return None;
                }
                let mut close = scan.clone();
                let end_name = close.get_end_block().ok()?;
                if !end_name.eq_ignore_ascii_case("table") {
                    return None;
                }
                scan.update(&close);
                break;
            }
            _ => return None,
        }
    }

    if rows.is_empty() {
        unreachable!("last_row_end is only set after rows.push");
    }
    clip_wikidot_table_anchor_scopes(&mut rows);

    let table = Element::Table(Box::new(Table {
        rows,
        attributes: table_attrs,
        table_type: TableType::Advanced,
    }));
    parser.update(&scan);
    Some(ok!(false; table, errors))
}

fn parse_row<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    if parser.settings().layout.legacy() && parser.in_wikidot_single_line_content() {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let owner_start = table_opener_start(parser, opener_start);
    if let Some(error) =
        cached_underclosed_table_error(parser, BLOCK_TABLE_ROW.name, owner_start)
    {
        return Err(error);
    }
    if legacy_block_name_is_spaced(parser, opener_start) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let parser = &mut ParserWrap::new(parser, AcceptsPartial::TableCell);
    let block = (&BLOCK_TABLE_ROW, "table row");
    let legacy = parser.settings().layout.legacy();
    let probe = (**parser).clone();
    if legacy && !wikidot_table_body_end_ahead(&probe, &BLOCK_TABLE_ROW) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if legacy {
        parser.clear_wikidot_borrowed_table_closers();
        parser.clear_wikidot_list_cut_by_cell_end();
        parser.clear_wikidot_li_tail_transfer();
        parser.clear_wikidot_explicit_list_yield_tail();
        parser.clear_wikidot_cell_div_li_opener();
        parser.clear_wikidot_cross_li_eject();
        parser.clear_wikidot_cell_list_count();
    }
    let cell_spans_guard =
        legacy.then(|| TableSpanFrameGuard::push(parser, TableSpanKind::Cell));
    let paired_row_span = legacy
        .then(|| parser.wikidot_block_pair_at_head_byte(opener_start))
        .flatten()
        .filter(|pair| {
            pair.kind == crate::parsing::parser::block_pairs::WikidotBlockKind::Row
                && pair.body_start_byte <= pair.closer_byte
                && pair.closer_byte <= parser.full_text().inner().len()
                && {
                    let full = parser.full_text().inner();
                    let mut search = pair.body_start_byte;
                    let mut found_unpaired = false;
                    while search < pair.closer_byte {
                        let Some(rel) = find_ignore_ascii_case(
                            &full[search..pair.closer_byte],
                            "[[/row]]",
                        ) else {
                            break;
                        };
                        let close_pos = search + rel;
                        if parser
                            .wikidot_block_pair_at_closer_byte(close_pos)
                            .is_none()
                            && !parser
                                .wikidot_list_line_table_closer_is_item_text(close_pos)
                        {
                            found_unpaired = true;
                            break;
                        }
                        search = close_pos + "[[/row]]".len();
                    }
                    found_unpaired
                }
        });
    let parsed = if let Some(row_pair) = paired_row_span {
        let (arguments, _) =
            parser.get_head_map_with_body_start_wikidot(&BLOCK_TABLE_ROW, in_head)?;
        let has_arguments = arguments.has_source();
        let attributes = arguments
            .to_attribute_map_without_bare_where(parser.settings(), |key, value| {
                AdvancedTableElement::Row.accepts_attribute(key, value)
            });
        let (elements, errors) =
            consume_legacy_paired_elements_until(parser, row_pair.closer_byte)?;
        assert_eq!(parser.current().span_start(), row_pair.closer_byte);
        let close_name = parser.get_end_block()?;
        if !close_name.eq_ignore_ascii_case("row") {
            unreachable!("paired row closer is row");
        }
        ParsedBlock {
            elements,
            attributes,
            errors,
            has_arguments,
        }
    } else {
        match parse_block(
            parser,
            name,
            flag_star,
            flag_score,
            in_head,
            block,
            AdvancedTableElement::Row,
        ) {
            Ok(parsed) => parsed,
            Err(error) => {
                cache_table_end_of_input_error(
                    parser,
                    BLOCK_TABLE_ROW.name,
                    owner_start,
                    &error,
                );
                return Err(error);
            }
        }
    };
    let source_end = parser.current().span_start();
    if legacy && !has_explicit_closer(&probe, source_end, &["row"]) {
        cache_underclosed_table_failure(parser, BLOCK_TABLE_ROW.name, owner_start);
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let straddle_list_pending = legacy && parser.take_wikidot_list_cut_by_cell_end();
    let li_tail_transfer = if legacy {
        parser.take_wikidot_li_tail_transfer()
    } else {
        None
    };
    let li_yield_tail = legacy && parser.take_wikidot_explicit_list_yield_tail();
    let cross_li_eject = if legacy {
        parser.wikidot_cross_li_eject()
    } else {
        Vec::new()
    };
    let cross_li_outer = if legacy {
        parser.take_wikidot_cross_li_outer()
    } else {
        None
    };
    let cell_spans = cell_spans_guard
        .map(TableSpanFrameGuard::finish)
        .unwrap_or_default();
    let (mut cells, mut residuals, foster) = extract_table_cells(
        parser,
        parsed.elements,
        straddle_list_pending,
        li_tail_transfer,
        li_yield_tail,
        cross_li_eject,
        cross_li_outer,
        &cell_spans,
        source_end,
    )?;
    if legacy {
        absorb_nested_failed_table_sibling_cells(
            parser.full_text().inner(),
            &mut cells,
            &cell_spans,
            source_end,
        );
    }
    let borrowed_row_closer =
        legacy && parser.take_wikidot_borrowed_row_closer_for_cell();
    if cells.is_empty() && legacy {
        return Err(parser.make_err(ParseErrorKind::TableRowContainsNonCell));
    }
    if borrowed_row_closer
        && let BorrowedRowCloserAppend::Pair(pair_cell_closer) =
            append_borrowed_table_row_closer(parser, &mut cells, &cell_spans, source_end)
        && let Some(pos) = residuals.iter().position(|residual| {
            residual
                .trim_matches(WIKIDOT_ROW_TRIM_CHARS)
                .eq_ignore_ascii_case(&pair_cell_closer)
        })
    {
        residuals.remove(pos);
    }
    let attributes = parsed.attributes;
    let errors = parsed.errors;

    if legacy {
        record_active_span(parser, TableSpanKind::Row, (opener_start, source_end));
    }
    let row = TableRow { cells, attributes };
    let element = Element::Partial(PartialElement::TableRow(Box::new(row)));
    if residuals.is_empty() && foster.is_empty() {
        ok!(false; element, errors)
    } else {
        let mut elements = residuals.into_iter().map(Element::Text).collect::<Vec<_>>();
        elements.push(element);
        elements.extend(foster);
        ok!(false; Elements::Multiple(elements), errors)
    }
}

fn clip_wikidot_table_anchor_scopes(rows: &mut [TableRow<'_>]) {
    let mut pending = 0usize;
    for row in rows.iter_mut() {
        for cell in row.cells.iter_mut() {
            clip_wikidot_table_anchor_cell(&mut cell.elements, &mut pending);
        }
    }
}

fn clip_wikidot_table_anchor_cell<'t>(
    elements: &mut Vec<Element<'t>>,
    pending: &mut usize,
) {
    let mut anchors = 0usize;
    elements.retain(|element| match element {
        Element::Partial(PartialElement::InlineAnchorOpen(..)) => {
            anchors += 1;
            true
        }
        Element::Partial(PartialElement::InlineAnchorClose(_)) if *pending > 0 => {
            *pending -= 1;
            false
        }
        Element::Partial(PartialElement::InlineAnchorClose(_)) if anchors > 0 => {
            anchors -= 1;
            true
        }
        _ => true,
    });
    let mut nested_anchors = 0usize;
    for element in elements.iter_mut() {
        if let Element::Container(container) = element {
            nested_anchors += close_nested_anchor_scopes(container.elements_mut());
        }
    }
    for _ in 0..anchors {
        elements.push(Element::Partial(PartialElement::InlineAnchorClose(
            Box::new(Cow::Borrowed("")),
        )));
    }
    *pending += anchors + nested_anchors;
}

fn close_nested_anchor_scopes<'t>(elements: &mut Vec<Element<'t>>) -> usize {
    let mut closed = 0usize;
    for element in elements.iter_mut() {
        if let Element::Container(container) = element {
            closed += close_nested_anchor_scopes(container.elements_mut());
        }
    }
    let mut anchors = 0usize;
    for element in elements.iter() {
        match element {
            Element::Partial(PartialElement::InlineAnchorOpen(..)) => anchors += 1,
            Element::Partial(PartialElement::InlineAnchorClose(_)) => {
                anchors = anchors.saturating_sub(1)
            }
            _ => {}
        }
    }
    for _ in 0..anchors {
        elements.push(Element::Partial(PartialElement::InlineAnchorClose(
            Box::new(Cow::Borrowed("")),
        )));
    }
    closed + anchors
}

fn cross_relocate_div_break<'t>(
    parser: &Parser<'_, '_>,
    cell_elements: &mut [Element<'t>],
) {
    if !parser.settings().layout.legacy() || !parser.wikidot_cross_li_fired() {
        return;
    }
    let Some(ordinal) = parser.wikidot_div_list_ordinal() else {
        return;
    };
    let Some(element) = cell_elements
        .iter_mut()
        .filter_map(|element| match element {
            Element::List { .. } => Some(element),
            _ => None,
        })
        .nth(ordinal)
    else {
        return;
    };
    let Element::List { items, .. } = element else {
        unreachable!();
    };
    let mut relocated = false;
    if let Some(crate::tree::ListItem::Elements { elements, .. }) = items.last_mut()
        && matches!(elements.last(), Some(Element::LineBreak))
    {
        elements.pop();
        relocated = true;
    }
    if relocated {
        parser.prepend_wikidot_cross_li_eject(Element::LineBreak);
    }
}

fn repay_borrowed_table_closers<'r, 't>(
    parser: &mut Parser<'r, 't>,
    cell_elements: &mut Vec<Element<'t>>,
    source: &str,
    nested_stray_outer_closer: &Option<String>,
) -> Option<String> {
    if nested_stray_outer_closer.is_none()
        && parser.wikidot_borrowed_table_cell_closers_remaining() == 0
        && take_borrowed_pair_residual(cell_elements)
    {
        parser.record_wikidot_borrowed_table_closers(1, 1);
    }
    if borrowed_table_trailing_shape(cell_elements)
        && find_table_opener_in_cell(source).is_some()
        && parser.take_wikidot_borrowed_table_cell_closer()
    {
        parser.set_wikidot_borrowed_row_closer_for_cell();
        last_cell_closer(source).map(|(pos, len)| source[pos..pos + len].to_owned())
    } else {
        None
    }
}

fn parse_cell_regular<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    let legacy = parser.settings().layout.legacy();
    if legacy && parser.in_wikidot_single_line_content() {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if legacy && !legacy_some_cell_closer_reaches_row(parser, opener_start) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let cache_rule = if legacy {
        BLOCK_TABLE_CELL_BODY.name
    } else {
        BLOCK_TABLE_CELL_REGULAR.name
    };
    let owner_start = table_opener_start(parser, opener_start);
    if let Some(error) = cached_underclosed_table_error(parser, cache_rule, owner_start) {
        return Err(error);
    }
    if legacy_block_name_is_spaced(parser, opener_start) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let block = if legacy {
        (&BLOCK_TABLE_CELL_BODY, "table cell (regular)")
    } else {
        (&BLOCK_TABLE_CELL_REGULAR, "table cell (regular)")
    };
    let source_start = parser.current().span_start();
    let probe = parser.clone();
    prepare_legacy_cell_body(parser, &probe, legacy)?;

    let parsed = match parse_block(
        parser,
        name,
        flag_star,
        flag_score,
        in_head,
        block,
        AdvancedTableElement::Cell,
    ) {
        Ok(parsed) => parsed,
        Err(error) => {
            if legacy
                && let Some(recovered) = try_recover_line_block_cell_close(
                    parser,
                    &probe,
                    opener_start,
                    in_head,
                    block.0,
                )
            {
                return Ok(recovered);
            }
            cache_table_end_of_input_error(parser, cache_rule, owner_start, &error);
            return Err(error);
        }
    };
    let source_end = parser.current().span_start();
    let source = &parser.full_text().inner()[source_start..source_end];
    if legacy && !has_explicit_closer(&probe, source_end, &["cell", "hcell"]) {
        return recover_or_fail_unclosed_cell(
            parser,
            &probe,
            opener_start,
            owner_start,
            in_head,
            block.0,
        );
    }
    let (mut cell_elements, foster, had_foster) =
        split_wikidot_foster(parser, parsed.elements);
    if legacy {
        cross_relocate_div_break(parser, &mut cell_elements);
    }
    let preserve_single_paragraph = legacy && (source.contains("\n\n") || had_foster);
    let mut header = legacy && cell_closer_is_header(&probe, source_end);
    let nested_stray_outer_closer = if legacy {
        consume_nested_table_stray_cell_closer(&mut cell_elements, source, header).map(
            |(stray_is_header, outer_closer)| {
                header = stray_is_header;
                outer_closer
            },
        )
    } else {
        None
    };
    if legacy
        && nested_stray_outer_closer.is_none()
        && cell_elements
            .iter()
            .any(|element| matches!(element, Element::Table(_)))
        && let Some(surplus_header) = nested_table_surplus_closer_header(source)
    {
        header = surplus_header;
    }
    let borrowed_cell_closer = if legacy {
        repay_borrowed_table_closers(
            parser,
            &mut cell_elements,
            source,
            &nested_stray_outer_closer,
        )
    } else {
        None
    };
    if legacy {
        record_active_span(parser, TableSpanKind::Cell, (opener_start, source_end));
    }

    parse_cell(
        cell_elements,
        parsed.attributes,
        parsed.errors,
        CellParseConfig {
            header,
            wikidot_paragraphs: legacy,
            preserve_single_paragraph,
            legacy,
            cell_body_source: legacy.then(|| extract_cell_body_source(source, in_head)),
            nested_stray_outer_closer: Some(CellTrailingClosers {
                stray_outer: nested_stray_outer_closer,
                borrowed: borrowed_cell_closer,
            }),
        },
        foster,
    )
}

fn parse_cell_header<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    let legacy = parser.settings().layout.legacy();
    if legacy && parser.in_wikidot_single_line_content() {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if legacy && !legacy_some_cell_closer_reaches_row(parser, opener_start) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let cache_rule = BLOCK_TABLE_CELL_BODY.name;
    let owner_start = table_opener_start(parser, opener_start);
    if let Some(error) = cached_underclosed_table_error(parser, cache_rule, owner_start) {
        return Err(error);
    }
    if legacy_block_name_is_spaced(parser, opener_start) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let block = (&BLOCK_TABLE_CELL_BODY, "table cell (header)");
    let source_start = parser.current().span_start();
    let probe = parser.clone();
    prepare_legacy_cell_body(parser, &probe, legacy)?;

    let parsed = match parse_block(
        parser,
        name,
        flag_star,
        flag_score,
        in_head,
        block,
        AdvancedTableElement::Cell,
    ) {
        Ok(parsed) => parsed,
        Err(error) => {
            if legacy
                && let Some(recovered) = try_recover_line_block_cell_close(
                    parser,
                    &probe,
                    opener_start,
                    in_head,
                    block.0,
                )
            {
                return Ok(recovered);
            }
            cache_table_end_of_input_error(parser, cache_rule, owner_start, &error);
            return Err(error);
        }
    };
    let source_end = parser.current().span_start();
    let source = &parser.full_text().inner()[source_start..source_end];
    if legacy && !has_explicit_closer(&probe, source_end, &["cell", "hcell"]) {
        return recover_or_fail_unclosed_cell(
            parser,
            &probe,
            opener_start,
            owner_start,
            in_head,
            block.0,
        );
    }
    let (mut cell_elements, foster, had_foster) =
        split_wikidot_foster(parser, parsed.elements);
    if legacy {
        cross_relocate_div_break(parser, &mut cell_elements);
    }
    let preserve_single_paragraph = legacy && (source.contains("\n\n") || had_foster);
    let mut header = cell_closer_is_header(&probe, source_end);
    let nested_stray_outer_closer = if legacy {
        consume_nested_table_stray_cell_closer(&mut cell_elements, source, header).map(
            |(stray_is_header, outer_closer)| {
                header = stray_is_header;
                outer_closer
            },
        )
    } else {
        None
    };
    if legacy
        && nested_stray_outer_closer.is_none()
        && cell_elements
            .iter()
            .any(|element| matches!(element, Element::Table(_)))
        && let Some(surplus_header) = nested_table_surplus_closer_header(source)
    {
        header = surplus_header;
    }
    let borrowed_cell_closer = if legacy {
        repay_borrowed_table_closers(
            parser,
            &mut cell_elements,
            source,
            &nested_stray_outer_closer,
        )
    } else {
        None
    };
    if legacy {
        record_active_span(parser, TableSpanKind::Cell, (opener_start, source_end));
    }

    parse_cell(
        cell_elements,
        parsed.attributes,
        parsed.errors,
        CellParseConfig {
            header,
            wikidot_paragraphs: legacy,
            preserve_single_paragraph,
            legacy,
            cell_body_source: legacy.then(|| extract_cell_body_source(source, in_head)),
            nested_stray_outer_closer: Some(CellTrailingClosers {
                stray_outer: nested_stray_outer_closer,
                borrowed: borrowed_cell_closer,
            }),
        },
        foster,
    )
}

fn cell_closer_is_header<'r: 't, 't>(probe: &Parser<'r, 't>, end: usize) -> bool {
    explicit_closer_name(probe, end).as_deref() == Some("hcell")
}

fn try_recover_line_block_cell_close<'r, 't>(
    parser: &mut Parser<'r, 't>,
    probe: &Parser<'r, 't>,
    opener_start: usize,
    in_head: bool,
    block_rule: &BlockRule,
) -> Option<ParseSuccess<'r, 't, Elements<'t>>>
where
    'r: 't,
{
    let mut head_scan = probe.clone();
    let (arguments, _) = head_scan
        .get_head_map_with_body_start_wikidot(block_rule, in_head)
        .ok()?;
    let body_byte_start = head_scan.current().span_start();
    let source = probe.full_text().inner();
    let index = probe.wikidot_table_scan_index();
    let (closer_byte, closer_len) =
        index.first_cell_closer_at_or_after(body_byte_start)?;
    let closer_end = closer_byte + closer_len;
    let on_list_or_heading = probe.wikidot_byte_on_list_item_line(closer_byte)
        || (probe.wikidot_byte_on_heading_line(closer_byte)
            && !probe.wikidot_byte_on_heading_line(opener_start));
    if !on_list_or_heading
        || cell_closer_on_native_table_row_line(probe, closer_byte, opener_start)
    {
        return None;
    }
    let row = WikidotTableScanIndex::first_at_or_after(&index.row_closers, closer_end)?;
    if source[closer_end..row].contains(['\n', '\r'])
        || !gap_is_space_or_quote_or_iftags(probe, closer_end, row)
    {
        return None;
    }
    let raw_body = &source[body_byte_start..closer_byte];
    if text_contains_wikidot_row_closer(raw_body) {
        return None;
    }

    let mut attributes = arguments
        .to_attribute_map_without_bare_where(probe.settings(), |key, value| {
            AdvancedTableElement::Cell.accepts_attribute(key, value)
        });
    if attributes
        .get()
        .get("colspan")
        .is_some_and(|value| value == "0")
    {
        attributes.remove("colspan");
    }
    if attributes
        .get()
        .get("rowspan")
        .is_some_and(|value| value == "0")
    {
        attributes.remove("rowspan");
    }
    let column_span = attributes
        .get()
        .get("colspan")
        .and_then(|value| parse_column_span_semantic(value))
        .unwrap_or_else(column_span_one);

    let synthetic =
        format!("[[table]][[row]][[cell]]{raw_body}\n[[/cell]][[/row]][[/table]]");
    let tokens = crate::tokenize(&synthetic);
    let (tree, _) = crate::parse(&tokens, probe.page_info(), probe.settings()).into();
    let recovered_elements = unwrap_synthetic_single_cell_table(tree.elements)?;
    let header = &source[closer_byte..closer_end] == "[[/hcell]]";

    let mut end_scan = head_scan;
    while end_scan.current().token != Token::InputEnd
        && end_scan.current().span_start() < closer_end
    {
        end_scan.step().ok()?;
    }
    if end_scan.current().span_start() != closer_end {
        return None;
    }
    parser.update(&end_scan);

    let cell = TableCell {
        header,
        column_span,
        align: None,
        elements: recovered_elements,
        attributes,
    };
    Some(ParseSuccess::new(
        Elements::Single(Element::Partial(PartialElement::TableCell(Box::new(cell)))),
        Vec::new(),
        false,
    ))
}

fn text_contains_wikidot_row_closer(text: &str) -> bool {
    find_ignore_ascii_case(text, "[[/row]]").is_some()
}

struct CellTrailingClosers {
    stray_outer: Option<String>,
    borrowed: Option<String>,
}

struct CellParseConfig<'t> {
    header: bool,
    wikidot_paragraphs: bool,
    preserve_single_paragraph: bool,
    legacy: bool,
    cell_body_source: Option<&'t str>,
    nested_stray_outer_closer: Option<CellTrailingClosers>,
}

/// An indented cell closer line leaves a break at the end of a
/// multi-paragraph cell body on live: inside the last paragraph, or
/// bare after a trailing div. A single-paragraph cell unwraps its
/// paragraph and keeps no break, and a closer at column zero or on the
/// content line leaves none either. The body source here has the closer
/// stripped, so an indented closer shows up as a trailing newline plus
/// horizontal whitespace.
fn restore_indented_cell_closer_break<'t>(
    elements: &mut Vec<Element<'t>>,
    body_source: &str,
) {
    // The closer is usually already stripped, leaving the indent as
    // trailing horizontal whitespace; do not trim it away. Only when
    // the closer is still present do we cut it (and anything after it).
    let trimmed = body_source.trim_end();
    let without_closer = ["[[/hcell]]", "[[/cell]]"]
        .iter()
        .find_map(|closer| {
            let start = trimmed.len().checked_sub(closer.len())?;
            trimmed.as_bytes()[start..]
                .eq_ignore_ascii_case(closer.as_bytes())
                .then(|| &trimmed[..start])
        })
        .unwrap_or(body_source);
    let indent_len = without_closer
        .bytes()
        .rev()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    if indent_len == 0 {
        return;
    }
    let before_indent = without_closer.trim_end_matches([' ', '\t']);
    if !before_indent.ends_with('\n') || !before_indent.contains("\n\n") {
        return;
    }
    // The break itself is materialized late in the legacy pipeline
    // (apply_wikidot_cell_indented_closer_breaks): block-edge trimming
    // between here and there would strip a trailing break pushed now,
    // and table assembly rebuilds containers, so the mark rides in an
    // attribute rather than an internal flag.
    if let Some(Element::Container(container)) = elements.last_mut()
        && matches!(
            container.ctype(),
            ContainerType::Paragraph
                | ContainerType::Div
                | ContainerType::Note
                | ContainerType::Align(_)
        )
    {
        container.attributes_mut().insert(
            crate::tree::WIKIDOT_CELL_INDENTED_CLOSER_BREAK_MARKER,
            std::borrow::Cow::Borrowed(""),
        );
    }
}

fn parse_cell<'r, 't>(
    mut elements: Vec<Element<'t>>,
    mut attributes: AttributeMap<'t>,
    errors: Vec<ParseError>,
    config: CellParseConfig<'t>,
    foster: Vec<Element<'t>>,
) -> ParseResult<'r, 't, Elements<'t>> {
    let CellParseConfig {
        header,
        wikidot_paragraphs,
        preserve_single_paragraph,
        legacy,
        cell_body_source,
        nested_stray_outer_closer,
    } = config;
    let (nested_stray_outer_closer, borrowed_cell_closer) =
        match nested_stray_outer_closer {
            Some(closers) => (closers.stray_outer, closers.borrowed),
            None => (None, None),
        };
    let dissolved_pre =
        wikidot_paragraphs && legacy && cell_starts_with_dissolved_pre(&elements);
    let dissolved_leading =
        wikidot_paragraphs && legacy && cell_starts_with_dissolved_leading(&elements);
    trim_cell_whitespace(&mut elements);
    if wikidot_paragraphs {
        strip_cell_paragraph_boundaries(&mut elements);
        if dissolved_pre {
            unwrap_cell_paragraph_before_dissolved_break(&mut elements);
        }
        if dissolved_leading {
            elements.insert(0, Element::LineBreak);
        }
        if !preserve_single_paragraph {
            unwrap_single_cell_paragraph(&mut elements);
            unwrap_cell_paragraph_before_centered(&mut elements);
            if let Some(body_source) = cell_body_source {
                unwrap_cell_paragraphs_around_aligned_images(&mut elements, body_source);
            }
        }
        if legacy {
            unwrap_wikidot_paragraph_after_explicit_list(&mut elements);
            if let Some(body_source) = cell_body_source {
                normalize_wikidot_cell_lead_before_scored_list(
                    &mut elements,
                    body_source,
                );
                restore_nested_table_cell_seams(&mut elements, body_source);
                restore_nested_table_cell_text_seam_breaks(&mut elements, body_source);
                restore_indented_cell_closer_break(&mut elements, body_source);
            }
            relocate_nested_failed_table_cell_residual(&mut elements);
            lift_triple_nested_table_stray_closer(&mut elements);
            if nested_stray_outer_closer.is_none() && borrowed_cell_closer.is_none() {
                repair_nested_table_foster_trailing_closers(&mut elements);
            }
            if let Some(outer_closer) = nested_stray_outer_closer {
                append_nested_table_stray_outer_closer(&mut elements, outer_closer);
            }
            if let Some(closer) = borrowed_cell_closer {
                append_borrowed_table_cell_closer(&mut elements, &closer);
            }
        }
    }

    let column_span = if legacy {
        if attributes
            .get()
            .get("colspan")
            .is_some_and(|value| value == "0")
        {
            attributes.remove("colspan");
        }
        if attributes
            .get()
            .get("rowspan")
            .is_some_and(|value| value == "0")
        {
            attributes.remove("rowspan");
        }
        attributes
            .get()
            .get("colspan")
            .and_then(|value| parse_column_span_semantic(value))
            .unwrap_or_else(column_span_one)
    } else {
        match attributes.remove("colspan") {
            Some(value) => match value.parse() {
                Ok(value) => value,
                Err(_) if value == "0" => column_span_one(),
                Err(_) => {
                    assert!(attributes.insert("colspan", value));
                    column_span_one()
                }
            },
            None => column_span_one(),
        }
    };

    let cell = TableCell {
        header,
        column_span,
        align: None,
        elements,
        attributes,
    };
    let element = Element::Partial(PartialElement::TableCell(Box::new(cell)));

    if foster.is_empty() {
        ok!(false; element, errors)
    } else {
        let mut elements = Vec::with_capacity(foster.len() + 1);
        elements.push(element);
        elements.extend(foster);
        ok!(false; Elements::Multiple(elements), errors)
    }
}

fn column_span_one() -> NonZeroU32 {
    NonZeroU32::MIN
}

struct BoundedU32DecimalLexeme<'a> {
    significant_digits: &'a str,
}

impl<'a> BoundedU32DecimalLexeme<'a> {
    const MAX_SIGNIFICANT_DIGITS: usize = 10;

    fn from_value(value: &'a str) -> Option<Self> {
        let digits = value.strip_prefix('+').unwrap_or(value);
        let significant_digits = digits.trim_start_matches('0');
        if significant_digits.is_empty()
            || significant_digits.len() > Self::MAX_SIGNIFICANT_DIGITS
        {
            return None;
        }
        Some(BoundedU32DecimalLexeme { significant_digits })
    }

    fn parse_non_zero(self) -> Option<NonZeroU32> {
        self.significant_digits.parse().ok()
    }
}

fn parse_column_span_semantic(value: &str) -> Option<NonZeroU32> {
    BoundedU32DecimalLexeme::from_value(value)?.parse_non_zero()
}

fn extract_cell_body_source(source: &str, in_head: bool) -> &str {
    let body = if in_head {
        source.find("]]").map_or(source, |idx| &source[idx + 2..])
    } else {
        source
    };
    let body = strip_trailing_block_closer_exact(body, "[[/hcell]]");
    strip_trailing_block_closer_exact(body, "[[/cell]]")
}

fn strip_trailing_block_closer_exact<'a>(slice: &'a str, closer: &str) -> &'a str {
    let start = slice.len().saturating_sub(closer.len());
    if slice.len() >= closer.len()
        && slice.as_bytes()[start..].eq_ignore_ascii_case(closer.as_bytes())
    {
        &slice[..start]
    } else {
        slice
    }
}

fn strip_wikidot_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut cursor = 0usize;
    while let Some(rel) = source[cursor..].find("[!--") {
        let start = cursor + rel;
        out.push_str(&source[cursor..start]);
        let after_open = start + 4;
        if let Some(end_rel) = source[after_open..].find("--]") {
            cursor = after_open + end_rel + 3;
        } else {
            out.push_str(&source[start..]);
            return out;
        }
    }
    out.push_str(&source[cursor..]);
    out
}

fn find_table_opener_in_cell(source: &str) -> Option<usize> {
    let lower = source.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut cursor = 0usize;
    while let Some(rel) = lower[cursor..].find("[[table") {
        let pos = cursor + rel;
        let after = pos + 7;
        if bytes
            .get(after)
            .is_some_and(|b| matches!(b, b']' | b' ' | b'\t' | b'\n' | b'\r'))
        {
            return Some(pos);
        }
        cursor = after;
    }
    None
}

fn is_horizontal_whitespace_seam(slice: &str) -> bool {
    let Some((before, after)) = slice.split_once('\n') else {
        return false;
    };
    let before = before.strip_suffix('\r').unwrap_or(before);
    !before.is_empty()
        && before.bytes().all(|b| matches!(b, b' ' | b'\t'))
        && !after.is_empty()
        && after.bytes().all(|b| matches!(b, b' ' | b'\t'))
}

fn has_leading_nested_table_break_paragraph(body_source: &str) -> bool {
    let Some(table_pos) = find_table_opener_in_cell(body_source) else {
        return false;
    };
    let prefix = strip_wikidot_comments(&body_source[..table_pos]);
    // Explicit Wikidot break (` _\n`) immediately before nested `[[table]]`.
    if let Some(before_break) = prefix
        .strip_suffix(" _\n")
        .or_else(|| prefix.strip_suffix(" _\r\n"))
        && before_break
            .bytes()
            .all(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r'))
    {
        return true;
    }
    // Whitespace seam: horizontal whitespace after `[[cell ...]]` (with
    // optional comments stripped above) + newline + horizontal indentation
    // before nested `[[table]]`.
    is_horizontal_whitespace_seam(&prefix)
}

fn has_trailing_nested_table_break_paragraph(body_source: &str) -> bool {
    let lower = body_source.to_ascii_lowercase();
    let Some(close_pos) = lower.rfind("[[/table]]") else {
        return false;
    };
    let mut suffix = &body_source[close_pos + 10..];
    // Horizontal whitespace must appear immediately after `[[/table]]`,
    // before any comment or newline.
    let leading_ws = suffix
        .bytes()
        .take_while(|b| matches!(b, b' ' | b'\t'))
        .count();
    if leading_ws == 0 {
        return false;
    }
    suffix = &suffix[leading_ws..];
    while let Some(rest) = suffix.strip_prefix("[!--") {
        let Some(end_rel) = rest.find("--]") else {
            return false;
        };
        suffix = &rest[end_rel + 3..];
    }
    let Some(after_nl) = suffix
        .strip_prefix("\r\n")
        .or_else(|| suffix.strip_prefix('\n'))
    else {
        return false;
    };
    !after_nl.is_empty() && after_nl.bytes().all(|b| matches!(b, b' ' | b'\t'))
}

fn make_break_only_paragraph<'t>() -> Element<'t> {
    Element::Container(Box::new(Container::new(
        ContainerType::Paragraph,
        vec![Element::LineBreak],
        AttributeMap::new(),
    )))
}

fn missing_table_closer_error_kind(source: &str, opener_start: usize) -> ParseErrorKind {
    if find_ignore_ascii_case(&source[opener_start..], "[[/table]]").is_some() {
        ParseErrorKind::TableContainsNonRow
    } else {
        ParseErrorKind::RuleFailed
    }
}

fn prepare_legacy_cell_body<'r, 't>(
    parser: &mut Parser<'r, 't>,
    probe: &Parser<'r, 't>,
    legacy: bool,
) -> Result<(), ParseError>
where
    'r: 't,
{
    if legacy {
        parser.clear_wikidot_cell_div_li_opener();
        parser.clear_wikidot_cell_list_count();
    }
    if legacy && !wikidot_table_body_end_ahead(probe, &BLOCK_TABLE_CELL_BODY) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    Ok(())
}

fn cache_underclosed_table_failure(
    parser: &Parser<'_, '_>,
    block_name: &'static str,
    owner_start: Option<usize>,
) {
    if let Some(owner_start) = owner_start {
        parser.cache_underclosed_block_failure(block_name, owner_start);
    }
}

fn recover_or_fail_unclosed_cell<'r, 't>(
    parser: &mut Parser<'r, 't>,
    probe: &Parser<'r, 't>,
    opener_start: usize,
    owner_start: Option<usize>,
    in_head: bool,
    block_rule: &BlockRule,
) -> ParseResult<'r, 't, Elements<'t>>
where
    'r: 't,
{
    if let Some(recovered) = try_recover_line_block_cell_close(
        parser,
        probe,
        opener_start,
        in_head,
        block_rule,
    ) {
        return Ok(recovered);
    }
    cache_underclosed_table_failure(parser, BLOCK_TABLE_CELL_BODY.name, owner_start);
    Err(parser.make_err(ParseErrorKind::RuleFailed))
}

fn push_ejected_closer_tail<'t>(
    tail: &str,
    post_table_ejected: Option<&mut Vec<Element<'t>>>,
) {
    let tail_trimmed = tail.trim_matches(['\n', '\r']);
    if !tail_trimmed.is_empty()
        && let Some(ejected) = post_table_ejected
    {
        ejected.push(Element::Text(Cow::Owned(format!("\n{tail_trimmed}"))));
    }
}

fn foster_leading_elements_with_newline<'t>(
    leading_elements: &mut Vec<Element<'t>>,
    foster: &mut Vec<Element<'t>>,
    foster_has_inter_row: &mut bool,
) {
    if !leading_elements.is_empty() {
        foster.append(leading_elements);
        foster.push(Element::Text(Cow::Borrowed("\n")));
        *foster_has_inter_row = true;
    }
}

fn foster_flat_table_residuals<'t>(residuals: Vec<Cow<'t, str>>) -> Element<'t> {
    let count = residuals.len();
    let mut fostered = Vec::with_capacity(count * 2);
    for (index, residual) in residuals.into_iter().enumerate() {
        if index > 0 {
            fostered.push(Element::LineBreak);
        }
        if index + 1 == count {
            fostered.push(Element::Text(Cow::Owned(format!("{residual}\n"))));
        } else {
            fostered.push(Element::Text(residual));
        }
    }
    Element::Partial(PartialElement::WikidotFoster(Box::new(fostered)))
}

fn should_expand_nested_failed_table_close(
    in_cell: bool,
    row_has_literal_table: bool,
    full_text: &str,
    outer_close_end: usize,
    cell_depth: usize,
) -> bool {
    !in_cell
        || row_has_literal_table
        || has_enclosing_table_closers_after(full_text, outer_close_end, cell_depth)
}

fn unwrap_synthetic_single_cell_table(
    mut elements: Vec<Element<'_>>,
) -> Option<Vec<Element<'static>>> {
    if elements.len() != 1 {
        return None;
    }
    let Element::Table(table) = elements.remove(0) else {
        return None;
    };
    if table.rows.len() != 1 || table.rows[0].cells.len() != 1 {
        return None;
    }
    Some(table.rows[0].cells[0].to_owned().elements)
}

#[cfg(test)]
mod coverage_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{FootnoteRef, ListItem, ListType};

    fn with_parser_mut<R>(
        input: &'static str,
        run: impl FnOnce(&mut Parser<'static, 'static>) -> R,
    ) -> R {
        let tokenization: &'static _ = Box::leak(Box::new(crate::tokenize(input)));
        let page_info: &'static PageInfo<'static> =
            Box::leak(Box::new(PageInfo::dummy()));
        let settings: &'static _ = Box::leak(Box::new(WikitextSettings::from_mode(
            WikitextMode::Page,
            Layout::Wikidot,
        )));
        let mut parser = Parser::new(tokenization, page_info, settings);
        parser
            .step()
            .expect("first token should follow input start");
        run(&mut parser)
    }

    fn with_parser_layout<R>(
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

    fn list_element(items: Vec<ListItem<'static>>) -> Element<'static> {
        Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(items),
            wikidot_explicit_block: false,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }
    }

    #[test]
    fn small_pure_table_helpers_cover_residual_branches() {
        assert_eq!(find_ignore_ascii_case("abc", ""), Some(0));
        assert_eq!(find_ignore_ascii_case("abc", "B"), Some(1));

        assert_eq!(stripslashes(r"\0a\"), Cow::<str>::Owned("\0a".to_owned()));

        assert_eq!(
            strip_wikidot_comments("a[!--unterminated"),
            "a[!--unterminated"
        );
        assert_eq!(strip_wikidot_comments("a[!--x--]b"), "ab");

        assert!(!has_trailing_nested_table_break_paragraph(
            "[[/table]] [!--unterminated"
        ));
        assert!(has_trailing_nested_table_break_paragraph(
            "[[/table]] [!--x--]\n  "
        ));
        assert!(!has_trailing_nested_table_break_paragraph("[[/table]] x"));

        assert!(table_body_opens_with_footnote(&[
            Element::LineBreak,
            text!("  "),
            Element::Footnote(FootnoteRef::new(1)),
        ]));
        assert!(!table_body_opens_with_footnote(&[text!("x")]));

        assert!(!wikidot_table_span_drops_below_quote_depth("abc", 5, 2, 1));
        assert!(!wikidot_table_cell_closer_swallowed_by_pipe_anchor(
            "abc", 5, 2
        ));
        assert!(!cell_closer_joined_via_scored_anchor_to_list_or_deflist(
            "abc", 0, 0
        ));
        assert!(!cell_closer_joined_via_scored_anchor_to_list_or_deflist(
            "abc", 9, 0
        ));
    }

    #[test]
    fn backtracked_head_attributes_cover_unquoted_segments() {
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let map = parse_wikidot_backtracked_head_attributes(
            "class=\"x\" data-a=\"unterminated next",
            &settings,
        );
        assert!(map.get().contains_key("class"));
        let map = parse_wikidot_backtracked_head_attributes(
            "rowspan=\"2\" style=\"color:red\" tail",
            &settings,
        );
        assert!(map.get().contains_key("style"));
        let map = parse_wikidot_backtracked_head_attributes("", &settings);
        assert!(map.get().is_empty());
    }

    #[test]
    fn legacy_region_scan_reuses_cached_end() {
        with_parser_mut("[[table]]\nx\n[[/table]]", |parser| {
            let first = legacy_table_region_end(parser, 0);
            let second = legacy_table_region_end(parser, 0);
            assert_eq!(first, second);
        });
    }

    #[test]
    fn raw_segment_and_table_inner_single_line_guards() {
        with_parser_mut("", |parser| {
            let _ = wikidot_table_line_raw_segment_end(parser);
        });
        with_parser_mut("@@raw@@", |parser| {
            let _ = wikidot_table_line_raw_segment_end(parser);
        });
        with_parser_mut("plain", |parser| {
            let _ = wikidot_table_line_raw_segment_end(parser);
        });
        with_parser_mut(
            "[[table]]\n[[row]][[cell]]x[[/cell]][[/row]]\n[[/table]]",
            |parser| {
                parser.set_in_wikidot_single_line_content(true);
                let result = parse_table_inner(parser, "table", 0, false, false, false);
                assert!(result.is_err());
            },
        );
    }

    #[test]
    fn recover_legacy_attributed_table_scans_rows_and_end() {
        with_parser_mut("[[row]][[cell]]x[[/cell]][[/row]][[/table]]", |parser| {
            let mut wrap = ParserWrap::new(parser, AcceptsPartial::TableRow);
            let recovered = recover_legacy_attributed_table(&mut wrap);
            assert!(recovered.is_some());
        });
        with_parser_mut("[[row]][[cell]]x[[/cell]][[/row]]", |parser| {
            parser.step().unwrap();
            parser.step().unwrap();
            let mut wrap = ParserWrap::new(parser, AcceptsPartial::TableRow);
            let recovered = recover_legacy_attributed_table(&mut wrap);
            assert!(recovered.is_none());
        });
        with_parser_mut(
            "text[[row]][[cell]]x[[/cell]][[/row]][[/table]]",
            |parser| {
                let mut wrap = ParserWrap::new(parser, AcceptsPartial::TableRow);
                let recovered = recover_legacy_attributed_table(&mut wrap);
                assert!(recovered.is_some());
            },
        );
    }

    #[test]
    fn nested_anchor_and_cross_li_helpers_cover_list_paths() {
        let mut elements = vec![Element::Partial(PartialElement::InlineAnchorOpen(
            AttributeMap::new(),
            None,
        ))];
        assert_eq!(close_nested_anchor_scopes(&mut elements), 1);
        assert_eq!(elements.len(), 2);

        with_parser_mut("x", |parser| {
            parser.set_wikidot_cross_li_fired();
            let mut elements = vec![text!("x")];
            cross_relocate_div_break(parser, &mut elements);
            assert_eq!(elements, vec![text!("x")]);

            parser.record_wikidot_div_list_ordinal(0);
            let mut elements = vec![text!("x")];
            cross_relocate_div_break(parser, &mut elements);
            assert_eq!(elements, vec![text!("x")]);

            let mut elements = vec![
                text!("before"),
                list_element(vec![ListItem::Elements {
                    attributes: AttributeMap::new(),
                    elements: Box::new(vec![text!("item"), Element::LineBreak]),
                }]),
            ];
            cross_relocate_div_break(parser, &mut elements);
            assert!(matches!(
                elements.as_slice(),
                [_, Element::List { items, .. }]
                    if matches!(
                        items.as_slice(),
                        [ListItem::Elements { elements, .. }]
                            if elements.as_slice() == vec![text!("item")]
                    )
            ));
        });
    }

    #[test]
    fn cell_close_recovery_clears_zero_spans_and_parses_body() {
        let source =
            "[[cell colspan=\"0\" rowspan=\"0\"]]body\n* x[[/cell]] [[/row]][[/table]]";
        with_parser_mut(source, |parser| {
            let probe = parser.clone();
            let recovered = try_recover_line_block_cell_close(
                parser,
                &probe,
                0,
                false,
                &BLOCK_TABLE_CELL_BODY,
            );
            assert!(recovered.is_some());
        });
    }

    #[test]
    fn parse_cell_with_body_source_runs_legacy_post_processing() {
        let outcome = parse_cell(
            vec![text!("lead"), text!("\n[[table]]")],
            AttributeMap::new(),
            Vec::new(),
            CellParseConfig {
                header: false,
                wikidot_paragraphs: true,
                preserve_single_paragraph: false,
                legacy: true,
                cell_body_source: Some("lead\n[[table]]"),
                nested_stray_outer_closer: None,
            },
            Vec::new(),
        );
        assert!(outcome.is_ok());
    }

    #[test]
    fn close_tag_helpers_match_triple_bracket_and_absent_closers() {
        assert!(source_ends_with_close_tag("x[[/TABLE]]]", "table"));
        assert!(!source_ends_with_close_tag("x[[/table]]", "table"));
        assert!(!source_ends_with_close_tag("[[/t]]]", "table"));
        assert!(source_contains_close_tag("a[[/Row]]b", "row"));
        assert!(!source_contains_close_tag("a[[/row]b", "row"));
        assert!(!source_contains_close_tag("a[[/ro", "row"));
    }

    #[test]
    fn head_backtracking_failure_is_memoized_across_attempts() {
        // No `[[/table]]` anywhere, so the one candidate row body reparse
        // fails; a second attempt at the same table must reuse the recorded
        // failure instead of reparsing the candidate.
        let src = "[[table ]][[row]][[cell]]a[[/cell]][[/row]][[rowx]][[row]][[cell]]b[[/cell]][[/row]]";
        with_parser_mut(src, |parser| {
            let head = parser.get_block_name(false).expect("table head");
            let probe = parser.clone();
            crate::reset_work();
            assert!(
                try_recover_legacy_table_via_head_backtracking(
                    parser,
                    &probe,
                    0,
                    "table".len(),
                    head.in_head,
                    src.len(),
                )
                .is_none()
            );
            assert!(
                crate::work_units() > 0,
                "first attempt should reparse a candidate"
            );
            crate::reset_work();
            assert!(
                try_recover_legacy_table_via_head_backtracking(
                    parser,
                    &probe,
                    0,
                    "table".len(),
                    head.in_head,
                    src.len(),
                )
                .is_none()
            );
            assert_eq!(
                crate::work_units(),
                0,
                "second attempt should hit the failure memo"
            );
        });
    }

    #[test]
    fn head_backtracking_success_boundary_is_reused_across_attempts() {
        let src = "[[table ]][[row]][[cell]]a[[/cell]][[/row]][[rowx]][[foo[!--c--]bar]][[row]][[cell]]b[[/cell]][[/row]][[/table]]";
        with_parser_mut(src, |parser| {
            let head = parser.get_block_name(false).expect("table head");
            let probe = parser.clone();
            let first = try_recover_legacy_table_via_head_backtracking(
                parser,
                &probe,
                0,
                "table".len(),
                head.in_head,
                src.len(),
            );
            assert!(first.is_some(), "first attempt should recover");
            let second = try_recover_legacy_table_via_head_backtracking(
                parser,
                &probe,
                0,
                "table".len(),
                head.in_head,
                src.len(),
            );
            assert!(second.is_some(), "second attempt should recover");
        });
    }

    #[test]
    fn head_backtracking_cached_boundary_failure_keeps_boundary() {
        // A recorded successful boundary is not overwritten by a later
        // failing scan in the same context, on either failure exit.
        for src in [
            "[[table ]]junk[[row]][[cell]]a[[/cell]][[/row]][[/table]]",
            "[[table ]][[row]][[cell]]a[[/cell]][[/row]][[rowx]][[row]][[cell]]b[[/cell]][[/row]]",
        ] {
            with_parser_mut(src, |parser| {
                let head = parser.get_block_name(false).expect("table head");
                let probe = parser.clone();
                probe.cache_table_head_backtracking_outcome(
                    0,
                    src.len(),
                    head.in_head,
                    Some(usize::MAX),
                );
                assert!(
                    try_recover_legacy_table_via_head_backtracking(
                        parser,
                        &probe,
                        0,
                        "table".len(),
                        head.in_head,
                        src.len(),
                    )
                    .is_none()
                );
                assert_eq!(
                    probe.table_head_backtracking_outcome(0, src.len(), head.in_head),
                    Some(Some(usize::MAX))
                );
            });
        }
    }

    #[test]
    fn residual_table_helpers_cover_false_branches() {
        with_parser_mut("[[table]]", |parser| {
            let _ = legacy_table_region_end(parser, 0);
            assert!(!has_explicit_closer(parser, 7, &["table"]));
        });
        with_parser_layout("abc", Layout::Wikijump, |parser| {
            assert!(!has_explicit_closer(parser, 3, &["table"]));
        });
        with_parser_mut("[[iftags +x]]y[[/iftags]]", |parser| {
            let len = parser.full_text().inner().len();
            assert!(!gap_is_space_or_quote_or_iftags(parser, 0, 5));
            assert!(gap_is_space_or_quote_or_iftags(parser, 0, len));
        });

        with_parser_mut(
            "[[row]][[cell]]x[[/cell]][[/row]][[/div]][[/table]]",
            |parser| {
                let mut wrap = ParserWrap::new(parser, AcceptsPartial::TableRow);
                let _ = recover_legacy_attributed_table(&mut wrap);
            },
        );
        with_parser_mut("[[row]][[cell]]x", |parser| {
            let mut wrap = ParserWrap::new(parser, AcceptsPartial::TableRow);
            let _ = recover_legacy_attributed_table(&mut wrap);
        });

        with_parser_mut("x", |parser| {
            parser.set_wikidot_cross_li_fired();
            parser.record_wikidot_div_list_ordinal(0);
            let mut elements = vec![list_element(vec![ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: Box::new(vec![text!("item")]),
            }])];
            cross_relocate_div_break(parser, &mut elements);
            assert!(
                matches!(&elements[0], Element::List { items, .. } if matches!(
                    &items[0],
                    ListItem::Elements { elements, .. } if elements.as_slice() == vec![text!("item")]
                ))
            );
        });
    }

    #[test]
    fn residual_table_parse_guards_cover_spaced_and_list_rows() {
        with_parser_mut("[[ row]][[cell]]x[[/cell]][[/row]]", |parser| {
            assert!(parse_row(parser, "row", 0, false, false, false).is_err());
        });
        with_parser_mut("[[ cell]]x[[/cell]][[/row]]", |parser| {
            assert!(parse_cell_regular(parser, "cell", 0, false, false, false).is_err());
        });
        with_parser_mut("[[ hcell]]x[[/hcell]][[/row]]", |parser| {
            assert!(parse_cell_header(parser, "hcell", 0, false, false, false).is_err());
        });

        for source in [
            "[[table]] [[footnote]]x[[/footnote]]",
            "[[table]][[footnote]]x[[/footnote]][[/table]]",
            "[[table]]\n[[row]][[cell]]x",
            "[[table]]\n[[row]][[cell]]x[[/cell]][[/row]]",
            "[[table class=\"x\"]]\n[[/table]]",
            "[[table]]\nplain\n[[/table]]",
        ] {
            with_parser_mut(source, |parser| {
                let _ = parse_table_inner(parser, "table", 0, false, false, false);
            });
        }
        for source in ["[[row]][[cell]]x[[/cell]]", "[[row]]plain"] {
            with_parser_mut(source, |parser| {
                let _ = parse_row(parser, "row", 0, false, false, false);
            });
        }

        let source = "[[cell]]\n>   || a ||[[/cell]]";
        with_parser_mut(source, |parser| {
            let byte = source.find("[[/cell]]").unwrap();
            assert!(cell_closer_on_native_table_row_line(parser, byte, 0));
        });
        with_parser_mut("[[row]][[cell]]x[[/cell]][[/row]]", |parser| {
            parser.set_discarding_hidden_body(true);
            parser.step().unwrap();
            parser.step().unwrap();
            let _ = parse_row(parser, "row", 0, false, false, false);
        });
        with_parser_mut("[[cell]]x[[/cell]][[/row]]", |parser| {
            parser.set_discarding_hidden_body(true);
            parser.step().unwrap();
            parser.step().unwrap();
            let _ = parse_cell_regular(parser, "cell", 0, false, false, false);
        });
        with_parser_mut("[[hcell]]x[[/hcell]][[/row]]", |parser| {
            parser.set_discarding_hidden_body(true);
            parser.step().unwrap();
            parser.step().unwrap();
            let _ = parse_cell_header(parser, "hcell", 0, false, false, false);
        });
        with_parser_mut("[[cell]]@@x[[/cell]][[/row]]", |parser| {
            parser.step().unwrap();
            parser.step().unwrap();
            let _ = parse_cell_regular(parser, "cell", 0, false, false, false);
        });
        with_parser_mut("[[hcell]]@@x[[/hcell]][[/row]]", |parser| {
            parser.step().unwrap();
            parser.step().unwrap();
            let _ = parse_cell_header(parser, "hcell", 0, false, false, false);
        });
    }

    #[test]
    fn residual_table_recovery_paths_cover_attributes_and_hcell() {
        let source = "[[cell class=\"x\" colspan=\"0\" rowspan=\"0\"]]body\n* x[[/cell]] [[/row]][[/table]]";
        with_parser_mut(source, |parser| {
            parser.step().unwrap();
            parser.step().unwrap();
            let probe = parser.clone();
            let recovered = try_recover_line_block_cell_close(
                parser,
                &probe,
                0,
                true,
                &BLOCK_TABLE_CELL_BODY,
            );
            assert!(recovered.is_some());
        });
        let hsource =
            "[[hcell colspan=\"0\" rowspan=\"0\"]]body\n* x[[/hcell]] [[/row]][[/table]]";
        with_parser_mut(hsource, |parser| {
            parser.step().unwrap();
            parser.step().unwrap();
            let probe = parser.clone();
            let recovered = try_recover_line_block_cell_close(
                parser,
                &probe,
                0,
                true,
                &BLOCK_TABLE_CELL_BODY,
            );
            assert!(recovered.is_some());
        });
        with_parser_mut(
            "[[cell colspan=\"0\" rowspan=\"0\"]]body\n* x[[/cell]] [[/row]][[/table]]",
            |parser| {
                parser.step().unwrap();
                parser.step().unwrap();
                let _ = parse_cell_regular(parser, "cell", 0, false, false, true);
            },
        );
        with_parser_mut(
            "[[hcell colspan=\"0\" rowspan=\"0\"]]body\n* x[[/hcell]] [[/row]][[/table]]",
            |parser| {
                parser.step().unwrap();
                parser.step().unwrap();
                let _ = parse_cell_header(parser, "hcell", 0, false, false, true);
            },
        );
        with_parser_mut(
            "[[cell colspan=\"2\"]]body\n* x[[/cell]] [[/row]][[/table]]",
            |parser| {
                parser.step().unwrap();
                parser.step().unwrap();
                let probe = parser.clone();
                let recovered = try_recover_line_block_cell_close(
                    parser,
                    &probe,
                    0,
                    true,
                    &BLOCK_TABLE_CELL_BODY,
                );
                let recovered = recovered.expect("recover cell");
                assert!(matches!(
                    recovered.item,
                    Elements::Single(Element::Partial(PartialElement::TableCell(cell)))
                        if cell.column_span.get() == 2
                ));
            },
        );
        with_parser_mut(
            "[[cell]]x[[/table]]y\n* [[/cell]] [[/row]][[/table]]",
            |parser| {
                parser.step().unwrap();
                parser.step().unwrap();
                let probe = parser.clone();
                let recovered = try_recover_line_block_cell_close(
                    parser,
                    &probe,
                    0,
                    true,
                    &BLOCK_TABLE_CELL_BODY,
                );
                assert!(recovered.is_some());
            },
        );
        for (wikidot_paragraphs, legacy, body_source) in [
            (true, true, None::<&'static str>),
            (true, false, None::<&'static str>),
        ] {
            let outcome = parse_cell(
                vec![text!("body")],
                AttributeMap::new(),
                Vec::new(),
                CellParseConfig {
                    header: false,
                    wikidot_paragraphs,
                    preserve_single_paragraph: false,
                    legacy,
                    cell_body_source: body_source,
                    nested_stray_outer_closer: None,
                },
                Vec::new(),
            );
            assert!(outcome.is_ok());
        }
    }

    #[test]
    fn residual_table_list_line_close_paths() {
        let source = "* [[table]]\n[[row]][[cell]]x[[/cell]][[/row]]\n* [[/table]]";
        let tokenization = crate::tokenize(source);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 2
            && parser.current().token != Token::InputEnd
        {
            parser.step().expect("advance to table head");
        }
        assert!(try_parse_table_with_list_line_close(&mut parser, false).is_none());
    }

    #[test]
    fn direct_extraction_and_recovery_guard_paths() {
        with_parser_mut("x", |parser| {
            let elements = vec![
                Element::Partial(PartialElement::TableRow(Box::new(TableRow {
                    attributes: AttributeMap::new(),
                    cells: Vec::new(),
                }))),
                Element::Text(Cow::Borrowed("\u{5b}\u{5b}/cell]]")),
                Element::Text(Cow::Borrowed("\u{5b}\u{5b}/hcell]]")),
                Element::Text(Cow::Borrowed(
                    "\u{5b}\u{5b}row]]\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]",
                )),
            ];
            let (rows, residuals, foster) =
                extract_table_rows(parser, elements, &[], None, None)
                    .expect("extract_table_rows should succeed");
            assert_eq!(rows.len(), 1);
            assert!(residuals.is_empty());
            assert!(foster.iter().any(|el| matches!(el, Element::LineBreak)));
        });

        with_parser_mut(
            "\u{5b}\u{5b}table]]\u{5b}\u{5b}[/table]] \u{5b}\u{5b}table]]x\u{5b}\u{5b}/row]]\u{5b}\u{5b}/table]]",
            |parser| {
                let probe = parser.clone();
                let source_len = parser.full_text().inner().len();
                assert!(
                    try_recover_legacy_table_flat_to_first_close(
                        parser, &probe, 0, false, source_len,
                    )
                    .is_none()
                );
            },
        );

        for source in [
            "* \u{5b}\u{5b}table]]\n\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]x\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\n\n* \u{5b}\u{5b}/table]]",
            "* \u{5b}\u{5b}table]]\n\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]x\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\n* \u{5b}\u{5b}/table]]",
            "* \u{5b}\u{5b}table]]\n\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]x\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\n\u{5b}\u{5b}/table]]",
        ] {
            with_parser_mut(source, |parser| {
                while parser.current().span_start() < 2
                    && parser.current().token != Token::InputEnd
                {
                    parser.step().expect("advance to table head");
                }
                let _ = try_parse_table_with_list_line_close(parser, false);
            });
        }
    }

    #[test]
    fn targeted_table_recovery_and_footnote_shapes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "* \u{5b}\u{5b}table]]\n\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]c\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\n\u{5b}\u{5b}/table]]",
            "* \u{5b}\u{5b}table]]\n\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]x\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\n* \u{5b}\u{5b}/table]]",
            "* \u{5b}\u{5b}table]]\n* \u{5b}\u{5b}row]]\n* \u{5b}\u{5b}cell]]\n* c\n* \u{5b}\u{5b}/cell]]\n* \u{5b}\u{5b}/row]]\n* \u{5b}\u{5b}/table]]",
            "\u{5b}\u{5b}table]]\n\u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]\n\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]a\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\n\u{5b}\u{5b}/table]]",
            "\u{5b}\u{5b}table]] \u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]\n\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]a\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\n\u{5b}\u{5b}/table]]",
            "\u{5b}\u{5b}table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]\n\u{5b}\u{5b}table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]inner\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]stray\u{5b}\u{5b}/table]]\n\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/table]]",
            "\u{5b}\u{5b}table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]\n\u{5b}\u{5b}table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]inner\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]stray1\u{5b}\u{5b}/table]]\nstray2\n\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/table]]",
            "\u{5b}\u{5b}table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]\n\u{5b}\u{5b}table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]\n\u{5b}\u{5b}table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]inner\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]stray\u{5b}\u{5b}/table]]\n\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/table]]\n\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/table]]",
            "\u{5b}\u{5b}table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]a\u{5b}\u{5b}table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]k\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]oops\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]n\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/table]]b\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/table]]",
            "\u{5b}\u{5b}table]]\u{5b}\u{5b}table]]\n\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]x\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\n\u{5b}\u{5b}/table]]",
            "\u{5b}\u{5b}table]]\u{5b}\u{5b}table]]\u{5b}\u{5b}table]]\n\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]x\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\n\u{5b}\u{5b}/table]]\u{5b}\u{5b}/table]]",
            "\u{5b}\u{5b}table]] \u{5b}\u{5b}table class=\"i\"]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]A\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/table]]\u{5b}\u{5b}/table]]",
            "\u{5b}\u{5b}table]]\n\u{5b}\u{5b}row]]\n\u{5b}\u{5b}cell]]\nA\n\u{5b}\u{5b}/cell]]\n\u{5b}\u{5b}/cell]]\n\u{5b}\u{5b}/cell]]\n\u{5b}\u{5b}/row]]\n\u{5b}\u{5b}/table]]",
            "\u{5b}\u{5b}table]]\n\u{5b}\u{5b}row]]\n\u{5b}\u{5b}cell]]\n\u{5b}\u{5b}footnote]]\n* \u{5b}\u{5b}/cell]] \u{5b}\u{5b}/row]]\n\u{5b}\u{5b}/footnote]]\nx\n\u{5b}\u{5b}/row]]\n\u{5b}\u{5b}/table]]",
            "\u{5b}\u{5b}table]]\n\u{5b}\u{5b}row]]\n\u{5b}\u{5b}hcell]]\n\u{5b}\u{5b}footnote]]\n* \u{5b}\u{5b}/hcell]] \u{5b}\u{5b}/row]]\n\u{5b}\u{5b}/footnote]]\nx\n\u{5b}\u{5b}/row]]\n\u{5b}\u{5b}/table]]",
            "\u{5b}\u{5b}table]]\n\u{5b}\u{5b}row]]\n\u{5b}\u{5b}cell]]\n* \u{5b}\u{5b}/cell]]\n\u{5b}\u{5b}/row]]\n\u{5b}\u{5b}/table]]",
            "\u{5b}\u{5b}table]]\n\u{5b}\u{5b}row]]\n\u{5b}\u{5b}cell]]\n* \u{5b}\u{5b}/cell]]\n* \u{5b}\u{5b}/row]]\n* \u{5b}\u{5b}/table]]\n\u{5b}\u{5b}/cell]]\n\u{5b}\u{5b}/row]]\n\u{5b}\u{5b}/table]]",
            "\u{5b}\u{5b}table]]\n\u{5b}\u{5b}row]]\n\u{5b}\u{5b}hcell]]\n* \u{5b}\u{5b}/hcell]]\n\u{5b}\u{5b}/row]]\n\u{5b}\u{5b}/table]]",
            "\u{5b}\u{5b}table]]\n\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]a\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\n\u{5b}\u{5b}/table ]]",
            "\u{5b}\u{5b}table ]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]a\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}rowx]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]b\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/table]]",
            "\u{5b}\u{5b}table ]]\n\u{5b}\u{5b}div]]head\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]a\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\n\u{5b}\u{5b}/table]]",
            "\u{5b}\u{5b}table ]]\n\u{5b}\u{5b}div class=\"h\"]]head\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]a\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\n\u{5b}\u{5b}/table]]",
            "\u{5b}\u{5b}table class=\"data\"]]\n\u{5b}\u{5b}row data-id=\"r1\"]]\n\u{5b}\u{5b}hcell colspan=\"2\" data-name=\"heading\"]] Group \u{5b}\u{5b}/hcell]]\n\u{5b}\u{5b}cell data-name=\"value\"]] Value \u{5b}\u{5b}/cell]]\n\u{5b}\u{5b}/row]]\n\u{5b}\u{5b}/table]]",
            "\u{5b}\u{5b}table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]a\u{5b}\u{5b}table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]n\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/table]]b\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/table]]",
            "\u{5b}\u{5b}table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]a\u{5b}\u{5b}table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]n\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/table]]b x\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/table]]",
            "\u{5b}\u{5b}table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]first\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]bad\u{5b}\u{5b}/table]]\n\u{5b}\u{5b}table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]\u{5b}\u{5b}table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]N\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/table]]\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/table]]",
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
    fn direct_parse_table_inner_footnote_attributed_and_nested_paths() {
        for source in [
            "\u{5b}\u{5b}table]] \u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]\n\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]a\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\n\u{5b}\u{5b}/table]]",
            "\u{5b}\u{5b}table]]\n\u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]\n\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]a\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\n\u{5b}\u{5b}/table]]",
        ] {
            with_parser_mut(source, |parser| {
                let _ = parser.get_block_name(false).expect("table head");
                let result = parse_table_inner(parser, "table", 0, false, false, false);
                assert!(result.is_err(), "{source}");
            });
        }
        for attributed in [
            "[[table class=\"x\"]][[/table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]",
            "[[table class=\"x\"]][[/table]]\n[[row]][[cell]]x[[/cell]][[/row]][[/table]]",
            "\u{5b}\u{5b}table class=\"x\"]]\n\u{5b}\u{5b}/table]]\n\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]x\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/table]]",
        ] {
            with_parser_mut(attributed, |parser| {
                let _ = parser.get_block_name(false).expect("table head");
                let result = parse_table_inner(parser, "table", 0, false, false, false)
                    .expect("attributed recovery should succeed");
                let (items, _, _) = result.into();
                assert!(matches!(
                    items,
                    Elements::Single(Element::Table(ref table)) if table.rows.len() == 1
                ));
            });
        }
    }

    #[test]
    fn table_block_exercises_additional_recovery_and_failure_shapes() {
        for source in [
            "[[table]][[footnote]]x[[/footnote]][[/table]]",
            "[[table]]\n[[footnote]]x[[/footnote]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]",
            "[[table]]\n[[footnote]]x[[/footnote]]\n[[/table]]",
            "[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/table]]",
            "[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]x\n[[/cell]][[/row]]y\n[[/table]]",
            "[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\nfoo\nbar\n[[/table]]",
            "[[table]]\n[[row]][[cell]]a\n[[/table]]",
            "[[table]]\n[[row]][[hcell]]a\n[[/table]]",
            "[[table]]\n[[row]]\n[[/table]]",
            "[[table]]\nno closer here",
            "[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[table]]\n[[row]][[cell]]b[[/cell]][[/row]]\n[[/table]]\n[[/table]]",
            "[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]\nextra",
            "[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/cell]][[/row]]tail\n[[/table]]",
            "[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\nlead\n[[/cell]][[/row]]tail\n[[/table]]",
            "[[table]]\n[[row]][[cell]]a[[/cell]]\n[[table]]\n[[row]][[cell]]b[[/cell]][[/row]][[/table]]\n[[/cell]][[/row]][[/table]]",
            "[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[row]][[cell]]b[[/cell]][[/row]]\n[[/table]]",
            "[[table]]\n[[row]]x[[/row]]\n[[row]]y[[/row]]\n[[/table]]",
        ] {
            let mut input = source.to_owned();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let page_info = PageInfo::dummy();
            crate::preprocess_for_layout(&mut input, settings.layout);
            let tokens = crate::tokenize(&input);
            let (tree, _) =
                crate::parsing::parse_for_test(&tokens, &page_info, &settings).into();
            assert!(tree.elements.len() < 1000, "{source}");
        }
        for source in [
            "[[table]][[footnote]]x[[/footnote]][[/table]]",
            "[[table]]\n[[footnote]]x[[/footnote]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]",
            "[[table]]\n[[footnote]]x[[/footnote]]\n[[/table]]",
            "[[table]]\nno closer here",
        ] {
            with_parser_mut(source, |parser| {
                let _ = parser.get_block_name(false).expect("table head");
                let result = parse_table_inner(parser, "table", 0, false, false, false);
                assert!(result.is_err(), "{source}");
            });
        }
        let row_unclosed = "[[row]][[cell]]x[[/cell]]";
        with_parser_mut(row_unclosed, |parser| {
            let _ = parser.get_block_name(false).expect("row head");
            let result = parse_row(parser, "row", 0, false, false, false);
            assert!(result.is_err());
        });
        let cell_unclosed = "[[cell]]x";
        with_parser_mut(cell_unclosed, |parser| {
            let _ = parser.get_block_name(false).expect("cell head");
            let result = parse_cell_regular(parser, "cell", 0, false, false, false);
            assert!(result.is_err());
        });
        let hcell_unclosed = "[[hcell]]x";
        with_parser_mut(hcell_unclosed, |parser| {
            let _ = parser.get_block_name(false).expect("hcell head");
            let result = parse_cell_header(parser, "hcell", 0, false, false, false);
            assert!(result.is_err());
        });
    }

    #[test]
    fn try_recover_line_block_cell_close_rejects_broken_synthetic_table() {
        with_parser_mut("* [[cell]]a[[/table]][[/cell]][[/row]]", |parser| {
            parser.step().expect("step past bullet");
            parser.step().expect("step past space");
            let opener_start = parser.current().span_start();
            let _ = parser.get_block_name(false).expect("cell head");
            let probe = parser.clone();
            let result = try_recover_line_block_cell_close(
                parser,
                &probe,
                opener_start,
                false,
                &BLOCK_TABLE_CELL_BODY,
            );
            assert!(result.is_some());
        });
    }

    #[test]
    fn foster_flat_table_residuals_joins_multiple_with_breaks() {
        let element =
            foster_flat_table_residuals(vec![Cow::Borrowed("a"), Cow::Borrowed("b")]);
        assert!(matches!(
            element,
            Element::Partial(PartialElement::WikidotFoster(ref items))
                if items.len() == 3
                    && matches!(&items[0], Element::Text(t) if t == "a")
                    && matches!(items[1], Element::LineBreak)
                    && matches!(&items[2], Element::Text(t) if t == "b\n")
        ));
    }

    #[test]
    fn should_expand_nested_failed_table_close_covers_all_branches() {
        assert!(should_expand_nested_failed_table_close(
            false, false, "", 0, 1
        ));
        assert!(should_expand_nested_failed_table_close(
            true, true, "", 0, 1
        ));
        assert!(!should_expand_nested_failed_table_close(
            true, false, "", 0, 1
        ));
        assert!(should_expand_nested_failed_table_close(
            true,
            false,
            "[[/cell]][[/row]][[/table]]",
            0,
            1,
        ));
    }

    #[test]
    fn unwrap_synthetic_single_cell_table_validates_shape() {
        assert!(unwrap_synthetic_single_cell_table(vec![]).is_none());
        assert!(unwrap_synthetic_single_cell_table(vec![Element::LineBreak]).is_none());
        let empty_table = Element::Table(Box::new(Table {
            rows: vec![],
            attributes: AttributeMap::new(),
            table_type: TableType::Advanced,
        }));
        assert!(unwrap_synthetic_single_cell_table(vec![empty_table]).is_none());
        let valid = Element::Table(Box::new(Table {
            rows: vec![TableRow {
                cells: vec![TableCell {
                    header: false,
                    align: None,
                    column_span: NonZeroU32::new(1).unwrap(),
                    attributes: AttributeMap::new(),
                    elements: vec![Element::Text(Cow::Borrowed("ok"))],
                }],
                attributes: AttributeMap::new(),
            }],
            attributes: AttributeMap::new(),
            table_type: TableType::Advanced,
        }));
        assert_eq!(
            unwrap_synthetic_single_cell_table(vec![valid]),
            Some(vec![Element::Text(Cow::Borrowed("ok"))])
        );
    }

    #[test]
    fn push_ejected_closer_tail_and_foster_leading_cover_all_branches() {
        let mut ejected = Vec::new();
        push_ejected_closer_tail("\n\r", Some(&mut ejected));
        assert!(ejected.is_empty());
        push_ejected_closer_tail("tail", None);
        push_ejected_closer_tail("\ntail\r", Some(&mut ejected));
        assert_eq!(
            ejected,
            vec![Element::Text(Cow::Owned("\ntail".to_owned()))]
        );

        let mut leading = Vec::new();
        let mut foster = Vec::new();
        let mut has_inter_row = false;
        foster_leading_elements_with_newline(
            &mut leading,
            &mut foster,
            &mut has_inter_row,
        );
        assert!(!has_inter_row);
        assert!(foster.is_empty());

        leading.push(Element::Text(Cow::Borrowed("lead")));
        foster_leading_elements_with_newline(
            &mut leading,
            &mut foster,
            &mut has_inter_row,
        );
        assert!(has_inter_row);
        assert!(leading.is_empty());
        assert_eq!(
            foster,
            vec![
                Element::Text(Cow::Borrowed("lead")),
                Element::Text(Cow::Borrowed("\n")),
            ]
        );
    }

    #[test]
    fn cache_underclosed_and_unclosed_cell_helpers_cover_branches() {
        with_parser_mut("[[cell]]x", |parser| {
            cache_underclosed_table_failure(parser, BLOCK_TABLE.name, None);
            cache_underclosed_table_failure(parser, BLOCK_TABLE.name, Some(0));
            let _ = parser.get_block_name(false).expect("cell head");
            let probe = parser.clone();
            let err = recover_or_fail_unclosed_cell(
                parser,
                &probe,
                0,
                Some(0),
                false,
                &BLOCK_TABLE_CELL_BODY,
            );
            assert!(err.is_err());
        });
        with_parser_mut("* [[cell]]a[[/table]][[/cell]][[/row]]", |parser| {
            parser.step().expect("step past bullet");
            parser.step().expect("step past space");
            let opener_start = parser.current().span_start();
            let _ = parser.get_block_name(false).expect("cell head");
            let probe = parser.clone();
            let ok = recover_or_fail_unclosed_cell(
                parser,
                &probe,
                opener_start,
                None,
                false,
                &BLOCK_TABLE_CELL_BODY,
            );
            assert!(ok.is_ok());
        });
    }

    #[test]
    fn prepare_legacy_cell_body_checks_body_end_when_legacy() {
        with_parser_mut("x", |parser| {
            let probe = parser.clone();
            assert!(prepare_legacy_cell_body(parser, &probe, false).is_ok());
            assert!(prepare_legacy_cell_body(parser, &probe, true).is_err());
        });
        with_parser_mut("x[[/cell]]", |parser| {
            let probe = parser.clone();
            assert!(prepare_legacy_cell_body(parser, &probe, true).is_ok());
        });
    }

    #[test]
    fn missing_table_closer_error_kind_checks_closer_presence() {
        assert_eq!(
            missing_table_closer_error_kind("[[table]]x[[/table]]", 0),
            ParseErrorKind::TableContainsNonRow
        );
        assert_eq!(
            missing_table_closer_error_kind("[[table]]x", 0),
            ParseErrorKind::RuleFailed
        );
    }

    #[test]
    fn try_parse_table_with_list_line_close_rejects_multiline_gap() {
        for source in [
            "* [[table]][[row]][[cell]]x[[/cell]][[/row]]\r[[/table]]",
            "* [[table]][[row]][[cell]]x[[/cell]][[/row]]\u{000b}[[/table]]",
            "* [[table]][[row]][[cell]]x[[/cell]][[/row]] * [[/table]]",
        ] {
            with_parser_mut(source, |parser| {
                parser.step().expect("step past bullet");
                parser.step().expect("step past space");
                let _ = parser.get_block_name(false).expect("table head");
                assert!(try_parse_table_with_list_line_close(parser, false).is_none());
            });
        }
    }

    #[test]
    fn parse_legacy_paired_table_body_fails_when_closer_not_reached() {
        with_parser_mut("[[table]]x", |parser| {
            let _ = parser.get_block_name(false).expect("table head");
            assert!(
                parse_legacy_paired_table_body(parser, 0, "table".len(), 9, 999, false)
                    .is_err()
            );
        });
    }

    #[test]
    fn try_recover_line_block_cell_close_rejects_unaligned_closer_end() {
        let source = "[[cell]]x\n* [[/cell]][[/row]][[/table]]";
        let tok =
            |token, slice: &'static str, span| ExtractedToken::new(token, slice, span);
        let custom = crate::tokenize(source).with_tokens(vec![
            tok(Token::LeftBlock, "[[", 0..2),
            tok(Token::Identifier, "cell", 2..6),
            tok(Token::RightBlock, "]]", 6..8),
            tok(Token::Identifier, "x", 8..9),
            tok(Token::LineBreak, "\n", 9..10),
            tok(Token::Identifier, "* [[/cell]][[/row]][[/table]]", 10..39),
            tok(Token::InputEnd, "", 39..39),
        ]);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let _ = parser.get_block_name(false).expect("cell head");
        let probe = parser.clone();
        assert!(
            try_recover_line_block_cell_close(
                &mut parser,
                &probe,
                0,
                false,
                &BLOCK_TABLE_CELL_BODY,
            )
            .is_none()
        );
    }

    #[test]
    fn try_parse_table_with_list_line_close_rejects_non_whitespace_gap() {
        let source = "* [[table]][[row]][[cell]]x[[/cell]][[/row]]x[[/table]]";
        let base = crate::tokenize(source);
        let mut tokens = base.tokens().to_vec();
        let gap = tokens
            .iter_mut()
            .find(|tok| tok.span() == (44..45))
            .expect("gap token at byte 44");
        gap.token = Token::Whitespace;
        let custom = base.with_tokens(tokens);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        while parser.current().span_start() < 2
            && parser.current().token != Token::InputEnd
        {
            parser.step().expect("advance to table opener");
        }
        let _ = parser.get_block_name(false).expect("table head");
        let mut wrap = ParserWrap::new(&mut parser, AcceptsPartial::TableRow);
        assert!(try_parse_table_with_list_line_close(&mut wrap, false).is_none());
    }

    #[test]
    fn parse_row_fails_when_paired_closer_byte_not_reached() {
        let source = "[[row]][[cell]]x[[/cell]][[/row]][[/row]]";
        let tok =
            |token, slice: &'static str, span| ExtractedToken::new(token, slice, span);
        let custom = crate::tokenize(source).with_tokens(vec![
            tok(Token::LeftBlock, "[[", 0..2),
            tok(Token::Identifier, "row", 2..5),
            tok(Token::RightBlock, "]]", 5..7),
            tok(Token::LeftBlock, "[[", 7..9),
            tok(Token::Identifier, "cell", 9..13),
            tok(Token::RightBlock, "]]", 13..15),
            tok(Token::Identifier, "x", 15..16),
            tok(Token::LeftBlockEnd, "[[/", 16..19),
            tok(Token::Identifier, "cell", 19..23),
            tok(Token::RightBlock, "]]", 23..25),
            tok(Token::Identifier, "[[/row]][[/row]]", 25..41),
            tok(Token::InputEnd, "", 41..41),
        ]);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let _ = parser.get_block_name(false).expect("row head");
        assert!(parse_row(&mut parser, "row", 0, false, false, false).is_err());
    }

    #[test]
    fn parse_table_inner_uses_list_line_close_when_preceded_by_pipe_row() {
        for (source, offset) in [
            (
                "||a||\n* [[table]][[row]][[cell]]x[[/cell]][[/row]] [[/table]]",
                8,
            ),
            (
                "||a|| [[table]]\n[[row]][[cell]]\n* x[[/cell]][[/row]] [[/table]]\n[[/table]]",
                6,
            ),
        ] {
            with_parser_mut(source, |parser| {
                while parser.current().span_start() < offset
                    && parser.current().token != Token::InputEnd
                {
                    parser.step().expect("advance to table opener");
                }
                let head = parser.get_block_name(false).expect("table head");
                let result = parse_table_inner(
                    parser,
                    "table",
                    offset,
                    false,
                    false,
                    head.in_head,
                );
                assert!(result.is_ok(), "{source}");
            });
        }
    }

    #[test]
    fn final_coverage_table_mod_branches() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let backtrack_src = "[[table ]][[row]][[cell]]a[[/cell]][[/row]][[rowx]][[foo[!--c--]bar]][[row]][[cell]]b[[/cell]][[/row]][[/table]]";
        let tok = crate::tokenize(backtrack_src);
        let _ = crate::parse(&tok, &page_info, &settings);

        for (source, offset, expect_ok) in [
            (
                "* [[table style=\"color:red\"]]\n[[/table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]",
                2,
                true,
            ),
            (
                "* [[table class=\"a\"]]\n[[footnote]]x[[/footnote]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]",
                2,
                false,
            ),
        ] {
            with_parser_mut(source, |parser| {
                while parser.current().span_start() < offset
                    && parser.current().token != Token::InputEnd
                {
                    parser.step().expect("advance to table opener");
                }
                let head = parser.get_block_name(false).expect("table head");
                let result = parse_table_inner(
                    parser,
                    "table",
                    offset,
                    false,
                    false,
                    head.in_head,
                );
                assert_eq!(result.is_ok(), expect_ok, "{source}");
            });
        }

        let no_close = "[[table ]][[row]][[cell]]a[[/cell]][[/row]][[rowx]][[row]][[cell]]b[[/cell]][[/row]]";
        with_parser_mut(no_close, |parser| {
            let head = parser.get_block_name(false).expect("table head");
            let probe = parser.clone();
            let recovered = try_recover_legacy_table_via_head_backtracking(
                parser,
                &probe,
                0,
                "table".len(),
                head.in_head,
                no_close.len(),
            );
            assert!(recovered.is_none());
        });

        let empty_tbl = "[[table]][[/table]]";
        with_parser_mut(empty_tbl, |parser| {
            let head = parser.get_block_name(false).expect("table head");
            let probe = parser.clone();
            assert!(
                try_recover_legacy_table_flat_to_first_close(
                    parser,
                    &probe,
                    0,
                    head.in_head,
                    empty_tbl.len(),
                )
                .is_none()
            );
        });
    }

    #[test]
    fn table_b55_helpers_cover_all_branches() {
        let empty_table = || {
            Element::Table(Box::new(Table {
                rows: Vec::new(),
                attributes: AttributeMap::new(),
                table_type: TableType::Advanced,
            }))
        };

        let mut foster = vec![empty_table()];
        let mut breaks = Vec::new();
        append_foster_table_break(&mut foster, &mut breaks, 0, 1, None, 1, true);
        assert!(breaks.is_empty());

        append_foster_table_break(&mut foster, &mut breaks, 0, 1, None, 0, false);
        assert!(breaks.is_empty());

        let mut foster_no_table = vec![text!("a")];
        append_foster_table_break(&mut foster_no_table, &mut breaks, 0, 1, None, 0, true);
        assert!(breaks.is_empty());

        let mut foster_split0 = vec![
            empty_table(),
            Element::LineBreak,
            text!("t"),
            Element::LineBreak,
        ];
        append_foster_table_break(
            &mut foster_split0,
            &mut breaks,
            0,
            2,
            Some("[[table]]"),
            0,
            true,
        );
        assert_eq!(foster_split0, vec![Element::LineBreak]);
        assert_eq!(breaks.len(), 1);
        assert_eq!(breaks[0].0, 2);

        let mut foster_split1 = vec![text!("p"), empty_table()];
        append_foster_table_break(
            &mut foster_split1,
            &mut breaks,
            0,
            3,
            Some("x[[table]]"),
            0,
            true,
        );
        assert_eq!(foster_split1, vec![text!("p")]);
        assert_eq!(breaks.len(), 2);

        with_parser_mut("[[row]][[cell]]x[[/cell]][[/row]][[/table]]", |parser| {
            let mut wrap = ParserWrap::new(parser, AcceptsPartial::TableRow);
            let mut rows = Vec::new();
            let mut errors = Vec::new();
            try_recover_empty_legacy_table_rows(&mut wrap, &mut rows, &mut errors, false);
            assert!(rows.is_empty());
            try_recover_empty_legacy_table_rows(&mut wrap, &mut rows, &mut errors, true);
            assert_eq!(rows.len(), 1);
            try_recover_empty_legacy_table_rows(&mut wrap, &mut rows, &mut errors, true);
            assert_eq!(rows.len(), 1);
        });
        with_parser_mut("plain", |parser| {
            let mut wrap = ParserWrap::new(parser, AcceptsPartial::TableRow);
            let mut rows = Vec::new();
            let mut errors = Vec::new();
            try_recover_empty_legacy_table_rows(&mut wrap, &mut rows, &mut errors, true);
            assert!(rows.is_empty());
        });
    }
}
