/*
 * parsing/rule/impls/block/blocks/table.rs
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

use super::merge_adjacent_native_lists;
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
            advanced_cell_body.then(WikidotTableCellDepthGuard::enter);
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

fn straddle_tail_text(element: &Element<'_>) -> Option<String> {
    match element {
        Element::Text(piece) => Some(piece.to_string()),
        Element::LineBreak => Some("\n".to_string()),
        Element::Container(container) => {
            let mut text = String::new();
            for child in container.elements() {
                text.push_str(&straddle_tail_text(child)?);
            }
            Some(text)
        }
        _ => None,
    }
}

fn straddle_nested_row_wrappers(tail: &[Element<'_>]) -> Option<usize> {
    let mut text = String::new();
    for element in tail {
        if let Some(piece) = straddle_tail_text(element) {
            text.push_str(&piece);
        }
    }
    let lower = text.to_ascii_lowercase();
    if !lower.contains("[[row") {
        return Some(0);
    }
    // REFCORR248 (#663) + REFCORR251 (#673, #675): interior closed invalid
    // [[row...]]...[[/row]] blocks between valid rows fall into the inter-row
    // gap for Stage 2 Tidy foster-parenting before <table> (even on attributed
    // tables when ending in [[/cell]]/[[/hcell]], since live never backtracks
    // past row 0). Outer [[row...]] wrapper opener(s) immediately preceding a
    // nested valid [[row]]...[[/row]] also stay in the inter-row gap, provided
    // matching outer [[/row]] closer(s) follow the nested row.
    let mut cursor = 0usize;
    let mut unclosed_wrappers = 0usize;
    while let Some(rel_open) = lower[cursor..].find("[[row") {
        let open_end = cursor + rel_open + 5;
        let rel_head_end = lower[open_end..].find("]]")?;
        let head = &lower[open_end..open_end + rel_head_end];
        let body_start = open_end + rel_head_end + 2;
        if let Some(rel_close) = lower[body_start..].find("[[/row]]") {
            let body_end = body_start + rel_close;
            if lower[body_start..body_end].contains("[[row") {
                return None;
            }
            cursor = body_end + 8;
        } else {
            let valid_row_head =
                head.is_empty() || head.as_bytes()[0].is_ascii_whitespace();
            if !valid_row_head {
                return None;
            }
            let next_non_ws =
                lower[body_start..].trim_start_matches(WIKIDOT_ROW_TRIM_CHARS);
            if next_non_ws.is_empty() || next_non_ws.starts_with("[[row") {
                unclosed_wrappers += 1;
                cursor = body_start;
            } else {
                return None;
            }
        }
    }
    Some(unclosed_wrappers)
}

fn count_leading_row_closers(tail: &[Element<'_>]) -> usize {
    let mut text = String::new();
    for element in tail {
        if let Some(piece) = straddle_tail_text(element) {
            text.push_str(&piece);
        }
    }
    let mut rest = text.trim_start_matches(WIKIDOT_ROW_TRIM_CHARS);
    let mut count = 0usize;
    while let Some(after) = strip_ascii_prefix_ignore_case(rest, "[[/row]]") {
        count += 1;
        rest = after.trim_start_matches(WIKIDOT_ROW_TRIM_CHARS);
    }
    count
}

fn straddle_opens_cell(tail: &[Element<'_>]) -> bool {
    let mut text = String::new();
    for element in tail {
        if let Some(piece) = straddle_tail_text(element) {
            text.push_str(&piece);
        }
    }
    find_ignore_ascii_case(&text, "[[cell").is_some()
        || find_ignore_ascii_case(&text, "[[hcell").is_some()
}

fn straddle_opens_scored_cell(tail: &[Element<'_>]) -> bool {
    let mut text = String::new();
    for element in tail {
        if let Some(piece) = straddle_tail_text(element) {
            text.push_str(&piece);
        }
    }
    find_ignore_ascii_case(&text, "[[cell_").is_some()
        || find_ignore_ascii_case(&text, "[[hcell_").is_some()
}

fn trim_inter_row_gap(tail: &mut Vec<Element<'_>>) {
    loop {
        match tail.first_mut() {
            Some(Element::LineBreak) => {
                tail.remove(0);
            }
            Some(Element::Text(first)) => {
                let trimmed = first.trim_start_matches([' ', '\t', '\n', '\r']);
                if trimmed.is_empty() {
                    tail.remove(0);
                } else {
                    if trimmed.len() != first.len() {
                        *first = Cow::Owned(trimmed.to_owned());
                    }
                    break;
                }
            }
            _ => break,
        }
    }
    loop {
        match tail.last_mut() {
            Some(Element::LineBreak) => {
                tail.pop();
            }
            Some(Element::Text(last)) => {
                let trimmed = last.trim_end_matches([' ', '\t', '\n', '\r']);
                if trimmed.is_empty() {
                    tail.pop();
                } else {
                    if trimmed.len() != last.len() {
                        *last = Cow::Owned(trimmed.to_owned());
                    }
                    break;
                }
            }
            _ => break,
        }
    }
    if tail.iter().all(Element::is_whitespace) {
        tail.clear();
    }
}

type TableSpanFrameStack = std::cell::RefCell<Vec<Vec<(usize, usize)>>>;

thread_local! {
    static ACTIVE_ROW_SPANS: TableSpanFrameStack =
        const { std::cell::RefCell::new(Vec::new()) };
    static ACTIVE_CELL_SPANS: TableSpanFrameStack =
        const { std::cell::RefCell::new(Vec::new()) };
}

struct TableSpanFrameGuard {
    stack: &'static std::thread::LocalKey<TableSpanFrameStack>,
    finished: bool,
}

impl TableSpanFrameGuard {
    fn push(stack: &'static std::thread::LocalKey<TableSpanFrameStack>) -> Self {
        stack.with(|frames| frames.borrow_mut().push(Vec::new()));
        Self {
            stack,
            finished: false,
        }
    }

    fn finish(mut self) -> Vec<(usize, usize)> {
        self.finished = true;
        self.stack
            .with(|frames| frames.borrow_mut().pop().unwrap_or_default())
    }
}

impl Drop for TableSpanFrameGuard {
    fn drop(&mut self) {
        if !self.finished {
            self.stack.with(|frames| {
                frames.borrow_mut().pop();
            });
        }
    }
}

fn record_active_span(
    stack: &'static std::thread::LocalKey<TableSpanFrameStack>,
    span: (usize, usize),
) {
    stack.with(|frames| {
        if let Some(top) = frames.borrow_mut().last_mut() {
            top.push(span);
        }
    });
}

fn strip_trailing_block_closer<'a>(slice: &'a str, closer: &str) -> &'a str {
    let trimmed = slice.trim_end_matches([' ', '\t', '\n', '\r']);
    if trimmed.len() >= closer.len()
        && trimmed.as_bytes()[trimmed.len() - closer.len()..]
            .eq_ignore_ascii_case(closer.as_bytes())
    {
        &trimmed[..trimmed.len() - closer.len()]
    } else {
        trimmed
    }
}

fn wikidot_gap_break_kinds(gap_source: &str) -> Vec<bool> {
    let trimmed = gap_source.trim_matches([' ', '\t', '\n', '\r']);
    let bytes = trimmed.as_bytes();
    let mut kinds = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            i += 1;
            let mut is_blank = false;
            loop {
                let mut j = i;
                while j < bytes.len() && matches!(bytes[j], b' ' | b'\t' | b'\r') {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b'\n' {
                    is_blank = true;
                    i = j + 1;
                } else {
                    break;
                }
            }
            kinds.push(is_blank);
        } else {
            i += 1;
        }
    }
    kinds
}

/// REFCORR166 (#339): In Wikidot's `Tableadv` + `Paragraph` pipeline, a hoisted
/// or inter-row/inter-cell fragment bounded by `Tableadv` structural tokens keeps
/// its leading and trailing blank-line-separated segments bare (not wrapped in
/// `<p>`) so `Tighten` collapses the outer blank line when only two segments are
/// present, while middle segments (in 3+ segment fragments) stay wrapped in `<p>`.
fn collapse_wikidot_tableadv_blank_lines<'t>(
    elements: &mut Vec<Element<'t>>,
    gap_source: Option<&str>,
) {
    let Some(gap_source) = gap_source else {
        return;
    };
    let break_kinds = wikidot_gap_break_kinds(gap_source);
    if !break_kinds.iter().any(|&is_blank| is_blank) {
        return;
    }
    let lb_count = elements
        .iter()
        .filter(|el| matches!(el, Element::LineBreak))
        .count();
    if lb_count != break_kinds.len() {
        return;
    }

    let mut segments: Vec<Vec<Element<'t>>> = Vec::new();
    let mut current: Vec<Element<'t>> = Vec::new();
    let mut lb_index = 0usize;
    for element in std::mem::take(elements) {
        if matches!(element, Element::LineBreak) {
            let is_blank = break_kinds[lb_index];
            lb_index += 1;
            if is_blank {
                trim_inter_row_gap(&mut current);
                segments.push(std::mem::take(&mut current));
            } else {
                current.push(element);
            }
        } else {
            current.push(element);
        }
    }
    trim_inter_row_gap(&mut current);
    segments.push(current);

    let len = segments.len();
    if len < 2 {
        if let Some(only) = segments.into_iter().next() {
            *elements = only;
        }
        return;
    }

    let mut out = Vec::new();
    let mut iter = segments.into_iter();
    if let Some(first) = iter.next() {
        out.extend(first);
    }
    if len == 2 {
        if let Some(last) = iter.next() {
            out.extend(last);
        }
    } else {
        out.push(Element::Text(Cow::Borrowed("\n")));
        let mut remaining: Vec<Vec<Element<'t>>> = iter.collect();
        let last = remaining.pop().unwrap_or_default();
        for middle in remaining {
            out.push(Element::Container(Container::new(
                ContainerType::Paragraph,
                middle,
                AttributeMap::new(),
            )));
            out.push(Element::Text(Cow::Borrowed("\n")));
        }
        out.extend(last);
    }
    *elements = out;
}

const WIKIDOT_ROW_TRIM_CHARS: &[char] = &[' ', '\t', '\n', '\r', '\0', '\x0B'];

fn flatten_trailing_tail_text(elements: &[Element<'_>], out: &mut String) {
    for element in elements {
        match element {
            Element::Text(piece) => out.push_str(piece),
            Element::LineBreak => out.push('\n'),
            Element::Container(container) => {
                flatten_trailing_tail_text(container.elements(), out);
            }
            _ => out.push('x'),
        }
    }
}

fn find_trailing_row_opener(text: &str, mut from: usize) -> Option<(usize, usize)> {
    while let Some(rel) = find_ignore_ascii_case(&text[from..], "[[row") {
        let start = from + rel;
        let after_row = &text[start + 5..];
        if after_row.starts_with("]]") {
            return Some((start, start + 7));
        }
        if let Some(&first) = after_row.as_bytes().first()
            && first != b']'
            && let Some(close_pos) = after_row.find(']')
            && after_row[close_pos..].starts_with("]]")
        {
            return Some((start, start + 5 + close_pos + 2));
        }
        from = start + 5;
    }
    None
}

fn trailing_row_body_ends_with_cell_closer(body: &str) -> bool {
    let trimmed = body.trim_end_matches(WIKIDOT_ROW_TRIM_CHARS).as_bytes();
    let len = trimmed.len();
    (len >= 9 && trimmed[len - 9..].eq_ignore_ascii_case(b"[[/cell]]"))
        || (len >= 10 && trimmed[len - 10..].eq_ignore_ascii_case(b"[[/hcell]]"))
}

fn is_trailing_invalid_row_tail(tail: &[Element<'_>]) -> bool {
    let mut text = String::new();
    flatten_trailing_tail_text(tail, &mut text);
    let mut cursor = 0usize;
    let mut matched_any = false;
    let mut last_body_ok = false;
    while let Some((open_start, body_start)) = find_trailing_row_opener(&text, cursor) {
        let Some(close_rel) = find_ignore_ascii_case(&text[body_start..], "[[/row]]")
        else {
            break;
        };
        if !text[cursor..open_start]
            .trim_matches(WIKIDOT_ROW_TRIM_CHARS)
            .is_empty()
        {
            return false;
        }
        // REFCORR251 (#674): only the final trailing [[row...]]...[[/row]]
        // before [[/table]] must end in [[/cell]]/[[/hcell]].
        let body = &text[body_start..body_start + close_rel];
        last_body_ok = trailing_row_body_ends_with_cell_closer(body);
        matched_any = true;
        cursor = body_start + close_rel + 8;
    }
    matched_any
        && last_body_ok
        && text[cursor..]
            .trim_matches(WIKIDOT_ROW_TRIM_CHARS)
            .is_empty()
}

fn strip_ascii_prefix_ignore_case<'a>(source: &'a str, prefix: &str) -> Option<&'a str> {
    let head = source.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &source[prefix.len()..])
}

fn strip_trailing_container_closer<'a>(
    source: &'a str,
    preceding_source: Option<&str>,
) -> Option<&'a str> {
    for tag in ["[[/div]]", "[[/span]]", "[[/a]]"] {
        if let Some(after) = strip_ascii_prefix_ignore_case(source, tag) {
            return Some(after);
        }
    }
    if let Some(src) = preceding_source {
        for (name, tag) in [
            ("collapsible", "[[/collapsible]]"),
            ("=", "[[/=]]"),
            ("==", "[[/==]]"),
            ("<", "[[/<]]"),
            (">", "[[/>]]"),
            ("tab", "[[/tab]]"),
            ("tabview", "[[/tabview]]"),
        ] {
            if has_unclosed_block_opener(src, name)
                && let Some(after) = strip_ascii_prefix_ignore_case(source, tag)
            {
                return Some(after);
            }
        }
    }
    None
}

fn is_trailing_block_container_closer(line: &str) -> bool {
    [
        "[[/div]]",
        "[[/collapsible]]",
        "[[/=]]",
        "[[/==]]",
        "[[/<]]",
        "[[/>]]",
        "[[/tab]]",
        "[[/tabview]]",
    ]
    .iter()
    .any(|tag| line.eq_ignore_ascii_case(tag))
}

fn strip_trailing_sibling_cell(source: &str) -> Option<&str> {
    for (open, close) in [("[[cell", "[[/cell]]"), ("[[hcell", "[[/hcell]]")] {
        let Some(after_open) = strip_ascii_prefix_ignore_case(source, open) else {
            continue;
        };
        if !after_open
            .as_bytes()
            .first()
            .is_some_and(|b| matches!(b, b']' | b' ' | b'\t' | b'\n' | b'\r'))
        {
            continue;
        }
        let head_end = after_open.find("]]")?;
        let body = &after_open[head_end + 2..];
        let lower = body.to_ascii_lowercase();
        let close_pos = lower.find(close)?;
        return Some(&body[close_pos + close.len()..]);
    }
    None
}

/// REFCORR199 (#460) + REFCORR202 (#471) + REFCORR205 (#479): matches trailing
/// optional container closers (`[[/div]]`, `[[/span]]`, `[[/a]]`,
/// `[[/collapsible]]`, `[[/=]]`/`[[/==]]`/`[[/<]]`/`[[/>]]`,
/// `[[/tab]]`/`[[/tabview]]`), `[[/cell]]`/`[[/hcell]]` closers, optional
/// trailing sibling `[[cell]]`/`[[hcell]]` blocks, and `[[/row]]` closer runs
/// left in the post-row gap when an unclosed nested table or row inside a cell
/// closes the outer row/cell non-greedily.
fn is_trailing_cell_row_closers(source: &str, preceding_source: Option<&str>) -> bool {
    let mut rest = source.trim_matches(WIKIDOT_ROW_TRIM_CHARS);
    let mut matched_any = false;
    while !rest.is_empty() {
        while let Some(after) = strip_trailing_container_closer(rest, preceding_source) {
            rest = after.trim_start_matches(WIKIDOT_ROW_TRIM_CHARS);
        }
        if rest.is_empty() {
            break;
        }
        let mut saw_cell_close = false;
        loop {
            if let Some(after) = strip_ascii_prefix_ignore_case(rest, "[[/cell]]") {
                rest = after.trim_start_matches(WIKIDOT_ROW_TRIM_CHARS);
                saw_cell_close = true;
            } else if let Some(after) = strip_ascii_prefix_ignore_case(rest, "[[/hcell]]")
            {
                rest = after.trim_start_matches(WIKIDOT_ROW_TRIM_CHARS);
                saw_cell_close = true;
            } else if let Some(after) =
                strip_trailing_container_closer(rest, preceding_source)
            {
                rest = after.trim_start_matches(WIKIDOT_ROW_TRIM_CHARS);
            } else if saw_cell_close
                && let Some(after) = strip_trailing_sibling_cell(rest)
            {
                rest = after.trim_start_matches(WIKIDOT_ROW_TRIM_CHARS);
            } else {
                break;
            }
        }
        if !saw_cell_close {
            return false;
        }
        let Some(after) = strip_ascii_prefix_ignore_case(rest, "[[/row]]") else {
            return false;
        };
        rest = after.trim_start_matches(WIKIDOT_ROW_TRIM_CHARS);
        matched_any = true;
    }
    matched_any
}

fn has_literal_table_opener(source: &str) -> bool {
    let bytes = source.as_bytes();
    let mut index = 0;
    while index + 7 <= bytes.len() {
        if bytes[index..index + 7].eq_ignore_ascii_case(b"[[table") {
            let tail = &bytes[index + 7..];
            if tail.first().is_some_and(|byte| byte.is_ascii_whitespace())
                || tail.starts_with(b"]]")
            {
                return true;
            }
        }
        index += 1;
    }
    false
}

fn strip_ascii_suffix_ignore_case<'a>(source: &'a str, suffix: &str) -> Option<&'a str> {
    let split = source.len().checked_sub(suffix.len())?;
    let head = source.get(..split)?;
    let tail = source.get(split..)?;
    if tail.eq_ignore_ascii_case(suffix) {
        Some(head)
    } else {
        None
    }
}

std::thread_local! {
    static WIKIDOT_TABLE_CELL_DEPTH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

struct WikidotTableCellDepthGuard;

impl WikidotTableCellDepthGuard {
    fn enter() -> Self {
        WIKIDOT_TABLE_CELL_DEPTH.with(|depth| depth.set(depth.get() + 1));
        Self
    }
}

impl Drop for WikidotTableCellDepthGuard {
    fn drop(&mut self) {
        WIKIDOT_TABLE_CELL_DEPTH.with(|depth| depth.set(depth.get().saturating_sub(1)));
    }
}

fn wikidot_table_cell_depth() -> usize {
    WIKIDOT_TABLE_CELL_DEPTH.with(std::cell::Cell::get)
}

fn is_table_tag_boundary(bytes: &[u8], pos: usize) -> bool {
    matches!(
        bytes.get(pos).copied(),
        Some(b']' | b'_' | b' ' | b'\t' | b'\n' | b'\r')
    )
}

fn has_enclosing_table_closers_after(
    full_text: &str,
    after_pos: usize,
    cell_depth: usize,
) -> bool {
    if cell_depth == 0 {
        return true;
    }
    let Some(tail) = full_text.get(after_pos..) else {
        return false;
    };
    let bytes = tail.as_bytes();
    let mut nested_depth = 0usize;
    let mut outer_table_closes = 0usize;
    let mut saw_outer_cell_close = false;
    let mut saw_outer_row_close = false;
    let mut idx = 0usize;

    while idx < bytes.len() {
        if bytes[idx] == b'[' && bytes.get(idx + 1) == Some(&b'[') {
            if bytes[idx..].len() >= 10
                && bytes[idx..idx + 10].eq_ignore_ascii_case(b"[[/table]]")
            {
                if nested_depth > 0 {
                    nested_depth -= 1;
                } else {
                    outer_table_closes += 1;
                }
                idx += 10;
                continue;
            }
            if bytes[idx..].len() >= 7
                && bytes[idx..idx + 7].eq_ignore_ascii_case(b"[[table")
                && is_table_tag_boundary(bytes, idx + 7)
            {
                nested_depth += 1;
                idx += 7;
                continue;
            }
            if nested_depth == 0 {
                if !saw_outer_cell_close {
                    if bytes[idx..].len() >= 9
                        && bytes[idx..idx + 9].eq_ignore_ascii_case(b"[[/cell]]")
                    {
                        saw_outer_cell_close = true;
                        idx += 9;
                        continue;
                    }
                    if bytes[idx..].len() >= 10
                        && bytes[idx..idx + 10].eq_ignore_ascii_case(b"[[/hcell]]")
                    {
                        saw_outer_cell_close = true;
                        idx += 10;
                        continue;
                    }
                    let is_bare_struct_opener = (bytes[idx..].len() >= 5
                        && bytes[idx..idx + 5].eq_ignore_ascii_case(b"[[row")
                        && is_table_tag_boundary(bytes, idx + 5))
                        || (bytes[idx..].len() >= 6
                            && bytes[idx..idx + 6].eq_ignore_ascii_case(b"[[cell")
                            && is_table_tag_boundary(bytes, idx + 6))
                        || (bytes[idx..].len() >= 7
                            && bytes[idx..idx + 7].eq_ignore_ascii_case(b"[[hcell")
                            && is_table_tag_boundary(bytes, idx + 7));
                    if is_bare_struct_opener {
                        return false;
                    }
                } else if bytes[idx..].len() >= 8
                    && bytes[idx..idx + 8].eq_ignore_ascii_case(b"[[/row]]")
                {
                    saw_outer_row_close = true;
                    idx += 8;
                    continue;
                }
            }
        }
        idx += 1;
    }

    saw_outer_cell_close && saw_outer_row_close && outer_table_closes >= cell_depth
}

fn find_ascii_ignore_case(haystack: &str, needle: &str) -> Option<usize> {
    let hay = haystack.as_bytes();
    let ned = needle.as_bytes();
    if ned.is_empty() || ned.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - ned.len())
        .find(|&idx| hay[idx..idx + ned.len()].eq_ignore_ascii_case(ned))
}

fn rfind_ascii_ignore_case(haystack: &str, needle: &str) -> Option<usize> {
    let hay = haystack.as_bytes();
    let ned = needle.as_bytes();
    if ned.is_empty() || ned.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - ned.len())
        .rev()
        .find(|&idx| hay[idx..idx + ned.len()].eq_ignore_ascii_case(ned))
}

fn has_table_structure_opener(source: &str) -> bool {
    let bytes = source.as_bytes();
    for index in 0..bytes.len() {
        if bytes[index..].starts_with(b"[[") {
            let after = &bytes[index + 2..];
            for kw in [b"table".as_slice(), b"row", b"cell", b"hcell"] {
                if after.len() >= kw.len() && after[..kw.len()].eq_ignore_ascii_case(kw) {
                    let tail = &after[kw.len()..];
                    if tail.first().is_some_and(|b| b.is_ascii_whitespace())
                        || tail.starts_with(b"]]")
                    {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// REFCORR264 (#720) + REFCORR267 (#729, #730): when an invalid inner
/// `[[table]]...[[/row]]stray[[/table]]` inside an outer cell fails to parse
/// and stays literal, the outer row/cell closes on the inner `[[/cell]][[/row]]`,
/// leaving `...[[/table]]` plus optional stray text / inline or block closers
/// and the outer `[[/cell]]`/`[[/hcell]][[/row]]` in `gap`. Split `gap` right
/// after the last `[[/table]]` before `[[/cell]]`/`[[/hcell]][[/row]]`.
fn split_nested_failed_table_trailing_gap(gap: &str) -> Option<(&str, &str)> {
    let rest = gap.trim_end_matches(WIKIDOT_ROW_TRIM_CHARS);
    let rest = strip_ascii_suffix_ignore_case(rest, "[[/row]]")?;
    let rest = rest.trim_end_matches(WIKIDOT_ROW_TRIM_CHARS);
    let rest = strip_ascii_suffix_ignore_case(rest, "[[/cell]]")
        .or_else(|| strip_ascii_suffix_ignore_case(rest, "[[/hcell]]"))?;
    let close_pos = rfind_ascii_ignore_case(rest, "[[/table]]")?;
    let split = close_pos + "[[/table]]".len();
    Some((&gap[..split], &gap[split..]))
}

/// REFCORR292 (#841): check whether `source` is a `[[/cell]]`/`[[/hcell]]`
/// followed by optional whitespace and `[[/row]]`.
fn is_cell_row_closer_pair(source: &str) -> bool {
    let trimmed = source.trim_matches(WIKIDOT_ROW_TRIM_CHARS);
    let Some(after) = strip_ascii_prefix_ignore_case(trimmed, "[[/cell]]")
        .or_else(|| strip_ascii_prefix_ignore_case(trimmed, "[[/hcell]]"))
    else {
        return false;
    };
    after
        .trim_start_matches(WIKIDOT_ROW_TRIM_CHARS)
        .eq_ignore_ascii_case("[[/row]]")
}

/// REFCORR292 (#841): when a stray `[[row]][[cell]]...[[/cell]][[/row]]` inside
/// a cell (or trailing text before extra `[[/cell]][[/row]]`) closes the row
/// early, accept arbitrary trailing text (without `[[table]]`, `[[/table]]`,
/// `[[row]]`, or `[[/collapsible]]`) before a final `[[/(?:cell|hcell)]]\s*[[/row]]`,
/// returning `(leading_text, closer_pair)`.
fn split_trailing_text_before_cell_row_closer(gap: &str) -> Option<(&str, &str)> {
    let rest = gap.trim_end_matches(WIKIDOT_ROW_TRIM_CHARS);
    let rest = strip_ascii_suffix_ignore_case(rest, "[[/row]]")?;
    let rest = rest.trim_end_matches(WIKIDOT_ROW_TRIM_CHARS);
    let before_cell = strip_ascii_suffix_ignore_case(rest, "[[/cell]]")
        .or_else(|| strip_ascii_suffix_ignore_case(rest, "[[/hcell]]"))?;
    if before_cell.trim_matches(WIKIDOT_ROW_TRIM_CHARS).is_empty() {
        return None;
    }
    if has_literal_table_opener(before_cell)
        || find_ascii_ignore_case(before_cell, "[[/table]]").is_some()
        || find_trailing_row_opener(before_cell, 0).is_some()
        || find_ascii_ignore_case(before_cell, "[[/collapsible]]").is_some()
    {
        return None;
    }
    let split = before_cell.len();
    Some((&gap[..split], &gap[split..]))
}

/// REFCORR292 (#841): unwrap paragraphs and strip the trailing `[[/row]]` (and
/// optional `[[/cell]]`/`[[/hcell]]`) from `straddle_tail` so inline markup in
/// the leading text (e.g. `**BoldAfter**`) stays parsed when fostered.
fn strip_trailing_text_suffix(flat: &mut Vec<Element<'_>>, suffix: &str) -> bool {
    let start = flat
        .iter()
        .rposition(|el| !matches!(el, Element::Text(_)))
        .map_or(0, |idx| idx + 1);
    if start >= flat.len() {
        return false;
    }
    let mut combined = String::new();
    for el in &flat[start..] {
        if let Element::Text(t) = el {
            combined.push_str(t);
        }
    }
    let trimmed = combined.trim_end_matches(WIKIDOT_ROW_TRIM_CHARS);
    let Some(before) = strip_ascii_suffix_ignore_case(trimmed, suffix) else {
        return false;
    };
    let before = before.trim_end_matches(WIKIDOT_ROW_TRIM_CHARS).to_owned();
    flat.truncate(start);
    if !before.is_empty() {
        flat.push(Element::Text(Cow::Owned(before)));
    }
    true
}

fn extract_leading_elements_before_cell_row_closer<'t>(
    straddle_tail: Vec<Element<'t>>,
) -> Vec<Element<'t>> {
    let mut flat = Vec::with_capacity(straddle_tail.len());
    for item in straddle_tail {
        match item {
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph =>
            {
                if !flat.is_empty() && !matches!(flat.last(), Some(Element::LineBreak)) {
                    flat.push(Element::LineBreak);
                }
                let children: Vec<Element<'t>> = container.into();
                flat.extend(children);
            }
            other => flat.push(other),
        }
    }
    trim_inter_row_gap(&mut flat);
    strip_trailing_text_suffix(&mut flat, "[[/row]]");
    trim_inter_row_gap(&mut flat);
    if !strip_trailing_text_suffix(&mut flat, "[[/cell]]") {
        strip_trailing_text_suffix(&mut flat, "[[/hcell]]");
    }
    trim_inter_row_gap(&mut flat);
    // REFCORR296 (#855): live Wikidot's Tableadv trims text segments between
    // inline tokens in fostered gaps, dropping spaces directly adjacent to
    // inline elements (e.g. `//ital// [[span]]red[[/span]] 5` -> `<em>ital</em><span>red</span>5`).
    let is_inline_token =
        |el: &Element<'_>| !matches!(el, Element::Text(_) | Element::LineBreak);
    let mut trimmed = Vec::with_capacity(flat.len());
    for idx in 0..flat.len() {
        let prev_token = idx > 0 && is_inline_token(&flat[idx - 1]);
        let next_token = idx + 1 < flat.len() && is_inline_token(&flat[idx + 1]);
        if let Element::Text(text) = &flat[idx]
            && (prev_token || next_token)
        {
            let mut s: &str = text;
            if prev_token {
                s = s.trim_start_matches([' ', '\t']);
            }
            if next_token {
                s = s.trim_end_matches([' ', '\t']);
            }
            if !s.is_empty() {
                trimmed.push(Element::Text(Cow::Owned(s.to_owned())));
            }
        } else {
            trimmed.push(flat[idx].clone());
        }
    }
    trimmed
}

/// REFCORR292 (#840): check whether the first stray `[[/cell]]`/`[[/hcell]]`
/// closer in a nested row's trailing gap is followed by a blank line (`>= 2`
/// newlines before the next closer) so consuming that first closer strips only
/// one newline and preserves `<br />\n` before the remaining fostered closers.
fn first_stray_cell_closer_followed_by_blank_line(gap: &str) -> bool {
    let trimmed = gap.trim_start_matches(WIKIDOT_ROW_TRIM_CHARS);
    let Some(after) = strip_ascii_prefix_ignore_case(trimmed, "[[/cell]]")
        .or_else(|| strip_ascii_prefix_ignore_case(trimmed, "[[/hcell]]"))
    else {
        return false;
    };
    gap_starts_with_blank_line(after)
}

/// REFCORR296 (#856): when a nested `[[table]]` row has intervening text
/// between its first stray `[[/cell]]`/`[[/hcell]]` closer and a later stray
/// closer before `[[/row]]` (e.g. `[[/cell]]\nMidBetween\n\n[[/cell]]`), build
/// the fostered element list starting with the first closer + `LineBreak` so
/// `consume_nested_table_stray_cell_closer` pairs the first closer with the
/// outer cell and fosters the remaining mid-text + closer(s) before the inner
/// `<table>`.
fn build_nested_midtext_stray_closer_foster<'t>(gap: &str) -> Option<Vec<Element<'t>>> {
    let trimmed = gap.trim_matches(WIKIDOT_ROW_TRIM_CHARS);
    let (first_len, after_first_trimmed) =
        if let Some(after) = strip_ascii_prefix_ignore_case(trimmed, "[[/cell]]") {
            ("[[/cell]]".len(), after)
        } else {
            let after = strip_ascii_prefix_ignore_case(trimmed, "[[/hcell]]")?;
            ("[[/hcell]]".len(), after)
        };
    let first_closer = &trimmed[..first_len];
    strip_ascii_suffix_ignore_case(after_first_trimmed, "[[/cell]]")
        .or_else(|| strip_ascii_suffix_ignore_case(after_first_trimmed, "[[/hcell]]"))?;
    if has_table_structure_opener(after_first_trimmed)
        || find_ascii_ignore_case(after_first_trimmed, "[[/table]]").is_some()
        || find_ascii_ignore_case(after_first_trimmed, "[[/row]]").is_some()
        || find_ascii_ignore_case(after_first_trimmed, "[[/collapsible]]").is_some()
    {
        return None;
    }
    let after_first = after_first_trimmed
        .strip_prefix("\r\n")
        .or_else(|| after_first_trimmed.strip_prefix('\n'))
        .unwrap_or(after_first_trimmed);
    let mut tail_elements = Vec::new();
    let mut saw_any = false;
    for line in after_first.trim_matches(WIKIDOT_ROW_TRIM_CHARS).split('\n') {
        let line = line.trim_end_matches('\r');
        if line.trim_matches([' ', '\t']).is_empty() {
            continue;
        }
        if saw_any {
            tail_elements.push(Element::LineBreak);
        }
        saw_any = true;
        tail_elements.push(Element::Text(Cow::Owned(line.to_owned())));
    }
    collapse_wikidot_tableadv_blank_lines(&mut tail_elements, Some(after_first));
    let mut fostered = Vec::with_capacity(tail_elements.len() + 4);
    fostered.push(Element::Text(Cow::Owned(first_closer.to_owned())));
    fostered.push(Element::LineBreak);
    if gap_starts_with_blank_line(after_first_trimmed) {
        fostered.push(Element::LineBreak);
    }
    fostered.append(&mut tail_elements);
    fostered.push(Element::Text(Cow::Borrowed("\n")));
    Some(fostered)
}

/// REFCORR264 (#720) + REFCORR267 (#729, #730): when an outer `[[table]]`
/// closed early on an invalid inner table's `[[/table]]` after stray text
/// (`stray[[/table]]`), check if the remaining source right after `source_end`
/// reaches the outer `[[/cell]]`/`[[/hcell]]` + `[[/row]]` + `[[/table]]`
/// closers (with optional intervening stray text or inline/block closers, but
/// no new table/row/cell openers) and return the byte offset immediately after
/// that outer `[[/table]]`.
fn match_outer_nested_failed_table_close_end(
    full_text: &str,
    source_end: usize,
) -> Option<usize> {
    let tail = full_text.get(source_end..)?;
    let closer_len = "[[/table]]".len();
    let mut search_from = 0usize;
    while let Some(rel) = find_ascii_ignore_case(&tail[search_from..], "[[/table]]") {
        let close_pos = search_from + rel;
        let prefix = tail.get(..close_pos)?;
        if has_table_structure_opener(prefix) {
            return None;
        }
        let rest = prefix.trim_end_matches(WIKIDOT_ROW_TRIM_CHARS);
        if let Some(rest) = strip_ascii_suffix_ignore_case(rest, "[[/row]]") {
            let rest = rest.trim_end_matches(WIKIDOT_ROW_TRIM_CHARS);
            if strip_ascii_suffix_ignore_case(rest, "[[/cell]]")
                .or_else(|| strip_ascii_suffix_ignore_case(rest, "[[/hcell]]"))
                .is_some()
            {
                return Some(source_end + close_pos + closer_len);
            }
        }
        search_from = close_pos + closer_len;
    }
    None
}

fn push_wikidot_trailing_gap_lines<'t>(
    gap: &str,
    foster: &mut Vec<Element<'t>>,
    foster_has_inter_row: &mut bool,
    mut post_table_ejected: Option<&mut Vec<Element<'t>>>,
) {
    let trimmed = gap.trim_matches(WIKIDOT_ROW_TRIM_CHARS);
    let mut gap_elements = Vec::new();
    let mut had_block_container_close = false;
    let mut skipped_inline_close = false;
    for line in trimmed.split('\n') {
        let line = line.trim_end_matches('\r');
        let line_trimmed = line.trim_matches([' ', '\t']);
        if is_trailing_block_container_closer(line_trimmed) {
            had_block_container_close = true;
            continue;
        }
        if line_trimmed.eq_ignore_ascii_case("[[/span]]") {
            skipped_inline_close = true;
            if let Some(ejected) = post_table_ejected.as_deref_mut() {
                ejected.push(Element::Partial(PartialElement::InlineSpanClose(
                    Cow::Owned(line_trimmed.to_owned()),
                )));
            }
            continue;
        }
        if line_trimmed.eq_ignore_ascii_case("[[/a]]") {
            skipped_inline_close = true;
            if let Some(ejected) = post_table_ejected.as_deref_mut() {
                ejected.push(Element::Partial(PartialElement::InlineAnchorClose(
                    Cow::Owned(line_trimmed.to_owned()),
                )));
            }
            continue;
        }
        if (!gap_elements.is_empty() && !skipped_inline_close)
            || had_block_container_close
        {
            gap_elements.push(Element::LineBreak);
            had_block_container_close = false;
        }
        skipped_inline_close = false;
        if !line.is_empty() {
            gap_elements.push(Element::Text(Cow::Owned(line.to_owned())));
        }
    }
    collapse_wikidot_tableadv_blank_lines(&mut gap_elements, Some(gap));
    if !gap_elements.is_empty() {
        foster.append(&mut gap_elements);
        foster.push(Element::Text(Cow::Borrowed("\n")));
        *foster_has_inter_row = true;
    }
}

fn gap_starts_with_blank_line(gap_source: &str) -> bool {
    let mut newlines = 0usize;
    for byte in gap_source.bytes() {
        match byte {
            b'\n' => {
                newlines += 1;
                if newlines >= 2 {
                    return true;
                }
            }
            b' ' | b'\t' | b'\r' => {}
            _ => break,
        }
    }
    false
}

fn has_unclosed_block_opener(source: &str, name: &str) -> bool {
    let lower = source.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let open_prefix = format!("[[{name}");
    let close_tag = format!("[[/{name}]]");
    let mut opens = 0usize;
    let mut cursor = 0usize;
    while let Some(rel) = lower[cursor..].find(&open_prefix) {
        let pos = cursor + rel;
        let after = pos + open_prefix.len();
        if bytes
            .get(after)
            .is_some_and(|b| matches!(b, b']' | b' ' | b'\t' | b'\n' | b'\r'))
        {
            opens += 1;
        }
        cursor = after;
    }
    let closes = lower.matches(&close_tag).count();
    opens > closes
}

fn rescue_straddle_tail<'t>(
    tail: Vec<Element<'t>>,
    preceding_source: Option<&str>,
) -> Result<Vec<Element<'t>>, Vec<Element<'t>>> {
    let mut text = String::new();
    for element in &tail {
        let Some(piece) = straddle_tail_text(element) else {
            return Err(tail);
        };
        text.push_str(&piece);
    }
    let lower = text.to_ascii_lowercase();
    let mut best: Option<(usize, usize)> = None;
    for name in ["div", "collapsible", "note", "=", "==", "<", ">"] {
        if preceding_source.is_some_and(|src| !has_unclosed_block_opener(src, name)) {
            continue;
        }
        let needle = format!("[[/{name}]]");
        if let Some(at) = lower.rfind(&needle)
            && best.is_none_or(|(best_at, _)| at > best_at)
        {
            best = Some((at, needle.len()));
        }
    }
    let Some((at, len)) = best else {
        return Err(tail);
    };
    let start = if at > 0 && text.as_bytes()[at - 1] == b'\n' {
        at - 1
    } else {
        at
    };
    let mut rest = text[..start].to_string();
    rest.push_str(&text[at + len..]);
    let mut elements = Vec::new();
    for (index, segment) in rest.split('\n').enumerate() {
        if index > 0 {
            elements.push(Element::LineBreak);
        }
        if !segment.is_empty() {
            elements.push(Element::Text(segment.to_string().into()));
        }
    }
    Ok(elements)
}

type ExtractedTableRows<'t> = (Vec<TableRow<'t>>, Vec<Cow<'t, str>>, Vec<Element<'t>>);

type ExtractedTableCells<'t> = (Vec<TableCell<'t>>, Vec<Cow<'t, str>>, Vec<Element<'t>>);

fn extract_table_rows<'r, 't>(
    parser: &Parser<'r, 't>,
    elements: Vec<Element<'t>>,
    row_spans: &[(usize, usize)],
    table_source_span: Option<(usize, usize)>,
    mut post_table_ejected: Option<&mut Vec<Element<'t>>>,
) -> Result<ExtractedTableRows<'t>, ParseError> {
    let legacy = parser.settings().layout.legacy();
    let mut rows = Vec::new();
    let mut residuals = Vec::new();
    let mut foster = Vec::new();
    let mut foster_has_splice = false;
    let mut foster_has_inter_row = false;
    let mut post_row_foster_start = 0usize;
    let mut straddle_tail: Vec<Element<'t>> = Vec::new();
    let mut pending_nested_row_closes = 0usize;
    let mut after_seam = false;

    for element in elements {
        let was_seam = after_seam;
        after_seam = false;
        match element {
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
                    if !straddle_tail.is_empty() {
                        let gap_source = if rows.len() < row_spans.len() {
                            let start = row_spans[rows.len() - 1].1;
                            let end = row_spans[rows.len()].0;
                            parser.full_text().inner().get(start..end)
                        } else {
                            None
                        };
                        collapse_wikidot_tableadv_blank_lines(
                            &mut straddle_tail,
                            gap_source,
                        );
                        if gap_source.is_some_and(gap_starts_with_blank_line) {
                            straddle_tail.insert(0, Element::LineBreak);
                        }
                        foster.append(&mut straddle_tail);
                        foster_has_inter_row = true;
                    }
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
                    trim_inter_row_gap(&mut straddle_tail);
                    if let Some(gap) = gap_source
                        && !parser.in_wikidot_advanced_table_cell_body()
                        && (is_trailing_cell_row_closers(gap, table_preceding_source)
                            || split_nested_failed_table_trailing_gap(gap).is_some())
                    {
                        residuals.clear();
                        foster.truncate(post_row_foster_start);
                        push_wikidot_trailing_gap_lines(
                            gap,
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
                                wikidot_table_cell_depth(),
                            )
                        }))
                        && let Some((pre_gap, post_tail)) =
                            split_nested_failed_table_trailing_gap(gap)
                    {
                        residuals.clear();
                        foster.truncate(post_row_foster_start);
                        push_wikidot_trailing_gap_lines(
                            pre_gap,
                            &mut foster,
                            &mut foster_has_inter_row,
                            None,
                        );
                        let tail_trimmed = post_tail.trim_matches(['\n', '\r']);
                        if !tail_trimmed.is_empty()
                            && let Some(ejected) = post_table_ejected
                        {
                            ejected.push(Element::Text(Cow::Owned(format!(
                                "\n{tail_trimmed}"
                            ))));
                        }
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
                                &mut foster,
                                &mut foster_has_inter_row,
                                post_table_ejected.as_deref_mut(),
                            );
                        } else {
                            if !leading_elements.is_empty() {
                                foster.append(&mut leading_elements);
                                foster.push(Element::Text(Cow::Borrowed("\n")));
                                foster_has_inter_row = true;
                            }
                            let tail_trimmed = closer_tail.trim_matches(['\n', '\r']);
                            if !tail_trimmed.is_empty()
                                && let Some(ejected) = post_table_ejected
                            {
                                ejected.push(Element::Text(Cow::Owned(format!(
                                    "\n{tail_trimmed}"
                                ))));
                            }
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
    {
        foster.push(Element::Text(Cow::Borrowed("\n")));
    }

    Ok((rows, residuals, foster))
}

fn cross_li_wrap_outer<'t>(
    outer: Option<Element<'t>>,
    inner: Element<'t>,
) -> Vec<Element<'t>> {
    let Some(Element::List {
        ltype,
        mut items,
        attributes,
        wikidot_explicit_block,
        wikidot_marker_head_spawn,
        wikidot_unclosed,
    }) = outer
    else {
        return vec![inner];
    };
    let mut slot: Option<(usize, Option<usize>)> = None;
    for (item_index, item) in items.iter().enumerate() {
        let crate::tree::ListItem::Elements { elements, .. } = item else {
            continue;
        };
        let position = elements
            .iter()
            .rposition(|element| matches!(element, Element::List { .. }));
        slot = Some((item_index, position));
    }
    let Some((item_index, position)) = slot else {
        return vec![inner];
    };
    let crate::tree::ListItem::Elements { elements, .. } = &mut items[item_index] else {
        return vec![inner];
    };
    if let Some(position) = position {
        elements[position] = inner;
    } else {
        elements.push(inner);
    }
    vec![Element::List {
        ltype,
        items,
        attributes,
        wikidot_explicit_block,
        wikidot_marker_head_spawn,
        wikidot_unclosed,
    }]
}

/// Pop one trailing break from the spliced li's last content item
/// path: the break terminating the spliced li's own last line belongs
/// to the splice (live eats it in every li-yield-tail splice shape).
fn trim_spliced_li_close_break(elements: &mut Vec<Element<'_>>) {
    match elements.last_mut() {
        Some(Element::LineBreak) => {
            elements.pop();
        }
        Some(Element::List { items, .. }) => trim_spliced_li_close_break_items(items),
        _ => {}
    }
}

fn trim_spliced_li_close_break_items(items: &mut [crate::tree::ListItem<'_>]) {
    match items.last_mut() {
        Some(crate::tree::ListItem::Elements { elements, .. }) => {
            trim_spliced_li_close_break(elements)
        }
        Some(crate::tree::ListItem::SubList { element }) => {
            if let Element::List { items, .. } = &mut **element {
                trim_spliced_li_close_break_items(items);
            }
        }
        _ => {}
    }
}

fn flatten_list_item<'t>(item: crate::tree::ListItem<'t>) -> Vec<Element<'t>> {
    match item {
        crate::tree::ListItem::Elements { elements, .. } => elements,
        crate::tree::ListItem::SubList { element } => vec![*element],
    }
}

/// Whether the list carries splice-residue close tokens (`[[row]]` etc.),
/// i.e. whether it is a spliced-items list whose contents were cut (the
/// flatten-and-foster shapes, e.g. bold-control's `* * [[/row]]` items)
/// rather than a fresh tail list block (a list line issued after the
/// splice point, e.g. splice-bare-close-list's `* **` line, which live
/// keeps as a real `<ul>`).
fn list_carries_splice_tokens(element: &Element<'_>) -> bool {
    match element {
        Element::List { items, .. } => items.iter().any(|item| match item {
            crate::tree::ListItem::Elements { elements, .. } => elements
                .iter()
                .any(|e| matches!(e, Element::Text(text) if text.contains("[["))),
            crate::tree::ListItem::SubList { element } => {
                list_carries_splice_tokens(element)
            }
        }),
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
fn extract_table_cells<'r, 't>(
    parser: &Parser<'r, 't>,
    elements: Vec<Element<'t>>,
    mut straddle_list_pending: bool,
    mut li_tail_transfer: Option<Element<'t>>,
    li_yield_tail: bool,
    cross_li_eject: Vec<Element<'t>>,
    mut cross_li_outer: Option<Element<'t>>,
    cell_spans: &[(usize, usize)],
    row_source_end: usize,
) -> Result<ExtractedTableCells<'t>, ParseError> {
    let legacy = parser.settings().layout.legacy();
    let mut cells = Vec::new();
    let mut residuals = Vec::new();
    let mut foster = Vec::new();
    let mut straddle_tail: Vec<Element<'t>> = Vec::new();
    let mut pending_break = false;
    let splice_active = li_yield_tail || straddle_list_pending;
    // A `[[div]]` that opens on a spliced list line is a real block on
    // live: the head's list markers are the splice's residue, not
    // nested-item context. It still parses flat (the source line has
    // `*` markers), but the frame builder pairs opens and closes
    // only within one region. Gather the open, the remaining spliced
    // lines, and the matching close into one foster region so the
    // pair forms a `<div>` around the list (live divafter).
    let mut open_div: Option<(Vec<Element<'t>>, usize)> = None;
    let mut absorb_item_close_breaks = false;
    let mut yield_foster_len = 0usize;
    let mut after_seam = false;
    for eject in cross_li_eject {
        foster.push(Element::Partial(PartialElement::WikidotFoster(vec![eject])));
    }
    if !foster.is_empty() {
        yield_foster_len = foster.len();
    }

    for element in elements {
        let was_seam = after_seam;
        after_seam = false;
        match element {
            Element::Partial(PartialElement::TableCell(cell)) if residuals.is_empty() => {
                if !straddle_tail.is_empty() {
                    if !legacy || cells.is_empty() || straddle_opens_cell(&straddle_tail)
                    {
                        return Err(
                            parser.make_err(ParseErrorKind::TableRowContainsNonCell)
                        );
                    }
                    trim_inter_row_gap(&mut straddle_tail);
                    if !straddle_tail.is_empty() {
                        let gap_source = if cells.len() < cell_spans.len() {
                            let start = cell_spans[cells.len() - 1].1;
                            let end = cell_spans[cells.len()].0;
                            parser.full_text().inner().get(start..end)
                        } else {
                            None
                        };
                        let mut fostered = std::mem::take(&mut straddle_tail);
                        collapse_wikidot_tableadv_blank_lines(&mut fostered, gap_source);
                        fostered.push(Element::Text(Cow::Borrowed("\n")));
                        foster.push(Element::Partial(PartialElement::WikidotFoster(
                            fostered,
                        )));
                    }
                }
                cells.push(cell);
                absorb_item_close_breaks = false;
            }

            Element::List { .. } if !cells.is_empty() => {
                if let Some((region, _)) = &mut open_div {
                    // Inside a spliced tail's div the following lines
                    // stay one nested list: live opens the div and
                    // parses its body as block content.
                    region.push(element);
                } else if let Some(transfer) = li_tail_transfer.take() {
                    match (transfer, element) {
                        (
                            Element::List {
                                ltype: head_type,
                                items: mut head_items,
                                ..
                            },
                            Element::List {
                                ltype,
                                items,
                                attributes,
                                wikidot_explicit_block,
                                wikidot_marker_head_spawn,
                                wikidot_unclosed,
                            },
                        ) if head_type == ltype => {
                            head_items.extend(items);
                            let merged = Element::List {
                                ltype,
                                attributes,
                                items: head_items,
                                wikidot_explicit_block,
                                wikidot_marker_head_spawn,
                                wikidot_unclosed,
                            };
                            let fostered =
                                cross_li_wrap_outer(cross_li_outer.take(), merged);
                            foster.push(Element::Partial(PartialElement::WikidotFoster(
                                fostered,
                            )));
                        }
                        (transfer, element) => {
                            let wrapped =
                                cross_li_wrap_outer(cross_li_outer.take(), transfer);
                            foster.push(Element::Partial(PartialElement::WikidotFoster(
                                wrapped,
                            )));
                            foster.push(Element::Partial(PartialElement::WikidotFoster(
                                vec![element],
                            )));
                        }
                    }
                    yield_foster_len = foster.len();
                } else if straddle_list_pending || li_yield_tail {
                    straddle_list_pending = false;
                    if !list_carries_splice_tokens(&element) {
                        // A fresh tail list block (a list line issued
                        // after the splice point, no cut tokens inside,
                        // e.g. splice-bare-close-list's `* **` line):
                        // live keeps it as a real `<ul>` in the foster
                        // and never pairs the marker inside it.
                        foster.push(Element::Partial(PartialElement::WikidotFoster(
                            vec![element],
                        )));
                        if li_yield_tail {
                            yield_foster_len = foster.len();
                        }
                    } else {
                        let Element::List { items, .. } = element else {
                            unreachable!()
                        };
                        let mut items = items;
                        let mut bare = Vec::new();
                        let div_head = items.iter().position(|item| {
                            matches!(
                                item,
                                crate::tree::ListItem::Elements { elements, .. }
                                    if elements.iter().any(|e| matches!(
                                        e,
                                        Element::Partial(
                                            PartialElement::WikidotBlockOpen(_)
                                        )
                                    ))
                            )
                        });
                        if let Some(div_at) = div_head {
                            let mut rest = items.split_off(div_at);
                            let head_item = rest.remove(0);
                            let crate::tree::ListItem::Elements { elements, .. } =
                                head_item
                            else {
                                unreachable!()
                            };
                            let mut elements = elements;
                            let open_at = elements
                                .iter()
                                .position(|e| {
                                    matches!(
                                        e,
                                        Element::Partial(
                                            PartialElement::WikidotBlockOpen(_)
                                        )
                                    )
                                })
                                .expect("div head position is present");
                            bare.extend(
                                items
                                    .into_iter()
                                    .flat_map(|item| flatten_list_item(item).into_iter()),
                            );
                            bare.extend(elements.drain(..open_at));
                            let mut region = vec![elements.remove(0)];
                            region.extend(elements);
                            for item in rest {
                                region.extend(flatten_list_item(item));
                            }
                            foster.push(Element::Partial(PartialElement::WikidotFoster(
                                bare,
                            )));
                            open_div = Some((region, 1));
                        } else {
                            for item in items {
                                bare.extend(flatten_list_item(item));
                            }
                            foster.push(Element::Partial(PartialElement::WikidotFoster(
                                bare,
                            )));
                        }
                        if li_yield_tail {
                            yield_foster_len = foster.len();
                        }
                    }
                } else {
                    foster.push(Element::Partial(PartialElement::WikidotFoster(vec![
                        element,
                    ])));
                }
            }

            Element::Partial(PartialElement::WikidotFoster(_)) => {
                foster.push(element);
                if li_yield_tail {
                    absorb_item_close_breaks = true;
                    pending_break = false;
                }
            }

            Element::Partial(
                PartialElement::WikidotBlockOpen(_)
                | PartialElement::WikidotBlockClose(_),
            ) => {
                if !straddle_tail.is_empty() {
                    let tail = std::mem::take(&mut straddle_tail);
                    foster.push(Element::Partial(PartialElement::WikidotFoster(tail)));
                }
                if matches!(
                    element,
                    Element::Partial(PartialElement::WikidotBlockOpen(_))
                ) {
                    if let Some((region, depth)) = &mut open_div {
                        *depth += 1;
                        region.push(element);
                    } else {
                        foster.push(Element::Partial(PartialElement::WikidotFoster(
                            vec![element],
                        )));
                    }
                } else if let Some((region, depth)) = &mut open_div {
                    *depth -= 1;
                    region.push(element);
                    if *depth == 0 {
                        let (finished, _) = open_div.take().expect("open div region");
                        foster.push(Element::Partial(PartialElement::WikidotFoster(
                            finished,
                        )));
                        // Live puts one line break after the div and
                        // before the `[[cell]]` residual (`</div><br/>`).
                        foster.push(Element::Partial(PartialElement::WikidotFoster(
                            vec![Element::LineBreak],
                        )));
                        if li_yield_tail {
                            absorb_item_close_breaks = true;
                            pending_break = false;
                            yield_foster_len = foster.len();
                        }
                    }
                } else {
                    foster.push(Element::Partial(PartialElement::WikidotFoster(vec![
                        element,
                    ])));
                }
            }

            Element::Text(text)
                if !cells.is_empty() && is_cell_closer_residual(&text) =>
            {
                if pending_break && !foster.is_empty() && foster.len() != yield_foster_len
                {
                    foster.push(Element::LineBreak);
                }
                pending_break = false;
                let closer_exact =
                    is_cell_closer(text.trim_end_matches([' ', '\t', '\n', '\r']));
                let same_line_prefix = !straddle_tail.is_empty()
                    && !straddle_tail
                        .iter()
                        .any(|el| matches!(el, Element::LineBreak));
                if closer_exact && same_line_prefix {
                    // Split "text before closer" residual (item 87): the prefix
                    // accumulated in straddle_tail, the closer arrived as a
                    // separate element. Merge into one residual line.
                    let mut prefix = String::new();
                    for el in straddle_tail.drain(..) {
                        if let Some(t) = straddle_tail_text(&el) {
                            prefix.push_str(&t);
                        }
                    }
                    residuals
                        .push(std::borrow::Cow::Owned(format!("{}{}", prefix, text)));
                } else if legacy
                    && !splice_active
                    && straddle_opens_scored_cell(&straddle_tail)
                {
                    let mut hoisted = std::mem::take(&mut straddle_tail);
                    hoisted.push(Element::Text(text));
                    trim_inter_row_gap(&mut hoisted);
                    let gap_source = if cells.len() < cell_spans.len() {
                        let start = cell_spans[cells.len() - 1].1;
                        let end = cell_spans[cells.len()].0;
                        parser.full_text().inner().get(start..end)
                    } else {
                        cell_spans.get(cells.len() - 1).and_then(|&(_, start)| {
                            parser.full_text().inner().get(start..row_source_end).map(
                                |slice| strip_trailing_block_closer(slice, "[[/row]]"),
                            )
                        })
                    };
                    collapse_wikidot_tableadv_blank_lines(&mut hoisted, gap_source);
                    hoisted.push(Element::Text(Cow::Borrowed("\n")));
                    foster.push(Element::Partial(PartialElement::WikidotFoster(hoisted)));
                } else {
                    residuals.push(text);
                }
            }

            Element::Text(ref text) if !cells.is_empty() && !text.trim().is_empty() => {
                straddle_tail.push(element);
            }

            Element::LineBreak if !straddle_tail.is_empty() => {
                straddle_tail.push(element);
            }

            Element::LineBreak if !cells.is_empty() && !foster.is_empty() => {
                if !absorb_item_close_breaks {
                    pending_break = true;
                }
            }

            Element::LineBreak if was_seam => {
                after_seam = true;
            }

            Element::Container(ref container)
                if !cells.is_empty()
                    && container.ctype() == crate::tree::ContainerType::Paragraph =>
            {
                straddle_tail.push(element);
            }

            Element::Delayed(delayed) if delayed.is_suppression_seam() => {
                after_seam = true;
            }

            element if element.is_whitespace() => {
                if !cells.is_empty()
                    && !straddle_tail.is_empty()
                    && matches!(element, Element::Text(_))
                {
                    straddle_tail.push(element);
                }
            }

            element
                if legacy
                    && !cells.is_empty()
                    && !matches!(element, Element::Partial(_)) =>
            {
                straddle_tail.push(element);
            }

            _element => {
                return Err(parser.make_err(ParseErrorKind::TableRowContainsNonCell));
            }
        }
    }
    if let Some(transfer) = li_tail_transfer.take() {
        let wrapped = cross_li_wrap_outer(cross_li_outer.take(), transfer);
        foster.push(Element::Partial(PartialElement::WikidotFoster(wrapped)));
    }
    if let Some((unclosed, _)) = open_div.take() {
        foster.push(Element::Partial(PartialElement::WikidotFoster(unclosed)));
    }
    if !straddle_tail.is_empty() {
        let preceding_source = if legacy {
            cell_spans
                .first()
                .zip(cell_spans.last())
                .and_then(|(first, last)| parser.full_text().inner().get(first.0..last.1))
                .or(Some(""))
        } else {
            None
        };
        match rescue_straddle_tail(straddle_tail, preceding_source) {
            Ok(fostered) => {
                if !fostered.is_empty() {
                    foster
                        .push(Element::Partial(PartialElement::WikidotFoster(fostered)));
                }
            }
            Err(tail) if splice_active => {
                // A splice is active in this row, so the tail is the
                // splice's residue: live fosters it as-is (a bare
                // closer like `**` is the fostered tail's inline
                // closer, so it must survive to the marker pass)
                // instead of rejecting the whole row. Its item-close
                // line breaks are structural (each closers line's
                // newline belongs to its structural closer): live
                // keeps only one line break after the tail's last
                // content line (`**` line, `y` line, one `<br/>` sum).
                let mut collapsed: Vec<Element<'t>> = Vec::with_capacity(tail.len());
                for element in tail {
                    if matches!(element, Element::LineBreak)
                        && matches!(collapsed.last(), Some(Element::LineBreak))
                    {
                        continue;
                    }
                    collapsed.push(element);
                }
                foster.push(Element::Partial(PartialElement::WikidotFoster(collapsed)));
            }
            Err(_)
                if legacy
                    && parser.in_wikidot_advanced_table_cell_body()
                    && !cells.is_empty() =>
            {
                let gap_source = cell_spans.last().and_then(|&(_, start)| {
                    parser
                        .full_text()
                        .inner()
                        .get(start..row_source_end)
                        .map(|slice| strip_trailing_block_closer(slice, "[[/row]]"))
                });
                if let Some(fostered) =
                    gap_source.and_then(build_nested_midtext_stray_closer_foster)
                {
                    residuals.clear();
                    foster
                        .push(Element::Partial(PartialElement::WikidotFoster(fostered)));
                } else {
                    return Err(parser.make_err(ParseErrorKind::TableRowContainsNonCell));
                }
            }
            Err(_) => {
                return Err(parser.make_err(ParseErrorKind::TableRowContainsNonCell));
            }
        }
    }

    if li_yield_tail {
        // The spliced li's last content line's own terminator belongs
        // to the splice, not to the value inside the cell: live eats
        // it (splicenolist `<li><strong>x</strong></li>`, splice-bare-
        // close-list `<li>**x<br>` → `<li>**x</li>`, splice-bare-tail-y
        // `<li>x</li>`).
        if let Some(cell) = cells.last_mut() {
            trim_spliced_li_close_break(&mut cell.elements);
        }
    }

    if legacy && parser.in_wikidot_advanced_table_cell_body() && residuals.len() >= 2 {
        let gap_source = cell_spans.last().and_then(|&(_, start)| {
            parser
                .full_text()
                .inner()
                .get(start..row_source_end)
                .map(|slice| strip_trailing_block_closer(slice, "[[/row]]"))
        });
        if gap_source.is_some_and(first_stray_cell_closer_followed_by_blank_line) {
            residuals[1] = Cow::Owned(format!("\n{}", residuals[1]));
        }
    }

    Ok((cells, residuals, foster))
}

fn split_wikidot_foster<'t>(
    parser: &Parser<'_, '_>,
    elements: Vec<Element<'t>>,
) -> (Vec<Element<'t>>, Vec<Element<'t>>, bool) {
    if !parser.settings().layout.legacy() {
        return (elements, Vec::new(), false);
    }
    let split = elements.iter().position(|element| {
        matches!(
            element,
            Element::Partial(PartialElement::WikidotBlockClose(kind))
                if parser.wikidot_close_is_foster(kind.head_byte())
        )
    });
    let (mut cell, mut foster, mut had) = match split {
        Some(index) => {
            let mut cell = elements;
            let mut foster = cell.split_off(index);
            foster.remove(0);
            let pre = partition_wikidot_foster(foster);
            (cell, pre, true)
        }
        None => (elements, Vec::new(), false),
    };
    if lift_ready_foster(&mut cell, &mut foster) {
        had = true;
    }
    (cell, foster, had)
}

fn lift_ready_foster<'t>(
    cell: &mut Vec<Element<'t>>,
    foster: &mut Vec<Element<'t>>,
) -> bool {
    let mut lifted = false;
    let mut index = 0;
    while index < cell.len() {
        let is_foster = matches!(
            cell[index],
            Element::Partial(PartialElement::WikidotFoster(_))
        );
        if is_foster && !followed_by_table(cell, index) {
            foster.push(cell.remove(index));
            lifted = true;
        } else {
            index += 1;
        }
    }
    lifted
}

fn followed_by_table(cell: &[Element<'_>], index: usize) -> bool {
    cell[index + 1..]
        .iter()
        .find(|element| !element.is_whitespace())
        .is_some_and(|element| matches!(element, Element::Table(_)))
}

fn partition_wikidot_foster<'t>(tail: Vec<Element<'t>>) -> Vec<Element<'t>> {
    let mut pre = Vec::new();
    let mut run = Vec::new();
    for element in tail {
        let hoisted = matches!(
            element,
            Element::Partial(ref partial) if partial.is_wikidot_block_control()
        );
        if hoisted {
            push_foster_run(&mut run, &mut pre);
            pre.push(element);
        } else {
            run.push(element);
        }
    }
    push_foster_run(&mut run, &mut pre);
    pre
}

fn push_foster_run<'t>(run: &mut Vec<Element<'t>>, pre: &mut Vec<Element<'t>>) {
    if run.iter().all(|element| element.is_whitespace()) {
        run.clear();
    } else if !run.is_empty() {
        pre.push(Element::Partial(PartialElement::WikidotFoster(
            std::mem::take(run),
        )));
    }
}

fn is_cell_closer(source: &str) -> bool {
    source.eq_ignore_ascii_case("[[/cell]]") || source.eq_ignore_ascii_case("[[/hcell]]")
}

/// True when `source` is a stray cell/hcell closer residual: either the exact
/// closer token, or text before the closer on the same line with no text after
/// it (item 87). Live keeps the whole residual line and a following newline
/// before the table; text after the closer makes the construction invalid.
fn is_cell_closer_residual(source: &str) -> bool {
    if is_cell_closer(source) {
        return true;
    }
    let content = source.trim_end_matches([' ', '\t', '\n', '\r']);
    let Some((pos, len)) = last_cell_closer(content) else {
        return false;
    };
    pos + len == content.len()
}

fn last_cell_closer(haystack: &str) -> Option<(usize, usize)> {
    let lower = haystack.to_ascii_lowercase();
    let mut best: Option<(usize, usize)> = None;
    for needle in ["[[/cell]]", "[[/hcell]]"] {
        if let Some(pos) = lower.rfind(needle)
            && best.is_none_or(|(b, _)| pos > b)
        {
            best = Some((pos, needle.len()));
        }
    }
    best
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
    let Some(at) = closer else {
        return TableRegionScanStep::End(first_end.unwrap_or(source.len()));
    };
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
    let reaches = legacy_some_cell_closer_reaches_row_uncached(parser, from);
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
        let Some(ch) = rest.chars().next() else {
            break;
        };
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
                let close_end = close.current().span.start;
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
    if accepted.iter().any(|name| {
        let close = format!("[[/{name}]]]");
        source
            .get(source.len().saturating_sub(close.len())..)
            .is_some_and(|tail| tail.eq_ignore_ascii_case(&close))
    }) {
        return true;
    }
    if probe.settings().layout.legacy() && !probe.discarding_hidden_body() {
        const BIB: &str = "[[/bibliography]]";
        if full
            .get(end..end + BIB.len())
            .is_some_and(|slice| slice.eq_ignore_ascii_case(BIB))
            && let Some(tail) = full.get(end + BIB.len()..)
        {
            return accepted.iter().any(|name| {
                let needle = format!("[[/{name}]]");
                find_ignore_ascii_case(tail, &needle).is_some()
            });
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
                    rows.push(row);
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
                if probe.step().is_err() {
                    return false;
                }
                scan.update(&probe);
                return true;
            }
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                return false;
            }
            _ => {
                if probe.step().is_err() {
                    return false;
                }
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
        if scan.step().is_err() {
            return false;
        }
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

fn wikidot_attributed_table_has_multiple_leading_plain_openers(
    source: &str,
    opener_start: usize,
    name_len: usize,
) -> bool {
    let head_start = opener_start + 2 + name_len;
    if !source
        .as_bytes()
        .get(head_start)
        .is_some_and(u8::is_ascii_whitespace)
    {
        return false;
    }
    let Some(head_close) = source[head_start..].find("]]") else {
        return false;
    };
    let mut rest =
        source[head_start + head_close + 2..].trim_start_matches(WIKIDOT_ROW_TRIM_CHARS);
    let mut plain_count = 0usize;
    while let Some(after) = strip_ascii_prefix_ignore_case(rest, "[[table]]") {
        plain_count += 1;
        rest = after.trim_start_matches(WIKIDOT_ROW_TRIM_CHARS);
    }
    plain_count >= 2
}

fn wikidot_scan_table_opener(source: &str, pos: usize) -> Option<(usize, bool)> {
    let rest = source.get(pos..)?;
    let after_name = strip_ascii_prefix_ignore_case(rest, "[[table")?;
    if after_name.starts_with("]]") {
        return Some((pos + "[[table]]".len(), false));
    }
    if !after_name
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_whitespace)
    {
        return None;
    }
    let bytes = after_name.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += 1;
                }
                if i < bytes.len() {
                    i += 1;
                    if i < bytes.len() && bytes[i] == b'"' {
                        i += 1;
                    }
                }
            }
            b']' => {
                if i + 1 < bytes.len() && bytes[i + 1] == b']' {
                    return Some((pos + "[[table".len() + i + 2, true));
                }
                return None;
            }
            _ => i += 1,
        }
    }
    None
}

fn wikidot_is_consecutive_opener_seam(
    source: &str,
    head_end: usize,
    has_attrs: bool,
) -> bool {
    if has_attrs {
        return false;
    }
    let bytes = source.as_bytes();
    let mut i = head_end;
    let mut had_hspace = false;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        had_hspace = true;
        i += 1;
    }
    let mut had_nl = false;
    if i < bytes.len() && bytes[i] == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
        had_nl = true;
        i += 2;
    } else if i < bytes.len() && bytes[i] == b'\n' {
        had_nl = true;
        i += 1;
    }
    if had_nl {
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
            i += 1;
        }
    }
    let Some((_, inner_has_attrs)) = wikidot_scan_table_opener(source, i) else {
        return false;
    };
    !inner_has_attrs || had_nl || !had_hspace
}

fn wikidot_consecutive_opener_run_last_start(
    source: &str,
    run_start: usize,
) -> Option<usize> {
    let (head_end, has_attrs) = wikidot_scan_table_opener(source, run_start)?;
    if !wikidot_is_consecutive_opener_seam(source, head_end, has_attrs) {
        return None;
    }
    let bytes = source.as_bytes();
    let mut cur_end = head_end;
    let mut last_start = run_start;
    loop {
        let mut next = cur_end;
        while next < bytes.len() && matches!(bytes[next], b' ' | b'\t' | b'\n' | b'\r') {
            next += 1;
        }
        let Some((next_end, _)) = wikidot_scan_table_opener(source, next) else {
            break;
        };
        last_start = next;
        cur_end = next_end;
    }
    (last_start > run_start).then_some(last_start)
}

fn wikidot_plain_opener_run_role(source: &str, opener_start: usize) -> Option<bool> {
    let mut earliest_plain_start = None;
    let mut cursor = opener_start;
    if let Some((head_end, has_attrs)) = wikidot_scan_table_opener(source, opener_start)
        && wikidot_is_consecutive_opener_seam(source, head_end, has_attrs)
    {
        earliest_plain_start = Some(opener_start);
    }
    let bytes = source.as_bytes();
    loop {
        let mut prev_end = cursor;
        while prev_end > 0 && matches!(bytes[prev_end - 1], b' ' | b'\t' | b'\n' | b'\r')
        {
            prev_end -= 1;
        }
        if prev_end < 2 || &bytes[prev_end - 2..prev_end] != b"]]" {
            break;
        }
        let Some(prev_open) = rfind_ascii_ignore_case(&source[..prev_end], "[[table")
        else {
            break;
        };
        let Some((scanned_end, prev_has_attrs)) =
            wikidot_scan_table_opener(source, prev_open)
        else {
            break;
        };
        if scanned_end != prev_end {
            break;
        }
        if !prev_has_attrs
            && wikidot_is_consecutive_opener_seam(source, scanned_end, false)
        {
            earliest_plain_start = Some(prev_open);
        }
        cursor = prev_open;
    }
    let run_start = earliest_plain_start?;
    let last_start = wikidot_consecutive_opener_run_last_start(source, run_start)?;
    if opener_start < last_start {
        Some(false)
    } else if opener_start == last_start {
        Some(true)
    } else {
        None
    }
}

fn wikidot_attributed_table_has_leading_attributed_opener(
    source: &str,
    opener_start: usize,
) -> bool {
    let Some((head_end, true)) = wikidot_scan_table_opener(source, opener_start) else {
        return false;
    };
    let rest = source[head_end..].trim_start_matches(WIKIDOT_ROW_TRIM_CHARS);
    let inner_pos = source.len() - rest.len();
    matches!(
        wikidot_scan_table_opener(source, inner_pos),
        Some((_, true))
    )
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

thread_local! {
    static FLAT_TABLE_SUPPRESS_RANGE: std::cell::RefCell<Option<(usize, usize)>> =
        const { std::cell::RefCell::new(None) };
}

struct FlatTableSuppressGuard(Option<(usize, usize)>);

impl FlatTableSuppressGuard {
    fn push(start: usize, end: usize) -> Self {
        let prev = FLAT_TABLE_SUPPRESS_RANGE
            .with(|slot| slot.borrow_mut().replace((start, end)));
        Self(prev)
    }
}

impl Drop for FlatTableSuppressGuard {
    fn drop(&mut self) {
        FLAT_TABLE_SUPPRESS_RANGE.with(|slot| *slot.borrow_mut() = self.0);
    }
}

fn wikidot_flat_table_suppresses_nested(opener_start: usize) -> bool {
    FLAT_TABLE_SUPPRESS_RANGE.with(|slot| {
        slot.borrow()
            .is_some_and(|(start, end)| opener_start >= start && opener_start < end)
    })
}

#[allow(clippy::too_many_arguments)]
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
    if FLAT_TABLE_SUPPRESS_RANGE.with(|slot| slot.borrow().is_some()) {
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
    let body_start = fallback.current().span.start;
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
    if after_first_close.is_empty() || !after_first_close.starts_with('\n') {
        return None;
    }
    let first_close_start = body_start + first_close_rel;
    let row_spans_guard = TableSpanFrameGuard::push(&ACTIVE_ROW_SPANS);
    let _guard = FlatTableSuppressGuard::push(body_start, first_close_start);
    let mut elements = Vec::new();
    let mut errors = Vec::new();
    while fallback.current().span.start < first_close_start
        && fallback.current().token != Token::InputEnd
    {
        let before = fallback.current().span.start;
        if fallback.current().token == Token::LeftBlock {
            let mut candidate = fallback.clone();
            let step = {
                let mut wrapped =
                    ParserWrap::new(&mut candidate, AcceptsPartial::TableRow);
                RULE_BLOCK.try_consume(&mut wrapped)
            };
            if let Ok(step) = step
                && candidate.current().span.start <= first_close_start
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
            _ => elements.push(Element::Text(Cow::Borrowed(fallback.current().slice))),
        }
        if fallback.step().is_err() {
            return None;
        }
        if fallback.current().span.start <= before {
            return None;
        }
    }
    let row_spans = row_spans_guard.finish();
    if fallback.current().span.start != first_close_start {
        return None;
    }
    let close_name = fallback.get_end_block().ok()?;
    if !close_name.eq_ignore_ascii_case("table") {
        return None;
    }
    let flat_source_end = fallback.current().span.start;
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
    let element = Element::Table(Table {
        rows,
        attributes,
        table_type: TableType::Advanced,
    });
    parser.update(&fallback);
    if residuals.is_empty() && foster.is_empty() {
        Some(ok!(false; element, errors))
    } else {
        let mut out = Vec::with_capacity(foster.len() + residuals.len() * 2 + 2);
        out.extend(foster);
        if !residuals.is_empty() {
            let count = residuals.len();
            let mut fostered = Vec::with_capacity(count * 2);
            for (index, residual) in residuals.into_iter().enumerate() {
                if index > 0 {
                    fostered.push(Element::LineBreak);
                }
                if index + 1 == count {
                    fostered.push(Element::Text(std::borrow::Cow::Owned(format!(
                        "{residual}\n"
                    ))));
                } else {
                    fostered.push(Element::Text(residual));
                }
            }
            out.push(Element::Partial(PartialElement::WikidotFoster(fostered)));
        }
        out.push(element);
        Some(ok!(false; out, errors))
    }
}

#[inline(never)]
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
        && wikidot_flat_table_suppresses_nested(opener_start)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let legacy_plain_run_role = parser
        .settings()
        .layout
        .legacy()
        .then(|| wikidot_plain_opener_run_role(parser.full_text().inner(), opener_start))
        .flatten();
    if legacy_plain_run_role == Some(false) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let legacy_active_table = parser.settings().layout.legacy()
        && ACTIVE_ROW_SPANS.with(|frames| !frames.borrow().is_empty());
    if parser.settings().layout.legacy()
        && parser.wikidot_in_literal_table_range(opener_start)
        && legacy_plain_run_role != Some(true)
        && !wikidot_attributed_table_has_multiple_leading_plain_openers(
            parser.full_text().inner(),
            opener_start,
            name.len(),
        )
        && !wikidot_attributed_table_has_leading_attributed_opener(
            parser.full_text().inner(),
            opener_start,
        )
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && legacy_active_table
        && legacy_plain_run_role != Some(true)
        && parser.wikidot_demoted_table_lead_at(opener_start)
    {
        parser.get_head_map_with_body_start_wikidot(&BLOCK_TABLE, in_head)?;
        if parser.current().token == Token::LineBreak {
            parser.step()?;
        }
        return ok!(false; Elements::None);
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
        let source_end = parser.current().span.start;
        if parser.full_text().inner()[opener_start..source_end].contains(['\n', '\r']) {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        return Ok(result);
    }
    parse_table_inner(parser, name, opener_start, flag_star, flag_score, in_head)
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
        let open_depth = ACTIVE_ROW_SPANS.with(|frames| frames.borrow().len());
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
    let row_spans_guard = legacy.then(|| TableSpanFrameGuard::push(&ACTIVE_ROW_SPANS));
    let parsed = match parse_block(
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
            cache_table_end_of_input_error(parser, BLOCK_TABLE.name, owner_start, &error);
            return Err(error);
        }
    };
    let mut source_end = parser.current().span.start;
    if legacy && !has_explicit_closer(&probe, source_end, &["table"]) {
        if let Some(owner_start) = owner_start {
            parser.cache_underclosed_block_failure(BLOCK_TABLE.name, owner_start);
        }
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
        let cell_depth = wikidot_table_cell_depth();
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
        if pre_close_gap_non_empty
            && let Some(outer_close_end) =
                match_outer_nested_failed_table_close_end(full_text, source_end)
            && (!parser.in_wikidot_advanced_table_cell_body()
                || row_has_literal_table
                || has_enclosing_table_closers_after(
                    full_text,
                    outer_close_end,
                    cell_depth,
                ))
        {
            while parser.current().span.start < outer_close_end
                && parser.current().token != Token::InputEnd
            {
                let _ = parser.step();
            }
            source_end = parser.current().span.start;
        }
    }
    let mut post_table_ejected = Vec::new();
    let (attributes, mut rows, residuals, foster, mut errors) = match extract_table_rows(
        parser,
        parsed.elements,
        &row_spans,
        Some((opener_start, source_end)),
        Some(&mut post_table_ejected),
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
    if rows.is_empty()
        && parsed.has_arguments
        && parser.settings().layout.legacy()
        && let Some((recovered_rows, mut recovered_errors)) =
            recover_legacy_attributed_table(parser)
    {
        rows = recovered_rows;
        errors.append(&mut recovered_errors);
    }
    if rows.is_empty() && parser.settings().layout.legacy() {
        if let Some(result) = try_recover_legacy_table_flat_to_first_close(
            parser,
            &probe,
            opener_start,
            in_head,
            source_end,
        ) {
            return result;
        }
        if let Some(owner_start) = owner_start {
            parser.cache_underclosed_block_failure(BLOCK_TABLE.name, owner_start);
        }
        return Err(parser.make_err(ParseErrorKind::TableContainsNonRow));
    }
    if legacy {
        clip_wikidot_table_anchor_scopes(&mut rows);
    }
    if legacy {
        flatten_quoted_nested_tables(
            &parser.full_text().inner()[opener_start..source_end],
            &mut rows,
            &mut post_table_ejected,
        );
    }

    let table_type = TableType::Advanced;
    let table = Table {
        rows,
        attributes,
        table_type,
    };
    let element = Element::Table(table);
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
    if residuals.is_empty() && foster.is_empty() && post_table_ejected.is_empty() {
        if fused_close {
            ok!(false; vec![element, text!("]")], errors)
        } else {
            ok!(false; element, errors)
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
            elements.push(Element::Partial(PartialElement::WikidotFoster(fostered)));
        }
        elements.push(element);
        if fused_close {
            elements.push(text!("]"));
        }
        elements.extend(post_table_ejected);
        ok!(false; Elements::Multiple(elements), errors)
    }
}

#[inline(never)]
fn wikidot_table_unclosed_explicit_list_item(table_source: &str) -> Option<(bool, bool)> {
    let bytes = table_source.as_bytes();
    let mut stack: Vec<(bool, bool, usize)> = Vec::new();
    let mut i = 0;
    while i + 5 <= bytes.len() {
        if bytes[i] == b'[' && bytes[i + 1] == b'[' {
            let Some(rel_end) = table_source[i + 2..].find("]]") else {
                break;
            };
            let tag = &table_source[i + 2..i + 2 + rel_end];
            let next_i = i + 4 + rel_end;
            if let Some(close) = tag.strip_prefix('/') {
                if close.eq_ignore_ascii_case("ul") {
                    if stack.last().is_some_and(|(is_ol, _, _)| !*is_ol) {
                        stack.pop();
                    }
                } else if close.eq_ignore_ascii_case("ol") {
                    if stack.last().is_some_and(|(is_ol, _, _)| *is_ol) {
                        stack.pop();
                    }
                } else if close.eq_ignore_ascii_case("li")
                    && let Some((_, _, open_li)) = stack.last_mut()
                {
                    *open_li = open_li.saturating_sub(1);
                }
            } else {
                let tag_bytes = tag.as_bytes();
                let name_len = tag_bytes
                    .iter()
                    .take_while(|b| b.is_ascii_alphanumeric() || **b == b'_')
                    .count();
                let name = &tag[..name_len];
                let rest = &tag[name_len..];
                let valid_rest =
                    rest.is_empty() || rest.as_bytes()[0].is_ascii_whitespace();
                if valid_rest {
                    if name.eq_ignore_ascii_case("ul") {
                        stack.push((false, false, 0));
                    } else if name.eq_ignore_ascii_case("ul_") {
                        stack.push((false, true, 0));
                    } else if name.eq_ignore_ascii_case("ol") {
                        stack.push((true, false, 0));
                    } else if name.eq_ignore_ascii_case("ol_") {
                        stack.push((true, true, 0));
                    } else if name.eq_ignore_ascii_case("li")
                        && let Some((_, _, open_li)) = stack.last_mut()
                    {
                        *open_li += 1;
                    }
                }
            }
            i = next_i;
            continue;
        }
        i += 1;
    }
    stack.last().and_then(|&(is_ol, is_scored, open_li)| {
        (open_li > 0).then_some((is_ol, is_scored))
    })
}

fn wikidot_skip_blank_line_prefix(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    if bytes.get(i) != Some(&b'\n') {
        return None;
    }
    i += 1;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    if bytes.get(i) != Some(&b'\n') {
        return None;
    }
    i += 1;
    if bytes.get(i).is_none_or(|b| b.is_ascii_whitespace()) {
        return None;
    }
    Some(i)
}

#[inline(never)]
fn consume_wikidot_post_table_crossed_explicit_list_tail<'r, 't>(
    parser: &mut Parser<'r, 't>,
    is_ol: bool,
    is_scored: bool,
) -> Option<(Element<'t>, Vec<ParseError>)>
where
    'r: 't,
{
    let full = parser.full_text().inner();
    let start = parser.current().span.start;
    let rest = full.get(start..)?;
    let tail_rel = wikidot_skip_blank_line_prefix(rest)?;
    let tail_start = start + tail_rel;
    let close_seq = if is_ol {
        "[[/li]][[/ol]]"
    } else {
        "[[/li]][[/ul]]"
    };
    let close_rel = find_ascii_ignore_case(&full[tail_start..], close_seq)?;
    if close_rel == 0 {
        return None;
    }
    let li_close_start = tail_start + close_rel;
    let list_close_end = li_close_start + close_seq.len();
    let para_rel = wikidot_skip_blank_line_prefix(full.get(list_close_end..)?)?;
    let para_start = list_close_end + para_rel;

    let mut probe = parser.clone();
    while probe.current().span.start < tail_start {
        if probe.current().token == Token::InputEnd {
            return None;
        }
        probe.step().ok()?;
    }
    if probe.current().span.start != tail_start {
        return None;
    }

    let mut elements = Vec::new();
    let mut errors = Vec::new();
    let mut saw_tail = false;
    {
        let mut wrap = ParserWrap::new(&mut probe, AcceptsPartial::None);
        while wrap.current().span.start < li_close_start {
            if matches!(
                wrap.current().token,
                Token::ParagraphBreak | Token::InputEnd
            ) {
                return None;
            }
            if wrap.current().token == Token::LineBreak {
                elements.push(Element::LineBreak);
                wrap.step().ok()?;
                continue;
            }
            let before = wrap.current().span.start;
            let Ok(parsed) = crate::parsing::consume::consume(&mut wrap) else {
                return None;
            };
            let (items, mut item_errors, paragraph_safe) = parsed.into();
            if !paragraph_safe || wrap.current().span.start == before {
                return None;
            }
            errors.append(&mut item_errors);
            elements.extend(items);
            saw_tail = true;
        }
    }
    if !saw_tail || probe.current().span.start != li_close_start {
        return None;
    }
    while probe.current().span.start < para_start {
        if probe.current().token == Token::InputEnd {
            return None;
        }
        probe.step().ok()?;
    }
    if probe.current().span.start != para_start {
        return None;
    }

    if is_scored {
        elements.push(Element::Text(Cow::Borrowed(" ")));
    } else {
        elements.push(Element::LineBreak);
    }

    let mut saw_para = false;
    {
        let mut wrap = ParserWrap::new(&mut probe, AcceptsPartial::None);
        while !matches!(
            wrap.current().token,
            Token::ParagraphBreak | Token::InputEnd
        ) {
            if wrap.current().token == Token::LineBreak {
                elements.push(Element::LineBreak);
                if wrap.step().is_err() {
                    break;
                }
                continue;
            }
            let before = wrap.current().span.start;
            let Ok(parsed) = crate::parsing::consume::consume(&mut wrap) else {
                return None;
            };
            let (items, mut item_errors, paragraph_safe) = parsed.into();
            if !paragraph_safe || wrap.current().span.start == before {
                return None;
            }
            errors.append(&mut item_errors);
            elements.extend(items);
            saw_para = true;
        }
    }
    if !saw_para {
        return None;
    }

    parser.update(&probe);
    Some((
        Element::Container(Container::new(
            ContainerType::Paragraph,
            elements,
            AttributeMap::new(),
        )),
        errors,
    ))
}

#[inline(never)]
fn consume_wikidot_post_table_spaced_paragraph<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<(Element<'t>, Vec<ParseError>)>
where
    'r: 't,
{
    thread_local! {
        static IN_SPACED_TAIL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if IN_SPACED_TAIL.with(std::cell::Cell::get) {
        return None;
    }
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            IN_SPACED_TAIL.with(|flag| flag.set(false));
        }
    }
    IN_SPACED_TAIL.with(|flag| flag.set(true));
    let _guard = Guard;

    let mut tail_probe = parser.clone();
    tail_probe.step().ok()?;
    tail_probe.step().ok()?;

    let mut tail_wrap = ParserWrap::new(&mut tail_probe, AcceptsPartial::None);
    let mut elements = vec![Element::LineBreak];
    let mut errors = Vec::new();
    let mut saw_content = false;
    while !matches!(
        tail_wrap.current().token,
        Token::ParagraphBreak | Token::InputEnd
    ) {
        if tail_wrap.current().token == Token::LineBreak {
            elements.push(Element::LineBreak);
            if tail_wrap.step().is_err() {
                break;
            }
            continue;
        }
        let before = tail_wrap.current().span.start;
        let Ok(parsed) = crate::parsing::consume::consume(&mut tail_wrap) else {
            return None;
        };
        let (items, mut item_errors, paragraph_safe) = parsed.into();
        if !paragraph_safe {
            return None;
        }
        if tail_wrap.current().span.start == before {
            return None;
        }
        errors.append(&mut item_errors);
        elements.extend(items);
        saw_content = true;
    }
    if !saw_content {
        return None;
    }
    drop(tail_wrap);
    parser.update(&tail_probe);
    Some((
        Element::Container(Container::new(
            ContainerType::Paragraph,
            elements,
            AttributeMap::new(),
        )),
        errors,
    ))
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
    let Some(first) = parts.next() else {
        return AttributeMap::new();
    };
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
/// head (and hoisting any valid attributes parsed from it) while dropping the
/// skipped rows. Attributeless `[[table]]` and tables whose trailing row is
/// invalid cannot backtrack and remain literal.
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

    let mut scan = probe.clone();
    scan.get_head_map_with_body_start_wikidot(&BLOCK_TABLE, in_head)
        .ok()?;
    let body_start_byte = scan.current().span.start;

    let mut nested_table_depth = 0usize;
    let mut saw_first_row = false;

    while scan.current().span.start < table_source_end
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
                    let row_start = scan.current().span.start;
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
                            return None;
                        }
                        saw_first_row = true;
                        if skipped_trimmed.ends_with("]]") {
                            let skipped_end = body_start_byte + skipped_trimmed.len();
                            let gap_has_newline = full_source[skipped_end..row_start]
                                .contains(['\n', '\r']);
                            let body_start = if gap_has_newline {
                                crate::parsing::rule::impls::block::BlockBodyStart::NextPhysicalLine
                            } else {
                                crate::parsing::rule::impls::block::BlockBodyStart::Inline
                            };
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
                                && candidate.current().span.start <= table_source_end
                                && has_explicit_closer(
                                    &scan,
                                    candidate.current().span.start,
                                    &["table"],
                                )
                            {
                                let (elements, errors, _) = body.into();
                                if let Ok((rows, residuals, foster)) = extract_table_rows(
                                    &candidate,
                                    elements,
                                    &[],
                                    None,
                                    None,
                                ) && !rows.is_empty()
                                {
                                    let folded_head =
                                        &full_source[head_start..skipped_end - 2];
                                    let attributes =
                                        parse_wikidot_backtracked_head_attributes(
                                            folded_head,
                                            parser.settings(),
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

        if scan.step().is_err() {
            break;
        }
    }

    None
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
                        rows.push(row);
                        errors.extend(success.errors);
                        last_row_end = Some(row_probe.current().span.start);
                        scan.update(&row_probe);
                    }
                    _ => return None,
                }
            }
            Token::LeftBlockEnd => {
                let close_start = scan.current().span.start;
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
        return None;
    }
    clip_wikidot_table_anchor_scopes(&mut rows);

    let table = Element::Table(Table {
        rows,
        attributes: table_attrs,
        table_type: TableType::Advanced,
    });
    parser.update(&scan);
    Some(ok!(false; table, errors))
}

fn quote_line_immediately_before_nested_table(source: &str) -> Option<(String, String)> {
    let lines: Vec<&str> = source.lines().collect();
    for window in lines.windows(3) {
        let prev = window[0].trim_start_matches([' ', '\t']);
        let table_line = window[1].trim();
        let row_line = window[2].trim();
        if prev.starts_with('>')
            && table_line
                .get(..7)
                .is_some_and(|head| head.eq_ignore_ascii_case("[[table"))
            && table_line.ends_with("]]")
            && row_line
                .get(..5)
                .is_some_and(|head| head.eq_ignore_ascii_case("[[row"))
            && row_line.ends_with("]]")
        {
            return Some((table_line.to_owned(), row_line.to_owned()));
        }
    }
    None
}

fn wrap_promoted_cell_paragraph<'t>(cell: &mut TableCell<'t>) {
    if !cell.elements.is_empty() && cell.elements.iter().all(Element::paragraph_safe) {
        let inner = std::mem::take(&mut cell.elements);
        cell.elements.push(Element::Container(Container::new(
            ContainerType::Paragraph,
            inner,
            AttributeMap::new(),
        )));
    }
}

fn flatten_quoted_nested_tables<'t>(
    table_source: &str,
    rows: &mut [TableRow<'t>],
    ejected: &mut Vec<Element<'t>>,
) {
    let Some((literal_table, literal_row)) =
        quote_line_immediately_before_nested_table(table_source)
    else {
        return;
    };
    for row in rows.iter_mut() {
        let mut cell_index = 0usize;
        while cell_index < row.cells.len() {
            let split_at = row.cells[cell_index].elements.windows(2).position(|pair| {
                matches!(
                    &pair[0],
                    Element::Container(container)
                        if container.ctype() == ContainerType::Blockquote
                ) && matches!(
                    &pair[1],
                    Element::Table(table) if table.table_type == TableType::Advanced
                )
            });
            let Some(bq_index) = split_at else {
                cell_index += 1;
                continue;
            };
            let mut tail = row.cells[cell_index].elements.split_off(bq_index + 1);
            let Element::Table(mut inner_table) = tail.remove(0) else {
                unreachable!();
            };
            row.cells[cell_index]
                .elements
                .push(Element::Text(Cow::Owned(literal_table.clone())));
            row.cells[cell_index].elements.push(Element::LineBreak);
            row.cells[cell_index]
                .elements
                .push(Element::Text(Cow::Owned(literal_row.clone())));
            ejected.extend(tail);
            if let Some(first_inner_row) = inner_table.rows.drain(..1).next() {
                let mut promoted = first_inner_row.cells;
                for cell in &mut promoted {
                    wrap_promoted_cell_paragraph(cell);
                }
                let insert_at = cell_index + 1;
                let count = promoted.len();
                row.cells.splice(insert_at..insert_at, promoted);
                cell_index += count + 1;
            } else {
                cell_index += 1;
            }
        }
    }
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
        parser.clear_wikidot_list_cut_by_cell_end();
        parser.clear_wikidot_li_tail_transfer();
        parser.clear_wikidot_explicit_list_yield_tail();
        parser.clear_wikidot_cell_div_li_opener();
        parser.clear_wikidot_cross_li_eject();
        parser.clear_wikidot_cell_list_count();
    }
    let cell_spans_guard = legacy.then(|| TableSpanFrameGuard::push(&ACTIVE_CELL_SPANS));
    let parsed = match parse_block(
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
    };
    let source_end = parser.current().span.start;
    if legacy && !has_explicit_closer(&probe, source_end, &["row"]) {
        if let Some(owner_start) = owner_start {
            parser.cache_underclosed_block_failure(BLOCK_TABLE_ROW.name, owner_start);
        }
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
    let (mut cells, residuals, foster) = extract_table_cells(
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
    if cells.is_empty() && parser.settings().layout.legacy() {
        return Err(parser.make_err(ParseErrorKind::TableRowContainsNonCell));
    }
    let attributes = parsed.attributes;
    let errors = parsed.errors;

    if legacy {
        record_active_span(&ACTIVE_ROW_SPANS, (opener_start, source_end));
    }
    let row = TableRow { cells, attributes };
    let element = Element::Partial(PartialElement::TableRow(row));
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
            Cow::Borrowed(""),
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
            Cow::Borrowed(""),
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
        return;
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
    let source_start = parser.current().span.start;
    let probe = parser.clone();
    if legacy {
        parser.clear_wikidot_cell_div_li_opener();
        parser.clear_wikidot_cell_list_count();
    }
    if legacy && !wikidot_table_body_end_ahead(&probe, &BLOCK_TABLE_CELL_BODY) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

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
    let source_end = parser.current().span.start;
    let source = &parser.full_text().inner()[source_start..source_end];
    if legacy && !has_explicit_closer(&probe, source_end, &["cell", "hcell"]) {
        if let Some(recovered) = try_recover_line_block_cell_close(
            parser,
            &probe,
            opener_start,
            in_head,
            block.0,
        ) {
            return Ok(recovered);
        }
        if let Some(owner_start) = owner_start {
            parser
                .cache_underclosed_block_failure(BLOCK_TABLE_CELL_BODY.name, owner_start);
        }
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let (mut cell_elements, foster, had_foster) =
        split_wikidot_foster(parser, parsed.elements);
    if legacy && parser.native_blockquote_depth().is_some() {
        merge_adjacent_native_lists(&mut cell_elements);
    }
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
    if legacy {
        record_active_span(&ACTIVE_CELL_SPANS, (opener_start, source_end));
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
            nested_stray_outer_closer,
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
    let source_start = parser.current().span.start;
    let probe = parser.clone();
    if legacy {
        parser.clear_wikidot_cell_div_li_opener();
        parser.clear_wikidot_cell_list_count();
    }
    if legacy && !wikidot_table_body_end_ahead(&probe, &BLOCK_TABLE_CELL_BODY) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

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
    let source_end = parser.current().span.start;
    let source = &parser.full_text().inner()[source_start..source_end];
    if legacy && !has_explicit_closer(&probe, source_end, &["cell", "hcell"]) {
        if let Some(recovered) = try_recover_line_block_cell_close(
            parser,
            &probe,
            opener_start,
            in_head,
            block.0,
        ) {
            return Ok(recovered);
        }
        if let Some(owner_start) = owner_start {
            parser
                .cache_underclosed_block_failure(BLOCK_TABLE_CELL_BODY.name, owner_start);
        }
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let (mut cell_elements, foster, had_foster) =
        split_wikidot_foster(parser, parsed.elements);
    if legacy && parser.native_blockquote_depth().is_some() {
        merge_adjacent_native_lists(&mut cell_elements);
    }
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
    if legacy {
        record_active_span(&ACTIVE_CELL_SPANS, (opener_start, source_end));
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
            nested_stray_outer_closer,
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
    let body_byte_start = head_scan.current().span.start;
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
    let mut elements = tree.elements;
    if elements.len() != 1 {
        return None;
    }
    let Element::Table(table) = elements.remove(0) else {
        return None;
    };
    if table.rows.len() != 1 || table.rows[0].cells.len() != 1 {
        return None;
    }
    let recovered_elements = table.rows[0].cells[0].to_owned().elements;
    let header = &source[closer_byte..closer_end] == "[[/hcell]]";

    let mut end_scan = head_scan;
    while end_scan.current().token != Token::InputEnd
        && end_scan.current().span.start < closer_end
    {
        end_scan.step().ok()?;
    }
    if end_scan.current().span.start != closer_end {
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
        Elements::Single(Element::Partial(PartialElement::TableCell(cell))),
        Vec::new(),
        false,
    ))
}

fn text_contains_wikidot_row_closer(text: &str) -> bool {
    find_ignore_ascii_case(text, "[[/row]]").is_some()
}

struct CellParseConfig<'t> {
    header: bool,
    wikidot_paragraphs: bool,
    preserve_single_paragraph: bool,
    legacy: bool,
    cell_body_source: Option<&'t str>,
    nested_stray_outer_closer: Option<String>,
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
        }
        if legacy {
            unwrap_wikidot_paragraph_after_explicit_list(&mut elements);
            if let Some(body_source) = cell_body_source {
                normalize_wikidot_cell_lead_before_scored_list(
                    &mut elements,
                    body_source,
                );
                restore_nested_table_cell_seams(&mut elements, body_source);
            }
            relocate_nested_failed_table_cell_residual(&mut elements);
            lift_triple_nested_table_stray_closer(&mut elements);
            if let Some(outer_closer) = nested_stray_outer_closer {
                append_nested_table_stray_outer_closer(&mut elements, outer_closer);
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
    let element = Element::Partial(PartialElement::TableCell(cell));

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

fn normalize_wikidot_cell_lead_before_scored_list<'t>(
    elements: &mut Vec<Element<'t>>,
    body_source: &str,
) {
    let body_source = if let Some(rest) = body_source
        .strip_prefix("\r\n")
        .or_else(|| body_source.strip_prefix('\n'))
    {
        if has_literal_table_opener(rest.lines().next().unwrap_or("")) {
            rest
        } else {
            return;
        }
    } else {
        body_source
    };
    let Some(nl_pos) = body_source.find('\n') else {
        return;
    };
    let first_line = body_source[..nl_pos].trim_end_matches('\r');
    if first_line.is_empty() || first_line == "--" {
        return;
    }
    let after_first = body_source[nl_pos + 1..].trim_start_matches([' ', '\t']);
    let lower = after_first.to_ascii_lowercase();
    if !(lower.starts_with("[[ul_") || lower.starts_with("[[ol_"))
        || !lower.get(5..).is_some_and(|tail| {
            tail.starts_with("]]")
                || tail.as_bytes().first().is_some_and(u8::is_ascii_whitespace)
        })
    {
        return;
    }
    let Some(list_idx) = elements
        .iter()
        .position(|el| matches!(el, Element::List { .. }))
    else {
        return;
    };
    if list_idx == 0 {
        return;
    }
    let list_has_para = match &elements[list_idx] {
        Element::List { items, .. } => items.iter().any(|item| match item {
            crate::tree::ListItem::Elements { elements, .. } => {
                elements.iter().any(|el| {
                    matches!(
                        el,
                        Element::Container(c) if c.ctype() == ContainerType::Paragraph
                    )
                })
            }
            _ => false,
        }),
        _ => false,
    } || matches!(
        elements.get(list_idx + 1),
        Some(Element::Container(c)) if c.ctype() == ContainerType::Paragraph
    );
    if list_idx == 1
        && let Element::Container(container) = &mut elements[0]
        && container.ctype() == ContainerType::Paragraph
    {
        while matches!(container.elements().last(), Some(Element::LineBreak)) {
            container.elements_mut().pop();
        }
        if !list_has_para {
            let Element::Container(container) = elements.remove(0) else {
                unreachable!();
            };
            let lead: Vec<Element<'t>> = container.into();
            elements.splice(0..0, lead);
        }
        return;
    }
    let mut lead: Vec<Element<'t>> = elements.drain(..list_idx).collect();
    while matches!(lead.last(), Some(Element::LineBreak)) {
        lead.pop();
    }
    if list_has_para {
        elements.insert(
            0,
            Element::Container(Container::new(
                ContainerType::Paragraph,
                lead,
                AttributeMap::new(),
            )),
        );
    } else {
        elements.splice(0..0, lead);
    }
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
    Element::Container(Container::new(
        ContainerType::Paragraph,
        vec![Element::LineBreak],
        AttributeMap::new(),
    ))
}

fn restore_nested_table_cell_seams<'t>(
    elements: &mut Vec<Element<'t>>,
    body_source: &str,
) {
    if matches!(elements.first(), Some(Element::Table(_)))
        && has_leading_nested_table_break_paragraph(body_source)
    {
        elements.insert(0, make_break_only_paragraph());
    }
    if matches!(elements.last(), Some(Element::Table(_)))
        && has_trailing_nested_table_break_paragraph(body_source)
    {
        elements.push(make_break_only_paragraph());
    }
}

/// REFCORR269 (#741): when a nested failed table inside a cell ejected a
/// trailing `[[/cell]][[/row]]` / `[[/hcell]][[/row]]` residual immediately
/// after `Element::Table` and the cell continues with further content (e.g.
/// `after`), move that residual to the end of the cell after `<br />` and
/// unwrap the trailing paragraph so live Wikidot's bare-tail layout matches.
#[inline(never)]
fn lift_triple_nested_table_stray_closer<'t>(elements: &mut Vec<Element<'t>>) {
    let Some(Element::Table(mid_table)) = elements.last_mut() else {
        return;
    };
    let Some(mid_row) = mid_table.rows.last_mut() else {
        return;
    };
    let Some(mid_cell) = mid_row.cells.last_mut() else {
        return;
    };
    let len = mid_cell.elements.len();
    if len < 3 {
        return;
    }
    let has_foster_stray_table = mid_cell.elements[..len - 2].iter().any(|el| {
        matches!(
            el,
            Element::Text(text) if text.to_ascii_lowercase().contains("[[/table]]")
        )
    });
    if !has_foster_stray_table
        || !matches!(&mid_cell.elements[len - 2], Element::Table(_))
        || !matches!(
            &mid_cell.elements[len - 1],
            Element::Text(text) if is_cell_row_closer_pair(text)
        )
    {
        return;
    }
    let closer = mid_cell.elements.pop().expect("len >= 3");
    elements.push(closer);
}

fn relocate_nested_failed_table_cell_residual<'t>(elements: &mut Vec<Element<'t>>) {
    let Some(res_idx) = elements.windows(2).position(|pair| {
        matches!(&pair[0], Element::Table(_))
            && matches!(&pair[1], Element::Text(text) if is_cell_row_closer_pair(text))
    }) else {
        return;
    };
    let residual_pos = res_idx + 1;
    if residual_pos + 1 >= elements.len() {
        return;
    }
    let Element::Text(residual_raw) = elements.remove(residual_pos) else {
        return;
    };
    let residual = residual_raw
        .trim_matches(['\n', '\r', ' ', '\t'])
        .to_owned();
    let tail: Vec<Element<'t>> = elements.drain(residual_pos..).collect();
    elements.push(Element::Text(Cow::Borrowed("\n")));
    for (idx, item) in tail.into_iter().enumerate() {
        if idx > 0 {
            elements.push(Element::LineBreak);
        }
        match item {
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph =>
            {
                let children: Vec<Element<'t>> = container.into();
                elements.extend(children);
            }
            other => elements.push(other),
        }
    }
    // REFCORR272 (#753): do not emit a spurious <br /> before [[/cell]][[/row]]
    // when the trailing content ends with a sibling nested table.
    if matches!(elements.last(), Some(Element::Table(_))) {
        elements.push(Element::Text(Cow::Borrowed("\n")));
    } else {
        elements.push(Element::LineBreak);
    }
    for (idx, line) in residual.split('\n').enumerate() {
        if idx > 0 {
            elements.push(Element::LineBreak);
        }
        let line = line.trim_end_matches('\r');
        if !line.is_empty() {
            elements.push(Element::Text(Cow::Owned(line.to_owned())));
        }
    }
}

/// REFCORR290 (#834) + REFCORR291 (#838): when a nested `[[table]]` inside an
/// outer cell has stray `[[/cell]]`/`[[/hcell]]` closer(s) before its inner
/// `[[/row]]`, live Wikidot pairs the enclosing outer cell with the first stray
/// closer (choosing `<th>` if `[[/hcell]]`), leaves any remaining stray closers
/// foster-parented before the inner table, and keeps the outer cell's own closer
/// as trailing literal text inside the outer cell.
fn consume_nested_table_stray_cell_closer<'t>(
    elements: &mut Vec<Element<'t>>,
    source: &str,
    outer_closer_is_header: bool,
) -> Option<(bool, String)> {
    let mut foster_idx = None;
    for idx in 0..elements.len() {
        if matches!(
            elements[idx],
            Element::Partial(PartialElement::WikidotFoster(_))
        ) && followed_by_table(elements, idx)
        {
            foster_idx = Some(idx);
            break;
        }
    }
    let idx = foster_idx?;
    let Element::Partial(PartialElement::WikidotFoster(ref mut fostered)) = elements[idx]
    else {
        return None;
    };
    let stray_is_header = match fostered.first() {
        Some(Element::Text(text)) => {
            let trimmed = text.trim_matches(['\n', '\r', ' ', '\t']);
            if !is_cell_closer(trimmed) {
                return None;
            }
            trimmed.eq_ignore_ascii_case("[[/hcell]]")
        }
        _ => return None,
    };
    fostered.remove(0);
    if matches!(fostered.first(), Some(Element::LineBreak)) {
        fostered.remove(0);
    }
    if fostered.is_empty() {
        elements.remove(idx);
    }
    let default_closer = if outer_closer_is_header {
        "[[/hcell]]"
    } else {
        "[[/cell]]"
    };
    let outer_closer = last_cell_closer(source)
        .and_then(|(start, end)| source.get(start..end))
        .unwrap_or(default_closer)
        .to_owned();
    Some((stray_is_header, outer_closer))
}

fn append_nested_table_stray_outer_closer<'t>(
    elements: &mut Vec<Element<'t>>,
    outer_closer: String,
) {
    let Some(table_idx) = elements
        .iter()
        .position(|element| matches!(element, Element::Table(_)))
    else {
        return;
    };
    let tail: Vec<Element<'t>> = elements.drain(table_idx + 1..).collect();
    elements.push(Element::Text(Cow::Borrowed("\n")));
    let has_tail = !tail.is_empty();
    for item in tail {
        match item {
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph =>
            {
                let children: Vec<Element<'t>> = container.into();
                elements.extend(children);
            }
            other => elements.push(other),
        }
    }
    if has_tail {
        elements.push(Element::LineBreak);
    }
    elements.push(Element::Text(Cow::Owned(outer_closer)));
}

/// REFCORR272 (#754): when a cell's nested failed table ejected a trailing
/// `[[/cell]][[/row]]` / `[[/hcell]][[/row]]` residual and the same outer row
/// immediately continues with sibling `[[cell]]`/`[[hcell]]` cells, keep that
/// sibling cell markup literal inside cell 1 instead of splitting into extra
/// `<td>`/`<th>` cells.
fn absorb_nested_failed_table_sibling_cells<'t>(
    full_text: &str,
    cells: &mut Vec<TableCell<'t>>,
    cell_spans: &[(usize, usize)],
    row_source_end: usize,
) {
    if cells.len() < 2 || cell_spans.len() != cells.len() {
        return;
    }
    let first_len = cells[0].elements.len();
    if first_len < 2 {
        return;
    }
    let has_table_and_residual = matches!(
        (&cells[0].elements[first_len - 2], &cells[0].elements[first_len - 1]),
        (Element::Table(_), Element::Text(text)) if {
            let trimmed = text.trim_matches(['\n', '\r', ' ', '\t']);
            trimmed.eq_ignore_ascii_case("[[/cell]][[/row]]")
                || trimmed.eq_ignore_ascii_case("[[/hcell]][[/row]]")
        }
    );
    if !has_table_and_residual {
        return;
    }
    let (cell0_start, cell0_end) = cell_spans[0];
    let (cell1_start, _) = cell_spans[1];
    let Some(between) = full_text.get(cell0_end..cell1_start) else {
        return;
    };
    if !between.chars().all(char::is_whitespace) {
        return;
    }
    let Some(cell0_slice) = full_text.get(cell0_start..cell0_end) else {
        return;
    };
    let closer_len = if strip_ascii_suffix_ignore_case(cell0_slice, "[[/cell]]").is_some()
    {
        9
    } else if strip_ascii_suffix_ignore_case(cell0_slice, "[[/hcell]]").is_some() {
        10
    } else {
        return;
    };
    let sib_start = cell0_end - closer_len;
    let Some(sib_slice) = full_text.get(sib_start..row_source_end) else {
        return;
    };
    if strip_ascii_suffix_ignore_case(sib_slice, "[[/row]]").is_none() {
        return;
    }
    let leading_newline = matches!(
        &cells[0].elements[first_len - 1],
        Element::Text(text) if text.starts_with('\n')
    );
    let replacement = if leading_newline {
        format!("\n{sib_slice}")
    } else {
        sib_slice.to_owned()
    };
    cells[0].elements[first_len - 1] = Element::Text(Cow::Owned(replacement));
    cells.drain(1..);
}

fn strip_cell_paragraph_boundaries(elements: &mut Vec<Element<'_>>) {
    let mut leading_empty = 0;
    for index in 0..elements.len() {
        let keep_break_before_align = next_content_is_align(elements, index);
        let Element::Container(paragraph) = &mut elements[index] else {
            break;
        };
        if paragraph.ctype() != ContainerType::Paragraph {
            break;
        }
        trim_cell_paragraph(paragraph.elements_mut(), keep_break_before_align);
        if !paragraph.elements().is_empty() {
            break;
        }
        leading_empty += 1;
    }
    if leading_empty > 0 {
        elements.drain(..leading_empty);
    }

    while let Some(Element::Container(paragraph)) = elements.last_mut() {
        if paragraph.ctype() != ContainerType::Paragraph {
            break;
        }
        trim_cell_whitespace(paragraph.elements_mut());
        if !paragraph.elements().is_empty() {
            break;
        }
        elements.pop();
    }
}

fn next_content_is_align(elements: &[Element<'_>], index: usize) -> bool {
    elements[index + 1..]
        .iter()
        .find(|element| {
            !matches!(element, Element::Delayed(delayed) if delayed.is_suppression_seam())
        })
        .is_some_and(is_align_block)
}

fn is_align_block(element: &Element<'_>) -> bool {
    match element {
        Element::Container(container) => {
            matches!(container.ctype(), ContainerType::Align(_))
        }
        Element::Partial(PartialElement::WikidotBlockOpen(
            WikidotBlockShell::Align { .. },
        )) => true,
        _ => false,
    }
}

fn trim_cell_paragraph(elements: &mut Vec<Element<'_>>, keep_trailing_break: bool) {
    let had_trailing_break = elements
        .iter()
        .rev()
        .find(|element| {
            !matches!(element, Element::Delayed(delayed) if delayed.is_suppression_seam())
        })
        .is_some_and(|element| *element == Element::LineBreak);
    trim_cell_whitespace(elements);
    if keep_trailing_break
        && had_trailing_break
        && !elements.is_empty()
        && !matches!(elements.last(), Some(Element::LineBreak))
    {
        elements.push(Element::LineBreak);
    }
}

fn trim_cell_whitespace(elements: &mut Vec<Element<'_>>) {
    let skippable = |element: &Element<'_>| match element {
        Element::LineBreak => true,
        Element::Text(text) => text.chars().all(|character| {
            matches!(character, ' ' | '\t' | '\n' | '\r' | '\0' | '\u{000b}')
        }),
        Element::Delayed(delayed) => delayed.is_suppression_seam(),
        _ => false,
    };
    let start = elements
        .iter()
        .position(|element| !skippable(element))
        .unwrap_or(elements.len());
    let end = elements
        .iter()
        .rposition(|element| !skippable(element))
        .map_or(start, |index| index + 1);

    elements.truncate(end);
    if start > 0 {
        elements.drain(..start);
    }
}

fn unwrap_single_cell_paragraph(elements: &mut Vec<Element<'_>>) {
    let [Element::Container(paragraph)] = elements.as_slice() else {
        return;
    };
    if paragraph.ctype() != ContainerType::Paragraph
        || paragraph
            .elements()
            .iter()
            .any(|element| matches!(element, Element::Html { .. }))
    {
        return;
    }

    let Some(Element::Container(paragraph)) = elements.pop() else {
        unreachable!("matched one paragraph container");
    };
    *elements = paragraph.into();
}

fn is_centered_paragraph(element: &Element<'_>) -> bool {
    let Element::Container(container) = element else {
        return false;
    };
    container.ctype() == ContainerType::Paragraph
        && container
            .attributes()
            .get()
            .get("style")
            .is_some_and(|style| style.as_ref() == "text-align: center;")
}

fn unwrap_cell_paragraph_before_centered(elements: &mut Vec<Element<'_>>) {
    if elements.len() < 2 || !is_centered_paragraph(&elements[1]) {
        return;
    }
    let Element::Container(paragraph) = &elements[0] else {
        return;
    };
    if paragraph.ctype() != ContainerType::Paragraph
        || !paragraph.attributes().get().is_empty()
        || paragraph
            .elements()
            .iter()
            .any(|element| matches!(element, Element::Html { .. }))
    {
        return;
    }
    let Element::Container(paragraph) = elements.remove(0) else {
        unreachable!("checked leading paragraph container");
    };
    let mut unwrapped: Vec<Element<'_>> = paragraph.into();
    unwrapped.push(text!("\n"));
    elements.splice(0..0, unwrapped);
}

/// Whether the pre-trim cell body starts with a paragraph ending in a line
/// break that a dissolved (all-empty) explicit list directly follows: the
/// stack kept that paragraph wrapped (body gathers suppress the toplevel
/// dissolved pre-candidate) and the dissolve break sits beside it. A
/// blank-line separation leaves the paragraph ending without the break,
/// which stays wrapped to match live.
fn cell_starts_with_dissolved_pre(elements: &[Element<'_>]) -> bool {
    let Some(Element::Container(paragraph)) = elements.first() else {
        return false;
    };
    if paragraph.ctype() != ContainerType::Paragraph {
        return false;
    }
    let ends_with_break = paragraph
        .elements()
        .iter()
        .rev()
        .find(|element| {
            !matches!(element, Element::Delayed(delayed) if delayed.is_suppression_seam())
        })
        .is_some_and(|element| *element == Element::LineBreak);
    ends_with_break
        && matches!(
            elements.get(1),
            Some(Element::LineBreak) | Some(Element::Text(_))
        )
}

/// Whether the pre-trim cell body starts with the break an all-empty
/// explicit list dissolved to, followed by content (live keeps it in a
/// cell; the cell trims would otherwise drop it).
fn cell_starts_with_dissolved_leading(elements: &[Element<'_>]) -> bool {
    elements.first() == Some(&Element::LineBreak)
        && matches!(elements.get(1), Some(Element::Text(_)))
}

/// Live keeps the text before a dissolved explicit list in an advanced
/// cell bare like the text before a formed list (`x<br>`, or `x<br>y`
/// when content follows). The stack leaves it wrapped, so unwrap the
/// head paragraph and restore the single break the dissolve stands for.
fn unwrap_cell_paragraph_before_dissolved_break(elements: &mut Vec<Element<'_>>) {
    let Some(Element::Container(paragraph)) = elements.first() else {
        return;
    };
    if paragraph.ctype() != ContainerType::Paragraph {
        return;
    }
    let Element::Container(paragraph) = elements.remove(0) else {
        unreachable!("matched paragraph container");
    };
    let contents: Vec<Element<'_>> = paragraph.into();
    let at = contents.len();
    elements.splice(0..0, contents);
    elements.insert(at, Element::LineBreak);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::ParseError;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};
    use std::panic::catch_unwind;

    fn with_parse<R>(
        source: &str,
        check: impl for<'t> FnOnce(Vec<Element<'t>>, Vec<ParseError>) -> R,
    ) -> R {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        check(tree.elements, errors)
    }

    fn element_text(elements: &[Element]) -> String {
        elements
            .iter()
            .filter_map(|element| match element {
                Element::Text(text) => Some(text.as_ref()),
                _ => None,
            })
            .collect()
    }

    fn render(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn table_parse_block_rejects_disallowed_flags() {
        let parse_with_flags = |flag_star, flag_score| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let tokenization = crate::tokenize("[[table]]\n[[/table]]");
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            let _ = parse_block(
                &mut parser,
                "table",
                flag_star,
                flag_score,
                false,
                (&BLOCK_TABLE, "table block"),
                AdvancedTableElement::Table,
            );
        };

        let star = catch_unwind(|| parse_with_flags(true, false));
        assert!(star.is_err());

        let score = catch_unwind(|| parse_with_flags(false, true));
        assert!(score.is_err());
    }

    #[test]
    fn advanced_table_preserves_rows_cells_headers_and_colspan() {
        with_parse(
            r#"[[table class="grid"]]
[[row class="top"]]
[[hcell colspan="2" class="heading"]]
 Heading 
[[/hcell]]
[[/row]]
[[row]]
[[cell class="body"]]Content[[/cell]]
[[/row]]
[[/table]]"#,
            |tree, errors| {
                assert!(errors.is_empty(), "{errors:?}");
                let [Element::Table(table)] = tree.as_slice() else {
                    panic!("expected one advanced table, got {tree:?}");
                };

                assert_eq!(table.table_type, TableType::Advanced);
                assert_eq!(
                    table
                        .attributes
                        .get()
                        .get("class")
                        .map(|value| value.as_ref()),
                    Some("grid")
                );
                assert_eq!(table.rows.len(), 2);

                let header_row = &table.rows[0];
                assert_eq!(
                    header_row
                        .attributes
                        .get()
                        .get("class")
                        .map(|value| value.as_ref()),
                    Some("top")
                );
                let [header_cell] = header_row.cells.as_slice() else {
                    panic!("expected one header cell, got {:?}", header_row.cells);
                };
                assert!(header_cell.header);
                assert_eq!(header_cell.column_span.get(), 2);
                assert_eq!(
                    header_cell
                        .attributes
                        .get()
                        .get("class")
                        .map(|value| value.as_ref()),
                    Some("heading")
                );
                assert_eq!(element_text(&header_cell.elements), "Heading");

                let body_row = &table.rows[1];
                let [body_cell] = body_row.cells.as_slice() else {
                    panic!("expected one body cell, got {:?}", body_row.cells);
                };
                assert!(!body_cell.header);
                assert_eq!(body_cell.column_span.get(), 1);
                assert_eq!(
                    body_cell
                        .attributes
                        .get()
                        .get("class")
                        .map(|value| value.as_ref()),
                    Some("body")
                );
                assert_eq!(element_text(&body_cell.elements), "Content");
            },
        );
    }

    #[test]
    fn wikidot_quoted_simple_table_keeps_adjacent_rows_in_one_table() {
        let source = concat!(
            "> Quote lead\n",
            ">\n",
            "> ||~ H || V ||\n",
            "> || A || //B// ||\n",
            ">\n",
            "> trailing quote\n",
            "\n",
            "Intro [[footnote]]note[[/footnote]] tail.",
        );

        let html = render(source);

        assert_eq!(
            html.matches("<table class=\"wiki-content-table\">").count(),
            1,
            "{html}"
        );
        assert_eq!(html.matches("<tr>").count(), 2, "{html}");
    }

    #[test]
    fn advanced_header_cell_accepts_wikidot_cell_closer() {
        with_parse(
            "[[table]][[row]][[hcell]]Heading[[/cell]][[/row]][[/table]]",
            |tree, errors| {
                assert!(errors.is_empty(), "{errors:?}");
                let [Element::Table(table)] = tree.as_slice() else {
                    panic!("expected one advanced table, got {tree:?}");
                };
                let [row] = table.rows.as_slice() else {
                    panic!("expected one row, got {:?}", table.rows);
                };
                let [cell] = row.cells.as_slice() else {
                    panic!("expected one cell, got {:?}", row.cells);
                };

                assert!(!cell.header);
                assert_eq!(element_text(&cell.elements), "Heading");
            },
        );
    }

    #[test]
    fn advanced_table_rejects_non_row_body() {
        with_parse("[[table]]plain text[[/table]]", |_tree, errors| {
            assert!(
                errors
                    .iter()
                    .any(|error| error.kind() == ParseErrorKind::TableContainsNonRow)
            );
        });
    }

    #[test]
    fn malformed_table_closes_reenter_wikidot_single_link_lexing() {
        assert_eq!(
            render("[[table]] [[cell]] Also no row [[/cell]] [[/table]]"),
            concat!(
                "<p>[[table]] [[cell]] Also no row ",
                "[<a href=\"/cell]]\">[[/table</a>]</p>",
            ),
        );
    }

    #[test]
    fn advanced_table_row_rejects_non_cell_body() {
        with_parse(
            "[[table]][[row]]plain text[[/row]][[/table]]",
            |_tree, errors| {
                assert!(
                    errors
                        .iter()
                        .any(|error| error.kind()
                            == ParseErrorKind::TableRowContainsNonCell)
                );
            },
        );
    }

    #[test]
    fn attributed_empty_table_recovers_at_later_valid_table() {
        let source = concat!(
            "[[table class=\"outer\"]]\n",
            "[[/table]]\n\n",
            "[[table]]\n",
            "[[row bad=1]]\n",
            "[[/row]]\n",
            "[[/table]]\n\n",
            "[[table class=\"inner\"]]",
            "[[row]][[cell]]x[[/cell]][[/row]]",
            "[[/table]]",
        );

        assert_eq!(
            render(source),
            "<table class=\"outer\">\n<tr>\n<td>x</td>\n</tr>\n</table>",
        );
    }

    #[test]
    fn bare_attributed_empty_table_recovers_without_rendering_bare_attribute() {
        let source = concat!(
            "[[table bad=1]]\n",
            "[[/table]]\n\n",
            "[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]",
        );

        assert_eq!(render(source), "<table>\n<tr>\n<td>x</td>\n</tr>\n</table>",);
    }

    #[test]
    fn attributed_empty_table_without_later_rows_remains_literal() {
        assert_eq!(
            render("[[table bad=1]]\n[[/table]]"),
            "<p>[[table bad=1]]<br />\n[[/table]]</p>",
        );
    }

    #[test]
    fn unadorned_empty_table_does_not_consume_later_valid_table() {
        let source = concat!(
            "[[table]]\n",
            "[[/table]]\n\n",
            "[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]",
        );

        assert_eq!(
            render(source),
            concat!(
                "<p>[[table]]<br />\n[[/table]]</p>",
                "<table>\n<tr>\n<td>x</td>\n</tr>\n</table>",
            ),
        );
    }

    #[test]
    fn wikidot_nested_table_wraps_blank_line_text_in_paragraph() {
        let source = concat!(
            "[[table]][[row]][[cell]]\n\n",
            "1\n\n",
            "[[table]][[row]][[cell]]2[[/cell]][[/row]][[/table]]",
            "[[/cell]][[/row]][[/table]]",
        );

        assert_eq!(
            render(source),
            concat!(
                "<table>\n<tr>\n<td><p>1</p>",
                "<table>\n<tr>\n<td>2</td>\n</tr>\n</table>",
                "</td>\n</tr>\n</table>",
            ),
        );
    }

    #[test]
    fn parse_cell_strips_whitespace_and_defaults_colspan() {
        let mut attributes = AttributeMap::new();
        assert!(attributes.insert("class", cow!("plain")));
        let elements = vec![
            Element::Text(cow!(" ")),
            Element::Text(cow!("Cell")),
            Element::Text(cow!(" ")),
        ];
        let success = parse_cell(
            elements,
            attributes,
            Vec::new(),
            CellParseConfig {
                header: false,
                wikidot_paragraphs: false,
                preserve_single_paragraph: false,
                legacy: true,
                cell_body_source: None,
                nested_stray_outer_closer: None,
            },
            Vec::new(),
        )
        .unwrap();
        let Elements::Single(Element::Partial(PartialElement::TableCell(cell))) =
            success.item
        else {
            panic!("expected one table cell, got {:?}", success.item);
        };

        assert!(!cell.header);
        assert_eq!(cell.column_span.get(), 1);
        assert_eq!(
            cell.attributes
                .get()
                .get("class")
                .map(|value| value.as_ref()),
            Some("plain")
        );
        assert_eq!(element_text(&cell.elements), "Cell");
    }

    #[test]
    fn iftags_wrapping_table_cells_and_rows_keeps_table_intact() {
        use crate::render::Render;
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[table]][[row]]\n[[iftags -foo]]\n[[cell]]hi[[/cell]]\n[[/iftags]]\n[[/row]][[/table]]",
            "[[table]][[row]][[cell]]ok[[/cell]]\n[[iftags +foo]]\n[[cell]]no[[/cell]]\n[[/iftags]]\n[[/row]][[/table]]",
            "[[table]]\n[[iftags -foo]]\n[[row]][[cell]]hi[[/cell]][[/row]]\n[[/iftags]]\n[[/table]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body;
            assert!(errors.is_empty(), "{source:?}: {errors:#?}");
            assert!(html.contains("<table>"), "{source:?}: {html}");
        }
    }

    // Live-verified standalone capture (REFCORR260 / #710): live Wikidot rejects
    // quoted `[[table]]` whose closers drop below the opener's blockquote depth.
    #[test]
    fn wikidot_nested_failed_table_stray_tail_fosters_before_outer_table() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        };

        let basic = render(
            "[[table]][[row]][[cell]]\n[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]\n[[/cell]][[/row]][[/table]]",
        );
        assert_eq!(
            basic,
            "stray[[/table]]<br />\n[[/cell]][[/row]]\n<table>\n<tr>\n<td>[[table]][[row]][[cell]]inner</td>\n</tr>\n</table>"
        );

        let hcell = render(
            "[[table class=\"outer\"]][[row]][[hcell]]\n[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]\n[[/hcell]][[/row]][[/table]]",
        );
        assert_eq!(
            hcell,
            "stray[[/table]]<br />\n[[/hcell]][[/row]]\n<table class=\"outer\">\n<tr>\n<td>[[table]][[row]][[cell]]inner</td>\n</tr>\n</table>"
        );
    }

    #[test]
    fn wikidot_nested_failed_table_intervening_stray_containers_and_depth() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        };

        // rc267-01: intervening stray text between [[/table]] and [[/cell]][[/row]]
        assert_eq!(
            render(
                "[[table]][[row]][[cell]]\n[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray1[[/table]]\nstray2\n[[/cell]][[/row]][[/table]]",
            ),
            "stray1[[/table]]<br />\nstray2<br />\n[[/cell]][[/row]]\n<table>\n<tr>\n<td>[[table]][[row]][[cell]]inner</td>\n</tr>\n</table>"
        );

        // rc267-02: rejected scored outer [[table_]] followed by inner [[table]] + outer closers
        assert_eq!(
            render(
                "[[table_]][[row_]][[cell_]]\n[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]\n[[/cell]][[/row]][[/table]]",
            ),
            "<p>[[table_]][[row_]][[cell_]]</p>\nstray[[/table]]<br />\n[[/cell]][[/row]]\n<table>\n<tr>\n<td>inner</td>\n</tr>\n</table>"
        );

        // rc267-03: intervening [[span_]]...[[/span]] around nested failed table
        assert_eq!(
            render(
                "[[table]][[row]][[cell]]\n[[span_]]\n[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]\n[[/span]]\n[[/cell]][[/row]][[/table]]",
            ),
            "stray[[/table]][[/cell]][[/row]]\n<table>\n<tr>\n<td><span>[[table]][[row]][[cell]]inner</span></td>\n</tr>\n</table>"
        );

        // rc267-04: intervening [[div_]]...[[/div]] around nested failed table
        assert_eq!(
            render(
                "[[table]][[row]][[cell]]\n[[div_]]\n[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]\n[[/div]]\n[[/cell]][[/row]][[/table]]",
            ),
            "stray[[/table]]<br />\n[[/cell]][[/row]]\n<table>\n<tr>\n<td><div>[[table]][[row]][[cell]]inner</div></td>\n</tr>\n</table>"
        );

        // rc267-05: 3-level nested table splits stray[[/table]] before inner <table> and [[/cell]][[/row]] after
        assert_eq!(
            render(
                "[[table]][[row]][[cell]]\n[[table]][[row]][[cell]]\n[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]\n[[/cell]][[/row]][[/table]]\n[[/cell]][[/row]][[/table]]",
            ),
            "<table>\n<tr>\n<td>stray[[/table]]\n<table>\n<tr>\n<td>[[table]][[row]][[cell]]inner</td>\n</tr>\n</table>\n[[/cell]][[/row]]</td>\n</tr>\n</table>"
        );
    }

    #[test]
    fn wikidot_nested_failed_table_with_extra_outer_closers_refcorr269() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        };

        // rc269-01: rejected [[table_]] prefix + inner [[table]]...stray[[/table]] + two outer closers
        assert_eq!(
            render(
                "[[table]][[row]][[cell]]\n[[table_]][[row_]][[cell_]]\n[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]\n[[/cell]][[/row]][[/table]]\n[[/cell]][[/row]][[/table]]",
            ),
            "<table>\n<tr>\n<td><p>[[table_]][[row_]][[cell_]]</p>\nstray[[/table]]\n<table>\n<tr>\n<td>inner</td>\n</tr>\n</table>\n[[/cell]][[/row]]</td>\n</tr>\n</table>"
        );

        // rc269-03: hcell variant
        assert_eq!(
            render(
                "[[table]][[row]][[hcell]]\n[[table_]][[row_]][[hcell_]]\n[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]\n[[/hcell]][[/row]][[/table]]\n[[/hcell]][[/row]][[/table]]",
            ),
            "<table>\n<tr>\n<th><p>[[table_]][[row_]][[hcell_]]</p>\nstray[[/table]]\n<table>\n<tr>\n<td>inner</td>\n</tr>\n</table>\n[[/hcell]][[/row]]</th>\n</tr>\n</table>"
        );

        // rc269-04: plain paragraphs before inner [[table]] without [[table_]] prefix
        assert_eq!(
            render(
                "[[table]][[row]][[cell]]\nbefore\n\nafter\n[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]\n[[/cell]][[/row]][[/table]]\n[[/cell]][[/row]][[/table]]",
            ),
            "<table>\n<tr>\n<td><p>before</p><p>after</p>\nstray[[/table]]\n<table>\n<tr>\n<td>inner</td>\n</tr>\n</table>\n[[/cell]][[/row]]</td>\n</tr>\n</table>"
        );

        // rc269-05: outer table has a second row after the inner recovery
        assert_eq!(
            render(
                "[[table]][[row]][[cell]]\n[[table_]][[row_]][[cell_]]\n[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]\n[[/cell]][[/row]][[/table]]\n[[/cell]][[/row]][[row]][[cell]]row2[[/cell]][[/row]][[/table]]",
            ),
            "<table>\n<tr>\n<td><p>[[table_]][[row_]][[cell_]]</p>\nstray[[/table]]\n<table>\n<tr>\n<td>inner</td>\n</tr>\n</table>\n[[/cell]][[/row]]</td>\n</tr>\n<tr>\n<td>row2</td>\n</tr>\n</table>"
        );

        // rc269-06: trailing text after inner [[table]] relocates [[/cell]][[/row]] to cell end
        assert_eq!(
            render(
                "[[table]][[row]][[cell]]\n[[table_]][[row_]][[cell_]]\n[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]\n[[/cell]][[/row]][[/table]]\n\nafter\n[[/cell]][[/row]][[/table]]",
            ),
            "<table>\n<tr>\n<td><p>[[table_]][[row_]][[cell_]]</p>\nstray[[/table]]\n<table>\n<tr>\n<td>inner</td>\n</tr>\n</table>\nafter<br />\n[[/cell]][[/row]]</td>\n</tr>\n</table>"
        );
    }

    #[test]
    fn wikidot_quoted_explicit_table_with_unprefixed_or_shallower_close_stays_literal() {
        let source = "> [[table]]\n> [[row]]\n> [[cell]]A[[/cell]]\n[[/row]]\n[[/table]]";
        assert_eq!(
            render(source),
            concat!(
                "<blockquote><p>[[table]]<br />\n[[row]]<br />\n[[cell]]A[[/cell]]</p></blockquote>",
                "<p>[[/row]]<br />\n[[/table]]</p>",
            ),
        );

        let nested_shallower = ">> [[table]]\n>> [[row]]\n>> [[cell]]deep[[/cell]]\n> [[/row]]\n> [[/table]]";
        assert_eq!(
            render(nested_shallower),
            concat!(
                "<blockquote><blockquote><p>[[table]]<br />\n[[row]]<br />\n[[cell]]deep[[/cell]]</p></blockquote>",
                "<p>[[/row]]<br />\n[[/table]]</p></blockquote>",
            ),
        );

        // Prefixed closer control stays clean.
        let prefixed = concat!(
            "> [[table]]\n",
            "> [[row]]\n",
            "> [[cell]]A[[/cell]]\n",
            "> [[cell]]B[[/cell]]\n",
            "> [[/row]]\n",
            "> [[/table]]",
        );
        assert_eq!(
            render(prefixed),
            "<blockquote><table>\n<tr>\n<td>A</td>\n<td>B</td>\n</tr>\n</table></blockquote>",
        );
    }

    // Live-pinned against P2:
    // https://sandbox-for-codex.wikidot.com/p-wave-p2-crossnest-20261208-135222-0c0b95ab
    // rev 0 (revision_id=1548881466), case p30_nested_tadv_with_bq_and_list_in_cell (#2498)
    #[test]
    fn wikidot_nested_explicit_table_after_blockquote_in_cell_promotes_cell_and_ejects_list()
     {
        let source = concat!(
            "[[table]]\n",
            "[[row]]\n",
            "[[cell]]\n",
            "> q\n",
            "[[table]]\n",
            "[[row]]\n",
            "[[cell]]inner[[/cell]]\n",
            "[[/row]]\n",
            "[[/table]]\n",
            "* li1\n",
            "[[/cell]]\n",
            "[[/row]]\n",
            "[[/table]]",
        );
        assert_eq!(
            render(source),
            concat!(
                "<table>\n<tr>\n",
                "<td><blockquote><p>q</p></blockquote>\n[[table]]<br />\n[[row]]</td>\n",
                "<td>\n<p>inner</p>\n</td>\n",
                "</tr>\n</table>",
                "<ul>\n<li>li1</li>\n</ul>",
            ),
        );
    }

    #[test]
    fn wikidot_row_closer_inside_cell_leaves_table_literal() {
        // Live Wikidot (refcorr176 #387): when an outer [[/row]] closes the row
        // after [[/cell]]/[[/hcell]], an inner [[/row]] stays literal inside the cell.
        let cell = "[[table]][[row]][[cell]]a[[/row]]b[[/cell]][[/row]][[/table]]";
        assert_eq!(
            render(cell),
            "<table>\n<tr>\n<td>a[[/row]]b</td>\n</tr>\n</table>",
        );

        let hcell = "[[table]][[row]][[hcell]]a[[/row]]b[[/hcell]][[/row]][[/table]]";
        assert_eq!(
            render(hcell),
            "<table>\n<tr>\n<th>a[[/row]]b</th>\n</tr>\n</table>",
        );

        let upper = "[[table]][[row]][[cell]]a[[/ROW]]b[[/cell]][[/row]][[/table]]";
        assert_eq!(
            render(upper),
            "<table>\n<tr>\n<td>a[[/ROW]]b</td>\n</tr>\n</table>",
        );

        // Without an outer [[/row]] after [[/cell]], the table remains literal.
        let unclosed_row = "[[table]][[row]][[cell]]a[[/row]]b[[/cell]][[/table]]";
        assert_eq!(render(unclosed_row), format!("<p>{unclosed_row}</p>"));

        let raw_shielded =
            "[[table]][[row]][[cell]]@@[[/row]]@@[[/cell]][[/row]][[/table]]";
        assert_eq!(
            render(raw_shielded),
            "<table>\n<tr>\n<td><span style=\"white-space: pre-wrap;\">[[/row]]</span></td>\n</tr>\n</table>",
        );
    }

    #[test]
    fn wikidot_single_line_explicit_table_in_native_list_renders_table() {
        assert_eq!(
            render("* [[table]][[row]][[cell]]a[[/cell]][[/row]][[/table]]"),
            "<ul>\n<li><table>\n<tr>\n<td>a</td>\n</tr>\n</table></li>\n</ul>",
        );
        assert_eq!(
            render("# [[table]][[row]][[cell]]a[[/cell]][[/row]][[/table]]"),
            "<ol>\n<li><table>\n<tr>\n<td>a</td>\n</tr>\n</table></li>\n</ol>",
        );
        assert_eq!(
            render("* [[table]][[row]][[hcell]]a[[/hcell]][[/row]][[/table]]"),
            "<ul>\n<li><table>\n<tr>\n<th>a</th>\n</tr>\n</table></li>\n</ul>",
        );
        // Multi-line explicit tables starting on a native list-item line stay literal.
        assert_eq!(
            render("* [[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]"),
            "<ul>\n<li>[[table]]</li>\n</ul><p>[[row]][[cell]]a[[/cell]][[/row]]<br />\n[[/table]]</p>",
        );
        assert_eq!(
            render("* [[table]][[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]"),
            "<ul>\n<li>[[table]][[row]][[cell]]a[[/cell]][[/row]]</li>\n</ul><p>[[/table]]</p>",
        );
    }

    #[test]
    fn wikidot_explicit_table_terminal_doubled_quote_in_head_parses_attribute() {
        assert_eq!(
            render(
                "[[table style=\"color:red;\"\"]][[row]][[cell]]a[[/cell]][[/row]][[/table]]",
            ),
            "<table style=\"color:red;&quot;\">\n<tr>\n<td>a</td>\n</tr>\n</table>",
        );
        assert_eq!(
            render(
                "[[table style=\"color:red;\"\" class=\"foo\"]][[row]][[cell]]a[[/cell]][[/row]][[/table]]",
            ),
            "<table class=\"foo\" style=\"color:red;&quot;\">\n<tr>\n<td>a</td>\n</tr>\n</table>",
        );
        assert_eq!(
            render("[[table class=\"\"\"]][[row]][[cell]]a[[/cell]][[/row]][[/table]]"),
            "<table class=\"&quot;\">\n<tr>\n<td>a</td>\n</tr>\n</table>",
        );
        assert_eq!(
            render(
                "[[table data-x=\"a]]b\"\"]][[row]][[cell]]a[[/cell]][[/row]][[/table]]",
            ),
            "<table data-x=\"a]]b&quot;\">\n<tr>\n<td>a</td>\n</tr>\n</table>",
        );
        // Preserves quoted `]]` when quotes are balanced.
        assert_eq!(
            render(
                "[[table data-x=\"a]]b\"]][[row]][[cell]]a[[/cell]][[/row]][[/table]]",
            ),
            "<table data-x=\"a]]b\">\n<tr>\n<td>a</td>\n</tr>\n</table>",
        );
        // Interior `""` before `]]` ends the head early like PHP `(?:"[^"]*""|"[^"]*"|[^\]])*`.
        let interior =
            "[[table data-x=\"a\"\"]]b\"]][[row]][[cell]]a[[/cell]][[/row]][[/table]]";
        assert_eq!(
            render(interior),
            "<p>[[table data-x=&quot;a&quot;&quot;]]b&quot;]][[row]][[cell]]a[[/cell]][[/row]][[/table]]</p>",
        );
    }

    #[test]
    fn wikidot_inline_explicit_table_with_native_list_or_heading_parses_table() {
        assert_eq!(
            render("[[table]][[row]][[cell]]* a\n* b[[/cell]][[/row]][[/table]]"),
            "<table>\n<tr>\n<td><p>* a</p><ul>\n<li>b</li>\n</ul></td>\n</tr>\n</table>",
        );
        assert_eq!(
            render("[[table]][[row]][[cell]]# a\n# b[[/cell]][[/row]][[/table]]"),
            "<table>\n<tr>\n<td><p># a</p><ol>\n<li>b</li>\n</ol></td>\n</tr>\n</table>",
        );
        assert_eq!(
            render("[[table]][[row]][[cell]]a\n+ b[[/cell]][[/row]][[/table]]"),
            "<table>\n<tr>\n<td><p>a</p><h1 id=\"toc0\"><span>b</span></h1></td>\n</tr>\n</table>",
        );
        assert_eq!(
            render("[[table]][[row]][[hcell]]* a\n* b[[/hcell]][[/row]][[/table]]"),
            "<table>\n<tr>\n<th><p>* a</p><ul>\n<li>b</li>\n</ul></th>\n</tr>\n</table>",
        );
        assert_eq!(
            render("[[table]][[row]][[hcell]]# a\n# b[[/hcell]][[/row]][[/table]]"),
            "<table>\n<tr>\n<th><p># a</p><ol>\n<li>b</li>\n</ol></th>\n</tr>\n</table>",
        );
        assert_eq!(
            render("[[table]][[row]][[hcell]]a\n+ b[[/hcell]][[/row]][[/table]]"),
            "<table>\n<tr>\n<th><p>a</p><h1 id=\"toc0\"><span>b</span></h1></th>\n</tr>\n</table>",
        );
        // Control: standalone list-item table closer on a later line still stays literal.
        let separate_list_close =
            "[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n* [[/table]]";
        assert!(!render(separate_list_close).contains("<table>"));
    }

    #[test]
    fn wikidot_explicit_table_cell_ending_with_native_table_row_breaks_outer_table() {
        assert_eq!(
            render(
                "[[table]]\n[[row]]\n[[cell]]a\n|| b ||[[/cell]]\n[[/row]]\n[[/table]]"
            ),
            concat!(
                "[[table]]<br />\n",
                "[[row]]<br />\n",
                "[[cell]]a<br />\n",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>b</td>\n</tr>\n</table>",
                "<p>[[/row]]<br />\n[[/table]]</p>",
            ),
        );
        assert_eq!(
            render(
                "[[table]]\n[[row]]\n[[hcell]]a\n|| b ||[[/hcell]]\n[[/row]]\n[[/table]]"
            ),
            concat!(
                "[[table]]<br />\n",
                "[[row]]<br />\n",
                "[[hcell]]a<br />\n",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>b</td>\n</tr>\n</table>",
                "<p>[[/row]]<br />\n[[/table]]</p>",
            ),
        );
        assert_eq!(
            render("[[table]][[row]][[cell]]a\n|| b ||[[/cell]][[/row]][[/table]]"),
            concat!(
                "[[table]][[row]][[cell]]a<br />\n",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>b</td>\n</tr>\n</table>",
            ),
        );
    }

    #[test]
    fn wikidot_explicit_table_inner_multiline_blockquote_breaks_table() {
        assert_eq!(
            render(
                "[[table]]\n[[row]]\n[[cell]]> q1\n> q2[[/cell]]\n[[/row]]\n[[/table]]"
            ),
            concat!(
                "<p>[[table]]<br />\n[[row]]<br />\n[[cell]]&gt; q1</p>",
                "<blockquote><p>q2[[/cell]]</p></blockquote>",
                "<p>[[/row]]<br />\n[[/table]]</p>",
            ),
        );
        assert_eq!(
            render("[[table]]\n[[row]]\n[[cell]]a\n> b[[/cell]]\n[[/row]]\n[[/table]]"),
            concat!(
                "<p>[[table]]<br />\n[[row]]<br />\n[[cell]]a</p>",
                "<blockquote><p>b[[/cell]]</p></blockquote>",
                "<p>[[/row]]<br />\n[[/table]]</p>",
            ),
        );
        assert_eq!(
            render(
                "[[table]]\n[[row]]\n[[hcell]]> q1\n> q2[[/hcell]]\n[[/row]]\n[[/table]]"
            ),
            concat!(
                "<p>[[table]]<br />\n[[row]]<br />\n[[hcell]]&gt; q1</p>",
                "<blockquote><p>q2[[/hcell]]</p></blockquote>",
                "<p>[[/row]]<br />\n[[/table]]</p>",
            ),
        );
    }

    #[test]
    fn wikidot_explicit_table_strips_legacy_and_global_html_attributes() {
        let legacy_attrs = concat!(
            "[[table id=\"t1\" class=\"c1\" style=\"color:red\" dir=\"ltr\" lang=\"en\" ",
            "role=\"grid\" tabindex=\"0\" type=\"t\" border=\"1\" bgcolor=\"#eee\" ",
            "width=\"100%\" height=\"50\" name=\"n1\" data-a=\"1\"]]\n",
            "[[row id=\"r1\" class=\"c2\" style=\"color:blue\" dir=\"rtl\" lang=\"ja\" ",
            "role=\"row\" tabindex=\"1\" bgcolor=\"#ddd\" width=\"90%\" height=\"20\" data-b=\"2\"]]\n",
            "[[hcell id=\"h1\" class=\"c3\" style=\"color:green\" dir=\"ltr\" lang=\"en\" ",
            "role=\"columnheader\" tabindex=\"2\" colspan=\"2\" rowspan=\"2\" width=\"50%\" ",
            "height=\"30\" bgcolor=\"#ccc\" span=\"2\" data-c=\"3\"]]H[[/hcell]]\n",
            "[[cell id=\"d1\" class=\"c4\" style=\"color:black\" dir=\"rtl\" lang=\"fr\" ",
            "role=\"cell\" tabindex=\"3\" colspan=\"2\" rowspan=\"2\" alt=\"a\" ",
            "href=\"http://x\" src=\"http://y\" value=\"v\" data-d=\"4\"]]C[[/cell]]\n",
            "[[/row]]\n",
            "[[/table]]",
        );
        assert_eq!(
            render(legacy_attrs),
            concat!(
                "<table id=\"u-t1\" class=\"c1\" style=\"color:red\" role=\"grid\" type=\"t\" data-a=\"1\">\n",
                "<tr id=\"u-r1\" class=\"c2\" style=\"color:blue\" role=\"row\" data-b=\"2\">\n",
                "<th id=\"u-h1\" class=\"c3\" style=\"color:green\" role=\"columnheader\" data-c=\"3\" colspan=\"2\" rowspan=\"2\">H</th>\n",
                "<td id=\"u-d1\" class=\"c4\" style=\"color:black\" role=\"cell\" data-d=\"4\" colspan=\"2\" rowspan=\"2\">C</td>\n",
                "</tr>\n",
                "</table>",
            ),
        );

        let cellpadding = concat!(
            "[[table border=\"1\" bgcolor=\"#eee\" width=\"100%\" height=\"30\" ",
            "cellpadding=\"5\" cellspacing=\"2\" summary=\"s\" title=\"t\" hidden=\"hidden\" ",
            "style=\"color:red\"]]\n",
            "[[row valign=\"top\" align=\"center\"]]\n",
            "[[hcell scope=\"col\" headers=\"h1\" colspan=\"2\" rowspan=\"2\"]]H[[/hcell]]\n",
            "[[/row]]\n",
            "[[/table]]",
        );
        assert_eq!(
            render(cellpadding),
            "<table style=\"color:red\">\n<tr>\n<th colspan=\"2\" rowspan=\"2\">H</th>\n</tr>\n</table>",
        );

        let ctrl = concat!(
            "[[table id=\"t\" class=\"c\" style=\"color:red\" role=\"grid\" type=\"x\" ",
            "data-k=\"v\" colspan=\"2\" rowspan=\"2\"]]\n",
            "[[row colspan=\"2\" rowspan=\"2\"]]\n",
            "[[cell colspan=\"2\" rowspan=\"3\"]]A[[/cell]]\n",
            "[[/row]]\n",
            "[[/table]]",
        );
        assert_eq!(
            render(ctrl),
            concat!(
                "<table id=\"u-t\" class=\"c\" style=\"color:red\" role=\"grid\" type=\"x\" data-k=\"v\">\n",
                "<tr>\n",
                "<td colspan=\"2\" rowspan=\"3\">A</td>\n",
                "</tr>\n",
                "</table>",
            ),
        );
    }

    #[test]
    fn wikidot_explicit_table_fosters_inter_cell_content_and_rejects_lead_or_trail() {
        assert_eq!(
            render(
                "[[table]]\n[[row]][[cell]]c1[[/cell]] inter-cell [[cell]]c2[[/cell]][[/row]]\n[[/table]]"
            ),
            "inter-cell\n<table>\n<tr>\n<td>c1</td>\n<td>c2</td>\n</tr>\n</table>",
        );
        assert_eq!(
            render(
                "[[table]]\n[[row]][[cell]]a[[/cell]]mid-cell[[cell]]b[[/cell]][[/row]]\n[[/table]]"
            ),
            "mid-cell\n<table>\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
        );
        assert_eq!(
            render(
                "[[table]]\n[[row]][[cell]]a[[/cell]]**bold**[[cell]]b[[/cell]][[/row]]\n[[/table]]"
            ),
            "<strong>bold</strong><table>\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
        );
        assert_eq!(
            render("[[table]]\n[[row]]lead-cell[[cell]]a[[/cell]][[/row]]\n[[/table]]"),
            "<p>[[table]]<br />\n[[row]]lead-cell[[cell]]a[[/cell]][[/row]]<br />\n[[/table]]</p>",
        );
        assert_eq!(
            render("[[table]]\n[[row]][[cell]]a[[/cell]]trail-cell[[/row]]\n[[/table]]"),
            "<p>[[table]]<br />\n[[row]][[cell]]a[[/cell]]trail-cell[[/row]]<br />\n[[/table]]</p>",
        );
    }

    #[test]
    fn wikidot_explicit_table_recovers_invalid_leading_row_and_hoists_attributes() {
        // i271-min-05-scored-cell
        assert_eq!(
            render(concat!(
                "[[table style=\"width:100%\"]]\n",
                "[[row]]\n",
                "[[cell_ class=\"r1\"]]x[[/cell]]\n",
                "[[/row]]\n",
                "[[row]]\n",
                "[[cell]]y[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            )),
            "<table style=\"width:100%\">\n<tr>\n<td>y</td>\n</tr>\n</table>",
        );

        // i271-w44-s6-19-hoist-class
        assert_eq!(
            render(concat!(
                "[[table style=\"width:100%\"]]\n",
                "[[row]]\n",
                "[[cell_ rowspan=\"1\" class=\"r1\"]]x[[/cell]]\n",
                "[[/row]]\n",
                "[[row]]\n",
                "[[cell]]y[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            )),
            "<table class=\"r1\" style=\"width:100%\">\n<tr>\n<td>y</td>\n</tr>\n</table>",
        );

        // i271-var-two-invalid-leading-rows
        assert_eq!(
            render(concat!(
                "[[table style=\"width:100%\"]]\n",
                "[[row]]\n",
                "[[cell_ class=\"r1\"]]x[[/cell]]\n",
                "[[/row]]\n",
                "[[row]]\n",
                "[[cell_ id=\"r2\" class=\"r2\"]]z[[/cell]]\n",
                "[[/row]]\n",
                "[[row]]\n",
                "[[cell]]y[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            )),
            "<table class=\"r2\" style=\"width:100%\">\n<tr>\n<td>y</td>\n</tr>\n</table>",
        );

        // i271-var-space-only-table-head
        assert_eq!(
            render(concat!(
                "[[table ]]\n",
                "[[row]]\n",
                "[[cell_ rowspan=\"1\" class=\"r1\"]]x[[/cell]]\n",
                "[[/row]]\n",
                "[[row]]\n",
                "[[cell]]y[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            )),
            "<table class=\"r1\">\n<tr>\n<td>y</td>\n</tr>\n</table>",
        );

        // i271-var-valid-then-invalid-then-valid
        // Superseded by REFCORR251 (#673): interior invalid row stays in foster gap.
        assert_eq!(
            render(concat!(
                "[[table style=\"width:100%\"]]\n",
                "[[row]]\n",
                "[[cell]]a[[/cell]]\n",
                "[[/row]]\n",
                "[[row]]\n",
                "[[cell_ class=\"r2\"]]x[[/cell]]\n",
                "[[/row]]\n",
                "[[row]]\n",
                "[[cell]]y[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            )),
            "[[row]]<br />\n[[cell_ class=&quot;r2&quot;]]x[[/cell]]<br />\n[[/row]]\n<table style=\"width:100%\">\n<tr>\n<td>a</td>\n</tr>\n<tr>\n<td>y</td>\n</tr>\n</table>",
        );

        // i271-var-leading-junk-in-first-row
        assert_eq!(
            render(concat!(
                "[[table style=\"width:100%\"]]\n",
                "[[row]]\n",
                "stray\n",
                "[[cell]]x[[/cell]]\n",
                "[[/row]]\n",
                "[[row]]\n",
                "[[cell]]y[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            )),
            "<table style=\"width:100%\">\n<tr>\n<td>y</td>\n</tr>\n</table>",
        );

        // ctrl-attributeless-table-stays-literal
        assert_eq!(
            render(concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell_ class=\"r1\"]]x[[/cell]]\n",
                "[[/row]]\n",
                "[[row]]\n",
                "[[cell]]y[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            )),
            concat!(
                "<p>[[table]]<br />\n",
                "[[row]]<br />\n",
                "[[cell_ class=&quot;r1&quot;]]x[[/cell]]<br />\n",
                "[[/row]]<br />\n",
                "[[row]]<br />\n",
                "[[cell]]y[[/cell]]<br />\n",
                "[[/row]]<br />\n",
                "[[/table]]</p>",
            ),
        );

        // ctrl-only-invalid-row-stays-literal
        assert_eq!(
            render(concat!(
                "[[table style=\"width:100%\"]]\n",
                "[[row]]\n",
                "[[cell_ class=\"r1\"]]x[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            )),
            concat!(
                "<p>[[table style=&quot;width:100%&quot;]]<br />\n",
                "[[row]]<br />\n",
                "[[cell_ class=&quot;r1&quot;]]x[[/cell]]<br />\n",
                "[[/row]]<br />\n",
                "[[/table]]</p>",
            ),
        );

        // i320-w52-s2-ctrl-03-attributed-table-trailing-row-scored-cell
        assert_eq!(
            render(concat!(
                "[[table style=\"width:100%\"]]\n",
                "[[row]]\n",
                "[[cell]]y[[/cell]]\n",
                "[[/row]]\n",
                "[[row]]\n",
                "[[cell_ class=\"r1\"]]x[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            )),
            concat!(
                "[[row]]<br />\n",
                "[[cell_ class=&quot;r1&quot;]]x[[/cell]]<br />\n",
                "[[/row]]\n",
                "<table style=\"width:100%\">\n",
                "<tr>\n",
                "<td>y</td>\n",
                "</tr>\n",
                "</table>",
            ),
        );

        // ctrl-valid-two-row-table
        assert_eq!(
            render(concat!(
                "[[table style=\"width:100%\"]]\n",
                "[[row]]\n",
                "[[cell class=\"r1\"]]x[[/cell]]\n",
                "[[/row]]\n",
                "[[row]]\n",
                "[[cell]]y[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            )),
            "<table style=\"width:100%\">\n<tr>\n<td class=\"r1\">x</td>\n</tr>\n<tr>\n<td>y</td>\n</tr>\n</table>",
        );
    }

    #[test]
    fn wikidot_explicit_table_fosters_trailing_scored_row() {
        // i289-live-witness-trailing-scored-row
        assert_eq!(
            render(concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]a[[/cell]]\n",
                "[[hcell]]b[[/hcell]]\n",
                "[[/row]]\n",
                "[[row_]]\n",
                "[[cell]]c[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            )),
            concat!(
                "[[row_]]<br />\n",
                "[[cell]]c[[/cell]]<br />\n",
                "[[/row]]\n",
                "<table>\n",
                "<tr>\n",
                "<td>a</td>\n",
                "<th>b</th>\n",
                "</tr>\n",
                "</table>",
            ),
        );

        // i289-trailing-scored-row-with-attrs
        assert_eq!(
            render(concat!(
                "[[table class=\"t1\"]]\n",
                "[[row]]\n",
                "[[cell]]a[[/cell]]\n",
                "[[/row]]\n",
                "[[row_ class=\"bad\"]]\n",
                "[[cell]]c[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            )),
            concat!(
                "[[row_ class=&quot;bad&quot;]]<br />\n",
                "[[cell]]c[[/cell]]<br />\n",
                "[[/row]]\n",
                "<table class=\"t1\">\n",
                "<tr>\n",
                "<td>a</td>\n",
                "</tr>\n",
                "</table>",
            ),
        );

        // i289-two-trailing-scored-rows
        assert_eq!(
            render(concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]a[[/cell]]\n",
                "[[/row]]\n",
                "[[row_]]\n",
                "[[cell]]c[[/cell]]\n",
                "[[/row]]\n",
                "[[row_]]\n",
                "[[cell]]d[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            )),
            concat!(
                "[[row_]]<br />\n",
                "[[cell]]c[[/cell]]<br />\n",
                "[[/row]]<br />\n",
                "[[row_]]<br />\n",
                "[[cell]]d[[/cell]]<br />\n",
                "[[/row]]\n",
                "<table>\n",
                "<tr>\n",
                "<td>a</td>\n",
                "</tr>\n",
                "</table>",
            ),
        );

        // ctrl-i289-only-scored-row-stays-literal
        assert_eq!(
            render(concat!(
                "[[table]]\n",
                "[[row_]]\n",
                "[[cell]]c[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            )),
            concat!(
                "<p>[[table]]<br />\n",
                "[[row_]]<br />\n",
                "[[cell]]c[[/cell]]<br />\n",
                "[[/row]]<br />\n",
                "[[/table]]</p>",
            ),
        );

        // ctrl-i289-trailing-plain-text-stays-literal
        assert_eq!(
            render(concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]a[[/cell]]\n",
                "[[/row]]\n",
                "tail\n",
                "[[/table]]",
            )),
            concat!(
                "<p>[[table]]<br />\n",
                "[[row]]<br />\n",
                "[[cell]]a[[/cell]]<br />\n",
                "[[/row]]<br />\n",
                "tail<br />\n",
                "[[/table]]</p>",
            ),
        );

        // i320-w52-s2-ctrl-01-trailing-row-scored-cell
        assert_eq!(
            render(concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]a[[/cell]]\n",
                "[[/row]]\n",
                "[[row]]\n",
                "[[cell_]]c[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            )),
            concat!(
                "[[row]]<br />\n",
                "[[cell_]]c[[/cell]]<br />\n",
                "[[/row]]\n",
                "<table>\n",
                "<tr>\n",
                "<td>a</td>\n",
                "</tr>\n",
                "</table>",
            ),
        );
    }

    #[test]
    fn wikidot_explicit_table_merges_cross_row_unclosed_cell() {
        // i290-live-witness-cross-row-hcell-pairing
        assert_eq!(
            render(concat!(
                "[[table]]\n",
                "[[row]][[cell]]z[[/row]]\n",
                "[[row]]\n",
                "[[hcell_]]eps[[/hcell]]\n",
                "[[hcell]]theta[[/hcell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            )),
            concat!(
                "<table>\n",
                "<tr>\n",
                "<th>z[[/row]]<br />\n",
                "[[row]]<br />\n",
                "[[hcell_]]eps</th>\n",
                "<th>theta</th>\n",
                "</tr>\n",
                "</table>",
            ),
        );

        // i290-cross-row-cell-closer-td
        assert_eq!(
            render(concat!(
                "[[table]]\n",
                "[[row]][[cell]]z[[/row]]\n",
                "[[row]]\n",
                "[[cell_]]eps[[/cell]]\n",
                "[[cell]]theta[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            )),
            concat!(
                "<table>\n",
                "<tr>\n",
                "<td>z[[/row]]<br />\n",
                "[[row]]<br />\n",
                "[[cell_]]eps</td>\n",
                "<td>theta</td>\n",
                "</tr>\n",
                "</table>",
            ),
        );

        // i290-cross-row-followed-by-valid-row
        assert_eq!(
            render(concat!(
                "[[table]]\n",
                "[[row]][[cell]]z[[/row]]\n",
                "[[row]]\n",
                "[[hcell_]]eps[[/hcell]]\n",
                "[[/row]]\n",
                "[[row]]\n",
                "[[cell]]after[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            )),
            concat!(
                "<table>\n",
                "<tr>\n",
                "<th>z[[/row]]<br />\n",
                "[[row]]<br />\n",
                "[[hcell_]]eps</th>\n",
                "</tr>\n",
                "<tr>\n",
                "<td>after</td>\n",
                "</tr>\n",
                "</table>",
            ),
        );

        // i289-i290-combined
        assert_eq!(
            render(concat!(
                "[[table]]\n",
                "[[row]][[cell]]z[[/row]]\n",
                "[[row]]\n",
                "[[hcell_]]eps[[/hcell]]\n",
                "[[/row]]\n",
                "[[row_]]\n",
                "[[cell]]c[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            )),
            concat!(
                "[[row_]]<br />\n",
                "[[cell]]c[[/cell]]<br />\n",
                "[[/row]]\n",
                "<table>\n",
                "<tr>\n",
                "<th>z[[/row]]<br />\n",
                "[[row]]<br />\n",
                "[[hcell_]]eps</th>\n",
                "</tr>\n",
                "</table>",
            ),
        );

        // ctrl-i290-unclosed-cell-no-closer-stays-literal
        assert_eq!(
            render(concat!(
                "[[table]]\n",
                "[[row]][[cell]]z[[/row]]\n",
                "[[/table]]",
            )),
            concat!(
                "<p>[[table]]<br />\n",
                "[[row]][[cell]]z[[/row]]<br />\n",
                "[[/table]]</p>",
            ),
        );

        // ctrl-i290-normal-two-row-table
        assert_eq!(
            render(concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]a[[/cell]]\n",
                "[[hcell]]b[[/hcell]]\n",
                "[[/row]]\n",
                "[[row]]\n",
                "[[cell]]c[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            )),
            concat!(
                "<table>\n",
                "<tr>\n",
                "<td>a</td>\n",
                "<th>b</th>\n",
                "</tr>\n",
                "<tr>\n",
                "<td>c</td>\n",
                "</tr>\n",
                "</table>",
            ),
        );
    }

    #[test]
    fn wikidot_refcorr156_trailing_and_leading_scored_row_parity() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |raw_source: &str| {
            let mut source = raw_source.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let cases = [
            (
                "i301-live-witness-trailing-scored-row-unclosed-cell",
                concat!(
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell]]a[[/cell]]\n",
                    "[[/row]]\n",
                    "[[row_]]\n",
                    "[[cell]]b\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "<p>[[table]]<br />\n",
                    "[[row]]<br />\n",
                    "[[cell]]a[[/cell]]<br />\n",
                    "[[/row]]<br />\n",
                    "[[row_]]<br />\n",
                    "[[cell]]b<br />\n",
                    "[[/row]]<br />\n",
                    "[[/table]]</p>",
                ),
            ),
            (
                "i301-trailing-scored-row-plain-text",
                concat!(
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell]]a[[/cell]]\n",
                    "[[/row]]\n",
                    "[[row_]]\n",
                    "plain\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "<p>[[table]]<br />\n",
                    "[[row]]<br />\n",
                    "[[cell]]a[[/cell]]<br />\n",
                    "[[/row]]<br />\n",
                    "[[row_]]<br />\n",
                    "plain<br />\n",
                    "[[/row]]<br />\n",
                    "[[/table]]</p>",
                ),
            ),
            (
                "i301-trailing-scored-row-closed-then-unclosed-cell",
                concat!(
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell]]a[[/cell]]\n",
                    "[[/row]]\n",
                    "[[row_]]\n",
                    "[[cell]]b[[/cell]]\n",
                    "[[cell]]c\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "<p>[[table]]<br />\n",
                    "[[row]]<br />\n",
                    "[[cell]]a[[/cell]]<br />\n",
                    "[[/row]]<br />\n",
                    "[[row_]]<br />\n",
                    "[[cell]]b[[/cell]]<br />\n",
                    "[[cell]]c<br />\n",
                    "[[/row]]<br />\n",
                    "[[/table]]</p>",
                ),
            ),
            (
                "ctrl-i301-valid-trailing-scored-row-still-hoists",
                concat!(
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell]]a[[/cell]]\n",
                    "[[/row]]\n",
                    "[[row_]]\n",
                    "[[cell]]b[[/cell]]\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "[[row_]]<br />\n",
                    "[[cell]]b[[/cell]]<br />\n",
                    "[[/row]]\n",
                    "<table>\n",
                    "<tr>\n",
                    "<td>a</td>\n",
                    "</tr>\n",
                    "</table>",
                ),
            ),
            (
                "i302-live-witness-leading-scored-row-table-spaces",
                concat!(
                    "[[table class=\"t\"]]\n",
                    "[[row_]]\n",
                    "lead\n",
                    "[[/row]]\n",
                    "[[row]]\n",
                    "[[cell]]a[[/cell]]\n",
                    "[[/row]]\n",
                    "[[/table]]   \n",
                    "[[table_]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "<table class=\"t\">\n",
                    "<tr>\n",
                    "<td>a</td>\n",
                    "</tr>\n",
                    "</table>",
                    "<p><br />\n",
                    "[[table_]]<br />\n",
                    "[[/table]]</p>",
                ),
            ),
            (
                "i302-leading-scored-row-attributed-table-standalone",
                concat!(
                    "[[table class=\"t\"]]\n",
                    "[[row_]]\n",
                    "lead\n",
                    "[[/row]]\n",
                    "[[row]]\n",
                    "[[cell]]a[[/cell]]\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "<table class=\"t\">\n",
                    "<tr>\n",
                    "<td>a</td>\n",
                    "</tr>\n",
                    "</table>",
                ),
            ),
            (
                "ctrl-i302-attributeless-table-leading-scored-row-stays-literal",
                concat!(
                    "[[table]]\n",
                    "[[row_]]\n",
                    "lead\n",
                    "[[/row]]\n",
                    "[[row]]\n",
                    "[[cell]]a[[/cell]]\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "<p>[[table]]<br />\n",
                    "[[row_]]<br />\n",
                    "lead<br />\n",
                    "[[/row]]<br />\n",
                    "[[row]]<br />\n",
                    "[[cell]]a[[/cell]]<br />\n",
                    "[[/row]]<br />\n",
                    "[[/table]]</p>",
                ),
            ),
        ];

        for (id, source, expected) in cases {
            assert_eq!(render(source), expected, "{id}");
        }
    }

    #[test]
    fn wikidot_refcorr160_tableadv_trailing_scored_cell_and_row_parity() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |raw_source: &str| {
            let mut source = raw_source.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        };

        let cases = [
            (
                "i320-w51-s2-min-07-tableadv-trailing-invalid-row",
                concat!(
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell]]a\n\n",
                    "b\n",
                    "[[/cell]]  [[/row]]\n",
                    "[[row]]\n",
                    "[[hcell_]]c[[/hcell]]\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "[[row]]<br />\n",
                    "[[hcell_]]c[[/hcell]]<br />\n",
                    "[[/row]]\n",
                    "<table>\n",
                    "<tr>\n",
                    "<td><p>a</p><p>b</p></td>\n",
                    "</tr>\n",
                    "</table>",
                ),
            ),
            (
                "i326-w51-s2-min-14-tableadv-trailing-scored-cell-and-row",
                concat!(
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell]]a[[/cell]]\n",
                    "[[cell_]]b[[/cell]]\n",
                    "[[/row]]\n",
                    "[[row]]\n",
                    "[[hcell_]]c[[/hcell]]\n",
                    "[[hcell]]d[[/hcell]]\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "[[cell_]]b[[/cell]][[row]]<br />\n",
                    "[[hcell_]]c[[/hcell]]<br />\n",
                    "[[hcell]]d[[/hcell]]<br />\n",
                    "[[/row]]\n",
                    "<table>\n",
                    "<tr>\n",
                    "<td>a</td>\n",
                    "</tr>\n",
                    "</table>",
                ),
            ),
            (
                "i320-w52-s2-ctrl-01-trailing-row-scored-cell",
                concat!(
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell]]a[[/cell]]\n",
                    "[[/row]]\n",
                    "[[row]]\n",
                    "[[cell_]]c[[/cell]]\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "[[row]]<br />\n",
                    "[[cell_]]c[[/cell]]<br />\n",
                    "[[/row]]\n",
                    "<table>\n",
                    "<tr>\n",
                    "<td>a</td>\n",
                    "</tr>\n",
                    "</table>",
                ),
            ),
            (
                "i326-w52-s2-ctrl-02-single-row-trailing-scored-cell",
                concat!(
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell]]a[[/cell]]\n",
                    "[[cell_]]b[[/cell]]\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "[[cell_]]b[[/cell]]\n",
                    "<table>\n",
                    "<tr>\n",
                    "<td>a</td>\n",
                    "</tr>\n",
                    "</table>",
                ),
            ),
            (
                "i320-w52-s2-ctrl-03-attributed-table-trailing-row-scored-cell",
                concat!(
                    "[[table style=\"width:100%\"]]\n",
                    "[[row]]\n",
                    "[[cell]]y[[/cell]]\n",
                    "[[/row]]\n",
                    "[[row]]\n",
                    "[[cell_ class=\"r1\"]]x[[/cell]]\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "[[row]]<br />\n",
                    "[[cell_ class=&quot;r1&quot;]]x[[/cell]]<br />\n",
                    "[[/row]]\n",
                    "<table style=\"width:100%\">\n",
                    "<tr>\n",
                    "<td>y</td>\n",
                    "</tr>\n",
                    "</table>",
                ),
            ),
            (
                "ctrl-i326-normal-two-row-table",
                concat!(
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell]]a[[/cell]]\n",
                    "[[/row]]\n",
                    "[[row]]\n",
                    "[[hcell]]d[[/hcell]]\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "<table>\n",
                    "<tr>\n",
                    "<td>a</td>\n",
                    "</tr>\n",
                    "<tr>\n",
                    "<th>d</th>\n",
                    "</tr>\n",
                    "</table>",
                ),
            ),
            (
                "ctrl-i326-trailing-row-unclosed-cell-stays-literal",
                concat!(
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell]]a[[/cell]]\n",
                    "[[/row]]\n",
                    "[[row]]\n",
                    "[[hcell_]]c\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "<p>[[table]]<br />\n",
                    "[[row]]<br />\n",
                    "[[cell]]a[[/cell]]<br />\n",
                    "[[/row]]<br />\n",
                    "[[row]]<br />\n",
                    "[[hcell_]]c<br />\n",
                    "[[/row]]<br />\n",
                    "[[/table]]</p>",
                ),
            ),
            (
                "i320-control-table-cell-spaces-row",
                concat!(
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell]]a\n",
                    "\n",
                    "b\n",
                    "[[/cell]]  [[/row]]\n",
                    "[[row]]\n",
                    "[[hcell_]]c[[/hcell]]\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "[[row]]<br />\n",
                    "[[hcell_]]c[[/hcell]]<br />\n",
                    "[[/row]]\n",
                    "<table>\n",
                    "<tr>\n",
                    "<td><p>a</p><p>b</p></td>\n",
                    "</tr>\n",
                    "</table>",
                ),
            ),
        ];

        for (id, source, expected) in cases {
            assert_eq!(render(source), expected, "{id}");
        }
    }

    #[test]
    fn wikidot_refcorr166_tableadv_hoisted_blank_line_parity() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |raw_source: &str| {
            let mut source = raw_source.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        };

        let cases = [
            (
                "i339-live-witness-hcell-hoist-blank",
                concat!(
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[hcell]]a[[/hcell]]\n",
                    "[[hcell_]]x\n",
                    "\n",
                    "y[[/hcell]]\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "[[hcell_]]xy[[/hcell]]\n",
                    "<table>\n",
                    "<tr>\n",
                    "<th>a</th>\n",
                    "</tr>\n",
                    "</table>",
                ),
            ),
            (
                "i339-variation-hcell-hoist-three-segments",
                concat!(
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[hcell]]a[[/hcell]]\n",
                    "[[hcell_]]x\n",
                    "\n",
                    "y\n",
                    "\n",
                    "z[[/hcell]]\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "[[hcell_]]x\n",
                    "<p>y</p>\n",
                    "z[[/hcell]]\n",
                    "<table>\n",
                    "<tr>\n",
                    "<th>a</th>\n",
                    "</tr>\n",
                    "</table>",
                ),
            ),
            (
                "i339-variation-cell-hoist-blank",
                concat!(
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell]]a[[/cell]]\n",
                    "[[cell_]]x\n",
                    "\n",
                    "y[[/cell]]\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "[[cell_]]xy[[/cell]]\n",
                    "<table>\n",
                    "<tr>\n",
                    "<td>a</td>\n",
                    "</tr>\n",
                    "</table>",
                ),
            ),
            (
                "i339-variation-cell-hoist-three-segments",
                concat!(
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell]]a[[/cell]]\n",
                    "[[cell_]]x\n",
                    "\n",
                    "y\n",
                    "\n",
                    "z[[/cell]]\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "[[cell_]]x\n",
                    "<p>y</p>\n",
                    "z[[/cell]]\n",
                    "<table>\n",
                    "<tr>\n",
                    "<td>a</td>\n",
                    "</tr>\n",
                    "</table>",
                ),
            ),
            (
                "i339-variation-mid-cell-hoist-blank",
                concat!(
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell]]a[[/cell]]\n",
                    "[[cell_]]x\n",
                    "\n",
                    "y[[/cell]]\n",
                    "[[cell]]b[[/cell]]\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "[[cell_]]xy[[/cell]]\n",
                    "<table>\n",
                    "<tr>\n",
                    "<td>a</td>\n",
                    "<td>b</td>\n",
                    "</tr>\n",
                    "</table>",
                ),
            ),
            (
                "i339-variation-inter-row-blank",
                concat!(
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell]]a[[/cell]]\n",
                    "[[/row]]\n",
                    "x\n",
                    "\n",
                    "y\n",
                    "[[row]]\n",
                    "[[cell]]b[[/cell]]\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "xy\n",
                    "<table>\n",
                    "<tr>\n",
                    "<td>a</td>\n",
                    "</tr>\n",
                    "<tr>\n",
                    "<td>b</td>\n",
                    "</tr>\n",
                    "</table>",
                ),
            ),
            (
                "i339-variation-trailing-invalid-row-blank",
                concat!(
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell]]a[[/cell]]\n",
                    "[[/row]]\n",
                    "[[row]]\n",
                    "[[hcell_]]x\n",
                    "\n",
                    "y[[/hcell]]\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "[[row]]<br />\n",
                    "[[hcell_]]xy[[/hcell]]<br />\n",
                    "[[/row]]\n",
                    "<table>\n",
                    "<tr>\n",
                    "<td>a</td>\n",
                    "</tr>\n",
                    "</table>",
                ),
            ),
            (
                "i339-variation-hcell-hoist-trailing-para",
                concat!(
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[hcell]]a[[/hcell]]\n",
                    "[[hcell_]]x\n",
                    "\n",
                    "y[[/hcell]]\n",
                    "[[/row]]\n",
                    "[[/table]]\n",
                    "\n",
                    "after",
                ),
                concat!(
                    "[[hcell_]]xy[[/hcell]]\n",
                    "<table>\n",
                    "<tr>\n",
                    "<th>a</th>\n",
                    "</tr>\n",
                    "</table><p>after</p>",
                ),
            ),
            (
                "i339-control-normal-cell-blank-line",
                concat!(
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell]]\n",
                    "x\n",
                    "\n",
                    "y\n",
                    "[[/cell]]\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "<table>\n",
                    "<tr>\n",
                    "<td><p>x</p><p>y</p></td>\n",
                    "</tr>\n",
                    "</table>",
                ),
            ),
            (
                "i339-control-normal-cell-inline-blank",
                concat!(
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell]]x\n",
                    "\n",
                    "y[[/cell]]\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "<table>\n",
                    "<tr>\n",
                    "<td><p>x</p><p>y</p></td>\n",
                    "</tr>\n",
                    "</table>",
                ),
            ),
            (
                "i339-control-hcell-hoist-single-line",
                concat!(
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[hcell]]a[[/hcell]]\n",
                    "[[hcell_]]x[[/hcell]]\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "[[hcell_]]x[[/hcell]]\n",
                    "<table>\n",
                    "<tr>\n",
                    "<th>a</th>\n",
                    "</tr>\n",
                    "</table>",
                ),
            ),
            (
                "i339-extra-inter-row-three-segments",
                concat!(
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell]]a[[/cell]]\n",
                    "[[/row]]\n",
                    "x\n",
                    "\n",
                    "y\n",
                    "\n",
                    "z\n",
                    "[[row]]\n",
                    "[[cell]]b[[/cell]]\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "x\n",
                    "<p>y</p>\n",
                    "z\n",
                    "<table>\n",
                    "<tr>\n",
                    "<td>a</td>\n",
                    "</tr>\n",
                    "<tr>\n",
                    "<td>b</td>\n",
                    "</tr>\n",
                    "</table>",
                ),
            ),
            (
                "i339-extra-trailing-invalid-row-three-segments",
                concat!(
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell]]a[[/cell]]\n",
                    "[[/row]]\n",
                    "[[row]]\n",
                    "[[hcell_]]x\n",
                    "\n",
                    "y\n",
                    "\n",
                    "z[[/hcell]]\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "[[row]]<br />\n",
                    "[[hcell_]]x\n",
                    "<p>y</p>\n",
                    "z[[/hcell]]<br />\n",
                    "[[/row]]\n",
                    "<table>\n",
                    "<tr>\n",
                    "<td>a</td>\n",
                    "</tr>\n",
                    "</table>",
                ),
            ),
        ];

        for (id, source, expected) in cases {
            assert_eq!(render(source), expected, "{id}");
        }
    }

    #[test]
    fn wikidot_refcorr167_nested_invalid_inner_table_closes_outer_parity() {
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut text = input.to_owned();
            crate::preprocess_for_layout(&mut text, Layout::Wikidot);
            let tokenization = crate::tokenize(&text);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        };

        for (id, source, expected) in [
            (
                "i350-live-witness-nested-invalid-inner-table-closes-outer",
                concat!(
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell]]\n",
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell_]]a[[/cell]]\n",
                    "[[hcell]]b[[/hcell]]\n",
                    "[[/row]]\n",
                    "[[/table]]\n",
                    "[[/cell]]\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "<table>\n",
                    "<tr>\n",
                    "<td>[[table]]<br />\n",
                    "[[row]]<br />\n",
                    "[[cell_]]a</td>\n",
                    "<th>b</th>\n",
                    "</tr>\n",
                    "</table>",
                    "<p>[[/cell]]<br />\n",
                    "[[/row]]<br />\n",
                    "[[/table]]</p>",
                ),
            ),
            (
                "i350-variation-nested-invalid-inner-table-trailing-line",
                concat!(
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell]]\n",
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell_]]a[[/cell]]\n",
                    "[[hcell]]b[[/hcell]]\n",
                    "[[/row]]\n",
                    "[[/table]]\n",
                    "[[/cell]]\n",
                    "[[/row]]\n",
                    "[[/table]]\n",
                    "after",
                ),
                concat!(
                    "<table>\n",
                    "<tr>\n",
                    "<td>[[table]]<br />\n",
                    "[[row]]<br />\n",
                    "[[cell_]]a</td>\n",
                    "<th>b</th>\n",
                    "</tr>\n",
                    "</table>",
                    "<p>[[/cell]]<br />\n",
                    "[[/row]]<br />\n",
                    "[[/table]]<br />\n",
                    "after</p>",
                ),
            ),
            (
                "i350-control-valid-nested-table-still-nests",
                concat!(
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell]]\n",
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell]]a[[/cell]]\n",
                    "[[hcell]]b[[/hcell]]\n",
                    "[[/row]]\n",
                    "[[/table]]\n",
                    "[[/cell]]\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "<table>\n",
                    "<tr>\n",
                    "<td>\n",
                    "<table>\n",
                    "<tr>\n",
                    "<td>a</td>\n",
                    "<th>b</th>\n",
                    "</tr>\n",
                    "</table>\n",
                    "</td>\n",
                    "</tr>\n",
                    "</table>",
                ),
            ),
        ] {
            assert_eq!(render(source), expected, "{id}");
        }
    }

    #[test]
    fn wikidot_refcorr176_crossed_cell_row_table_closers() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let cases = [
            (
                "i387-w61-s3-min-03-crossed-cell-row-table-close",
                "[[table]]\n[[row]]\n[[cell]]in1[[/row]]\n[[/table]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td>in1[[/row]]<br />\n[[/table]]</td>\n</tr>\n</table>",
            ),
            (
                "i387-var-crossed-cell-then-second-row",
                "[[table]]\n[[row]]\n[[cell]]in1[[/row]]\n[[/table]]\n[[/cell]]\n[[/row]]\n[[row]]\n[[cell]]in2[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td>in1[[/row]]<br />\n[[/table]]</td>\n</tr>\n<tr>\n<td>in2</td>\n</tr>\n</table>",
            ),
            (
                "i387-var-crossed-cell-row-single-table",
                "[[table]]\n[[row]]\n[[cell]]in1[[/row]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td>in1[[/row]]</td>\n</tr>\n</table>",
            ),
            (
                "i387-var-crossed-hcell-row-table-close",
                "[[table]]\n[[row]]\n[[hcell]]hdr[[/row]]\n[[/table]]\n[[/hcell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<th>hdr[[/row]]<br />\n[[/table]]</th>\n</tr>\n</table>",
            ),
            (
                "ctrl-i387-missing-outer-table-close",
                "[[table]]\n[[row]]\n[[cell]]in1[[/row]]\n[[/table]]\n[[/cell]]\n[[/row]]",
                "<p>[[table]]<br />\n[[row]]<br />\n[[cell]]in1[[/row]]<br />\n[[/table]]<br />\n[[/cell]]<br />\n[[/row]]</p>",
            ),
        ];
        let mut failures = Vec::new();
        for (name, source, expected) in cases {
            let actual = render(source);
            if actual != expected {
                failures.push(format!(
                    "{name}:\n  expected: {expected:?}\n  actual:   {actual:?}"
                ));
            }
        }
        assert!(failures.is_empty(), "failures:\n{}", failures.join("\n"));
    }

    #[test]
    fn wikidot_refcorr27_37_nested_table_cell_seams() {
        let render = |source: &str| {
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let page_info = PageInfo::dummy();
            let tokens = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        // refcorr27/tableadv-comment-indented-line & refcorr37/PROBE-TABLECELL-LEADING-SEAM
        let leading = render(
            "  [[table]]\n    [[row]]\n      [[cell style=\"border: 2px solid black\"]]  [!-- Begin Page 1--]\n        [[table]]\n          [[row]]\n            [[cell]]x[[/cell]]\n          [[/row]]\n          [!--add image 1 --]\n          [[row]]\n            [[cell]]y[[/cell]]\n          [[/row]]\n        [[/table]]\n      [[/cell]]  [!-- End Page 1--]\n    [[/row]]\n  [[/table]]",
        );
        assert_eq!(
            leading,
            "<table>\n<tr>\n<td style=\"border: 2px solid black\"><p><br /></p><table>\n<tr>\n<td>x</td>\n</tr>\n<tr>\n<td>y</td>\n</tr>\n</table></td>\n</tr>\n</table>",
            "refcorr27/tableadv-comment-indented-line",
        );

        // refcorr37/PROBE-TABLECELL C2 (explicit break lead) + C1/C3/C4 controls
        let c2 = render(
            "[[table]]\n[[row]]\n[[cell]]\n _\n[[table]]\n[[row]]\n[[cell]]inner[[/cell]]\n[[/row]]\n[[/table]]\n[[/cell]]\n[[/row]]\n[[/table]]",
        );
        assert_eq!(
            c2,
            "<table>\n<tr>\n<td><p><br /></p><table>\n<tr>\n<td>inner</td>\n</tr>\n</table></td>\n</tr>\n</table>",
            "refcorr37/PROBE-TABLECELL C2",
        );
        for (label, src) in [
            (
                "C1-newline",
                "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]inner[[/cell]]\n[[/row]]\n[[/table]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            ),
            (
                "C3-blank",
                "[[table]]\n[[row]]\n[[cell]]\n\n[[table]]\n[[row]]\n[[cell]]inner[[/cell]]\n[[/row]]\n[[/table]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            ),
            (
                "C4-sameline",
                "[[table]]\n[[row]]\n[[cell]][[table]]\n[[row]]\n[[cell]]inner[[/cell]]\n[[/row]]\n[[/table]][[/cell]]\n[[/row]]\n[[/table]]",
            ),
        ] {
            let actual = render(src);
            assert!(
                !actual.contains("<p><br /></p>"),
                "{label} control must not emit break paragraph: {actual}",
            );
        }

        // refcorr37/PROBE-TABLECELL-TRAILING-SEAM F1 + F2/F3/F4 controls
        let f1 = render(
            "[[table]]\n  [[row]]\n    [[cell]]\n      [[table]]\n      [[row]]\n      [[cell]]inner[[/cell]]\n      [[/row]]\n      [[/table]]  \n    [[/cell]]\n  [[/row]]\n[[/table]]",
        );
        assert_eq!(
            f1,
            "<table>\n<tr>\n<td><table>\n<tr>\n<td>inner</td>\n</tr>\n</table><p><br /></p></td>\n</tr>\n</table>",
            "refcorr37/PROBE-TABLECELL-TRAILING-SEAM F1",
        );
        for (label, src) in [
            (
                "F2-nospaces",
                "[[table]]\n  [[row]]\n    [[cell]]\n      [[table]]\n      [[row]]\n      [[cell]]inner[[/cell]]\n      [[/row]]\n      [[/table]]\n    [[/cell]]\n  [[/row]]\n[[/table]]",
            ),
            (
                "F3-noindent",
                "[[table]]\n  [[row]]\n    [[cell]]\n      [[table]]\n      [[row]]\n      [[cell]]inner[[/cell]]\n      [[/row]]\n      [[/table]]  \n[[/cell]]\n  [[/row]]\n[[/table]]",
            ),
            (
                "F4-comment-nospaces",
                "[[table]]\n  [[row]]\n    [[cell]]\n      [[table]]\n      [[row]]\n      [[cell]]inner[[/cell]]\n      [[/row]]\n      [[/table]][!-- x --]\n    [[/cell]]\n  [[/row]]\n[[/table]]",
            ),
        ] {
            let actual = render(src);
            assert!(
                !actual.contains("<p><br /></p>"),
                "{label} control must not emit trailing break paragraph: {actual}",
            );
        }
    }

    #[test]
    fn wikidot_refcorr36_f1000_cell_rejects_unmatched_trailing_closer() {
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let page_info = PageInfo::dummy();
        let source = "[[table]]\n[[row]]\n[[cell style=\"text-align: center;\"]]\n\n[[size smaller]][[collapsible show=\"+ show\" hide=\"- hide\"]][[/size]]\n||a||\n[[/collapsible]]\n\n[[/cell]][[/row]]\n\n[[/collapsible]]\n[[/cell]]\n[[/row]]\n[[/table]]";
        let tokens = crate::tokenize(source);
        let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(
            html.starts_with(
                "<p>[[table]]<br />\n[[row]]<br />\n[[cell style=&quot;text-align: center;&quot;]]</p>"
            ),
            "refcorr36/F1000_CELL outer table must stay literal: {html}",
        );
        assert!(
            html.contains("<div class=\"collapsible-block-content\"><br />\n<table class=\"wiki-content-table\">"),
            "refcorr36/F1000_CELL inner collapsible must still render: {html}",
        );
        assert!(
            html.ends_with(
                "<p>[[/collapsible]]<br />\n[[/cell]]<br />\n[[/row]]<br />\n[[/table]]</p>"
            ),
            "refcorr36/F1000_CELL trailing closers must stay literal: {html}",
        );
    }

    #[test]
    fn wikidot_refcorr50_54_inter_row_blank_line_foster_break() {
        let render = |source: &str| {
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let page_info = PageInfo::dummy();
            let tokens = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        // refcorr50/tableadv-t4 (root)
        let t4 = render(
            "shape T4 rawspace-root\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n\n@@ @@\n\n[[row]]\n[[cell]]b[[/cell]]\n[[/row]]\n[[/table]]",
        );
        assert!(
            t4.contains("<p>shape T4 rawspace-root</p><br />\n<span style=\"white-space: pre-wrap;\">&#32;</span>\n<table>"),
            "refcorr50/tableadv-t4: {t4}",
        );

        // refcorr50/tableadv-t5 & refcorr54/exact-springfestival-projection (collapsible + UTF-8 hcell)
        let t5 = render(
            "[[collapsible show=\"+T\"]]\n[[table]]\n[[row]]\n[[hcell]]基本信息[[/hcell]]\n[[/row]]\n\n@@ @@\n\n[[row]]\n[[cell]]b[[/cell]]\n[[/row]]\n[[/table]]\n[[/collapsible]]",
        );
        assert!(
            t5.contains("<div class=\"collapsible-block-content\"><br />\n<span style=\"white-space: pre-wrap;\">&#32;</span>\n<table>"),
            "refcorr50/tableadv-t5 + refcorr54 UTF-8 hcell: {t5}",
        );

        // Controls: single-newline inter-row gap must NOT add a leading <br />
        let ctrl_zwsp = render(
            "shape T2\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n\u{200b}[[row]]\n[[cell]]b[[/cell]]\n[[/row]]\n[[/table]]",
        );
        assert!(
            !ctrl_zwsp.contains("<br />"),
            "control single-newline zwsp must not emit <br />: {ctrl_zwsp}",
        );
        let ctrl_raw_noblank = render(
            "[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n@@ @@\n[[row]]\n[[cell]]b[[/cell]]\n[[/row]]\n[[/table]]",
        );
        assert!(
            !ctrl_raw_noblank.contains("<br />"),
            "control single-newline rawspace must not emit <br />: {ctrl_raw_noblank}",
        );
    }

    #[test]
    fn wikidot_refcorr186_trailing_scored_row_parity() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |raw_source: &str| {
            let mut source = raw_source.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let cases = [
            (
                "i417-min-01-row-scored-cell",
                "[[table]]\n[[row]]\n[[hcell]]H[[/hcell]]\n[[/row]]\n[[row_]]\n[[cell_]]C[[/cell]]\n[[/row]]\n[[/table]]",
                "[[row_]]<br />\n[[cell_]]C[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<th>H</th>\n</tr>\n</table>",
            ),
            (
                "i417-min-02-row-scored-hcell",
                "[[table]]\n[[row]]\n[[cell]]A[[/cell]]\n[[/row]]\n[[row_]]\n[[hcell_]]B[[/hcell]]\n[[/row]]\n[[/table]]",
                "[[row_]]<br />\n[[hcell_]]B[[/hcell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>A</td>\n</tr>\n</table>",
            ),
            (
                "i417-min-03-row-scored-cell-attrs-mismatched",
                "[[table]]\n[[row]]\n[[cell]]A[[/cell]]\n[[/row]]\n[[row_]]\n[[cell_ style=\"color:red\"]]Scored[[/cell]]\n[[cell]]Mismatched[[/hcell]]\n[[/row]]\n[[/table]]",
                "[[row_]]<br />\n[[cell_ style=&quot;color:red&quot;]]Scored[[/cell]]<br />\n[[cell]]Mismatched[[/hcell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>A</td>\n</tr>\n</table>",
            ),
            (
                "i417-var-01-two-trailing-scored-rows",
                "[[table]]\n[[row]]\n[[cell]]A[[/cell]]\n[[/row]]\n[[row_]]\n[[cell_]]B[[/cell]]\n[[/row]]\n[[row_]]\n[[hcell_]]C[[/hcell]]\n[[/row]]\n[[/table]]",
                "[[row_]]<br />\n[[cell_]]B[[/cell]]<br />\n[[/row]]<br />\n[[row_]]<br />\n[[hcell_]]C[[/hcell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>A</td>\n</tr>\n</table>",
            ),
            (
                "i417-var-02-trailing-scored-row-plain-cell-closer",
                "[[table]]\n[[row]]\n[[cell]]A[[/cell]]\n[[/row]]\n[[row_ class=\"r2\"]]\nplain[[/cell]]\n[[/row]]\n[[/table]]",
                "[[row_ class=&quot;r2&quot;]]<br />\nplain[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>A</td>\n</tr>\n</table>",
            ),
            (
                "ctrl-i417-trailing-scored-row-unclosed-scored-cell",
                "[[table]]\n[[row]]\n[[cell]]A[[/cell]]\n[[/row]]\n[[row_]]\n[[cell_]]C\n[[/row]]\n[[/table]]",
                "<p>[[table]]<br />\n[[row]]<br />\n[[cell]]A[[/cell]]<br />\n[[/row]]<br />\n[[row_]]<br />\n[[cell_]]C<br />\n[[/row]]<br />\n[[/table]]</p>",
            ),
            (
                "ctrl-i417-only-scored-row-with-scored-cell",
                "[[table]]\n[[row_]]\n[[cell_]]C[[/cell]]\n[[/row]]\n[[/table]]",
                "<p>[[table]]<br />\n[[row_]]<br />\n[[cell_]]C[[/cell]]<br />\n[[/row]]<br />\n[[/table]]</p>",
            ),
        ];

        let mut failures = Vec::new();
        for (case_id, input, expected) in cases {
            let actual = render(input);
            if actual != expected {
                failures.push(format!(
                    "{case_id}:\n  expected: {expected:?}\n  actual:   {actual:?}"
                ));
            }
        }
        assert!(
            failures.is_empty(),
            "refcorr186 #417 mismatches:\n{}",
            failures.join("\n")
        );
    }

    #[test]
    fn wikidot_refcorr199_tableadv_nested_and_duplicate_openers_parity() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let cases = [
            (
                "i460-unclosed-nested-table",
                "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>[[table]]<br />\n[[row]]<br />\n[[cell]]a</td>\n</tr>\n</table>",
            ),
            (
                "i460-var-hcell",
                "[[table]]\n[[row]]\n[[hcell]]\n[[table]]\n[[row]]\n[[hcell]]a[[/hcell]]\n[[/row]]\n[[/hcell]]\n[[/row]]\n[[/table]]",
                "[[/hcell]]<br />\n[[/row]]\n<table>\n<tr>\n<th>[[table]]<br />\n[[row]]<br />\n[[hcell]]a</th>\n</tr>\n</table>",
            ),
            (
                "i460-var-no-inner-table",
                "[[table]]\n[[row]]\n[[cell]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>[[row]]<br />\n[[cell]]a</td>\n</tr>\n</table>",
            ),
            (
                "i460-var-inline-closers",
                "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/cell]][[/row]]\n[[/table]]",
                "[[/cell]][[/row]]\n<table>\n<tr>\n<td>[[table]]<br />\n[[row]]<br />\n[[cell]]a</td>\n</tr>\n</table>",
            ),
            (
                "i460-var-two-rows-then-unclosed",
                "[[table]]\n[[row]]\n[[cell]]x[[/cell]]\n[[/row]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>x</td>\n</tr>\n<tr>\n<td>[[table]]<br />\n[[row]]<br />\n[[cell]]a</td>\n</tr>\n</table>",
            ),
            (
                "i460-ctrl-extra-row-only",
                "[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/row]]\n[[/table]]",
                "<p>[[table]]<br />\n[[row]]<br />\n[[cell]]a[[/cell]]<br />\n[[/row]]<br />\n[[/row]]<br />\n[[/table]]</p>",
            ),
            (
                "i460-ctrl-trailing-cell-only",
                "[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/cell]]\n[[/table]]",
                "<p>[[table]]<br />\n[[row]]<br />\n[[cell]]a[[/cell]]<br />\n[[/row]]<br />\n[[/cell]]<br />\n[[/table]]</p>",
            ),
            (
                "i460-ctrl-closed-nested-table",
                "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/table]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td>\n<table>\n<tr>\n<td>a</td>\n</tr>\n</table>\n</td>\n</tr>\n</table>",
            ),
            (
                "i461-dup-opener-trailing-text",
                "[[table]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/table]]\nb\n[[/table]]",
                "<p>[[table]]</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>b<br />\n[[/table]]</p>",
            ),
            (
                "i461-var-spaced-dup-trailing-text",
                "[[table]] [[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/table]]\nb\n[[/table]]",
                "<p>[[table]]</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>b<br />\n[[/table]]</p>",
            ),
            (
                "i461-var-trailing-same-line",
                "[[table]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/table]]\nb[[/table]]",
                "<p>[[table]]</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>b[[/table]]</p>",
            ),
            (
                "i461-var-multiline-trailing",
                "[[table]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/table]]\nb\nc\n[[/table]]",
                "<p>[[table]]</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>b<br />\nc<br />\n[[/table]]</p>",
            ),
            (
                "i461-ctrl-blank-line-before-closer",
                "[[table]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/table]]\nb\n\n[[/table]]",
                "<p>[[table]]</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>b</p><p>[[/table]]</p>",
            ),
            (
                "i461-ctrl-no-trailing-text",
                "[[table]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/table]]\n[[/table]]",
                "<p>[[table]]</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>[[/table]]</p>",
            ),
        ];

        let mut failures = Vec::new();
        for (case_id, input, expected) in cases {
            let actual = render(input);
            if actual != expected {
                failures.push(format!(
                    "{case_id}:\n  expected: {expected:?}\n  actual:   {actual:?}"
                ));
            }
        }
        assert!(
            failures.is_empty(),
            "refcorr199 #460/#461 mismatches:\n{}",
            failures.join("\n")
        );
    }

    #[test]
    fn wikidot_refcorr202_tableadv_triple_and_nested_div_parity() {
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let cases = [
            (
                "i470-triple-opener-witness",
                "[[table]]\n[[table]]\n[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]\n[[/table]]\n[[/table]]",
                "<p>[[table]]<br />\n[[table]]</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>[[/table]]<br />\n[[/table]]</p>",
            ),
            (
                "i470-var-triple-with-trailing-text",
                "[[table]]\n[[table]]\n[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]\nb\n[[/table]]\nc\n[[/table]]",
                "<p>[[table]]<br />\n[[table]]</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>b<br />\n[[/table]]<br />\nc<br />\n[[/table]]</p>",
            ),
            (
                "i470-var-quadruple-openers",
                "[[table]]\n[[table]]\n[[table]]\n[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]\n[[/table]]\n[[/table]]\n[[/table]]",
                "<p>[[table]]<br />\n[[table]]<br />\n[[table]]</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>[[/table]]<br />\n[[/table]]<br />\n[[/table]]</p>",
            ),
            (
                "i470-var-spaced-triple-openers",
                "[[table]] [[table]] [[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]][[/table]][[/table]]",
                "<p>[[table]] [[table]]</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>[[/table]][[/table]]</p>",
            ),
            (
                "i470-var-blank-line-in-triple",
                "[[table]]\n[[table]]\n\n[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]\n[[/table]]\n[[/table]]",
                "<p>[[table]]<br />\n[[table]]</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>[[/table]]<br />\n[[/table]]</p>",
            ),
            (
                "i470-ctrl-adjacent-triple-openers",
                "[[table]][[table]][[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]][[/table]][[/table]]",
                "<p>[[table]][[table]]</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>[[/table]][[/table]]</p>",
            ),
            (
                "i470-ctrl-double-opener-trailing",
                "[[table]]\n[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]\nb\n[[/table]]",
                "<p>[[table]]</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>b<br />\n[[/table]]</p>",
            ),
            (
                "i470-ctrl-attributed-outer-triple",
                "[[table class=\"x\"]]\n[[table]]\n[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]\n[[/table]]\n[[/table]]",
                "<table class=\"x\">\n<tr>\n<td>a</td>\n</tr>\n</table><p>[[/table]]<br />\n[[/table]]</p>",
            ),
            (
                "i471-unclosed-middle-div-witness",
                "[[table]]\n[[row]]\n[[cell]]\n[[div_]]\n[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]\n[[/cell]]\n[[/row]]\n[[/div]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td><div><table>\n<tr>\n<td>[[table]]<br />\n[[row]][[cell]]a</td>\n</tr>\n</table></div></td>\n</tr>\n</table>",
            ),
            (
                "i471-var-unscored-div",
                "[[table]]\n[[row]]\n[[cell]]\n[[div]]\n[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]\n[[/cell]]\n[[/row]]\n[[/div]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td><div><table>\n<tr>\n<td>[[table]]<br />\n[[row]][[cell]]a</td>\n</tr>\n</table></div></td>\n</tr>\n</table>",
            ),
            (
                "i471-var-span-around-unclosed",
                "[[table]]\n[[row]]\n[[cell]]\n[[span_]]\n[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]\n[[/cell]]\n[[/row]]\n[[/span]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>\n<table>\n<tr>\n<td>[[table]]<br />\n[[row]][[cell]]a</td>\n</tr>\n</table>\n</td>\n</tr>\n</table>",
            ),
            (
                "i471-var-two-level-div-unclosed",
                "[[table]]\n[[row]]\n[[cell]]\n[[div_]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/div]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td><div>[[table]]<br />\n[[row]]<br />\n[[cell]]a</div></td>\n</tr>\n</table>",
            ),
            (
                "i471-var-hcell-div-unclosed",
                "[[table]]\n[[row]]\n[[hcell]]\n[[div_]]\n[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]\n[[/cell]]\n[[/row]]\n[[/div]]\n[[/hcell]]\n[[/row]]\n[[/table]]",
                "<br />\n[[/hcell]]<br />\n[[/row]]\n<table>\n<tr>\n<td><div><table>\n<tr>\n<td>[[table]]<br />\n[[row]][[cell]]a</td>\n</tr>\n</table></div></td>\n</tr>\n</table>",
            ),
            (
                "i471-ctrl-closed-middle-div",
                "[[table]]\n[[row]]\n[[cell]]\n[[div_]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/table]]\n[[/div]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td><div><table>\n<tr>\n<td>a</td>\n</tr>\n</table></div></td>\n</tr>\n</table>",
            ),
            (
                "i471-ctrl-div-trailing-row-only",
                "[[table]]\n[[row]]\n[[cell]]\n[[div_]]\na\n[[/cell]]\n[[/row]]\n[[/div]]\n[[/row]]\n[[/table]]",
                "<p>[[table]]<br />\n[[row]]<br />\n[[cell]]</p><div>a<br />\n[[/cell]]<br />\n[[/row]]</div><br />\n[[/row]]<br />\n[[/table]]",
            ),
        ];

        let mut failures = Vec::new();
        for (case_id, input, expected) in cases {
            let actual = render(input);
            if actual != expected {
                failures.push(format!(
                    "{case_id}:\n  expected: {expected:?}\n  actual:   {actual:?}"
                ));
            }
        }
        assert!(
            failures.is_empty(),
            "refcorr202 #470/#471 mismatches:\n{}",
            failures.join("\n")
        );
    }

    #[test]
    fn wikidot_refcorr205_size_divalign_and_tableadv_unclosed_parity() {
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let tokens = crate::tokenize(input);
            let (tree, _errors) = crate::parse(&tokens, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let cases: &[(&str, &str, &str)] = &[
            (
                "rc205-01",
                "[[size 130%]]Start\n[[=]]\nMiddle[[/size]]\n[[/=]]",
                "<p><span style=\"font-size:130%;\">Start<br /></span></p><div style=\"text-align: center;\"><span style=\"font-size:130%;\"><br />\n<br /></span><p><span style=\"font-size:130%;\">Middle</span></p></div>",
            ),
            (
                "rc205-02",
                "[[size 130%]]Start\n[[=]]\nMiddle\n[[/=]]\nEnd[[/size]]",
                "<p><span style=\"font-size:130%;\">Start<br /></span></p><div style=\"text-align: center;\"><span style=\"font-size:130%;\"><br />\n<br /></span><p><span style=\"font-size:130%;\">Middle</span></p></div><span style=\"font-size:130%;\"><br />\nEnd</span>",
            ),
            (
                "rc205-03",
                "[[span style=\"color:red\"]]Start\n[[=]]\nMiddle[[/span]]\n[[/=]]",
                "<p><span style=\"color:red\">Start<br /></span></p><div style=\"text-align: center;\"><span style=\"color:red\"><br />\n<br /></span><p><span style=\"color:red\">Middle</span></p></div>",
            ),
            (
                "rc205-04",
                "[[size 120%]]Line 1\nLine 2\n[[=]]\nCentered[[/size]]\n[[/=]]",
                "<p><span style=\"font-size:120%;\">Line 1<br />\nLine 2<br /></span></p><div style=\"text-align: center;\"><span style=\"font-size:120%;\"><br />\n<br /></span><p><span style=\"font-size:120%;\">Centered</span></p></div>",
            ),
            (
                "rc205-05",
                "[[>]]\nRight\n[[/>]]\n[[size 110%]]Start\n[[=]]\nCenter\n[[/=]]\nEnd[[/size]]",
                "<div style=\"text-align: right;\"><p>Right</p></div><br />\n<span style=\"font-size:110%;\">Start<br /></span><div style=\"text-align: center;\"><span style=\"font-size:110%;\"><br />\n<br /></span><p><span style=\"font-size:110%;\">Center</span></p></div><span style=\"font-size:110%;\"><br />\nEnd</span>",
            ),
            (
                "rc205-06",
                "[[size 130%]]\n[[=]]\nMiddle[[/size]]\n[[/=]]",
                "<p><span style=\"font-size:130%;\"><br /></span></p><div style=\"text-align: center;\"><span style=\"font-size:130%;\"><br />\n<br /></span><p><span style=\"font-size:130%;\">Middle</span></p></div>",
            ),
            (
                "rc205-07",
                "[[div]]\n[[size 130%]]Start\n[[=]]\nMiddle[[/size]]\n[[/=]]\n[[/div]]",
                "<div><p><span style=\"font-size:130%;\">Start<br /></span></p><div style=\"text-align: center;\"><span style=\"font-size:130%;\"><br />\n<br /></span><p><span style=\"font-size:130%;\">Middle</span></p></div></div>",
            ),
            (
                "rc205-08",
                "[[table]]\n[[row]]\n[[cell]]\n[[collapsible show=\"+ C\" hide=\"- C\"]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/collapsible]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;C</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">-&nbsp;C</a></div><div class=\"collapsible-block-content\"><p>[[table]]<br />\n[[row]]<br />\n[[cell]]a</p></div></div></div></td>\n</tr>\n</table>",
            ),
            (
                "rc205-09",
                "[[table]]\n[[row]]\n[[cell]]\n[[collapsible show=\"+ Outer\" hide=\"- Outer\"]]\n[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]deep[[/cell]]\n[[/row]]\n[[/collapsible]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;Outer</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">-&nbsp;Outer</a></div><div class=\"collapsible-block-content\"><p>[[table]]<br />\n[[row]]<br />\n[[cell]]<br />\n[[table]]<br />\n[[row]]<br />\n[[cell]]deep</p></div></div></div></td>\n</tr>\n</table>",
            ),
            // Deferred: rc205-10 (unclosed nested table inside [[tabview]]/[[tab]])
            // requires out-of-ownership `src/parsing/rule/impls/block/blocks/tabs.rs`
            // to yield to enclosing table cell/row closers before `table.rs` sees
            // the post-row closer gap.
            (
                "rc205-11",
                "[[table]]\n[[row]]\n[[cell]]\n[[=]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/=]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td><div style=\"text-align: center;\"><p>[[table]]<br />\n[[row]]<br />\n[[cell]]a</p></div></td>\n</tr>\n</table>",
            ),
            (
                "rc205-12",
                "[[table]]\n[[row]]\n[[hcell]]\n[[collapsible show=\"+ H\" hide=\"- H\"]]\n[[table]]\n[[row]]\n[[hcell]]hdr[[/hcell]]\n[[/row]]\n[[/collapsible]]\n[[/hcell]]\n[[/row]]\n[[/table]]",
                "<br />\n[[/hcell]]<br />\n[[/row]]\n<table>\n<tr>\n<th><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;H</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">-&nbsp;H</a></div><div class=\"collapsible-block-content\"><p>[[table]]<br />\n[[row]]<br />\n[[hcell]]hdr</p></div></div></div></th>\n</tr>\n</table>",
            ),
            (
                "rc205-13",
                "[[table]]\n[[row]]\n[[cell]]\n[[collapsible show=\"+ S\" hide=\"- S\"]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/collapsible]]\n[[/cell]]\n[[cell]]b[[/cell]]\n[[/row]]\n[[/table]]",
                "<br />\n[[/cell]]<br />\n[[cell]]b[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;S</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">-&nbsp;S</a></div><div class=\"collapsible-block-content\"><p>[[table]]<br />\n[[row]]<br />\n[[cell]]a</p></div></div></div></td>\n</tr>\n</table>",
            ),
            (
                "rc205-14",
                "[[table]]\n[[row]]\n[[cell]]\n[[collapsible show=\"+ OK\" hide=\"- OK\"]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/table]]\n[[/collapsible]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;OK</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">-&nbsp;OK</a></div><div class=\"collapsible-block-content\"><table>\n<tr>\n<td>a</td>\n</tr>\n</table></div></div></div></td>\n</tr>\n</table>",
            ),
        ];

        let mut failures = Vec::new();
        for (case_id, input, expected) in cases {
            let actual = render(input);
            if actual != *expected {
                failures.push(format!(
                    "{case_id}:\n  expected: {expected:?}\n  actual:   {actual:?}"
                ));
            }
        }
        assert!(
            failures.is_empty(),
            "refcorr205 #477/#479 mismatches:\n{}",
            failures.join("\n")
        );
    }

    #[test]
    fn wikidot_refcorr239_parity() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "rc239-01",
                "[[table]]\nstray\n[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]\n[[/table]]",
                "<p>[[table]]<br />\nstray</p><table>\n<tr>\n<td>x</td>\n</tr>\n</table><p>[[/table]]</p>",
            ),
            (
                "rc239-02",
                "[[table]]\n[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]",
                "<p>[[table]]</p><table>\n<tr>\n<td>x</td>\n</tr>\n</table>",
            ),
            (
                "rc239-03",
                "[[table]]\n[[row]]\n[[hcell]]\n[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]\n[[/hcell]]\n[[cell]]unclosed\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td>[[table]][[row]][[cell]]x</td>\n</tr>\n</table><p>[[/hcell]]<br />\n[[cell]]unclosed<br />\n[[/row]]<br />\n[[/table]]</p>",
            ),
            (
                "rc239-04",
                "[[table]]\nstray-top\n[[row]]\nstray-row\n[[hcell]]\n[[table]][[row]][[cell]]nested[[/cell]][[/row]][[/table]]\n[[/hcell]]\n[[cell]]unclosed-cell\n[[/row]]\n[[/table]]",
                "<p>[[table]]<br />\nstray-top<br />\n[[row]]<br />\nstray-row<br />\n[[hcell]]</p><table>\n<tr>\n<td>nested</td>\n</tr>\n</table><p>[[/hcell]]<br />\n[[cell]]unclosed-cell<br />\n[[/row]]<br />\n[[/table]]</p>",
            ),
            (
                "rc239-05",
                "[[table]]\nstray\n[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]",
                "<p>[[table]]<br />\nstray</p><table>\n<tr>\n<td>x</td>\n</tr>\n</table>",
            ),
            (
                "rc239-06",
                "[[table class=\"outer\"]]\nstray\n[[table class=\"inner\"]][[row]][[cell]]x[[/cell]][[/row]][[/table]]\n[[/table]]",
                "<table class=\"outer\">\n<tr>\n<td>x</td>\n</tr>\n</table><p>[[/table]]</p>",
            ),
            (
                "rc239-07",
                "[[table]]\n[[row]]\n[[cell]]\n[[table]][[row]][[hcell]]x[[/hcell]][[/row]][[/table]]\n[[/cell]]\n[[cell]]unclosed\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<th>[[table]][[row]][[hcell]]x</th>\n</tr>\n</table><p>[[/cell]]<br />\n[[cell]]unclosed<br />\n[[/row]]<br />\n[[/table]]</p>",
            ),
            (
                "rc239-08",
                "[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[table]][[row]][[cell]]b[[/cell]][[/row]][[/table]]\n[[/table]]",
                "[[table]]\n<table>\n<tr>\n<td>a</td>\n</tr>\n<tr>\n<td>b</td>\n</tr>\n</table><p>[[/table]]</p>",
            ),
            (
                "rc239-09",
                "[[table]]\nstray1\n[[table]][[row]][[cell]]a[[/cell]][[/row]][[/table]]\nstray2\n[[table]][[row]][[cell]]b[[/cell]][[/row]][[/table]]\n[[/table]]",
                "<p>[[table]]<br />\nstray1</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>stray2</p><table>\n<tr>\n<td>b</td>\n</tr>\n</table><p>[[/table]]</p>",
            ),
            (
                "rc239-10",
                "[[table]]\nstray\n[[table]][[row]][[cell]][[table]][[row]][[cell]]deep[[/cell]][[/row]][[/table]][[/cell]][[/row]][[/table]]\n[[/table]]",
                "<p>[[table]]<br />\nstray</p><table>\n<tr>\n<td>\n<table>\n<tr>\n<td>deep</td>\n</tr>\n</table>\n</td>\n</tr>\n</table><p>[[/table]]</p>",
            ),
            (
                "rc239-11",
                "[[table]]\n[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]\n[[/table]]",
                "<p>[[table]]</p><table>\n<tr>\n<td>x</td>\n</tr>\n</table><p>[[/table]]</p>",
            ),
            (
                "rc239-12",
                "[[table]]\n[[row]]\n[[cell]]\n[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td>\n<table>\n<tr>\n<td>x</td>\n</tr>\n</table>\n</td>\n</tr>\n</table>",
            ),
        ];
        for (id, source, expected) in cases {
            assert_eq!(render(source), *expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_refcorr248_parity() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "rc248-01",
                "[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[row]][[/row]]\n[[row]][[cell]]b[[/cell]][[/row]]\n[[/table]]",
                "[[row]][[/row]]\n<table>\n<tr>\n<td>a</td>\n</tr>\n<tr>\n<td>b</td>\n</tr>\n</table>",
            ),
            (
                "rc248-02",
                "[[table]]\n[[row]][[hcell style=\"width:50%\" class=\"hc\"]]H[[/hcell]][[/row]]\n[[row]][[/row]]\n[[row]][[cell colspan=\"2\"]]\n|| a || b ||\n[[/cell]][[/row]]\n[[/table]]",
                "[[row]][[/row]]\n<table>\n<tr>\n<th class=\"hc\" style=\"width:50%\">H</th>\n</tr>\n<tr>\n<td colspan=\"2\">\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n</td>\n</tr>\n</table>",
            ),
            (
                "rc248-03",
                "[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[row]][[/row]]\n[[/table]]",
                "<p>[[table]]<br />\n[[row]][[cell]]a[[/cell]][[/row]]<br />\n[[row]][[/row]]<br />\n[[/table]]</p>",
            ),
            (
                "rc248-04",
                "[[table]]\n[[row]][[/row]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]",
                "<p>[[table]]<br />\n[[row]][[/row]]<br />\n[[row]][[cell]]a[[/cell]][[/row]]<br />\n[[/table]]</p>",
            ),
            (
                "rc248-05",
                "[[table class=\"t\"]]\n[[row]][[/row]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]",
                "<table class=\"t\">\n<tr>\n<td>a</td>\n</tr>\n</table>",
            ),
            (
                "rc248-06",
                "[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[row]]   \n[[/row]]\n[[row]][[cell]]b[[/cell]][[/row]]\n[[/table]]",
                "[[row]]<br />\n[[/row]]\n<table>\n<tr>\n<td>a</td>\n</tr>\n<tr>\n<td>b</td>\n</tr>\n</table>",
            ),
            (
                "rc248-07",
                "[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[row]][[/row]]\n[[row]][[/row]]\n[[row]][[cell]]b[[/cell]][[/row]]\n[[/table]]",
                "[[row]][[/row]]<br />\n[[row]][[/row]]\n<table>\n<tr>\n<td>a</td>\n</tr>\n<tr>\n<td>b</td>\n</tr>\n</table>",
            ),
            (
                "rc248-08",
                "[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[row]]loose[[/row]]\n[[row]][[cell]]b[[/cell]][[/row]]\n[[/table]]",
                "[[row]]loose[[/row]]\n<table>\n<tr>\n<td>a</td>\n</tr>\n<tr>\n<td>b</td>\n</tr>\n</table>",
            ),
            (
                "rc248-09",
                "[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[row style=\"color:red\"]][[/row]]\n[[row]][[cell]]b[[/cell]][[/row]]\n[[/table]]",
                "[[row style=&quot;color:red&quot;]][[/row]]\n<table>\n<tr>\n<td>a</td>\n</tr>\n<tr>\n<td>b</td>\n</tr>\n</table>",
            ),
            (
                "rc248-10",
                "[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[row]][[cell_]]c[[/cell]][[/row]]\n[[row]][[cell]]b[[/cell]][[/row]]\n[[/table]]",
                "[[row]][[cell_]]c[[/cell]][[/row]]\n<table>\n<tr>\n<td>a</td>\n</tr>\n<tr>\n<td>b</td>\n</tr>\n</table>",
            ),
            (
                "rc248-11",
                "[[table class=\"t\"]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[row]][[/row]]\n[[row]][[cell]]b[[/cell]][[/row]]\n[[/table]]",
                "[[row]][[/row]]\n<table class=\"t\">\n<tr>\n<td>a</td>\n</tr>\n<tr>\n<td>b</td>\n</tr>\n</table>",
            ),
            (
                "rc248-12",
                "[[table]][[row]][[cell]]\n[[table]]\n[[row]][[cell]]in1[[/cell]][[/row]]\n[[row]][[/row]]\n[[row]][[cell]]in2[[/cell]][[/row]]\n[[/table]]\n[[/cell]][[/row]][[/table]]",
                "<table>\n<tr>\n<td>[[row]][[/row]]\n<table>\n<tr>\n<td>in1</td>\n</tr>\n<tr>\n<td>in2</td>\n</tr>\n</table></td>\n</tr>\n</table>",
            ),
            (
                "rc248-13",
                "[[table]]\n[[row]][[/row]]\n[[/table]]",
                "<p>[[table]]<br />\n[[row]][[/row]]<br />\n[[/table]]</p>",
            ),
            (
                "rc248-14",
                "[[table]]\n[[row]][[cell]]1[[/cell]][[/row]]\n[[row]][[/row]]\n[[row]][[cell]]2[[/cell]][[/row]]\n[[row]][[/row]]\n[[row]][[cell]]3[[/cell]][[/row]]\n[[/table]]",
                "[[row]][[/row]][[row]][[/row]]\n<table>\n<tr>\n<td>1</td>\n</tr>\n<tr>\n<td>2</td>\n</tr>\n<tr>\n<td>3</td>\n</tr>\n</table>",
            ),
        ];
        for (id, source, expected) in cases {
            assert_eq!(render(source), *expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_refcorr251_parity() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "rc251-01",
                "[[table class=\"t1\"]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[row]][[cell_]]X[[/cell]][[/row]]\n[[row]][[cell]]B[[/cell]][[/row]]\n[[/table]]",
                "[[row]][[cell_]]X[[/cell]][[/row]]\n<table class=\"t1\">\n<tr>\n<td>A</td>\n</tr>\n<tr>\n<td>B</td>\n</tr>\n</table>",
            ),
            (
                "rc251-02",
                "[[table class=\"t1\"]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[row]][[hcell_ style=\"color:red\"]]X[[/hcell]][[/row]]\n[[row]][[cell]]B[[/cell]][[/row]]\n[[/table]]",
                "[[row]][[hcell_ style=&quot;color:red&quot;]]X[[/hcell]][[/row]]\n<table class=\"t1\">\n<tr>\n<td>A</td>\n</tr>\n<tr>\n<td>B</td>\n</tr>\n</table>",
            ),
            (
                "rc251-03",
                "[[table class=\"t1\"]]\n[[row]][[cell_ style=\"color:red\"]]X[[/cell]][[/row]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[/table]]",
                "<table class=\"t1\">\n<tr>\n<td>A</td>\n</tr>\n</table>",
            ),
            (
                "rc251-04",
                "[[table class=\"t1\"]]\n[[row]][[cell_]]L[[/cell]][[/row]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[row]][[cell_]]M[[/cell]][[/row]]\n[[row]][[cell]]B[[/cell]][[/row]]\n[[/table]]",
                "[[row]][[cell_]]M[[/cell]][[/row]]\n<table class=\"t1\">\n<tr>\n<td>A</td>\n</tr>\n<tr>\n<td>B</td>\n</tr>\n</table>",
            ),
            (
                "rc251-05",
                "[[table]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[row]][[/row]]\n[[row]][[cell_]]Z[[/cell]][[/row]]\n[[/table]]",
                "[[row]][[/row]]<br />\n[[row]][[cell_]]Z[[/cell]][[/row]]\n<table>\n<tr>\n<td>A</td>\n</tr>\n</table>",
            ),
            (
                "rc251-06",
                "[[table]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[row]]loose[[/row]]\n[[row]][[hcell_]]Z[[/hcell]][[/row]]\n[[/table]]",
                "[[row]]loose[[/row]]<br />\n[[row]][[hcell_]]Z[[/hcell]][[/row]]\n<table>\n<tr>\n<td>A</td>\n</tr>\n</table>",
            ),
            (
                "rc251-07",
                "[[table class=\"t1\"]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[row]][[/row]]\n[[row]][[/row]]\n[[row]][[cell_]]Z[[/cell]][[/row]]\n[[/table]]",
                "[[row]][[/row]]<br />\n[[row]][[/row]]<br />\n[[row]][[cell_]]Z[[/cell]][[/row]]\n<table class=\"t1\">\n<tr>\n<td>A</td>\n</tr>\n</table>",
            ),
            (
                "rc251-08",
                "[[table]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[row_]]bad[[/row]]\n[[row]][[cell_]]Z[[/cell]][[/row]]\n[[/table]]",
                "[[row_]]bad[[/row]]<br />\n[[row]][[cell_]]Z[[/cell]][[/row]]\n<table>\n<tr>\n<td>A</td>\n</tr>\n</table>",
            ),
            (
                "rc251-09",
                "[[table]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[row]][[cell_]]Z[[/cell]][[/row]]\n[[row]][[/row]]\n[[/table]]",
                "<p>[[table]]<br />\n[[row]][[cell]]A[[/cell]][[/row]]<br />\n[[row]][[cell_]]Z[[/cell]][[/row]]<br />\n[[row]][[/row]]<br />\n[[/table]]</p>",
            ),
            (
                "rc251-10",
                "[[table]]\n[[row]][[/row]]\n[[row]][[cell_]]Z[[/cell]][[/row]]\n[[/table]]",
                "<p>[[table]]<br />\n[[row]][[/row]]<br />\n[[row]][[cell_]]Z[[/cell]][[/row]]<br />\n[[/table]]</p>",
            ),
            (
                "rc251-11",
                "[[table]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[row]][[row]][[cell]]X[[/cell]][[/row]][[/row]]\n[[row]][[cell]]B[[/cell]][[/row]]\n[[/table]]",
                "[[row]][[/row]]\n<table>\n<tr>\n<td>A</td>\n</tr>\n<tr>\n<td>X</td>\n</tr>\n<tr>\n<td>B</td>\n</tr>\n</table>",
            ),
            (
                "rc251-12",
                "[[table]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[row]]\n[[row class=\"r2\"]][[cell]]X[[/cell]][[/row]]\n[[/row]]\n[[row]][[cell]]B[[/cell]][[/row]]\n[[/table]]",
                "[[row]][[/row]]\n<table>\n<tr>\n<td>A</td>\n</tr>\n<tr class=\"r2\">\n<td>X</td>\n</tr>\n<tr>\n<td>B</td>\n</tr>\n</table>",
            ),
            (
                "rc251-13",
                "[[table]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[row]][[row]][[row]][[cell]]X[[/cell]][[/row]][[/row]][[/row]]\n[[row]][[cell]]B[[/cell]][[/row]]\n[[/table]]",
                "[[row]][[row]][[/row]][[/row]]\n<table>\n<tr>\n<td>A</td>\n</tr>\n<tr>\n<td>X</td>\n</tr>\n<tr>\n<td>B</td>\n</tr>\n</table>",
            ),
            (
                "rc251-14",
                "[[table]]\n[[row]][[row]][[cell]]X[[/cell]][[/row]][[/row]]\n[[/table]]",
                "<p>[[table]]<br />\n[[row]][[row]][[cell]]X[[/cell]][[/row]][[/row]]<br />\n[[/table]]</p>",
            ),
            (
                "rc251-15",
                "[[table]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[row]][[row]][[cell]]X[[/cell]][[/row]][[/row]]\n[[/table]]",
                "<p>[[table]]<br />\n[[row]][[cell]]A[[/cell]][[/row]]<br />\n[[row]][[row]][[cell]]X[[/cell]][[/row]][[/row]]<br />\n[[/table]]</p>",
            ),
            (
                "rc251-16",
                "[[table class=\"t1\"]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[row class=\"outer\"]][[row]][[hcell]]H[[/hcell]][[cell]]X[[/cell]][[/row]][[/row]]\n[[row]][[cell]]B[[/cell]][[/row]]\n[[/table]]",
                "[[row class=&quot;outer&quot;]][[/row]]\n<table class=\"t1\">\n<tr>\n<td>A</td>\n</tr>\n<tr>\n<th>H</th>\n<td>X</td>\n</tr>\n<tr>\n<td>B</td>\n</tr>\n</table>",
            ),
        ];
        for (id, source, expected) in cases {
            assert_eq!(render(source), *expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_nested_failed_table_post_table_and_sibling_cells_refcorr272() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        };

        let cases: &[(&str, &str, &str)] = &[
            (
                "rc272-01",
                "[[table]][[row]][[cell]]
[[table_]][[row_]][[cell_]]
[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]
[[/cell]][[/row]][[/table]]

[[span_]]sp[[/span]]
[[/cell]][[/row]][[/table]]",
                "<table>
<tr>
<td><p>[[table_]][[row_]][[cell_]]</p>
stray[[/table]]
<table>
<tr>
<td>inner</td>
</tr>
</table>
<span>sp</span>[[/cell]][[/row]]</td>
</tr>
</table>",
            ),
            (
                "rc272-02",
                "[[table]][[row]][[cell]]
[[table_]][[row_]][[cell_]]
[[table]][[row]][[cell]]in1[[/cell]][[/row]]stray[[/table]]
[[/cell]][[/row]][[/table]]

[[table]][[row]][[cell]]in2[[/cell]][[/row]][[/table]]
[[/cell]][[/row]][[/table]]",
                "<table>
<tr>
<td><p>[[table_]][[row_]][[cell_]]</p>
stray[[/table]]
<table>
<tr>
<td>in1</td>
</tr>
</table>
<table>
<tr>
<td>in2</td>
</tr>
</table>
[[/cell]][[/row]]</td>
</tr>
</table>",
            ),
            (
                "rc272-03",
                "[[table]][[row]][[cell]]
[[table_]][[row_]][[cell_]]
[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]
[[/cell]][[/row]][[/table]]

[[span]]sp[[/span]]
[[/cell]][[/row]][[/table]]",
                "<table>
<tr>
<td><p>[[table_]][[row_]][[cell_]]</p>
stray[[/table]]
<table>
<tr>
<td>inner</td>
</tr>
</table>
<span>sp</span><br />
[[/cell]][[/row]]</td>
</tr>
</table>",
            ),
            (
                "rc272-04",
                "[[table]][[row]][[cell]]
[[table_]][[row_]][[cell_]]
[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]
[[/cell]][[/row]][[/table]]
[[/cell]][[cell]]c2[[/cell]][[/row]][[/table]]",
                "<table>
<tr>
<td><p>[[table_]][[row_]][[cell_]]</p>
stray[[/table]]
<table>
<tr>
<td>inner</td>
</tr>
</table>
[[/cell]][[cell]]c2[[/cell]][[/row]]</td>
</tr>
</table>",
            ),
            (
                "rc272-05",
                "[[table]][[row]][[cell]]
[[table_]][[row_]][[cell_]]
[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]
[[/cell]][[/row]][[/table]]
[[/cell]][[hcell]]h2[[/hcell]][[/row]][[/table]]",
                "<table>
<tr>
<td><p>[[table_]][[row_]][[cell_]]</p>
stray[[/table]]
<table>
<tr>
<td>inner</td>
</tr>
</table>
[[/cell]][[hcell]]h2[[/hcell]][[/row]]</td>
</tr>
</table>",
            ),
            (
                "rc272-06",
                "[[table]][[row]][[cell]]
[[table_]][[row_]][[cell_]]
[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]
[[/cell]][[/row]][[/table]]
[[/cell]][[/row]][[row]][[cell]]r2[[/cell]][[/row]][[/table]]",
                "<table>
<tr>
<td><p>[[table_]][[row_]][[cell_]]</p>
stray[[/table]]
<table>
<tr>
<td>inner</td>
</tr>
</table>
[[/cell]][[/row]]</td>
</tr>
<tr>
<td>r2</td>
</tr>
</table>",
            ),
        ];

        for (id, source, expected) in cases {
            assert_eq!(render(source), *expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_refcorr290_parity() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "rc290-14",
                "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/cell]]\n[[/row]]\n[[/table]]\nAfter\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td><table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\nAfter<br />\n[[/cell]]</td>\n</tr>\n</table>",
            ),
            (
                "rc290-15",
                "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/hcell]]\n[[/row]]\n[[/table]]\nAfter\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<th><table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\nAfter<br />\n[[/cell]]</th>\n</tr>\n</table>",
            ),
            (
                "rc290-16",
                "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/cell]]\n[[/row]]\n[[/table]]\n[[collapsible show=\"S\" hide=\"H\"]]\nInside coll\n[[/collapsible]]\n[[/collapsible]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td><table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\n<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">S</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></div><div class=\"collapsible-block-content\"><p>Inside coll</p></div></div></div><br />\n[[/collapsible]]<br />\n[[/cell]]</td>\n</tr>\n</table>",
            ),
            (
                "rc290-17",
                "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/cell]]\n[[/row]]\n[[/table]]\n[[/cell]]\n[[cell]]Cell2[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td><table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\n[[/cell]]</td>\n<td>Cell2</td>\n</tr>\n</table>",
            ),
            (
                "rc290-18",
                "[[table]]\n[[row]]\n[[cell]]Top[[/cell]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "[[/cell]]\n<table>\n<tr>\n<td>Top</td>\n</tr>\n</table>",
            ),
        ];
        for (id, source, expected) in cases {
            assert_eq!(render(source), *expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_refcorr291_parity() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "rc291-07",
                "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/row]]\n[[/row]]\n[[/table]]\n[[/table]]\nAfterRow\n[[/cell]]\n[[/row]]\n[[/table]]",
                "[[/row]]<br />\n[[/table]]<br />\n[[/table]]<br />\nAfterRow<br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>[[table]]<br />\n[[row]]<br />\n[[cell]]Inner</td>\n</tr>\n</table>",
            ),
            (
                "rc291-08",
                "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/row]]\n[[/row]]\n[[/table]]\n[[/table]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "[[/row]]<br />\n[[/table]]<br />\n[[/table]]<br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>[[table]]<br />\n[[row]]<br />\n[[cell]]Inner</td>\n</tr>\n</table>",
            ),
            (
                "rc291-09",
                "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/row]]\n[[/row]]\n[[/table]]\n[[/table]]\nAfterH\n[[/hcell]]\n[[/row]]\n[[/table]]",
                "[[/row]]<br />\n[[/table]]<br />\n[[/table]]<br />\nAfterH<br />\n[[/hcell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>[[table]]<br />\n[[row]]<br />\n[[cell]]Inner</td>\n</tr>\n</table>",
            ),
            (
                "rc291-10",
                "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/row]]\n[[/table]]\n[[/cell]]\n[[/row]]\n[[/table]]\n[[table]]\n[[row]]\n[[cell]]Second[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td>\n<table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\n</td>\n</tr>\n</table><table>\n<tr>\n<td>Second</td>\n</tr>\n</table>",
            ),
            (
                "rc291-11",
                "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/cell]]\n[[/cell]]\n[[/row]]\n[[/table]]\nAfterTwo\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td>[[/cell]]\n<table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\nAfterTwo<br />\n[[/cell]]</td>\n</tr>\n</table>",
            ),
            (
                "rc291-12",
                "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/cell]]\n[[/cell]]\n[[/cell]]\n[[/row]]\n[[/table]]\nAfterThree\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td>[[/cell]]<br />\n[[/cell]]\n<table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\nAfterThree<br />\n[[/cell]]</td>\n</tr>\n</table>",
            ),
            (
                "rc291-13",
                "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/cell]][[/cell]]\n[[/row]]\n[[/table]]\nAfterSame\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td>[[/cell]]\n<table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\nAfterSame<br />\n[[/cell]]</td>\n</tr>\n</table>",
            ),
            (
                "rc291-14",
                "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/hcell]]\n[[/cell]]\n[[/row]]\n[[/table]]\nAfterHC\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<th>[[/cell]]\n<table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\nAfterHC<br />\n[[/cell]]</th>\n</tr>\n</table>",
            ),
            (
                "rc291-15",
                "[[table]]\n[[row]]\n[[cell]]Top[[/cell]]\n[[/cell]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "[[/cell]]<br />\n[[/cell]]\n<table>\n<tr>\n<td>Top</td>\n</tr>\n</table>",
            ),
        ];
        for (id, source, expected) in cases {
            assert_eq!(render(source), *expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_refcorr292_parity() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "rc292-01",
                "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/cell]]\n\n[[/cell]]\n[[/row]]\n[[/table]]\nAfterBlank\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td><br />\n[[/cell]]\n<table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\nAfterBlank<br />\n[[/cell]]</td>\n</tr>\n</table>",
            ),
            (
                "rc292-02",
                "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/cell]]\n\n\n[[/cell]]\n[[/row]]\n[[/table]]\nAfterTriple\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td><br />\n[[/cell]]\n<table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\nAfterTriple<br />\n[[/cell]]</td>\n</tr>\n</table>",
            ),
            (
                "rc292-03",
                "[[table]]\n[[row]]\n[[hcell]]\n[[table]]\n[[row]]\n[[hcell]]InnerH[[/hcell]]\n[[/hcell]]\n\n[[/hcell]]\n[[/row]]\n[[/table]]\nAfterBlankH\n[[/hcell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<th><br />\n[[/hcell]]\n<table>\n<tr>\n<th>InnerH</th>\n</tr>\n</table>\nAfterBlankH<br />\n[[/hcell]]</th>\n</tr>\n</table>",
            ),
            (
                "rc292-04",
                "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/cell]]\n[[/cell]]\n[[/row]]\n[[/table]]\nAfterSingle\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td>[[/cell]]\n<table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\nAfterSingle<br />\n[[/cell]]</td>\n</tr>\n</table>",
            ),
            (
                "rc292-05",
                "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/cell]]\n\n[[/cell]]\n[[/cell]]\n[[/row]]\n[[/table]]\nAfterThree\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td><br />\n[[/cell]]<br />\n[[/cell]]\n<table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\nAfterThree<br />\n[[/cell]]</td>\n</tr>\n</table>",
            ),
            (
                "rc292-06",
                "[[table]]\n[[row]]\n[[cell]]\nBeforeStrayRow\n[[row]][[cell]]StrayInCell[[/cell]][[/row]]\nAfterStrayRow\n[[/cell]]\n[[/row]]\n[[/table]]",
                "AfterStrayRow<br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>BeforeStrayRow<br />\n[[row]][[cell]]StrayInCell</td>\n</tr>\n</table>",
            ),
            (
                "rc292-07",
                "[[table]]\n[[row]]\n[[hcell]]\nBeforeStrayH\n[[row]][[hcell]]StrayHInCell[[/hcell]][[/row]]\nAfterStrayH\n[[/hcell]]\n[[/row]]\n[[/table]]",
                "AfterStrayH<br />\n[[/hcell]]<br />\n[[/row]]\n<table>\n<tr>\n<th>BeforeStrayH<br />\n[[row]][[hcell]]StrayHInCell</th>\n</tr>\n</table>",
            ),
            (
                "rc292-08",
                "[[table]]\n[[row]]\n[[cell]]\nBeforeBold\n[[row]][[cell]]InCell[[/cell]][[/row]]\n**BoldAfter**\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<strong>BoldAfter</strong><br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>BeforeBold<br />\n[[row]][[cell]]InCell</td>\n</tr>\n</table>",
            ),
            (
                "rc292-09",
                "[[table]]\n[[row]]\n[[cell]]\nBeforeMulti\n[[row]][[cell]]InCell[[/cell]][[/row]]\nAfterLine1\nAfterLine2\n[[/cell]]\n[[/row]]\n[[/table]]",
                "AfterLine1<br />\nAfterLine2<br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>BeforeMulti<br />\n[[row]][[cell]]InCell</td>\n</tr>\n</table>",
            ),
            (
                "rc292-10",
                "[[table]]\n[[row]]\n[[cell]]NormalCell[[/cell]]\n[[/row]]\nLooseText\n[[/cell]]\n[[/row]]\n[[/table]]",
                "LooseText<br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>NormalCell</td>\n</tr>\n</table>",
            ),
            (
                "rc292-11",
                "[[table]]\n[[row]]\n[[cell]]NormalCell[[/cell]]\n[[/row]]\nLooseText\n[[/row]]\n[[/table]]",
                "<p>[[table]]<br />\n[[row]]<br />\n[[cell]]NormalCell[[/cell]]<br />\n[[/row]]<br />\nLooseText<br />\n[[/row]]<br />\n[[/table]]</p>",
            ),
            (
                "rc292-12",
                "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]\nInnerBefore\n[[row]][[cell]]InnerStray[[/cell]][[/row]]\nInnerAfter\n[[/cell]]\n[[/row]]\n[[/table]]\nOuterAfter\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td>InnerAfter\n<table>\n<tr>\n<td>InnerBefore<br />\n[[row]][[cell]]InnerStray</td>\n</tr>\n</table>\nOuterAfter<br />\n[[/cell]]<br />\n[[/row]]</td>\n</tr>\n</table>",
            ),
        ];
        for (id, source, expected) in cases {
            assert_eq!(render(source), *expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_refcorr296_parity() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "rc296-01",
                "[[table]]\n[[row]]\n[[cell]]\nTop\n[[row]][[cell]]Mid[[/cell]][[/row]]\n[[span style=\"color:red\"]]red[[/span]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<span style=\"color:red\">red</span><br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>Top<br />\n[[row]][[cell]]Mid</td>\n</tr>\n</table>",
            ),
            (
                "rc296-02",
                "[[table]]\n[[row]]\n[[cell]]\nTop\n[[row]][[cell]]Mid[[/cell]][[/row]]\n//ital// [[span style=\"color:red\"]]red[[/span]] [[#expr 2+3]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<em>ital</em><span style=\"color:red\">red</span>5<br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>Top<br />\n[[row]][[cell]]Mid</td>\n</tr>\n</table>",
            ),
            (
                "rc296-03",
                "[[table]]\n[[row]]\n[[cell]]\nTopS\n[[row]][[cell]]MidS[[/cell]][[/row]]\n[[size 80%]]small[[/size]] [[button print text=\"P\"]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<span style=\"font-size:80%;\">small</span><a class=\"wiki-standalone-button\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.printClick(event)\">P</a><br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>TopS<br />\n[[row]][[cell]]MidS</td>\n</tr>\n</table>",
            ),
            (
                "rc296-04",
                "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]\nInTop\n[[row]][[cell]]InMid[[/cell]][[/row]]\n[[span class=\"hi\"]]InSpan[[/span]]\n[[/cell]]\n[[/row]]\n[[/table]]\nOutTail\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td><span class=\"hi\">InSpan</span>\n<table>\n<tr>\n<td>InTop<br />\n[[row]][[cell]]InMid</td>\n</tr>\n</table>\nOutTail<br />\n[[/cell]]<br />\n[[/row]]</td>\n</tr>\n</table>",
            ),
            (
                "rc296-05",
                "[[table]]\n[[row]]\n[[cell]]\nTopD\n[[row]][[cell]]MidD[[/cell]][[/row]]\n[[div class=\"d\"]]blk[[/div]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "[[div class=&quot;d&quot;]]blk[[/div]]<br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>TopD<br />\n[[row]][[cell]]MidD</td>\n</tr>\n</table>",
            ),
            (
                "rc296-06",
                "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/cell]]\nMidBetween\n\n[[/cell]]\n[[/row]]\n[[/table]]\nAfterMid\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td>MidBetween[[/cell]]\n<table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\nAfterMid<br />\n[[/cell]]</td>\n</tr>\n</table>",
            ),
            (
                "rc296-07",
                "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/cell]]\nMidLine\n[[/cell]]\n[[/row]]\n[[/table]]\nAfterLine\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td>MidLine<br />\n[[/cell]]\n<table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\nAfterLine<br />\n[[/cell]]</td>\n</tr>\n</table>",
            ),
            (
                "rc296-08",
                "[[table]]\n[[row]]\n[[hcell]]\n[[table]]\n[[row]]\n[[hcell]]InnerH[[/hcell]]\n[[/hcell]]\nMidH\n\n[[/hcell]]\n[[/row]]\n[[/table]]\nAfterH\n[[/hcell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<th>MidH[[/hcell]]\n<table>\n<tr>\n<th>InnerH</th>\n</tr>\n</table>\nAfterH<br />\n[[/hcell]]</th>\n</tr>\n</table>",
            ),
            (
                "rc296-09",
                "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/cell]]\n\n[[/cell]]\n[[/row]]\n[[/table]]\nAfterCtrl\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td><br />\n[[/cell]]\n<table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\nAfterCtrl<br />\n[[/cell]]</td>\n</tr>\n</table>",
            ),
        ];
        for (id, source, expected) in cases {
            let mut text = (*source).to_owned();
            crate::preprocess(&mut text);
            assert_eq!(render(&text), *expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_advanced_table_cell_closer_swallowed_by_pipe_anchor() {
        let render = |source: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut text = source.to_owned();
            crate::preprocess_for_layout(&mut text, settings.layout);
            let tokenization = crate::tokenize(&text);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        };
        assert_eq!(
            render(
                "[[table]]\n[[row]]\n[[cell]]\n||p1||p2||\n[[a_ href=\"https://example.com\"]]lk[[/a]]\n[[/cell]]\n[[/row]]\n[[/table]]"
            ),
            "[[table]]<br />\n[[row]]<br />\n[[cell]]<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>p1</td>\n<td>p2</td>\n</tr>\n</table><p>[[/row]]<br />\n[[/table]]</p>"
        );
        assert_eq!(
            render(
                "[[table]]\n[[row]]\n[[cell]]\n[[a_ href=\"https://example.com/1\"]]a1[[/a]]\n||p1||p2||\n[[a_ href=\"https://example.com/2\"]]a2[[/a]]\n[[/cell]]\n[[/row]]\n[[/table]]"
            ),
            "<table>\n<tr>\n<td><a href=\"https://example.com/1\">a1</a>||p1||p2||<a href=\"https://example.com/2\">a2</a></td>\n</tr>\n</table>"
        );
    }

    #[test]
    fn wikidot_consecutive_table_opener_seams_and_scored_anchor_cell_guard() {
        // Plain outer + attributed inner (glued, single-LF, triple, unclosed, in div).
        assert_eq!(
            render(
                "[[table]][[table class=\"t\"]][[row]][[cell]]x[[/cell]][[/row]][[/table]][[/table]]"
            ),
            "<p>[[table]]</p><table class=\"t\">\n<tr>\n<td>x</td>\n</tr>\n</table><p>[[/table]]</p>"
        );
        assert_eq!(
            render(
                "[[table]]\n[[table class=\"t\"]]\n[[row]][[cell]]x[[/cell]][[/row]]\n[[/table]][[/table]]"
            ),
            "<p>[[table]]</p><table class=\"t\">\n<tr>\n<td>x</td>\n</tr>\n</table><p>[[/table]]</p>"
        );
        assert_eq!(
            render(
                "[[table]][[table class=\"a\"]][[table class=\"b\"]][[row]][[cell]]x[[/cell]][[/row]][[/table]][[/table]][[/table]]"
            ),
            "<p>[[table]][[table class=&quot;a&quot;]]</p><table class=\"b\">\n<tr>\n<td>x</td>\n</tr>\n</table><p>[[/table]][[/table]]</p>"
        );
        assert_eq!(
            render(
                "[[table]][[table]]\n\n[[table class=\"t\"]][[row]][[cell]]x[[/cell]][[/row]][[/table]]"
            ),
            "<p>[[table]][[table]]</p><table class=\"t\">\n<tr>\n<td>x</td>\n</tr>\n</table>"
        );
        // Attributed outer + attributed inner (glued, space, single-LF).
        for src in [
            "[[table class=\"a\"]][[table class=\"b\"]][[row]][[cell]]x[[/cell]][[/row]][[/table]][[/table]]",
            "[[table class=\"a\"]] [[table class=\"b\"]][[row]][[cell]]x[[/cell]][[/row]][[/table]][[/table]]",
            "[[table class=\"a\"]]\n[[table class=\"b\"]]\n[[row]][[cell]]x[[/cell]][[/row]]\n[[/table]][[/table]]",
        ] {
            assert_eq!(
                render(src),
                "<table class=\"a\">\n<tr>\n<td>x</td>\n</tr>\n</table><p>[[/table]]</p>",
                "case: {src}"
            );
        }
        // Negative controls stay literal.
        assert!(render("[[table]] [[table class=\"i\"]][[row]][[cell]]A[[/cell]][[/row]][[/table]][[/table]]").starts_with("<p>[[table]]"));
        assert!(render("[[table class=\"a\"]][[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]][[/table]]").starts_with("<p>[[table class=&quot;a&quot;]]"));
        assert!(render("[[table]]\n\n[[table class=\"t\"]]\n[[row]][[cell]]x[[/cell]][[/row]]\n[[/table]][[/table]]").starts_with("<p>[[table]]</p>"));
        // Scored anchor joining cell closer onto native list / deflist breaks table.
        assert!(
            render("[[table]]\n[[row]]\n[[cell]]\n* li1\n* li2\n[[a_ href=\"https://example.com\"]]lk[[/a]]\n[[/cell]]\n[[/row]]\n[[/table]]")
                .contains("<li>li2<a href=\"https://example.com\">lk</a>[[/cell]]</li>")
        );
        assert!(
            render("[[table]]\n[[row]]\n[[cell]]\n: t1 : d1\n[[a_ href=\"https://example.com\"]]lk[[/a]]\n[[/cell]]\n[[/row]]\n[[/table]]")
                .contains("<dd>d1<a href=\"https://example.com\">lk</a>[[/cell]]</dd>")
        );

        // Triple-nested table with foster stray [[/table]] lifts trailing [[/cell]][[/row]] to outer cell.
        let nested_out = render(
            "[[table]][[row]][[cell]][[table]][[row]][[cell]][[table]][[row]][[cell]]x[[/cell]][[/row]]stray[[/table]][[/cell]][[/row]][[/table]][[/cell]][[/row]][[/table]][[/cell]][[/row]][[/table]]",
        );
        assert!(
            nested_out.contains("</table>\n[[/cell]][[/row]]</td>"),
            "unexpected nested table output: {nested_out}"
        );
    }

    #[test]
    fn wikidot_crossed_explicit_list_post_table_tail_para() {
        assert_eq!(
            render(
                "[[table]][[row]][[cell]][[ul]][[li]]x[[/cell]][[/row]][[/table]]\n\ntail[[/li]][[/ul]]\n\npara"
            ),
            "<table>\n<tr>\n<td>\n<ul>\n<li>x</li>\n</ul>\n</td>\n</tr>\n</table><p>tail<br />\npara</p>",
        );
        assert_eq!(
            render(
                "[[table]][[row]][[cell]][[ol_]][[li]]x[[/cell]][[/row]][[/table]]\n\ntail[[/li]][[/ol]]\n\npara"
            ),
            "<table>\n<tr>\n<td>\n<ol>\n<li>x</li>\n</ol>\n</td>\n</tr>\n</table><p>tail para</p>",
        );
        assert_eq!(
            render(
                "[[table]][[row]][[cell]][[ul_]][[li]]x[[/cell]][[/row]][[/table]]\n\ntail[[/li]][[/ul]]\n\npara"
            ),
            "<table>\n<tr>\n<td>\n<ul>\n<li>x</li>\n</ul>\n</td>\n</tr>\n</table><p>tail para</p>",
        );
        assert_eq!(
            render(
                "[[table]][[row]][[cell]][[ol]][[li]]x[[/cell]][[/row]][[/table]]\n\ntail[[/li]][[/ol]]\n\npara"
            ),
            "<table>\n<tr>\n<td>\n<ol>\n<li>x</li>\n</ol>\n</td>\n</tr>\n</table><p>tail<br />\npara</p>",
        );
    }
}
