/*
 * parsing/rule/impls/block/blocks/table/post_table.rs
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

use super::*;
use crate::parsing::wikidot_scan::SourceCursor;
use crate::parsing::wikidot_scored::ScoredConstruct;

pub(super) fn split_gap_at_table_opener(gap: &str) -> Option<(&str, &str)> {
    let pos = find_table_opener_in_cell(gap)?;
    let after = pos + "[[table".len();
    let end = gap[after..].find("]]").map(|idx| after + idx + 2)?;
    Some((&gap[..pos], &gap[pos..end]))
}

pub(super) fn straddle_table_shape_ok(table: &Table<'_>) -> bool {
    table.rows.len() == 1 && table.rows[0].cells.len() == 1 && {
        let elements = &table.rows[0].cells[0].elements;
        elements
            .iter()
            .all(|element| matches!(element, Element::Text(_)))
            && {
                let mut text = String::new();
                let mut cursor = 0usize;
                let mut opener_boundary = false;
                for element in elements {
                    let piece =
                        straddle_tail_text(element).expect("shape elements are text");
                    text.push_str(&piece);
                    cursor += piece.len();
                    opener_boundary |= cursor == "[[table]][[row]][[cell]]".len();
                }
                opener_boundary && split_text_cell_triple_opener(&text).is_some()
            }
    }
}

fn split_text_cell_triple_opener(text: &str) -> Option<usize> {
    const TRIPLE_OPEN_LEN: usize = "[[table]][[row]][[cell]]".len();

    let lower = text.to_ascii_lowercase();
    let rest = lower.strip_prefix("[[table]][[row]][[cell]]")?;
    (!rest.is_empty()).then_some(TRIPLE_OPEN_LEN)
}

pub(super) fn mangle_straddle_nested_table<'t>(
    table: Table<'t>,
    opener_text: &str,
) -> Table<'t> {
    let Table {
        table_type,
        attributes,
        mut rows,
    } = table;
    let row = rows.remove(0);
    let mut cells = row.cells;
    let cell = cells.remove(0);
    let mut text = String::new();
    for element in &cell.elements {
        text.push_str(&straddle_tail_text(element).expect("shape elements are text"));
    }
    let third_end = split_text_cell_triple_opener(&text)
        .expect("shape checked by straddle_table_shape_ok");
    let mut rest: Vec<Element<'t>> = Vec::new();
    let mut cursor = 0usize;
    for element in cell.elements {
        let piece = straddle_tail_text(&element).expect("shape elements are text");
        cursor += piece.len();
        if cursor <= third_end {
            continue;
        }
        rest.push(element);
    }
    let mut mangled_rows = vec![TableRow {
        attributes: AttributeMap::new(),
        cells: vec![TableCell {
            header: cell.header,
            column_span: std::num::NonZeroU32::MIN,
            align: None,
            attributes: AttributeMap::new(),
            elements: vec![Element::Text(Cow::Owned(opener_text.trim().to_owned()))],
        }],
    }];
    mangled_rows.push(TableRow {
        attributes: AttributeMap::new(),
        cells: vec![TableCell {
            header: false,
            column_span: std::num::NonZeroU32::MIN,
            align: None,
            attributes: AttributeMap::new(),
            elements: rest,
        }],
    });
    Table {
        table_type,
        attributes,
        rows: mangled_rows,
    }
}

pub(super) fn text_gap_elements<'t>(gap: &str) -> Vec<Element<'t>> {
    let segment = gap
        .trim_matches(['\n', '\r', ' ', '\t'])
        .trim_end_matches('\r');
    (!segment.is_empty())
        .then(|| Element::Text(Cow::Owned(segment.to_owned())))
        .into_iter()
        .collect()
}

pub(super) fn straddle_tail_text(element: &Element<'_>) -> Option<String> {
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

pub(super) fn straddle_nested_row_wrappers(tail: &[Element<'_>]) -> Option<usize> {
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

pub(super) fn count_leading_row_closers(tail: &[Element<'_>]) -> usize {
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

pub(super) fn straddle_opens_cell(tail: &[Element<'_>]) -> bool {
    let mut text = String::new();
    for element in tail {
        if let Some(piece) = straddle_tail_text(element) {
            text.push_str(&piece);
        }
    }
    find_ignore_ascii_case(&text, "[[cell").is_some()
        || find_ignore_ascii_case(&text, "[[hcell").is_some()
}

pub(super) fn straddle_opens_scored_cell(tail: &[Element<'_>]) -> bool {
    let mut text = String::new();
    for element in tail {
        if let Some(piece) = straddle_tail_text(element) {
            text.push_str(&piece);
        }
    }
    find_ignore_ascii_case(&text, "[[cell_").is_some()
        || find_ignore_ascii_case(&text, "[[hcell_").is_some()
}

pub(super) fn trim_inter_row_gap(tail: &mut Vec<Element<'_>>) {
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

pub(super) fn strip_trailing_block_closer<'a>(slice: &'a str, closer: &str) -> &'a str {
    let trimmed = slice.trim_end_matches([' ', '\t', '\n', '\r']);
    if trimmed.len() >= closer.len()
        && trimmed
            .as_bytes()
            .get(trimmed.len() - closer.len()..)
            .is_some_and(|tail| tail.eq_ignore_ascii_case(closer.as_bytes()))
    {
        trimmed
            .get(..trimmed.len() - closer.len())
            .unwrap_or(trimmed)
    } else {
        trimmed
    }
}

pub(super) fn wikidot_gap_break_kinds(gap_source: &str) -> Vec<bool> {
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
pub(super) fn collapse_wikidot_tableadv_blank_lines<'t>(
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
    let mut out = Vec::new();
    let mut iter = segments.into_iter();
    out.extend(iter.next().expect("segments has at least two entries"));
    if len == 2 {
        out.extend(iter.next().expect("segments has two entries"));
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

pub(super) fn flatten_trailing_tail_text(elements: &[Element<'_>], out: &mut String) {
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

pub(super) fn find_trailing_row_opener(
    text: &str,
    mut from: usize,
) -> Option<(usize, usize)> {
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

pub(super) fn trailing_row_body_ends_with_cell_closer(body: &str) -> bool {
    let trimmed = body.trim_end_matches(WIKIDOT_ROW_TRIM_CHARS).as_bytes();
    let len = trimmed.len();
    (len >= 9 && trimmed[len - 9..].eq_ignore_ascii_case(b"[[/cell]]"))
        || (len >= 10 && trimmed[len - 10..].eq_ignore_ascii_case(b"[[/hcell]]"))
}

pub(super) fn is_trailing_invalid_row_tail(tail: &[Element<'_>]) -> bool {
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

pub(super) fn strip_ascii_prefix_ignore_case<'a>(
    source: &'a str,
    prefix: &str,
) -> Option<&'a str> {
    let head = source.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &source[prefix.len()..])
}

pub(super) fn strip_trailing_container_closer<'a>(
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

pub(super) fn strip_trailing_sibling_cell(source: &str) -> Option<&str> {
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
pub(super) fn is_trailing_cell_row_closers(
    source: &str,
    preceding_source: Option<&str>,
) -> bool {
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

pub(super) fn has_literal_table_opener(source: &str) -> bool {
    let bytes = source.as_bytes();
    let mut index = 0;
    while index + 7 <= bytes.len() {
        if SourceCursor::new(source, index)
            .is_some_and(|cursor| cursor.starts_with_ci("[[table"))
        {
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

pub(super) fn strip_ascii_suffix_ignore_case<'a>(
    source: &'a str,
    suffix: &str,
) -> Option<&'a str> {
    let split = source.len().checked_sub(suffix.len())?;
    let head = source.get(..split)?;
    let tail = source.get(split..)?;
    if tail.eq_ignore_ascii_case(suffix) {
        Some(head)
    } else {
        None
    }
}

pub(super) fn is_table_tag_boundary(bytes: &[u8], pos: usize) -> bool {
    matches!(
        bytes.get(pos).copied(),
        Some(b']' | b'_' | b' ' | b'\t' | b'\n' | b'\r')
    )
}

pub(super) fn has_enclosing_table_closers_after(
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
            if ScoredConstruct::Table.match_closer_at(tail, idx).is_some() {
                if nested_depth > 0 {
                    nested_depth -= 1;
                } else {
                    outer_table_closes += 1;
                }
                idx += 10;
                continue;
            }
            if SourceCursor::new(tail, idx)
                .is_some_and(|cursor| cursor.starts_with_ci("[[table"))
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

pub(super) fn find_ascii_ignore_case(haystack: &str, needle: &str) -> Option<usize> {
    let hay = haystack.as_bytes();
    let ned = needle.as_bytes();
    if ned.is_empty() || ned.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - ned.len())
        .find(|&idx| hay[idx..idx + ned.len()].eq_ignore_ascii_case(ned))
}

pub(super) fn rfind_ascii_ignore_case(haystack: &str, needle: &str) -> Option<usize> {
    let hay = haystack.as_bytes();
    let ned = needle.as_bytes();
    if ned.is_empty() || ned.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - ned.len())
        .rev()
        .find(|&idx| hay[idx..idx + ned.len()].eq_ignore_ascii_case(ned))
}

pub(super) fn has_table_structure_opener(source: &str) -> bool {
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
pub(super) fn split_nested_failed_table_trailing_gap(gap: &str) -> Option<(&str, &str)> {
    let rest = gap.trim_end_matches(WIKIDOT_ROW_TRIM_CHARS);
    let rest = strip_ascii_suffix_ignore_case(rest, "[[/row]]")?;
    let rest = rest.trim_end_matches(WIKIDOT_ROW_TRIM_CHARS);
    let rest = strip_ascii_suffix_ignore_case(rest, "[[/cell]]")
        .or_else(|| strip_ascii_suffix_ignore_case(rest, "[[/hcell]]"))?;
    let close_pos = rfind_ascii_ignore_case(rest, "[[/table]]")?;
    let split = close_pos + "[[/table]]".len();
    Some((&gap[..split], &gap[split..]))
}

pub(super) fn straddle_tail_surplus_closers(
    tail: &[Element<'_>],
) -> Option<(usize, usize)> {
    let text = concat_tail_text(tail)?;
    let mut rest = text.trim_matches(WIKIDOT_ROW_TRIM_CHARS);
    let mut cells = 0usize;
    let mut rows = 0usize;
    while !rest.is_empty() {
        if let Some(after) = strip_ascii_prefix_ignore_case(rest, "[[/cell]]")
            .or_else(|| strip_ascii_prefix_ignore_case(rest, "[[/hcell]]"))
        {
            cells += 1;
            rest = after.trim_start_matches(WIKIDOT_ROW_TRIM_CHARS);
        } else {
            let after = strip_ascii_prefix_ignore_case(rest, "[[/row]]")?;
            rows += 1;
            rest = after.trim_start_matches(WIKIDOT_ROW_TRIM_CHARS);
        }
    }
    Some((cells, rows))
}

pub(super) struct TrailingGapTableEjection {
    pub(super) head_offset: usize,
    pub(super) post_text: Option<String>,
    pub(super) post_tail: String,
}

pub(super) fn trailing_gap_table_ejection(
    gap: &str,
    tail: &[Element<'_>],
) -> Option<TrailingGapTableEjection> {
    let table_index = tail
        .iter()
        .position(|element| matches!(element, Element::Table(_)))?;
    let before = concat_tail_text(&tail[..table_index])?;
    let after = concat_tail_text(&tail[table_index + 1..])?;
    let after_trimmed = after.trim_matches(WIKIDOT_ROW_TRIM_CHARS);
    let mut splits: Vec<(&str, &str)> = Vec::new();
    splits.extend(split_nested_failed_table_trailing_gap(gap));
    let lower = gap.to_ascii_lowercase();
    let mut cursor = 0usize;
    while let Some(rel) = lower[cursor..].find("[[/table]]") {
        let pos = cursor + rel;
        let split = (
            &gap[..pos + "[[/table]]".len()],
            &gap[pos + "[[/table]]".len()..],
        );
        if !splits.contains(&split) {
            splits.push(split);
        }
        cursor = pos + 1;
    }
    for (pre_gap, post_tail) in splits {
        let Some(head_offset) = super::find_table_opener_in_cell(pre_gap) else {
            continue;
        };
        if before.trim_matches(WIKIDOT_ROW_TRIM_CHARS)
            != gap[..head_offset].trim_matches(WIKIDOT_ROW_TRIM_CHARS)
        {
            continue;
        }
        let post_tail_trimmed = post_tail.trim_matches(WIKIDOT_ROW_TRIM_CHARS);
        if !post_tail_trimmed.to_ascii_lowercase().ends_with("[[/row]]")
            || (after_trimmed != post_tail_trimmed
                && (after_trimmed.is_empty()
                    || !post_tail_trimmed.starts_with(after_trimmed)))
        {
            continue;
        }
        let post_core = strip_trailing_gap_closers(post_tail);
        let post_text = if post_core.is_empty() {
            None
        } else {
            Some(post_core.to_owned())
        };
        return Some(TrailingGapTableEjection {
            head_offset,
            post_text,
            post_tail: post_tail_trimmed.to_owned(),
        });
    }
    None
}

pub(super) fn push_ejection_post_text(
    ejected: &mut Vec<Element<'_>>,
    post_tail: &str,
    post_text: String,
) {
    let split = ["[[/cell]]", "[[/hcell]]"]
        .iter()
        .filter_map(|closer| {
            super::find_ignore_ascii_case(post_tail, closer)
                .map(|pos| (pos, closer.len()))
        })
        .min_by_key(|(pos, _)| *pos);
    let before = split.map_or(post_text.as_str(), |(pos, _)| {
        post_tail[..pos].trim_matches(WIKIDOT_ROW_TRIM_CHARS)
    });
    if !before.is_empty() {
        ejected.push(Element::Container(Container::new(
            ContainerType::Paragraph,
            vec![Element::Text(Cow::Owned(before.to_owned()))],
            AttributeMap::new(),
        )));
    }
    let bare = split.map_or("", |(pos, closer_len)| {
        strip_trailing_row_closers(&post_tail[pos + closer_len..])
    });
    if !bare.is_empty() {
        ejected.push(Element::Text(Cow::Owned(bare.to_owned())));
    }
}

fn strip_trailing_row_closers(text: &str) -> &str {
    let mut rest = text;
    loop {
        let trimmed = rest.trim_matches(WIKIDOT_ROW_TRIM_CHARS);
        match strip_ascii_suffix_ignore_case(trimmed, "[[/row]]") {
            Some(stripped) => rest = stripped,
            None => return trimmed,
        }
    }
}

fn concat_tail_text(tail: &[Element<'_>]) -> Option<String> {
    let mut text = String::new();
    for element in tail {
        match element {
            Element::Text(fragment) => text.push_str(fragment),
            Element::LineBreak => text.push('\n'),
            _ => return None,
        }
    }
    Some(text)
}

fn strip_trailing_gap_closers(source: &str) -> &str {
    let mut rest = source.trim_matches(WIKIDOT_ROW_TRIM_CHARS);
    loop {
        if let Some(before) = strip_ascii_suffix_ignore_case(rest, "[[/row]]") {
            rest = before.trim_end_matches(WIKIDOT_ROW_TRIM_CHARS);
        } else if let Some(before) = strip_ascii_suffix_ignore_case(rest, "[[/cell]]")
            .or_else(|| strip_ascii_suffix_ignore_case(rest, "[[/hcell]]"))
        {
            rest = before.trim_end_matches(WIKIDOT_ROW_TRIM_CHARS);
        } else {
            return rest;
        }
    }
}

/// REFCORR292 (#841): check whether `source` is a `[[/cell]]`/`[[/hcell]]`
/// followed by optional whitespace and `[[/row]]`.
pub(super) fn is_cell_row_closer_pair(source: &str) -> bool {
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
pub(super) fn split_trailing_text_before_cell_row_closer(
    gap: &str,
) -> Option<(&str, &str)> {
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
pub(super) fn strip_trailing_text_suffix(
    flat: &mut Vec<Element<'_>>,
    suffix: &str,
) -> bool {
    let start = flat
        .iter()
        .rposition(|el| !matches!(el, Element::Text(_)))
        .map_or(0, |idx| idx + 1);
    if start >= flat.len() {
        return false;
    }
    let mut combined = String::new();
    for el in &flat[start..] {
        let Element::Text(t) = el else {
            unreachable!();
        };
        combined.push_str(t);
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

pub(super) fn extract_leading_elements_before_cell_row_closer<'t>(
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
pub(super) fn first_stray_cell_closer_followed_by_blank_line(gap: &str) -> bool {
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
pub(super) fn build_nested_midtext_stray_closer_foster<'t>(
    gap: &str,
) -> Option<Vec<Element<'t>>> {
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
pub(super) fn match_outer_nested_failed_table_close_end(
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

fn has_unclosed_gap_container_opener(source: &str, name: &str) -> bool {
    let lower = source.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut opens = 0usize;
    for prefix in [format!("[[{name}"), format!("[[{name}_")] {
        let mut cursor = 0usize;
        while let Some(rel) = lower[cursor..].find(&prefix) {
            let pos = cursor + rel;
            let after = pos + prefix.len();
            if bytes
                .get(after)
                .is_some_and(|b| matches!(b, b']' | b' ' | b'\t' | b'\n' | b'\r'))
            {
                opens += 1;
            }
            cursor = after;
        }
    }
    let closes = lower.matches(&format!("[[/{name}]]")).count();
    opens > closes
}

fn trailing_block_container_closer_name(line: &str) -> Option<&'static str> {
    [
        ("div", "[[/div]]"),
        ("collapsible", "[[/collapsible]]"),
        ("=", "[[/=]]"),
        ("==", "[[/==]]"),
        ("<", "[[/<]]"),
        (">", "[[/>]]"),
        ("tab", "[[/tab]]"),
        ("tabview", "[[/tabview]]"),
    ]
    .iter()
    .find(|(_, tag)| line.eq_ignore_ascii_case(tag))
    .map(|(name, _)| *name)
}

pub(super) fn push_wikidot_trailing_gap_lines<'t>(
    gap: &str,
    preceding_source: &str,
    foster: &mut Vec<Element<'t>>,
    foster_has_inter_row: &mut bool,
    mut post_table_ejected: Option<&mut Vec<Element<'t>>>,
) {
    let trimmed = gap.trim_matches(WIKIDOT_ROW_TRIM_CHARS);
    let mut gap_elements = Vec::new();
    let mut had_block_container_close = gap_starts_with_blank_line(gap);
    let mut skipped_inline_close = false;
    for line in trimmed.split('\n') {
        let line = line.trim_end_matches('\r');
        let line_trimmed = line.trim_matches([' ', '\t']);
        if let Some(name) = trailing_block_container_closer_name(line_trimmed)
            && has_unclosed_gap_container_opener(preceding_source, name)
        {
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

pub(super) fn gap_starts_with_blank_line(gap_source: &str) -> bool {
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

pub(super) fn has_unclosed_block_opener(source: &str, name: &str) -> bool {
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

pub(super) fn rescue_straddle_tail<'t>(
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

pub(super) fn wikidot_table_unclosed_explicit_list_item(
    table_source: &str,
) -> Option<(bool, bool)> {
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

pub(super) fn wikidot_skip_blank_line_prefix(s: &str) -> Option<usize> {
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

fn advance_probe_to_byte(probe: &mut Parser<'_, '_>, target: usize) -> Option<()> {
    while probe.current().span_start() < target {
        if probe.current().token == Token::InputEnd {
            return None;
        }
        probe.step().ok()?;
    }
    (probe.current().span_start() == target).then_some(())
}

pub(super) fn consume_wikidot_post_table_crossed_explicit_list_tail<'r, 't>(
    parser: &mut Parser<'r, 't>,
    is_ol: bool,
    is_scored: bool,
) -> Option<(Element<'t>, Vec<ParseError>)>
where
    'r: 't,
{
    let full = parser.full_text().inner();
    let start = parser.current().span_start();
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
    advance_probe_to_byte(&mut probe, tail_start)?;

    let mut elements = Vec::new();
    let mut errors = Vec::new();
    let mut saw_tail = false;
    {
        let mut wrap = ParserWrap::new(&mut probe, AcceptsPartial::None);
        while wrap.current().span_start() < li_close_start {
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
            let before = wrap.current().span_start();
            let Ok(parsed) = crate::parsing::consume::consume(&mut wrap) else {
                return None;
            };
            let (items, mut item_errors, paragraph_safe) = parsed.into();
            if !paragraph_safe || wrap.current().span_start() == before {
                return None;
            }
            errors.append(&mut item_errors);
            elements.extend(items);
            saw_tail = true;
        }
    }
    if !saw_tail || probe.current().span_start() != li_close_start {
        return None;
    }
    advance_probe_to_byte(&mut probe, para_start)?;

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
                    unreachable!();
                }
                continue;
            }
            let before = wrap.current().span_start();
            let Ok(parsed) = crate::parsing::consume::consume(&mut wrap) else {
                return None;
            };
            let (items, mut item_errors, paragraph_safe) = parsed.into();
            if !paragraph_safe || wrap.current().span_start() == before {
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

pub(super) fn consume_wikidot_post_table_spaced_paragraph<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<(Element<'t>, Vec<ParseError>)>
where
    'r: 't,
{
    if parser.shared.store.cursor.borrow().in_spaced_tail.get() {
        return None;
    }
    struct Guard<'t>(std::rc::Rc<crate::parsing::parser::ParserShared<'t>>);
    impl Drop for Guard<'_> {
        fn drop(&mut self) {
            self.0.store.cursor.borrow().in_spaced_tail.set(false);
        }
    }
    parser.shared.store.cursor.borrow().in_spaced_tail.set(true);
    let _guard = Guard(std::rc::Rc::clone(&parser.shared));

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
                unreachable!();
            }
            continue;
        }
        let before = tail_wrap.current().span_start();
        let Ok(parsed) = crate::parsing::consume::consume(&mut tail_wrap) else {
            return None;
        };
        let (items, mut item_errors, paragraph_safe) = parsed.into();
        if !paragraph_safe {
            return None;
        }
        if tail_wrap.current().span_start() == before {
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

#[cfg(test)]
mod coverage_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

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

    fn paragraph(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Container::new(
            ContainerType::Paragraph,
            elements,
            AttributeMap::new(),
        ))
    }

    #[test]
    fn trim_and_closer_helpers_cover_guard_branches() {
        assert_eq!(
            count_leading_row_closers(&[Element::AnchorName(cow!("anchor"))]),
            0
        );
        assert_eq!(count_leading_row_closers(&[text!("[[/row]]")]), 1);

        let mut tail = vec![text!("   "), text!("x")];
        trim_inter_row_gap(&mut tail);
        assert_eq!(tail, vec![text!("x")]);

        let mut tail = vec![text!("  x  ")];
        trim_inter_row_gap(&mut tail);
        assert_eq!(tail, vec![text!("x")]);

        assert_eq!(strip_trailing_container_closer("x", Some("[[tab]]")), None);
        assert_eq!(strip_trailing_sibling_cell("[[cellX]]"), None);
        assert_eq!(
            strip_trailing_sibling_cell("[[cell]]a[[/cell]]tail"),
            Some("tail")
        );

        assert!(!is_trailing_cell_row_closers("[[/div]]", None));
        assert!(is_trailing_cell_row_closers(
            "[[/cell]][[/div]][[/row]]",
            None
        ));
        assert!(is_trailing_cell_row_closers(
            "[[/cell]][[cell]]x[[/cell]][[/row]]",
            None
        ));

        assert!(has_enclosing_table_closers_after("abc", 0, 0));
        assert!(!has_enclosing_table_closers_after("abc", 99, 1));
        assert!(!has_enclosing_table_closers_after("abc", 0, 1));
        assert!(has_enclosing_table_closers_after(
            "[[/cell]][[/row]][[/table]]",
            0,
            1
        ));

        assert!(has_table_structure_opener("[[row]]"));
        assert!(!has_table_structure_opener("plain"));

        assert_eq!(
            split_trailing_text_before_cell_row_closer("[[/cell]][[/row]]"),
            None
        );
        assert!(
            split_trailing_text_before_cell_row_closer("lead[[/cell]][[/row]]").is_some()
        );

        let mut flat = vec![text!("a[[/row]]")];
        assert!(strip_trailing_text_suffix(&mut flat, "[[/row]]"));
        assert_eq!(flat, vec![text!("a")]);

        let mut flat = vec![text!("abc")];
        assert!(!strip_trailing_text_suffix(&mut flat, "[[/row]]"));
        assert_eq!(flat, vec![text!("abc")]);

        let extracted = extract_leading_elements_before_cell_row_closer(vec![
            text!("a"),
            paragraph(vec![text!("b")]),
            text!("[[/cell]][[/row]]"),
        ]);
        assert!(!extracted.is_empty());

        let full = "[[/cell]][[/row]][[/table]]";
        assert_eq!(
            match_outer_nested_failed_table_close_end(full, 0),
            Some(full.len())
        );
        assert_eq!(match_outer_nested_failed_table_close_end(full, 99), None);

        let mut ejected = Vec::new();
        let mut foster = Vec::new();
        let mut inter_row = false;
        push_wikidot_trailing_gap_lines(
            "[[/a]]\nplain",
            "",
            &mut foster,
            &mut inter_row,
            Some(&mut ejected),
        );
        assert_eq!(ejected.len(), 1);
        assert!(inter_row);

        assert_eq!(
            wikidot_table_unclosed_explicit_list_item("[[ul]][[xabcdef"),
            None
        );
        assert_eq!(wikidot_skip_blank_line_prefix(" \t\n \t\nx"), Some(6));
        assert_eq!(wikidot_skip_blank_line_prefix("\n\n"), None);
    }

    #[test]
    fn collapse_blank_lines_covers_two_and_many_segments() {
        let mut elements = vec![text!("a"), Element::LineBreak, text!("b")];
        collapse_wikidot_tableadv_blank_lines(&mut elements, Some("a\n\nb"));
        assert_eq!(elements, vec![text!("a"), text!("b")]);

        let mut elements = vec![
            text!("a"),
            Element::LineBreak,
            text!("b"),
            Element::LineBreak,
            text!("c"),
        ];
        collapse_wikidot_tableadv_blank_lines(&mut elements, Some("a\n\nb\n\nc"));
        assert!(elements.iter().any(|el| matches!(
            el,
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph
        )));
        assert_eq!(elements.last(), Some(&text!("c")));
    }

    #[test]
    fn crossed_explicit_list_tail_helpers_cover_success_and_guards() {
        with_parser_mut("\n\nx[[/li]][[/ul]]\n\ny", |parser| {
            assert!(
                consume_wikidot_post_table_crossed_explicit_list_tail(
                    parser, false, false
                )
                .is_some()
            );
        });
        with_parser_mut("\n\nx[[/li]][[/ul]]\n\ny", |parser| {
            assert!(
                consume_wikidot_post_table_crossed_explicit_list_tail(
                    parser, false, true
                )
                .is_some()
            );
        });
        with_parser_mut("\n\nx[[/li]][[/ol]]\n\ny", |parser| {
            assert!(
                consume_wikidot_post_table_crossed_explicit_list_tail(
                    parser, true, false
                )
                .is_some()
            );
        });
        with_parser_mut("\n\n[[/li]][[/ul]]\n\ny", |parser| {
            assert!(
                consume_wikidot_post_table_crossed_explicit_list_tail(
                    parser, false, false
                )
                .is_none()
            );
        });
        with_parser_mut("\n\n[[/cell]]x[[/li]][[/ul]]\n\ny", |parser| {
            let _ = consume_wikidot_post_table_crossed_explicit_list_tail(
                parser, false, false,
            );
        });
        with_parser_mut("\n\n[[div]]x[[/li]][[/ul]]\n\ny", |parser| {
            let _ = consume_wikidot_post_table_crossed_explicit_list_tail(
                parser, false, false,
            );
        });
        with_parser_mut("\n\nx[[/li]][[/ul]]\n\ny\nz", |parser| {
            assert!(
                consume_wikidot_post_table_crossed_explicit_list_tail(
                    parser, false, false
                )
                .is_some()
            );
        });
    }

    #[test]
    fn spaced_paragraph_helpers_cover_guard_and_empty_paths() {
        with_parser_mut(" \n x", |parser| {
            parser.shared.store.cursor.borrow().in_spaced_tail.set(true);
            assert!(consume_wikidot_post_table_spaced_paragraph(parser).is_none());
            parser
                .shared
                .store
                .cursor
                .borrow()
                .in_spaced_tail
                .set(false);
        });
        with_parser_mut(" \n x", |parser| {
            assert!(consume_wikidot_post_table_spaced_paragraph(parser).is_some());
        });
        with_parser_mut(" \n", |parser| {
            assert!(consume_wikidot_post_table_spaced_paragraph(parser).is_none());
        });
        with_parser_mut(" \n [[div]]x[[/div]]", |parser| {
            let _ = consume_wikidot_post_table_spaced_paragraph(parser);
        });
    }

    #[test]
    fn residual_post_table_helper_branches() {
        assert!(!has_table_structure_opener("[[tablex"));
        assert!(has_table_structure_opener("[[cell "));

        let extracted = extract_leading_elements_before_cell_row_closer(vec![
            paragraph(vec![text!("a")]),
            paragraph(vec![text!("b")]),
        ]);
        assert!(extracted.len() >= 2);

        assert_eq!(
            match_outer_nested_failed_table_close_end("[[/cell]]x[[/row]][[/table]]", 0),
            None
        );

        let mut foster = Vec::new();
        let mut inter_row = false;
        push_wikidot_trailing_gap_lines(
            "[[/a]]\nplain",
            "",
            &mut foster,
            &mut inter_row,
            None,
        );
        assert!(!foster.is_empty());
    }

    #[test]
    fn residual_post_table_consume_shapes() {
        for source in [
            "\n\n@@x[[/li]][[/ul]]@@\n\ny",
            "\n\n[[span]][[/li]][[/ul]]\n\ny",
            "\n\nx[[/li]][[/ul]]\n\n\u{5b}\u{5b}div]]y[[/div]]",
            "\n\nx[[/li]][[/ul]]\n\n\\\ny",
            "\n\nx[[/li]][[/ul]]\n\n\\\r\ny",
        ] {
            with_parser_mut(source, |parser| {
                let _ = consume_wikidot_post_table_crossed_explicit_list_tail(
                    parser, false, false,
                );
            });
        }
        for source in [" \n [[span]]x", " \n \\", " \n @@x", " \n [[div]]x"] {
            with_parser_mut(source, |parser| {
                let _ = consume_wikidot_post_table_spaced_paragraph(parser);
            });
        }
    }

    #[test]
    fn crossed_list_tail_heading_and_break_only_guards() {
        with_parser_mut(
            "\n\n+ h\n\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n\ny",
            |parser| {
                assert!(
                    consume_wikidot_post_table_crossed_explicit_list_tail(
                        parser, false, false
                    )
                    .is_none()
                );
            },
        );
        with_parser_mut(
            "\n\n\\\n\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n\ny",
            |parser| {
                assert!(
                    consume_wikidot_post_table_crossed_explicit_list_tail(
                        parser, false, false
                    )
                    .is_none()
                );
            },
        );
    }

    #[test]
    fn post_table_error_and_break_only_paths() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let limit_cases = [
            ("\n\nx\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n\ny", 0, false),
            (
                "\n\nx\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n\n\u{5b}\u{5b}div]]\n\u{5b}\u{5b}div]]\n\u{5b}\u{5b}div]]\nx\n\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/div]]",
                1,
                false,
            ),
            (
                " \n \u{5b}\u{5b}div]]\n\u{5b}\u{5b}div]]\nx\n\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/div]]",
                1,
                true,
            ),
        ];
        for (source, limit, spaced) in limit_cases {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new_with_recursion_limit_and_user_info(
                &tokenization,
                &page_info,
                &settings,
                limit,
                &crate::render::SHARED_HANDLE,
            );
            parser
                .step()
                .expect("first token should follow input start");
            if spaced {
                assert!(
                    consume_wikidot_post_table_spaced_paragraph(&mut parser).is_none(),
                    "{source:?} {limit}"
                );
            } else {
                assert!(
                    consume_wikidot_post_table_crossed_explicit_list_tail(
                        &mut parser,
                        false,
                        false,
                    )
                    .is_none(),
                    "{source:?} {limit}"
                );
            }
        }
        with_parser_mut(
            "\n\nx\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n\n\\\n",
            |parser| {
                assert!(
                    consume_wikidot_post_table_crossed_explicit_list_tail(
                        parser, false, false
                    )
                    .is_none()
                );
            },
        );
    }

    #[test]
    fn advance_probe_to_byte_covers_exact_misaligned_and_eof() {
        with_parser_mut("hello world", |parser| {
            let mut exact = parser.clone();
            assert_eq!(advance_probe_to_byte(&mut exact, 6), Some(()));
            let mut misaligned = parser.clone();
            assert_eq!(advance_probe_to_byte(&mut misaligned, 2), None);
            let mut past_eof = parser.clone();
            assert_eq!(advance_probe_to_byte(&mut past_eof, 99), None);
        });
    }

    #[test]
    fn spaced_paragraph_returns_none_on_zero_width_consume_b50() {
        let base = crate::tokenize("  x");
        let tokens = base.with_tokens(vec![
            ExtractedToken {
                token: Token::InputStart,
                slice: "",
                span: 0..0,
            },
            ExtractedToken {
                token: Token::Whitespace,
                slice: " ",
                span: 0..1,
            },
            ExtractedToken {
                token: Token::LineBreak,
                slice: " ",
                span: 1..2,
            },
            ExtractedToken {
                token: Token::Whitespace,
                slice: "",
                span: 2..2,
            },
            ExtractedToken {
                token: Token::Identifier,
                slice: "x",
                span: 2..3,
            },
            ExtractedToken {
                token: Token::InputEnd,
                slice: "",
                span: 3..3,
            },
        ]);
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut parser = Parser::new(&tokens, &info, &settings);
        parser.step().expect("advance past InputStart");
        assert!(consume_wikidot_post_table_spaced_paragraph(&mut parser).is_none());
    }
}
