/*
 * parsing/rule/impls/block/blocks/tabs.rs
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

use super::super::mapping::get_block_rule_with_name_for_layout;
use super::prelude::*;
use super::trim_wikidot_trailing_explicit_list_break;
use crate::parsing::ParserWrap;
use crate::parsing::collect::{
    consume_iftags_segment_fused, consume_valid_comment, iftags_segment_fused,
    is_table_column_token,
};
use crate::parsing::consume::consume;
use crate::parsing::paragraph::{ParagraphStack, gather_paragraphs};
use crate::parsing::parser::block_pairs::WikidotBlockKind;
use crate::parsing::parser::{QuoteBodyLineStatus, QuoteEscapedUnit, RowSuffixCut};
use crate::parsing::rule::impls::block::parser::WikidotHeadSpaceRegion;
use crate::tree::{
    AcceptsPartial, AttributeMap, Container, ContainerType, LinkLabel, LinkLocation,
    PartialElement, Tab, TabViewItem, WikidotRowCut,
};
use std::rc::Rc;

struct TabviewCellYieldGuard<'t> {
    shared: Rc<crate::parsing::parser::ParserShared<'t>>,
    prev_active: bool,
    prev_yielded: bool,
}

impl<'t> TabviewCellYieldGuard<'t> {
    fn enter(parser: &Parser<'_, 't>) -> Self {
        let cursor = parser.shared.store.cursor.borrow();
        let prev_active = cursor.tabview_yield_on_table_cell.replace(true);
        let prev_yielded = cursor.tabview_yielded_on_table_cell.replace(false);
        Self {
            shared: Rc::clone(&parser.shared),
            prev_active,
            prev_yielded,
        }
    }
}

impl Drop for TabviewCellYieldGuard<'_> {
    fn drop(&mut self) {
        let cursor = self.shared.store.cursor.borrow();
        cursor.tabview_yield_on_table_cell.set(self.prev_active);
        cursor.tabview_yielded_on_table_cell.set(self.prev_yielded);
    }
}

/// REFCORR205 (#479, `rc205-10`): detect when a `[[tabview]]` inside an
/// enclosing advanced table cell contains an unclosed `[[table]]` with a
/// `[[/cell]]`/`[[/hcell]]` closer before `[[/tabview]]`, so `[[tab]]` and
/// `[[tabview]]` yield to the enclosing table cell boundary instead of
/// swallowing the inner closer as literal text.
fn wikidot_tabview_has_unclosed_table_cell_yield(
    source: &str,
    body_start: usize,
    closer_byte: usize,
) -> bool {
    let Some(slice) = source.get(body_start..closer_byte) else {
        return false;
    };
    let bytes = slice.as_bytes();
    let mut cursor = 0usize;
    let mut table_depth = 0usize;
    let mut saw_cell_close_in_table = false;
    while cursor + 4 <= bytes.len() {
        if bytes[cursor] == b'[' && bytes[cursor + 1] == b'[' {
            let rest = &slice[cursor + 2..];
            if let Some(end_rel) = rest.find("]]") {
                let tag = rest[..end_rel].trim();
                let lower = tag.to_ascii_lowercase();
                if lower == "/table" {
                    table_depth = table_depth.saturating_sub(1);
                } else if lower == "table"
                    || lower
                        .strip_prefix("table")
                        .is_some_and(|tail| tail.starts_with(char::is_whitespace))
                {
                    table_depth += 1;
                } else if table_depth > 0 && matches!(lower.as_str(), "/cell" | "/hcell")
                {
                    saw_cell_close_in_table = true;
                }
                cursor += 2 + end_rel + 2;
                continue;
            }
        }
        cursor += 1;
    }
    table_depth > 0 && saw_cell_close_in_table
}

fn wikidot_at_table_cell_close<'r, 't>(parser: &Parser<'r, 't>) -> bool {
    parser.current().token == Token::LeftBlockEnd
        && parser.wikidot_ancestor_boundary_accepts_table_cell_end()
}

fn wikidot_at_block_closer_named<'r, 't>(
    parser: &Parser<'r, 't>,
    names: &[&str],
) -> bool {
    if parser.current().token != Token::LeftBlockEnd {
        return false;
    }
    let mut probe = parser.clone();
    probe
        .get_end_block()
        .is_ok_and(|name| names.iter().any(|n| name.eq_ignore_ascii_case(n)))
}

fn wikidot_at_tab_or_table_cell_close<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<bool, ParseError> {
    Ok(wikidot_at_table_cell_close(parser)
        || wikidot_at_block_closer_named(parser, BLOCK_TAB.accepts_names))
}

pub const BLOCK_TABVIEW: BlockRule = BlockRule {
    kind: BlockKind::TabView,
    name: "block-tabview",
    accepts_names: &["tabview", "tabs"],
    accepts_star: false,
    accepts_score: false,
    accepts_newlines_outside_body: true,
    parse_fn: parse_tabview,
};

pub const BLOCK_TAB: BlockRule = BlockRule {
    kind: BlockKind::Tab,
    name: "block-tab",
    accepts_names: &["tab"],
    accepts_star: false,
    accepts_score: false,
    accepts_newlines_outside_body: true,
    parse_fn: parse_tab,
};

fn wikidot_quote_opener_at_row_start(source: &str, opener_start: usize) -> bool {
    let line_start = source[..opener_start]
        .rfind('\n')
        .map_or(0, |offset| offset + 1);
    let mut prefix = &source[line_start..opener_start];
    let mut saw_quote = false;
    while let Some(rest) = prefix.strip_prefix('>') {
        saw_quote = true;
        prefix = rest.strip_prefix(' ').unwrap_or(rest);
    }
    saw_quote && prefix.is_empty()
}

fn close_content_run<'t>(
    run: &mut Vec<Element<'t>>,
    items: &mut Vec<TabViewItem<'t>>,
    runs: &mut usize,
    pop_trailing: bool,
) {
    if pop_trailing {
        while matches!(run.last(), Some(element) if element.is_whitespace()) {
            run.pop();
        }
    }
    if !run.is_empty() {
        let close_only = !pop_trailing
            && run.iter().all(|element| {
                element.is_whitespace()
                    || matches!(
                        element,
                        Element::LineBreak
                            | Element::Partial(PartialElement::WikidotBlockClose(_))
                    )
            });
        if !close_only {
            *runs += 1;
        }
        items.push(TabViewItem::Content(std::mem::take(run)));
    }
    run.clear();
}

fn split_tabview_row_suffix<'t>(items: &mut Vec<TabViewItem<'t>>) -> bool {
    let mut split_tail = None;
    let mut remove_empty_content = false;
    if let Some(TabViewItem::Content(content)) = items.last_mut()
        && let Some(index) =
            crate::parsing::rule::impls::wikidot_row_suffix_start_index(content)
    {
        let mut tail = content.split_off(index);
        pop_trailing_tab_tail_break(&mut tail);
        remove_empty_content = content.is_empty();
        split_tail = Some(tail);
    }
    if let Some(tail) = split_tail {
        if remove_empty_content {
            items.pop();
        }
        items.push(TabViewItem::Content(vec![tabview_tail_element(tail)]));
        true
    } else {
        false
    }
}

fn wikidot_failed_tab_gap_valid(lower: &[u8], start: usize, end: usize) -> bool {
    lower[start..end]
        .iter()
        .all(|byte| matches!(byte, b' ' | b'\t' | b'\n' | b'\r'))
}

fn wikidot_find_failed_opener(lower: &[u8], from: usize) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize)> = None;
    for pattern in [b"[[tab ]]" as &[u8], b"[[tab\n]]"] {
        let mut offset = from;
        while offset + pattern.len() <= lower.len() {
            if &lower[offset..offset + pattern.len()] == pattern {
                if best.is_none_or(|(found, _)| offset < found) {
                    best = Some((offset, offset + pattern.len()));
                }
                break;
            }
            offset += 1;
        }
    }

    let mut offset = from;
    while offset + 5 <= lower.len() {
        if &lower[offset..offset + 5] == b"[[tab"
            && matches!(lower.get(offset + 5), Some(b' ' | b'\t' | b'\n' | b']'))
        {
            let mut cursor = offset + 5;
            let mut lone = false;
            while cursor < lower.len() {
                if lower[cursor] == b']' {
                    if lower.get(cursor + 1) == Some(&b']') {
                        if lone {
                            let end = cursor + 2;
                            if best.is_none_or(|(found, _)| offset < found) {
                                best = Some((offset, end));
                            }
                        }
                        break;
                    }
                    lone = true;
                }
                cursor += 1;
            }
        }
        offset += 1;
    }
    best
}

fn wikidot_find_leading_opener(lower: &[u8], from: usize) -> Option<(usize, usize)> {
    let mut offset = from;
    while offset + 7 <= lower.len() {
        if lower[offset] == b'['
            && lower[offset + 1] == b'['
            && matches!(lower[offset + 2], b' ' | b'\t')
        {
            let mut cursor = offset + 2;
            while cursor < lower.len() && matches!(lower[cursor], b' ' | b'\t') {
                cursor += 1;
            }
            if lower[cursor..].starts_with(b"tab") {
                let mut end = cursor + 3;
                while end < lower.len()
                    && !matches!(lower[end], b'\n' | b'\r' | b'[' | b']')
                {
                    end += 1;
                }
                if lower[end..].starts_with(b"]]") {
                    return Some((offset, end + 2));
                }
            }
        }
        offset += 1;
    }
    None
}

fn wikidot_find_tab_closer(lower: &[u8], from: usize) -> Option<usize> {
    let pattern = b"[[/tab]]" as &[u8];
    let mut offset = from;
    while offset + pattern.len() <= lower.len() {
        if &lower[offset..offset + pattern.len()] == pattern {
            return Some(offset);
        }
        offset += 1;
    }
    None
}

fn wikidot_failed_tab_push_link_target(joined: &mut String, link: &LinkLocation) {
    match link {
        LinkLocation::Url(url) => joined.push_str(url),
        LinkLocation::Page(page) => {
            joined.push_str(&page.page);
            if let Some(extra) = &page.extra {
                joined.push_str(extra);
            }
        }
    }
}

fn wikidot_tabview_failed_content_gate(items: &[TabViewItem]) -> bool {
    let tab_count = items
        .iter()
        .filter(|item| matches!(item, TabViewItem::Tab(_)))
        .count();
    let last_tab = items
        .iter()
        .rposition(|item| matches!(item, TabViewItem::Tab(_)));
    let content_after_last_tab = match last_tab {
        Some(index) => items[index + 1..]
            .iter()
            .any(|item| matches!(item, TabViewItem::Content(_))),
        None => false,
    };
    let mut singles = 0usize;
    let mut inside: Option<bool> = None;
    for item in items {
        let TabViewItem::Content(content) = item else {
            continue;
        };
        let mut joined = String::new();
        for element in content {
            match element {
                Element::Text(text) => joined.push_str(text),
                Element::LineBreak => joined.push('\n'),
                Element::Link { link, label, .. } => {
                    joined.push('[');
                    wikidot_failed_tab_push_link_target(&mut joined, link);
                    joined.push(' ');
                    match label.as_ref() {
                        LinkLabel::Text(text)
                        | LinkLabel::TextPreservingNul(text)
                        | LinkLabel::Slug(text)
                        | LinkLabel::Title(text) => {
                            joined.push_str(text);
                        }
                        LinkLabel::Url | LinkLabel::Page => {
                            wikidot_failed_tab_push_link_target(&mut joined, link);
                        }
                    }
                    joined.push(']');
                }
                _ => joined.push('\0'),
            }
        }
        let lower = joined.to_ascii_lowercase();
        let bytes = lower.as_bytes();
        let mut pos = 0usize;
        loop {
            if inside.is_some() {
                match wikidot_find_tab_closer(bytes, pos) {
                    Some(close) => {
                        pos = close + 8;
                        inside = None;
                    }
                    None => break,
                }
            } else {
                let single = wikidot_find_failed_opener(bytes, pos);
                let leading = wikidot_find_leading_opener(bytes, pos);
                let next_opener = match (single, leading) {
                    (Some((open, _end)), Some((start, end2))) if start < open => {
                        Some((start, end2, true))
                    }
                    (Some((open, end)), _) => Some((open, end, false)),
                    (None, Some((start, end))) => Some((start, end, true)),
                    (None, None) => None,
                };
                let next_closer = wikidot_find_tab_closer(bytes, pos);
                match (next_opener, next_closer) {
                    (None, None) => {
                        if !wikidot_failed_tab_gap_valid(bytes, pos, bytes.len()) {
                            return false;
                        }
                        break;
                    }
                    (None, Some(close)) => {
                        if !wikidot_failed_tab_gap_valid(bytes, pos, close) {
                            return false;
                        }
                        pos = close + 8;
                    }
                    (Some((open, end, leading)), None) => {
                        if !wikidot_failed_tab_gap_valid(bytes, pos, open) {
                            return false;
                        }
                        pos = end;
                        inside = Some(leading);
                        if !leading {
                            singles += 1;
                        }
                    }
                    (Some((open, end, leading)), Some(close)) => {
                        if close < open {
                            if !wikidot_failed_tab_gap_valid(bytes, pos, close) {
                                return false;
                            }
                            pos = close + 8;
                        } else {
                            if !wikidot_failed_tab_gap_valid(bytes, pos, open) {
                                return false;
                            }
                            pos = end;
                            inside = Some(leading);
                            if !leading {
                                singles += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    match inside {
        Some(true) => false,
        Some(false) => tab_count > 0 && !content_after_last_tab,
        None => tab_count > 0 || singles > 0,
    }
}

/// The first significant construct of a Wikidot tabview body must be a tab
/// head: live literalizes the whole view when prose or a stray closer comes
/// first, even though an attached `[[/tabview]]` closer follows later. The
/// probe predictions this rule was frozen against live in
/// `co-parse/work/b19-predictions2.json` (q2, q6).
fn wikidot_tabview_body_starts_with_tab_head<'r, 't>(parser: &Parser<'r, 't>) -> bool {
    let mut probe = parser.clone();
    loop {
        match probe.current().token {
            Token::Whitespace
            | Token::LineBreak
            | Token::ParagraphBreak
            | Token::InputStart
            | Token::DiscardedControl => {
                if probe.step().is_err() {
                    return false;
                }
            }
            Token::LeftComment => {
                let mut comment = probe.clone();
                if consume_valid_comment(&mut comment).is_err() {
                    return false;
                }
                probe.update(&comment);
            }
            Token::LeftBlock | Token::LeftBlockStar => {
                let source = probe.full_text().inner();
                let start = probe.current().span_start();
                let rest = source[start + 2..].trim_start_matches([' ', '\t']);
                let name_len = rest
                    .find(|character: char| {
                        !character.is_ascii_alphanumeric() && character != '_'
                    })
                    .unwrap_or(rest.len());
                if rest[..name_len].eq_ignore_ascii_case("iftags") {
                    if let Some(elision) = parser.wikidot_iftags_elision_at(start) {
                        while probe.current().token != Token::InputEnd
                            && probe.current().span_start() < elision.end
                        {
                            if probe.step().is_err() {
                                return false;
                            }
                        }
                        continue;
                    }
                    while !matches!(
                        probe.current().token,
                        Token::RightBlock | Token::InputEnd
                    ) {
                        if probe.step().is_err() {
                            return false;
                        }
                    }
                    if probe.current().token == Token::RightBlock && probe.step().is_err()
                    {
                        return false;
                    }
                    continue;
                }
                return rest[..name_len].eq_ignore_ascii_case("tab");
            }
            Token::LeftBlockEnd => {
                let source = probe.full_text().inner();
                let start = probe.current().span_start();
                let rest = source[start + 3..].trim_start_matches([' ', '\t']);
                let name_len = rest
                    .find(|character: char| {
                        !character.is_ascii_alphanumeric() && character != '_'
                    })
                    .unwrap_or(rest.len());
                if rest[..name_len].eq_ignore_ascii_case("iftags") {
                    while !matches!(
                        probe.current().token,
                        Token::RightBlock | Token::InputEnd
                    ) {
                        if probe.step().is_err() {
                            return false;
                        }
                    }
                    if probe.current().token == Token::RightBlock && probe.step().is_err()
                    {
                        return false;
                    }
                    continue;
                }
                return false;
            }
            _ => return false,
        }
    }
}

fn element_is_plain_prose(element: &Element<'_>) -> bool {
    match element {
        Element::Text(_) | Element::LineBreak | Element::LineBreaks(_) => true,
        Element::Container(container)
            if container.ctype() == ContainerType::Paragraph =>
        {
            container.elements().iter().all(element_is_plain_prose)
        }
        _ => false,
    }
}

type RelocatedTabProse<'t> =
    (Vec<TabViewItem<'t>>, usize, Vec<(usize, Vec<Element<'t>>)>);

fn relocate_ejected_tab_prose<'t>(
    items: Vec<TabViewItem<'t>>,
    remote_ordinals: &[usize],
) -> RelocatedTabProse<'t> {
    let mut kept = Vec::new();
    let mut splices = Vec::new();
    let mut ordinal = 0usize;
    let mut remote_seen = 0usize;
    let mut runs = 0usize;
    for item in items {
        match item {
            TabViewItem::Content(content)
                if content.iter().all(element_is_plain_prose) =>
            {
                let mut inline = prose_line(content);
                if remote_seen > 0 && !inline.is_empty() {
                    inline.insert(0, Element::Text(std::borrow::Cow::Borrowed("\n")));
                }
                if !inline.is_empty() {
                    splices.push((remote_seen, inline));
                }
            }
            TabViewItem::Content(content) => {
                runs += 1;
                kept.push(TabViewItem::Content(content));
            }
            TabViewItem::Tab(tab) => {
                if remote_ordinals.contains(&ordinal) {
                    remote_seen += 1;
                }
                ordinal += 1;
                kept.push(TabViewItem::Tab(tab));
            }
            other => kept.push(other),
        }
    }
    (kept, runs, splices)
}

fn prose_line<'t>(content: Vec<Element<'t>>) -> Vec<Element<'t>> {
    let mut inline = Vec::new();
    for element in content {
        match element {
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph =>
            {
                inline.extend(Vec::<Element<'t>>::from(*container));
            }
            other => inline.push(other),
        }
    }
    while matches!(
        inline.last(),
        Some(Element::LineBreak | Element::LineBreaks(_))
    ) {
        inline.pop();
    }
    if !inline.is_empty() {
        inline.push(Element::LineBreak);
    }
    inline
}

fn tabview_tail_element<'t>(mut tail: Vec<Element<'t>>) -> Element<'t> {
    if matches!(tail.last(), Some(Element::LineBreak)) {
        tail.pop();
    }
    let mut attributes = AttributeMap::new();
    attributes.insert_raw(cow!(crate::tree::WIKIDOT_TABVIEW_TAIL_MARKER), cow!(""));
    Element::Container(Box::new(Container::new(
        ContainerType::Div,
        tail,
        attributes,
    )))
}

fn wikidot_tab_starts_with_scored_anchor(source: &str, start: usize) -> bool {
    let rest = source
        .get(start..)
        .unwrap_or("")
        .trim_start_matches([' ', '\t', '\r', '\n']);
    let bytes = rest.as_bytes();
    bytes.len() >= 5
        && bytes[0] == b'['
        && bytes[1] == b'['
        && bytes[2].eq_ignore_ascii_case(&b'a')
        && bytes[3] == b'_'
        && matches!(bytes[4], b' ' | b'\t' | b'\r' | b'\n' | b']')
}

fn wikidot_tab_scored_anchor_unwraps_before(element: &Element<'_>) -> bool {
    match element {
        Element::Collapsible { .. } | Element::Code(_) | Element::HorizontalRule => true,
        Element::Container(container) => matches!(
            container.ctype(),
            ContainerType::Note
                | ContainerType::Div
                | ContainerType::Header(_)
                | ContainerType::Blockquote
        ),
        _ => false,
    }
}

fn is_single_scored_anchor_elements(items: &[Element<'_>]) -> bool {
    if matches!(items, [Element::Anchor { .. }]) {
        return true;
    }
    if items.len() < 2 {
        return false;
    }
    let first_scored_open = matches!(
        items.first(),
        Some(Element::Partial(PartialElement::InlineAnchorOpen(attrs, _)))
            if attrs
                .get()
                .contains_key(crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE)
    );
    let last_close = matches!(
        items.last(),
        Some(Element::Partial(PartialElement::InlineAnchorClose(_)))
    );
    if !first_scored_open || !last_close {
        return false;
    }
    let mut depth = 0usize;
    for (idx, item) in items.iter().enumerate() {
        match item {
            Element::Partial(PartialElement::InlineAnchorOpen(..)) => depth += 1,
            Element::Partial(PartialElement::InlineAnchorClose(_)) => {
                depth = depth.saturating_sub(1);
                if depth == 0 && idx + 1 != items.len() {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0
}

fn normalize_wikidot_tab_leading_scored_anchor<'t>(
    source: &str,
    tab_body_start: usize,
    elements: &mut Vec<Element<'t>>,
) {
    if elements.len() < 2
        || !wikidot_tab_starts_with_scored_anchor(source, tab_body_start)
    {
        return;
    }
    let mut unwrap_inner = None;
    {
        let (first_slice, rest) = elements.split_at_mut(1);
        let Element::Container(first_container) = &mut first_slice[0] else {
            return;
        };
        if first_container.ctype() != ContainerType::Paragraph
            || !is_single_scored_anchor_elements(first_container.elements())
        {
            return;
        }
        let second = &mut rest[0];
        if wikidot_tab_scored_anchor_unwraps_before(second) {
            unwrap_inner = Some(std::mem::take(first_container.elements_mut()));
        } else if let Element::Container(second_container) = second
            && second_container.ctype() == ContainerType::Paragraph
        {
            let first_inner = std::mem::take(first_container.elements_mut());
            second_container.elements_mut().splice(0..0, first_inner);
        } else {
            return;
        }
    }
    elements.remove(0);
    if let Some(inner) = unwrap_inner {
        elements.splice(0..0, inner);
    }
}

fn eject_collapsible_row_suffix_paragraph<'t>(
    elements: &mut Vec<Element<'t>>,
) -> Option<Vec<Element<'t>>> {
    let Some(Element::Container(paragraph)) = elements.last_mut() else {
        return None;
    };
    if paragraph.ctype() != ContainerType::Paragraph {
        return None;
    }
    let split = paragraph.elements().iter().position(
        |element| matches!(element, Element::Text(text) if text.as_ref() == "||"),
    )?;
    let tail = paragraph.elements_mut().split_off(split);
    if paragraph.elements().is_empty() {
        elements.pop();
    }
    Some(tail)
}

fn div_closer_line<'r, 't>(parser: &Parser<'r, 't>) -> bool {
    if parser.current().token != Token::LeftBlockEnd {
        return false;
    }
    let mut end = parser.clone();
    let Ok(name) = end.get_end_block() else {
        return false;
    };
    if !name.eq_ignore_ascii_case("div") {
        return false;
    }
    if end.get_optional_space().is_err() {
        return false;
    }
    matches!(
        end.current().token,
        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
    )
}

fn absorb_yielded_div_tail<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<Vec<Element<'t>>> {
    let mut probe = parser.clone();
    let mut tail = Vec::new();
    let mut saw_text = false;
    loop {
        match probe.current().token {
            Token::InputEnd | Token::ParagraphBreak => return None,
            Token::LineBreak => {
                let mut next = probe.clone();
                next.step().ok()?;
                if saw_text && div_closer_line(&next) {
                    probe = next;
                    continue;
                }
                if saw_text {
                    return None;
                }
                tail.push(Element::LineBreak);
                probe.step().ok()?;
            }
            Token::LeftBlockEnd if div_closer_line(&probe) => {
                let mut end = probe.clone();
                end.get_end_block().ok()?;
                end.get_optional_space().ok()?;
                parser.update(&end);
                return Some(tail);
            }
            Token::Identifier | Token::Other | Token::Whitespace => {
                if probe.current().token != Token::Whitespace {
                    saw_text = true;
                }
                tail.push(Element::Text(std::borrow::Cow::Borrowed(
                    probe.current_slice(),
                )));
                probe.step().ok()?;
            }
            _ => return None,
        }
    }
}

fn wikidot_quote_prev_line_closes_scored_anchor(
    source: &str,
    opener_start: usize,
    depth: usize,
) -> bool {
    let prefix = source.get(..opener_start).unwrap_or("");
    let Some(cur_nl) = prefix.rfind('\n') else {
        return false;
    };
    let prev_prefix = &prefix[..cur_nl];
    let prev_start = prev_prefix.rfind('\n').map_or(0, |off| off + 1);
    let prev_line = prev_prefix[prev_start..].trim_end_matches('\r');
    let prev_depth = prev_line.bytes().take_while(|&b| b == b'>').count();
    if prev_depth != depth {
        return false;
    }
    let body = prev_line[prev_depth..].trim_end_matches([' ', '\t']);
    let bytes = body.as_bytes();
    if bytes.len() < 6
        || !bytes
            .get(bytes.len() - 6..)
            .is_some_and(|tail| tail.eq_ignore_ascii_case(b"[[/a]]"))
    {
        return false;
    }
    let lower = body.to_ascii_lowercase();
    let Some(open_pos) = lower.rfind("[[a_").or_else(|| lower.rfind("[[*a_")) else {
        return false;
    };
    let after_open = if lower[open_pos..].starts_with("[[*a_") {
        open_pos + 5
    } else {
        open_pos + 4
    };
    matches!(bytes.get(after_open), Some(b']' | b' ' | b'\t'))
}

fn parse_tabview<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    if parser.settings().layout.legacy() && parser.in_wikidot_heading_line_tail() {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.settings().layout.legacy() && parser.wikidot_break_join_head(opener_start) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.settings().layout.legacy()
        && let Some(bq_depth) = parser.native_blockquote_depth()
        && (!wikidot_quote_opener_at_row_start(parser.full_text().inner(), opener_start)
            || wikidot_quote_prev_line_closes_scored_anchor(
                parser.full_text().inner(),
                opener_start,
                bq_depth,
            ))
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.wikidot_footnote_zone_blocks(opener_start) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.settings().layout.legacy()
        && parser.in_wikidot_bibliography_body()
        && crate::parsing::rule::bibliography_order::block_rule_cannot_form_in_bibliography_body(
            BlockKind::TabView,
        )
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.settings().layout.legacy()
        && parser
            .full_text()
            .inner()
            .as_bytes()
            .get(opener_start + 2)
            .is_some_and(|byte| matches!(byte, b' ' | b'\t' | b'\n' | b'\r'))
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let quote_ejection =
        parser.settings().layout.legacy() && parser.native_blockquote_depth().is_some();

    let parser = &mut ParserWrap::new(parser, AcceptsPartial::Tab);

    debug!("Parsing tabview block (name '{name}', in-head {in_head})");
    assert!(!flag_star, "Tabview doesn't allow star flag");
    assert!(!flag_score, "Tabview doesn't allow score flag");
    assert_block_name(&BLOCK_TABVIEW, name);

    let (tabview_name, body_start) = parser.get_head_value_resolved_with_body_start(
        &BLOCK_TABVIEW,
        in_head,
        |_, value| Ok(value),
    )?;
    let tabview_name = tabview_name.filter(|name| {
        name.chars()
            .any(|character| !matches!(character, '\u{000b}' | '\u{000c}'))
    });

    let records_at_entry = parser.degraded_title_record_count();

    let native = !parser.settings().layout.legacy();
    let tabview_pair = (!native && !quote_ejection)
        .then(|| {
            parser
                .wikidot_block_pair_at_head_byte(opener_start)
                .filter(|pair| pair.kind == WikidotBlockKind::TabView)
        })
        .flatten();
    let scan_paired = tabview_pair.is_some();
    if !native && !quote_ejection && !scan_paired {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    // Live starts a tabview body with a tab head: prose or a stray closer
    // first fails the whole view even when an attached closer follows later.
    let body_starts_with_tab = quote_ejection
        || !parser.settings().layout.legacy()
        || wikidot_tabview_body_starts_with_tab_head(parser);

    let previous_ejection = parser.wikidot_tab_quote_ejection();
    let previous_split = quote_ejection.then(|| {
        (
            parser.wikidot_tabview_ejected(),
            parser.wikidot_tabview_tab_ordinal(),
            parser.take_wikidot_tabview_remote_ordinals(),
        )
    });
    if quote_ejection {
        parser.set_wikidot_tab_quote_ejection(true);
        parser.set_wikidot_body_soft_ended(false);
        parser.set_wikidot_tabview_ejected(false);
        parser.set_wikidot_tabview_tab_ordinal(0);
    }

    let cell_yield_mode = !native
        && !quote_ejection
        && parser.in_wikidot_advanced_table_cell_body()
        && tabview_pair.is_some_and(|pair| {
            wikidot_tabview_has_unclosed_table_cell_yield(
                parser.full_text().inner(),
                parser.current().span_start(),
                pair.closer_byte,
            )
        });
    let (elements, mut errors, _) = if cell_yield_mode {
        let _guard = TabviewCellYieldGuard::enter(parser);
        parser.push_body_end_boundary(BLOCK_TABVIEW.accepts_names, true);
        let mut collected = Vec::new();
        let mut all_errors = Vec::new();
        let mut loop_err = None;
        loop {
            if parser
                .shared
                .store
                .cursor
                .borrow()
                .tabview_yielded_on_table_cell
                .get()
                || wikidot_at_table_cell_close(parser)
            {
                break;
            }
            if wikidot_at_block_closer_named(parser, BLOCK_TABVIEW.accepts_names) {
                parser.get_end_block().expect("validated tabview closer");
                break;
            }
            if parser.current().token == Token::InputEnd {
                break;
            }
            match consume(parser) {
                Ok(success) => {
                    let (els, errs, _) = success.into();
                    match els {
                        Elements::None => {}
                        Elements::Single(el) => collected.push(el),
                        Elements::Multiple(els) => collected.extend(els),
                    }
                    all_errors.extend(errs);
                }
                Err(error) => {
                    loop_err = Some(error);
                    break;
                }
            }
        }
        parser.pop_body_end_boundary();
        if let Some(error) = loop_err {
            restore_wikidot_tabview_split_state(parser, previous_split.clone());
            parser.truncate_degraded_title_records(records_at_entry);
            return Err(error);
        }
        (collected, all_errors, false)
    } else {
        match parser.get_body_elements_with_context(
            &BLOCK_TABVIEW,
            false,
            body_start,
            None,
        ) {
            Ok(success) => success.into(),
            Err(error) => {
                restore_wikidot_tabview_split_state(parser, previous_split.clone());
                if quote_ejection {
                    parser.set_wikidot_tab_quote_ejection(previous_ejection);
                }
                parser.truncate_degraded_title_records(records_at_entry);
                return Err(error);
            }
        }
    };
    let div_yielded = parser.take_wikidot_div_yielded_to_tab();

    let mut remote_ordinals = Vec::new();
    if quote_ejection {
        let soft_ended = parser.take_wikidot_body_soft_ended();
        let degraded = if soft_ended {
            consume_degraded_tabview_close(parser, &mut errors)
        } else {
            Ok(())
        };
        parser.set_wikidot_tab_quote_ejection(previous_ejection);
        if let Err(error) = degraded {
            restore_wikidot_tabview_split_state(parser, previous_split.clone());
            parser.truncate_degraded_title_records(records_at_entry);
            return Err(error);
        }
        remote_ordinals = parser.take_wikidot_tabview_remote_ordinals();
    }

    let mut items = Vec::new();
    let mut run = Vec::new();
    let mut runs = 0usize;

    let legacy = parser.settings().layout.legacy();
    let mut after_size_tab_break = false;
    for element in elements {
        match element {
            Element::Partial(PartialElement::Tab(tab)) => {
                after_size_tab_break = false;
                close_content_run(&mut run, &mut items, &mut runs, !legacy);
                items.push(TabViewItem::Tab(*tab));
            }

            Element::LineBreaks(count)
                if legacy
                    && count.get() == 1
                    && run.is_empty()
                    && matches!(items.last(), Some(TabViewItem::Tab(_))) =>
            {
                run.push(Element::LineBreak);
                after_size_tab_break = true;
            }

            Element::LineBreak if after_size_tab_break => {
                after_size_tab_break = false;
            }

            element if element.is_whitespace() && run.is_empty() => (),

            Element::Delayed(delayed) if delayed.is_suppression_seam() => (),

            element => {
                after_size_tab_break = false;
                run.push(element);
            }
        }
    }
    close_content_run(&mut run, &mut items, &mut runs, true);

    if parser.wikidot_row_suffix_at().is_some() && split_tabview_row_suffix(&mut items) {
        parser.clear_wikidot_row_suffix_at();
    }

    let mut pending_splices = Vec::new();
    if quote_ejection && !remote_ordinals.is_empty() && parser.tab_split_has_panel() {
        let (kept, kept_runs, moved) =
            relocate_ejected_tab_prose(std::mem::take(&mut items), &remote_ordinals);
        items = kept;
        runs = kept_runs;
        pending_splices = moved;
    }

    let records_added = parser.degraded_title_record_count() - records_at_entry;
    parser.truncate_degraded_title_records(records_at_entry);

    if runs > 0 && native && runs != records_added {
        restore_wikidot_tabview_split_state(parser, previous_split);
        return Err(parser.make_err(ParseErrorKind::TabViewContainsNonTab));
    }

    // A failed tab head (one whose title is an elided footnoteblock) leaves its
    // source literal inside the view; live keeps the view and renders that
    // content instead of failing the whole tabview.
    let collection_hit_eof = errors
        .iter()
        .any(|error| error.kind() == ParseErrorKind::EndOfInput);
    if runs > 0
        && !native
        && runs > records_added
        && (!body_starts_with_tab
            || (!scan_paired && !wikidot_tabview_failed_content_gate(&items))
            || (body_starts_with_tab && scan_paired && collection_hit_eof))
    {
        restore_wikidot_tabview_split_state(parser, previous_split);
        return Err(parser.make_err(ParseErrorKind::TabViewContainsNonTab));
    }

    if items.is_empty() {
        restore_wikidot_tabview_split_state(parser, previous_split);
        return Err(parser.make_err(ParseErrorKind::TabViewEmpty));
    }

    if !remote_ordinals.is_empty() {
        let mut ordinal = 0usize;
        for item in items.iter_mut() {
            if !matches!(item, TabViewItem::Tab(_)) {
                continue;
            }
            if remote_ordinals.contains(&ordinal)
                && let TabViewItem::Tab(tab) =
                    std::mem::replace(item, TabViewItem::Content(Vec::new()))
            {
                *item = TabViewItem::Remote(tab);
            }
            ordinal += 1;
        }
    }

    if !pending_splices.is_empty() {
        parser.insert_tab_split_segment_runs(pending_splices);
    }

    if div_yielded && let Some(tail) = absorb_yielded_div_tail(parser) {
        items.push(TabViewItem::Content(vec![tabview_tail_element(tail)]));
    }

    if parser.bibliography_split_tail() {
        let tail = take_bibliography_split_tail(parser);
        if !tail.is_empty() {
            items.push(TabViewItem::Content(tail));
        }
    }

    let fused_close = parser.wikidot_body_closed_with_fused_close(&BLOCK_TABVIEW);
    let tabview = Element::TabView(items);
    restore_wikidot_tabview_split_state(parser, previous_split);
    if parser.settings().layout.legacy()
        && let Some(name) = tabview_name
    {
        let mut elements = vec![
            Element::Text(std::borrow::Cow::Owned(format!("{name} {name}\n"))),
            tabview,
        ];
        if fused_close {
            elements.push(text!("]"));
        }
        return ok!(false; elements, errors);
    }
    if fused_close {
        return ok!(false; vec![tabview, text!("]")], errors);
    }
    success_elements_with_paragraph_safety(false, tabview, errors)
}

fn classify_quote_line<'r, 't>(
    parser: &Parser<'r, 't>,
) -> Option<(usize, Parser<'r, 't>)> {
    let mut probe = parser.clone();
    let mut depth = 0usize;
    while probe.current().token == Token::Quote {
        depth += probe.current_slice().len();
        probe.step().ok()?;
        probe.get_optional_space().ok()?;
    }
    if depth == 0 {
        return None;
    }
    Some((depth, probe))
}

fn take_bibliography_split_tail<'r, 't>(parser: &mut Parser<'r, 't>) -> Vec<Element<'t>> {
    let mut elements = Vec::new();
    let mut guard = 0_usize;
    while parser.bibliography_split_tail() && guard < 64 {
        guard += 1;
        let before = parser.current().span_start();
        let Ok(consumed) = consume(parser) else {
            parser.set_bibliography_split_tail(false);
            break;
        };
        let crate::parsing::ParseSuccess { item, .. } = consumed;
        let added = match item {
            Elements::Multiple(batch) => {
                let count = batch.len();
                elements.extend(batch);
                count
            }
            Elements::Single(element) => {
                elements.push(element);
                1
            }
            Elements::None => 0,
        };
        if parser.current().span_start() == before && added == 0 {
            parser.set_bibliography_split_tail(false);
            break;
        }
    }
    elements
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TabEndBlockTag {
    Tab,
    TabView,
}

fn end_block_tag_at<'r, 't>(parser: &Parser<'r, 't>) -> Option<TabEndBlockTag> {
    let mut probe = parser.clone();
    let name = probe.get_end_block().ok()?;
    let tag = if name.eq_ignore_ascii_case("tab") {
        TabEndBlockTag::Tab
    } else if name.eq_ignore_ascii_case("tabview") || name.eq_ignore_ascii_case("tabs") {
        TabEndBlockTag::TabView
    } else {
        return None;
    };
    let _ = probe.get_optional_space();
    matches!(
        probe.current().token,
        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd | Token::LeftBlockEnd
    )
    .then_some(tag)
}

fn consume_degraded_tabview_close<'r, 't>(
    parser: &mut Parser<'r, 't>,
    errors: &mut Vec<ParseError>,
) -> Result<(), ParseError> {
    if parser.current().token == Token::LineBreak {
        let mut probe = parser.clone();
        probe.step()?;
        if end_block_tag_at(&probe) == Some(TabEndBlockTag::TabView) {
            parser.step()?;
            let saved_cursor = parser.quote_body_cursor();
            parser.set_quote_body_cursor(None);
            let result = parser.get_body_elements(&BLOCK_TABVIEW, false);
            parser.set_quote_body_cursor(saved_cursor);
            let (_elements, close_errors, _) = result?.into();
            errors.extend(close_errors);
            if parser.current().token == Token::LineBreak {
                parser.step()?;
            }
            return Ok(());
        }
    } else if end_block_tag_at(parser) == Some(TabEndBlockTag::TabView)
        && parser.wikidot_tabview_ejected()
    {
        let saved_cursor = parser.quote_body_cursor();
        parser.set_quote_body_cursor(None);
        let result = parser.get_body_elements(&BLOCK_TABVIEW, false);
        parser.set_quote_body_cursor(saved_cursor);
        let (_elements, close_errors, _) = result?.into();
        errors.extend(close_errors);
        if parser.current().token == Token::LineBreak {
            parser.step()?;
        }
        return Ok(());
    }
    let Some((depth, after_prefix)) = classify_quote_line(parser) else {
        return Err(parser.make_err(ParseErrorKind::EndOfInput));
    };
    if end_block_tag_at(&after_prefix) != Some(TabEndBlockTag::TabView) {
        return Err(parser.make_err(ParseErrorKind::EndOfInput));
    }
    let saved_cursor = parser.quote_body_cursor();
    parser.install_quote_body_cursor(depth);
    let result = parser.get_body_elements(&BLOCK_TABVIEW, false);
    parser.set_quote_body_cursor(saved_cursor);
    let (_elements, close_errors, _) = result?.into();
    errors.extend(close_errors);
    if parser.current().token == Token::LineBreak {
        parser.step()?;
    }
    Ok(())
}

fn collect_quote_scan_line<'r, 't>(
    parser: &mut Parser<'r, 't>,
    errors: &mut Vec<ParseError>,
) -> Result<(Vec<Element<'t>>, bool), ParseError> {
    let line_end = std::iter::once(parser.current())
        .chain(parser.remaining().iter())
        .find(|token| {
            matches!(
                token.token,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
            )
        })
        .expect("tokenization always ends with input-end")
        .span_end();
    let mut elements = Vec::new();
    let mut paragraph_safe = true;
    loop {
        if matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        ) {
            break;
        }
        let before = parser.current().span_start();
        let success = consume(parser)?;
        let crate::parsing::ParseSuccess {
            item,
            errors: chunk_errors,
            paragraph_safe: chunk_safe,
            ..
        } = success;
        errors.extend(chunk_errors);
        paragraph_safe &= chunk_safe;
        match item {
            Elements::Multiple(chunk) => elements.extend(chunk),
            Elements::Single(element) => elements.push(element),
            Elements::None => {}
        }
        if parser.current().span_start() >= line_end
            || parser.current().span_start() == before
        {
            break;
        }
    }
    Ok((elements, paragraph_safe))
}

fn gather_quote_ejecta_run<'r, 't>(
    parser: &mut Parser<'r, 't>,
    errors: &mut Vec<ParseError>,
) -> Result<(Vec<Element<'t>>, bool), ParseError> {
    let saved_cursor = parser.quote_body_cursor();
    let saved_depth = parser.native_blockquote_depth();
    parser.set_quote_body_cursor(None);
    parser.set_native_blockquote_depth(None);
    let rule = parser.rule();
    let result = gather_paragraphs(
        parser,
        rule,
        Some(|p: &mut Parser<'r, 't>| {
            Ok(p.start_of_line() && p.current().token == Token::Quote)
        }),
    );
    parser.set_quote_body_cursor(saved_cursor);
    parser.set_native_blockquote_depth(saved_depth);
    let (elements, run_errors, paragraph_safe) = result?.into();
    errors.extend(run_errors);
    Ok((elements, paragraph_safe))
}

fn form_quote_scan_segment<'t>(
    row_elements: Vec<Element<'t>>,
    wrap_depth: usize,
) -> Vec<Element<'t>> {
    let mut stack = ParagraphStack::new_wikidot();
    for element in row_elements {
        stack.push_element(element, true);
    }
    stack.pop_line_break();
    let mut formed = stack.into_elements();
    for _ in 0..wrap_depth {
        formed = vec![Element::Container(Box::new(Container::new(
            ContainerType::Blockquote,
            formed,
            AttributeMap::new(),
        )))];
    }
    formed
}

fn flush_quote_scan_segment<'t>(
    units: &mut Vec<QuoteEscapedUnit<'t>>,
    pending: &mut Option<(usize, Vec<Element<'t>>)>,
) {
    if let Some((depth, elements)) = pending.take() {
        units.push(QuoteEscapedUnit::Elements(
            form_quote_scan_segment(elements, depth),
            false,
        ));
    }
}

fn empty_blockquote_nest<'t>(nesting: usize) -> Vec<Element<'t>> {
    let mut inner: Vec<Element<'t>> = Vec::new();
    for _ in 0..nesting {
        let mut attributes = AttributeMap::new();
        attributes.insert(crate::tree::WIKIDOT_EMPTY_QUOTE_MARKER, cow!(""));
        inner = vec![Element::Container(Box::new(Container::new(
            ContainerType::Blockquote,
            inner,
            attributes,
        )))];
    }
    inner
}

fn pop_trailing_tab_tail_break(tail: &mut Vec<Element<'_>>) {
    if matches!(tail.last(), Some(Element::LineBreak)) {
        tail.pop();
    }
}

fn ensure_leading_break_for_tab_foster(tail: &mut Vec<Element<'_>>) {
    if !matches!(
        tail.first(),
        Some(Element::LineBreak | Element::LineBreaks(_))
    ) {
        tail.insert(0, Element::LineBreak);
    }
}

fn fail_degraded_tab_title(parser: &mut Parser<'_, '_>, start: usize) -> ParseError {
    parser.record_degraded_title(start);
    parser.make_err(ParseErrorKind::RuleFailed)
}

fn append_blockquote_tail<'t>(elements: &mut Vec<Element<'t>>, nesting: usize) {
    if let Some(Element::Container(container)) = elements.last_mut()
        && container.ctype() == ContainerType::Blockquote
    {
        append_blockquote_tail(container.elements_mut(), nesting);
        return;
    }
    elements.extend(empty_blockquote_nest(nesting));
}

fn restore_wikidot_tabview_split_state<'r, 't>(
    parser: &mut Parser<'r, 't>,
    state: Option<(bool, usize, Vec<usize>)>,
) {
    if let Some((ejected, ordinal, remote)) = state {
        parser.set_wikidot_tabview_ejected(ejected);
        parser.set_wikidot_tabview_tab_ordinal(ordinal);
        parser.set_wikidot_tabview_remote_ordinals(remote);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TabLeftoverGap {
    /// The tab body starts on the following physical line: live keeps the
    /// residual text and that body line in one paragraph separated by a break.
    Line,
    Paragraph,
}

/// The bare panel div live leaves in a later quote segment when a tab's opener
/// lives there: `<div id="wiki-tab-0-N" style="display:none">…body…</div>`.
/// The marker attribute carries the tab panel index; the Wikidot renderer
/// consumes it and writes the live-shaped div, never the marker.
fn wikidot_split_tab_panel_element<'t>(
    index: usize,
    elements: Vec<Element<'t>>,
) -> Element<'t> {
    let mut attributes = AttributeMap::new();
    attributes.insert_raw(
        cow!(crate::tree::WIKIDOT_TAB_PANEL_MARKER),
        std::borrow::Cow::Owned(index.to_string()),
    );
    Element::Container(Box::new(Container::new(
        ContainerType::Div,
        elements,
        attributes,
    )))
}

fn quote_scan_segment_open_depth(segment: &[Element]) -> usize {
    let mut depth = 0;
    let mut current = segment;
    loop {
        match current.last() {
            Some(Element::Container(container))
                if container.ctype() == ContainerType::Blockquote =>
            {
                depth += 1;
                current = container.elements();
            }
            _ => break,
        }
    }
    depth
}

fn quote_scan_open_depth<'t>(units: &[QuoteEscapedUnit<'t>]) -> usize {
    match units.last() {
        Some(QuoteEscapedUnit::Elements(segment, _)) => {
            quote_scan_segment_open_depth(segment)
        }
        Some(QuoteEscapedUnit::Row(depth, _, _)) => *depth,
        None => 0,
    }
}

/// After a tab ejection the rows holding the remaining tab/tabview closers
/// still open their blockquote run in live, even though their content is
/// consumed: the run survives as an empty blockquote (nested when the closer
/// rows are deeper than the row that was open).
fn append_quote_scan_closer_nest<'t>(
    units: &mut Vec<QuoteEscapedUnit<'t>>,
    closer_depth: usize,
) {
    let open_depth = quote_scan_open_depth(units);
    if closer_depth <= open_depth {
        return;
    }
    let nesting = closer_depth - open_depth;
    match units.last_mut() {
        Some(QuoteEscapedUnit::Elements(segment, _)) => {
            append_blockquote_tail(segment, nesting);
        }
        Some(QuoteEscapedUnit::Row(row_depth, _, _)) => {
            let row_depth = *row_depth;
            units.push(QuoteEscapedUnit::Row(
                row_depth,
                empty_blockquote_nest(nesting),
                false,
            ));
        }
        None => {
            units.push(QuoteEscapedUnit::Elements(
                empty_blockquote_nest(nesting),
                false,
            ));
        }
    }
}

fn scan_tab_close_after_soft_end<'r, 't>(
    parser: &mut Parser<'r, 't>,
    required_depth: usize,
    errors: &mut Vec<ParseError>,
) -> Result<(), ParseError> {
    let mut units: Vec<QuoteEscapedUnit<'t>> = Vec::new();
    let mut pending_segment: Option<(usize, Vec<Element<'t>>)> = None;
    let mut saw_content = false;
    loop {
        match parser.current().token {
            Token::InputEnd => {
                return Err(parser.make_err(ParseErrorKind::EndOfInput));
            }
            Token::ParagraphBreak | Token::LineBreak => {
                parser.step()?;
            }
            Token::Quote => {
                let Some((depth, after_prefix)) = classify_quote_line(parser) else {
                    return Err(parser.make_err(ParseErrorKind::EndOfInput));
                };
                if after_prefix.current().token == Token::LineBreak {
                    while parser.current().token == Token::Quote {
                        parser.step()?;
                        parser.get_optional_space()?;
                    }
                    parser.step()?;
                    continue;
                }
                match end_block_tag_at(&after_prefix) {
                    Some(TabEndBlockTag::TabView) if depth <= required_depth => {
                        return Err(parser.make_err(ParseErrorKind::EndOfInput));
                    }
                    Some(TabEndBlockTag::Tab) if depth <= required_depth => {
                        if depth < required_depth {
                            parser.install_quote_body_cursor(depth);
                        }
                        let (_elements, close_errors, _) =
                            parser.get_body_elements(&BLOCK_TAB, true)?.into();
                        errors.extend(close_errors);
                        flush_quote_scan_segment(&mut units, &mut pending_segment);
                        if saw_content {
                            append_quote_scan_closer_nest(&mut units, depth);
                        }
                        break;
                    }
                    _ => {
                        saw_content = true;
                        let saved_cursor = parser.quote_body_cursor();
                        let saved_depth = parser.native_blockquote_depth();
                        while parser.current().token == Token::Quote {
                            parser.step()?;
                            parser.get_optional_space()?;
                        }
                        parser.mark_virtual_start_of_line();
                        parser.install_quote_body_cursor_at_current_line(depth);
                        parser.set_native_blockquote_depth(Some(depth));
                        let collected = collect_quote_scan_line(parser, errors);
                        parser.set_quote_body_cursor(saved_cursor);
                        parser.set_native_blockquote_depth(saved_depth);
                        let (row_elements, row_safe) = collected?;
                        if depth < required_depth {
                            flush_quote_scan_segment(&mut units, &mut pending_segment);
                            let run_ended = units.iter().any(|unit| {
                                matches!(unit, QuoteEscapedUnit::Elements(..))
                            });
                            if run_ended {
                                units.push(QuoteEscapedUnit::Elements(
                                    form_quote_scan_segment(row_elements, depth),
                                    false,
                                ));
                            } else {
                                units.push(QuoteEscapedUnit::Row(
                                    depth,
                                    row_elements,
                                    row_safe,
                                ));
                            }
                        } else {
                            match &mut pending_segment {
                                Some((pending_depth, elements))
                                    if *pending_depth == depth =>
                                {
                                    elements.push(Element::LineBreak);
                                    elements.extend(row_elements);
                                }
                                _ => {
                                    flush_quote_scan_segment(
                                        &mut units,
                                        &mut pending_segment,
                                    );
                                    pending_segment = Some((depth, row_elements));
                                }
                            }
                        }
                    }
                }
            }
            _ => {
                if let Some(tag) = end_block_tag_at(parser) {
                    match tag {
                        TabEndBlockTag::TabView => {
                            return Err(parser.make_err(ParseErrorKind::EndOfInput));
                        }
                        TabEndBlockTag::Tab => {
                            let saved_cursor = parser.quote_body_cursor();
                            parser.set_quote_body_cursor(None);
                            let close_result = parser.get_body_elements(&BLOCK_TAB, true);
                            parser.set_quote_body_cursor(saved_cursor);
                            let (_elements, close_errors, _) = close_result?.into();
                            errors.extend(close_errors);
                            (parser.current().token == Token::LineBreak)
                                .then(|| parser.step())
                                .transpose()?;
                            flush_quote_scan_segment(&mut units, &mut pending_segment);
                            break;
                        }
                    }
                }
                saw_content = true;
                flush_quote_scan_segment(&mut units, &mut pending_segment);
                let (elements, safe) = gather_quote_ejecta_run(parser, errors)?;
                if !elements.is_empty() {
                    // From here on, every later tab opener in this view sits in
                    // a later quote segment (Wikidot's cross-segment split).
                    parser.set_wikidot_tabview_ejected(true);
                }
                units.push(QuoteEscapedUnit::Elements(elements, safe));
            }
        }
    }
    for unit in units {
        parser.push_quote_escaped_unit(unit);
    }
    Ok(())
}

fn tab_label_finish<'t>(
    source: &'t str,
    start: usize,
    output: Option<String>,
    copied_until: usize,
    end: usize,
) -> std::borrow::Cow<'t, str> {
    match output {
        Some(mut output) => {
            if end >= copied_until {
                output.push_str(&source[copied_until..end]);
            }
            std::borrow::Cow::Owned(output)
        }
        None => std::borrow::Cow::Borrowed(&source[start..end]),
    }
}

fn tab_title_unit_end<'r, 't>(
    parser: &Parser<'r, 't>,
    probe: &Parser<'r, 't>,
    closer_name: Option<&str>,
) -> bool {
    if probe.current().token == Token::InputEnd {
        return false;
    }
    let end = probe.current().span_start();
    let mut terminator = false;
    let tokens: Vec<&crate::parsing::ExtractedToken> = std::iter::once(parser.current())
        .chain(parser.remaining())
        .take_while(|token| token.span_start() < end)
        .collect();
    for (index, token) in tokens.iter().enumerate() {
        match token.token {
            Token::LineBreak | Token::ParagraphBreak => return false,
            Token::RightBlock | Token::RightLink => {
                if closer_name.is_none() {
                    terminator = true;
                }
            }
            Token::LeftBlockEnd => {
                let name = tokens
                    .get(index + 1)
                    .map_or("", |next| parser.token_slice(next));
                if name.eq_ignore_ascii_case("tab")
                    || name.eq_ignore_ascii_case("tabview")
                    || name.eq_ignore_ascii_case("tabs")
                {
                    return false;
                }
                if let Some(closer) = closer_name
                    && name.eq_ignore_ascii_case(closer)
                {
                    terminator = true;
                }
            }
            _ => {}
        }
    }
    terminator
}

fn tab_title_unit_fused_end<'r, 't>(
    parser: &Parser<'r, 't>,
    probe: &Parser<'r, 't>,
) -> bool {
    let current = probe.current();
    if current.token != Token::RightBracket {
        return false;
    }
    let end = current.span_start();
    let last = std::iter::once(parser.current())
        .chain(parser.remaining())
        .take_while(|token| token.span_start() < end)
        .last();
    matches!(last, Some(token) if token.token == Token::RightLink && token.span_end() == end)
}

fn tab_title_block_unit<'r, 't>(
    parser: &Parser<'r, 't>,
) -> Option<(Parser<'r, 't>, bool)> {
    let mut name_probe = parser.clone();
    let crate::parsing::rule::impls::block::BlockHeadName { name, .. } =
        name_probe.get_block_name(false).ok()?;
    let rule = get_block_rule_with_name_for_layout(&name, parser.settings().layout)?;
    let (closer_name, head_only) = match rule.kind() {
        BlockKind::Span => (Some("span"), false),
        BlockKind::Size => (Some("size"), false),
        BlockKind::Collapsible => (Some("collapsible"), false),
        BlockKind::Anchor => (Some("a"), false),
        BlockKind::User | BlockKind::Date | BlockKind::EquationRef => (None, true),
        _ => return None,
    };
    let mut probe = parser.clone();
    let success = match consume(&mut probe) {
        Ok(success) => success,
        Err(_) => {
            if head_only {
                return tab_title_head_only_fused_unit(parser);
            }
            closer_name?;
            return tab_title_scoped_block_unit(parser, rule.kind());
        }
    };
    if matches!(success.item, Elements::None) {
        return None;
    }
    let fused_end = tab_title_unit_fused_end(parser, &probe);
    if head_only {
        if tab_title_unit_end(parser, &probe, None) {
            return Some((probe, fused_end));
        }
        return tab_title_head_only_fused_unit(parser);
    }
    if tab_title_unit_end(parser, &probe, closer_name) {
        return Some((probe, fused_end));
    }
    closer_name?;
    tab_title_scoped_block_unit(parser, rule.kind())
}

fn tab_title_token_block_kind(
    source: &str,
    tokens: &[&crate::parsing::ExtractedToken],
    index: usize,
    layout: crate::layout::Layout,
) -> Option<BlockKind> {
    let mut cursor = index + 1;
    if tokens.get(cursor).map(|token| token.token) == Some(Token::Whitespace) {
        cursor += 1;
    }
    let raw = tokens.get(cursor)?.slice_in(source);
    let name = raw.strip_suffix('_').unwrap_or(raw);
    get_block_rule_with_name_for_layout(name, layout).map(BlockRule::kind)
}

fn tab_title_scoped_block_unit<'r, 't>(
    parser: &Parser<'r, 't>,
    rule_kind: BlockKind,
) -> Option<(Parser<'r, 't>, bool)> {
    let layout = parser.settings().layout;
    let tokens: Vec<&crate::parsing::ExtractedToken> = std::iter::once(parser.current())
        .chain(parser.remaining())
        .collect();
    if tab_title_token_block_kind(parser.full_text().inner(), &tokens, 0, layout)
        != Some(rule_kind)
    {
        return None;
    }
    let mut depth = 0_usize;
    let mut end_close = None;
    let mut index = 0_usize;
    while index < tokens.len() {
        let token = tokens[index];
        match token.token {
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                return None;
            }
            Token::LeftBlock | Token::LeftBlockStar => {
                if tab_title_token_block_kind(
                    parser.full_text().inner(),
                    &tokens,
                    index,
                    layout,
                ) == Some(rule_kind)
                {
                    depth += 1;
                }
            }
            Token::LeftBlockEnd => {
                let kind = tab_title_token_block_kind(
                    parser.full_text().inner(),
                    &tokens,
                    index,
                    layout,
                );
                if matches!(kind, Some(BlockKind::Tab | BlockKind::TabView)) {
                    return None;
                }
                if kind == Some(rule_kind) {
                    if depth <= 1 {
                        let mut close_index = index + 1;
                        let close = loop {
                            let close_token = tokens.get(close_index)?;
                            match close_token.token {
                                Token::RightBlock | Token::RightLink => {
                                    break *close_token;
                                }
                                Token::LineBreak
                                | Token::ParagraphBreak
                                | Token::InputEnd => {
                                    return None;
                                }
                                _ => {
                                    close_index += 1;
                                }
                            }
                        };
                        end_close = Some(close);
                        break;
                    }
                    depth -= 1;
                }
            }
            _ => {}
        }
        index += 1;
    }
    let close = end_close?;
    let start = parser.current().span_start();
    let slice = &parser.full_text().inner()[start..close.span_start() + 2];
    let tokenization = crate::tokenize(slice);
    let outcome =
        crate::parsing::parse(&tokenization, parser.page_info(), parser.settings());
    let (tree, _) = outcome.into();
    if !tab_title_single_construct(&tree.elements) {
        return None;
    }
    let mut probe = parser.clone();
    while probe.current().span_start() < close.span_end() {
        probe.step().ok()?;
    }
    let fused_end = tab_title_unit_fused_end(parser, &probe);
    Some((probe, fused_end))
}

fn tab_title_single_construct(elements: &[Element]) -> bool {
    match elements {
        [Element::Container(container)]
            if container.ctype() == crate::tree::ContainerType::Paragraph =>
        {
            tab_title_single_construct(container.elements())
        }
        [element] => !matches!(element, Element::Text(_)),
        _ => false,
    }
}

fn tab_title_head_only_fused_unit<'r, 't>(
    parser: &Parser<'r, 't>,
) -> Option<(Parser<'r, 't>, bool)> {
    let start = parser.current().span_start();
    let mut close = None;
    for token in std::iter::once(parser.current()).chain(parser.remaining()) {
        match token.token {
            Token::RightBlock | Token::RightLink => {
                close = Some(token);
                break;
            }
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                return None;
            }
            _ => {}
        }
    }
    let close = close?;
    let slice = &parser.full_text().inner()[start..close.span_start() + 2];
    let tokenization = crate::tokenize(slice);
    let outcome =
        crate::parsing::parse(&tokenization, parser.page_info(), parser.settings());
    let (tree, _) = outcome.into();
    if !tab_title_single_construct(&tree.elements) {
        return None;
    }
    let mut probe = parser.clone();
    while probe.current().span_start() < close.span_end() {
        probe.step().ok()?;
    }
    let fused_end = tab_title_unit_fused_end(parser, &probe);
    Some((probe, fused_end))
}

fn tab_title_link_unit<'r, 't>(
    parser: &Parser<'r, 't>,
) -> Option<(Parser<'r, 't>, bool)> {
    let mut probe = parser.clone();
    let success = consume(&mut probe).ok()?;
    if matches!(success.item, Elements::None) {
        return None;
    }
    let end = probe.current().span_start();
    let mut terminator = false;
    for token in std::iter::once(parser.current())
        .chain(parser.remaining())
        .take_while(|token| token.span_start() < end)
    {
        match token.token {
            Token::LineBreak | Token::ParagraphBreak => return None,
            Token::RightLink => terminator = true,
            Token::LeftBlockEnd => {
                return None;
            }
            _ => {}
        }
    }
    let fused_end = tab_title_unit_fused_end(parser, &probe);
    terminator.then_some((probe, fused_end))
}

fn advance_parser_to<'r, 't>(
    parser: &mut Parser<'r, 't>,
    target: &Parser<'r, 't>,
) -> Result<(), ParseError> {
    let end = target.current().span_start();
    while parser.current().span_start() < end {
        parser.step()?;
    }
    Ok(())
}

enum TabTitleFootnote<'r, 't> {
    NotFootnote,
    Break,
    Unit(Parser<'r, 't>, bool),
    Elided(Parser<'r, 't>, bool),
}

fn tab_title_footnote_construct<'r, 't>(
    parser: &Parser<'r, 't>,
    title_has_content: bool,
) -> TabTitleFootnote<'r, 't> {
    let layout = parser.settings().layout;
    let tokens: Vec<&crate::parsing::ExtractedToken> = std::iter::once(parser.current())
        .chain(parser.remaining())
        .collect();
    match tab_title_token_block_kind(parser.full_text().inner(), &tokens, 0, layout) {
        Some(BlockKind::Footnote) => {
            if !tab_title_footnote_closes(parser.full_text().inner(), &tokens, layout) {
                return TabTitleFootnote::NotFootnote;
            }
            let footnote_count = parser.footnote_count();
            let mut probe = parser.clone();
            let outer_fused_end = probe.title_footnote_fused_end();
            probe.set_title_footnote_fused_end(true);
            let probe_result = consume(&mut probe);
            probe.set_title_footnote_fused_end(outer_fused_end);
            let consumed = match probe_result {
                Ok(success) => {
                    success
                        .item
                        .as_ref()
                        .iter()
                        .any(|element| matches!(element, Element::Footnote(_)))
                        && probe.footnote_count() == footnote_count + 1
                }
                Err(_) => false,
            };
            if !consumed {
                probe.truncate_footnotes(footnote_count);
                return TabTitleFootnote::NotFootnote;
            }
            let end = probe.current().span_start();
            let crossed_break = std::iter::once(parser.current())
                .chain(parser.remaining())
                .take_while(|token| token.span_start() < end)
                .any(|token| {
                    matches!(token.token, Token::LineBreak | Token::ParagraphBreak)
                });
            if crossed_break {
                probe.truncate_footnotes(footnote_count);
                return TabTitleFootnote::NotFootnote;
            }
            if !title_has_content {
                probe.truncate_footnotes(footnote_count);
                return TabTitleFootnote::Break;
            }
            let fused_end = tab_title_unit_fused_end(parser, &probe);
            TabTitleFootnote::Unit(probe, fused_end)
        }
        Some(BlockKind::FootnoteBlock) => {
            match tab_title_footnoteblock_probe(parser, &tokens) {
                Some(probe) => {
                    let fused_end = tab_title_unit_fused_end(parser, &probe);
                    TabTitleFootnote::Elided(probe, fused_end)
                }
                None => TabTitleFootnote::NotFootnote,
            }
        }
        _ => TabTitleFootnote::NotFootnote,
    }
}

fn tab_title_footnoteblock_probe<'r, 't>(
    parser: &Parser<'r, 't>,
    tokens: &[&crate::parsing::ExtractedToken],
) -> Option<Parser<'r, 't>> {
    let mut close = None;
    for token in tokens.iter().skip(1) {
        match token.token {
            Token::RightBlock | Token::RightLink => {
                close = Some(*token);
                break;
            }
            Token::LeftBlock
            | Token::LeftBlockEnd
            | Token::LineBreak
            | Token::ParagraphBreak
            | Token::InputEnd => {
                return None;
            }
            _ => {}
        }
    }
    let close = close?;
    let start = parser.current().span_start();
    let slice = &parser.full_text().inner()[start..close.span_start() + 2];
    let tokenization = crate::tokenize(slice);
    let outcome =
        crate::parsing::parse(&tokenization, parser.page_info(), parser.settings());
    let (tree, _) = outcome.into();
    if !tab_title_single_footnoteblock(&tree.elements) {
        return None;
    }
    let mut probe = parser.clone();
    while probe.current().span_start() < close.span_end() {
        probe.step().ok()?;
    }
    Some(probe)
}

fn tab_title_single_footnoteblock(elements: &[Element]) -> bool {
    match elements {
        [Element::Container(container)]
            if container.ctype() == crate::tree::ContainerType::Paragraph =>
        {
            tab_title_single_footnoteblock(container.elements())
        }
        [Element::FootnoteBlock { .. }] => true,
        _ => false,
    }
}

fn tab_title_remainder_empty<'r, 't>(parser: &Parser<'r, 't>) -> bool {
    let mut probe = parser.clone();
    loop {
        match probe.current().token {
            Token::RightBlock | Token::RightLink => return true,
            Token::LeftComment => {
                if consume_valid_comment(&mut probe).is_err() {
                    return false;
                }
            }
            _ => return false,
        }
    }
}

fn tab_title_footnote_closes(
    source: &str,
    tokens: &[&crate::parsing::ExtractedToken],
    layout: crate::layout::Layout,
) -> bool {
    let mut depth = 0_usize;
    for (index, token) in tokens.iter().enumerate() {
        match token.token {
            Token::LeftBlock => {
                match tab_title_token_block_kind(source, tokens, index, layout) {
                    Some(BlockKind::Footnote) => depth += 1,
                    Some(BlockKind::Tab | BlockKind::TabView) => return false,
                    _ => {}
                }
            }
            Token::LeftBlockEnd => {
                match tab_title_token_block_kind(source, tokens, index, layout) {
                    Some(BlockKind::Footnote) => {
                        if depth <= 1 {
                            return true;
                        }
                        depth -= 1;
                    }
                    Some(BlockKind::Tab | BlockKind::TabView) => return false,
                    _ => {}
                }
            }
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                return false;
            }
            _ => {}
        }
    }
    false
}

struct TabLabel<'t> {
    label: std::borrow::Cow<'t, str>,
    leftover: Option<&'t str>,
    saw_unit: bool,
}

fn collect_tab_label<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<TabLabel<'t>, ParseError> {
    let source = parser.full_text().inner();
    let start = parser.wikidot_head_control_start();
    let mut copied_until = start;
    let mut output = None::<String>;
    let mut saw_unit = false;
    let mut link_unit_end = None::<usize>;
    let mut elided_footnoteblock = false;
    // A lone `]` ends a Wikidot tab head unless it sits inside a quoted
    // argument value (`title="a]b"`); outside one the opener stays literal.
    let mut in_argument_value = false;
    let mut previous_token = None;

    loop {
        let current = parser.current();
        let pending_link_end = link_unit_end.take();
        match current.token {
            Token::GeneratedPageLink | Token::GeneratedTagLinks => {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            Token::InputEnd => {
                return Err(parser.make_err(ParseErrorKind::EndOfInput));
            }
            Token::LineBreak
                if parser.settings().layout.legacy()
                    && !parser.discarding_hidden_body() =>
            {
                let out = output.get_or_insert_with(String::new);
                out.push_str(&source[copied_until..current.span_start()]);
                out.push(' ');
                copied_until = current.span_end();
                parser.step()?;
            }
            Token::LineBreak | Token::ParagraphBreak => {
                return Err(parser.make_err(ParseErrorKind::BlockMalformedArguments));
            }
            Token::RightBlock => {
                let text = tab_label_finish(
                    source,
                    start,
                    output,
                    copied_until,
                    current.span_start(),
                );
                if elided_footnoteblock && !saw_unit && text.is_empty() {
                    parser.record_degraded_title(current.span_start());
                    return Err(parser.make_err(ParseErrorKind::RuleFailed));
                }
                parser.step()?;
                return Ok(TabLabel {
                    label: text,
                    leftover: None,
                    saw_unit,
                });
            }
            Token::RightLink => {
                let text = tab_label_finish(
                    source,
                    start,
                    output,
                    copied_until,
                    current.span_start(),
                );
                if elided_footnoteblock && !saw_unit && text.is_empty() {
                    parser.record_degraded_title(current.span_start());
                    return Err(parser.make_err(ParseErrorKind::RuleFailed));
                }
                let leftover = &source[current.span_start() + 2..current.span_end()];
                parser.step()?;
                return Ok(TabLabel {
                    label: text,
                    leftover: Some(leftover),
                    saw_unit,
                });
            }
            Token::LeftComment => {
                let range = consume_valid_comment(parser)?;
                let output = output.get_or_insert_with(String::new);
                output.push_str(&source[copied_until..range.start]);
                copied_until = range.end;
            }
            Token::LeftBlock => {
                let title_has_content = saw_unit
                    || output
                        .as_deref()
                        .is_some_and(|text| text.chars().any(|c| !c.is_whitespace()))
                    || source[copied_until..current.span_start()]
                        .chars()
                        .any(|c| !c.is_whitespace());
                match tab_title_footnote_construct(parser, title_has_content) {
                    TabTitleFootnote::Break => {
                        if !parser.settings().layout.legacy() {
                            parser.record_degraded_title(current.span_start());
                        }
                        return Err(parser.make_err(ParseErrorKind::RuleFailed));
                    }
                    TabTitleFootnote::Unit(unit, fused_end) => {
                        saw_unit = true;
                        output = Some(String::new());
                        advance_parser_to(parser, &unit)?;
                        copied_until = parser.current().span_start();
                        if fused_end {
                            parser.step()?;
                            return Ok(TabLabel {
                                label: std::borrow::Cow::Borrowed(""),
                                leftover: None,
                                saw_unit,
                            });
                        }
                        continue;
                    }
                    TabTitleFootnote::Elided(elided, fused_end) => {
                        let title_so_far_empty = !saw_unit
                            && output.as_deref().is_none_or(|text| text.is_empty())
                            && copied_until == start
                            && current.span_start() == start;
                        if title_so_far_empty
                            && (fused_end || tab_title_remainder_empty(&elided))
                        {
                            parser.record_degraded_title(current.span_start());
                            return Err(parser.make_err(ParseErrorKind::RuleFailed));
                        }
                        let construct_start = current.span_start();
                        advance_parser_to(parser, &elided)?;
                        let out_text = output.get_or_insert_with(String::new);
                        out_text.push_str(&source[copied_until..construct_start]);
                        copied_until = parser.current().span_start();
                        if title_so_far_empty {
                            elided_footnoteblock = true;
                        }
                        if fused_end {
                            let text = tab_label_finish(
                                source,
                                start,
                                output,
                                copied_until,
                                parser.current().span_start(),
                            );
                            if elided_footnoteblock && !saw_unit && text.is_empty() {
                                return Err(fail_degraded_tab_title(
                                    parser,
                                    current.span_start(),
                                ));
                            }
                            parser.step()?;
                            return Ok(TabLabel {
                                label: text,
                                leftover: None,
                                saw_unit,
                            });
                        }
                        continue;
                    }
                    TabTitleFootnote::NotFootnote => {}
                }
                if iftags_segment_fused(parser).is_some() {
                    let segment = consume_iftags_segment_fused(parser)?
                        .expect("segment presence was just checked");
                    {
                        let output = output.get_or_insert_with(String::new);
                        output.push_str(&source[copied_until..segment.range.start]);
                        if segment.include_body {
                            output.push_str(&source[segment.body.clone()]);
                        }
                    }
                    copied_until = segment.range.end;
                    if segment.fused_closer {
                        let next = parser.current();
                        if next.token == Token::RightBracket
                            && next.span_start() == segment.range.end + 1
                        {
                            let text = tab_label_finish(
                                source,
                                start,
                                output,
                                copied_until,
                                segment.range.end,
                            );
                            parser.step()?;
                            return Ok(TabLabel {
                                label: text,
                                leftover: None,
                                saw_unit,
                            });
                        }
                    }
                    continue;
                }
                if let Some((unit, fused_end)) = tab_title_block_unit(parser) {
                    saw_unit = true;
                    output = Some(String::new());
                    parser.update(&unit);
                    copied_until = parser.current().span_start();
                    if fused_end {
                        parser.step()?;
                        return Ok(TabLabel {
                            label: std::borrow::Cow::Borrowed(""),
                            leftover: None,
                            saw_unit,
                        });
                    }
                    continue;
                }
                return finish_tab_label_at_construct(
                    parser,
                    source,
                    start,
                    output,
                    copied_until,
                    saw_unit,
                );
            }
            Token::RightBracket => {
                if pending_link_end == Some(current.span_start())
                    && let Some(next) = parser.remaining().first()
                    && next.token == Token::RightBracket
                    && next.span_start() == current.span_end()
                {
                    parser.step()?;
                    parser.step()?;
                    return Ok(TabLabel {
                        label: std::borrow::Cow::Borrowed(""),
                        leftover: None,
                        saw_unit,
                    });
                }
                if in_argument_value {
                    previous_token = Some(current.token);
                    parser.step()?;
                    continue;
                }
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            Token::LeftLink => {
                if let Some((unit, _fused_end)) = tab_title_link_unit(parser) {
                    saw_unit = true;
                    output = Some(String::new());
                    parser.update(&unit);
                    copied_until = parser.current().span_start();
                    link_unit_end = Some(copied_until);
                    continue;
                }
                return finish_tab_label_at_construct(
                    parser,
                    source,
                    start,
                    output,
                    copied_until,
                    saw_unit,
                );
            }
            Token::DoubleQuote => {
                in_argument_value = matches!(previous_token, Some(Token::Equals));
                previous_token = Some(current.token);
                parser.step()?;
            }
            _ => {
                if !matches!(current.token, Token::Whitespace) {
                    previous_token = Some(current.token);
                }
                parser.step()?;
            }
        }
    }
}

fn finish_tab_label_at_construct<'r, 't>(
    parser: &mut Parser<'r, 't>,
    source: &'t str,
    start: usize,
    output: Option<String>,
    copied_until: usize,
    saw_unit: bool,
) -> Result<TabLabel<'t>, ParseError> {
    let cur = parser.current();
    let rem = parser.remaining();
    for token in std::iter::once(cur).chain(rem) {
        match token.token {
            Token::RightBlock => {
                let text = tab_label_finish(
                    source,
                    start,
                    output,
                    copied_until,
                    token.span_start(),
                );
                while parser.current().span_start() < token.span_end() {
                    parser.step()?;
                }
                return Ok(TabLabel {
                    label: text,
                    leftover: None,
                    saw_unit,
                });
            }
            Token::RightLink => {
                let text = tab_label_finish(
                    source,
                    start,
                    output,
                    copied_until,
                    token.span_start(),
                );
                let leftover = &source[token.span_start() + 2..token.span_end()];
                while parser.current().span_start() < token.span_end() {
                    parser.step()?;
                }
                return Ok(TabLabel {
                    label: text,
                    leftover: Some(leftover),
                    saw_unit,
                });
            }
            Token::LineBreak | Token::ParagraphBreak => {
                return Err(parser.make_err(ParseErrorKind::BlockMalformedArguments));
            }
            Token::InputEnd => {
                return Err(parser.make_err(ParseErrorKind::EndOfInput));
            }
            _ => {}
        }
    }
    Err(parser.make_err(ParseErrorKind::EndOfInput))
}

struct WikidotTabHeadToken<'t> {
    key: Option<(&'t str, &'t str)>,
    raw: &'t str,
}

fn wikidot_tab_head_argument_at(text: &str, start: usize) -> Option<(&str, &str, usize)> {
    let bytes = text.as_bytes();
    let mut index = start;
    while index < bytes.len()
        && (bytes[index].is_ascii_alphanumeric() || matches!(bytes[index], b'_' | b'-'))
    {
        index += 1;
    }
    if index == start
        || bytes.get(index) != Some(&b'=')
        || bytes.get(index + 1) != Some(&b'"')
    {
        return None;
    }
    let value_start = index + 2;
    let value_end = value_start + text[value_start..].find('"')?;
    if value_end == value_start {
        return None;
    }
    let end = value_end + 1;
    if bytes
        .get(end)
        .is_some_and(|byte| !byte.is_ascii_whitespace())
    {
        return None;
    }
    Some((&text[start..index], &text[value_start..value_end], end))
}

fn wikidot_tab_head_token_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

fn wikidot_tab_head_tokens(text: &str) -> Vec<WikidotTabHeadToken<'_>> {
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if wikidot_tab_head_token_space(bytes[index]) {
            index += 1;
            continue;
        }
        if let Some((key, value, end)) = wikidot_tab_head_argument_at(text, index) {
            tokens.push(WikidotTabHeadToken {
                key: Some((key, value)),
                raw: &text[index..end],
            });
            index = end;
            continue;
        }
        let mut end = index;
        while end < bytes.len() && !wikidot_tab_head_token_space(bytes[end]) {
            end += 1;
        }
        tokens.push(WikidotTabHeadToken {
            key: None,
            raw: &text[index..end],
        });
        index = end;
    }
    tokens
}

fn wikidot_tab_head_normalize(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for word in text.split_ascii_whitespace() {
        if !output.is_empty() {
            output.push(' ');
        }
        output.push_str(word);
    }
    output
}

fn wikidot_tab_head_label(text: &str) -> String {
    let text = text.trim_start_matches(['\u{000b}', '\u{000c}']);
    let tokens = wikidot_tab_head_tokens(text);
    if tokens.is_empty() {
        return "untitled".to_owned();
    }

    if tokens.len() == 1
        && let Some((key, value)) = tokens[0].key
    {
        return if key == "title" {
            wikidot_tab_head_title_value(value)
        } else {
            "untitled".to_owned()
        };
    }

    let trailing_whitespace = text
        .as_bytes()
        .last()
        .is_some_and(|byte| byte.is_ascii_whitespace());
    let mut suffix_start = tokens.len();
    if !trailing_whitespace {
        while suffix_start > 0 && tokens[suffix_start - 1].key.is_some() {
            suffix_start -= 1;
        }
    }
    let suffix = &tokens[suffix_start..];
    let rest = &tokens[..suffix_start];

    let title = if rest.is_empty()
        && let Some(("title", value)) = suffix.first().and_then(|token| token.key)
    {
        Some(value)
    } else {
        suffix.iter().rev().find_map(|token| match token.key {
            Some(("title", value)) => Some(value),
            _ => None,
        })
    };
    if let Some(title) = title {
        return wikidot_tab_head_title_value(title);
    }
    if rest.is_empty() {
        return "untitled".to_owned();
    }

    let mut raw_joined = String::new();
    for token in rest {
        if !raw_joined.is_empty() {
            raw_joined.push(' ');
        }
        raw_joined.push_str(token.raw);
    }
    let joined = wikidot_tab_head_normalize(&raw_joined);
    let joined = joined.trim_matches(|character| matches!(character, '\0' | '\u{000b}'));
    if joined.is_empty()
        || joined == "0"
        || joined
            .chars()
            .all(|character| matches!(character, ' ' | '\t' | '\r' | '\n'))
    {
        return "untitled".to_owned();
    }
    if wikidot_tab_head_has_raw_construct(joined) {
        return String::new();
    }
    joined.to_owned()
}

/// The label of a tab head that held an inline construct: live keeps only the
/// trailing argument suffix after the last construct, and only its `title`
/// argument names the tab (`[[tab [[span]]x[[/span]] title="B"]]` -> `B`).
fn wikidot_tab_head_construct_label(text: &str) -> String {
    let tokens = wikidot_tab_head_tokens(text);
    if tokens.is_empty() {
        return String::new();
    }

    let trailing_whitespace = text
        .as_bytes()
        .last()
        .is_some_and(|byte| byte.is_ascii_whitespace());
    let mut suffix_start = tokens.len();
    if !trailing_whitespace {
        while suffix_start > 0 && tokens[suffix_start - 1].key.is_some() {
            suffix_start -= 1;
        }
    }
    if suffix_start == tokens.len() {
        return String::new();
    }

    let suffix = &tokens[suffix_start..];
    let rest = &tokens[..suffix_start];
    let title = if rest.is_empty()
        && let Some(("title", value)) = suffix.first().and_then(|token| token.key)
    {
        Some(value)
    } else {
        suffix.iter().rev().find_map(|token| match token.key {
            Some(("title", value)) => Some(value),
            _ => None,
        })
    };
    title.map(wikidot_tab_head_title_value).unwrap_or_default()
}

/// A title argument whose value holds raw inline markup evaluates to the empty
/// label, matching live's escaped placeholder handling.
fn wikidot_tab_head_title_value(value: &str) -> String {
    if wikidot_tab_head_has_raw_construct(value) {
        return String::new();
    }
    let normalized = wikidot_tab_head_normalize(value);
    if normalized == "0" {
        return "untitled".to_owned();
    }
    normalized
}

fn wikidot_tab_head_has_raw_construct(text: &str) -> bool {
    let mut search = 0;
    while let Some(offset) = text[search..].find("@@") {
        let close = offset + 2;
        if text[close..].contains("@@") {
            return true;
        }
        search = close;
    }
    let mut search = 0;
    while let Some(offset) = text[search..].find("@<") {
        let close = offset + 2;
        if text[close..].contains(">@") {
            return true;
        }
        search = close;
    }
    false
}

/// The line break that ends the last quoted row of a tab body is the row
/// terminator, not content: live drops it before the panel paragraph closes.
fn trim_wikidot_quote_tab_body_break<'t>(elements: &mut Vec<Element<'t>>) {
    while matches!(elements.last(), Some(Element::LineBreak)) {
        elements.pop();
    }
    if elements.is_empty() {
        return;
    }
    let Some(Element::Container(paragraph)) = elements.last_mut() else {
        return;
    };
    if paragraph.ctype() != ContainerType::Paragraph {
        return;
    }
    if !matches!(paragraph.elements().last(), Some(Element::LineBreak)) {
        return;
    }
    let inner = paragraph.elements_mut();
    inner.pop();
    if inner.is_empty() {
        elements.pop();
    }
}

/// A tab head whose title is an elided `[[footnoteblock]]` fails, but live
/// keeps the head as literal tab content with the footnoteblock construct
/// removed: `[[tab [[footnoteblock]]]]` renders `[[tab ]]`.
fn wikidot_degraded_tab_head_literal<'t>(
    source: &'t str,
    opener_start: usize,
) -> Option<(std::borrow::Cow<'t, str>, usize)> {
    let head_end = source[opener_start..]
        .find('\n')
        .map_or(source.len(), |offset| opener_start + offset);
    let head = &source[opener_start..head_end];
    let lower = head.to_ascii_lowercase();
    let mut search = 0;
    let construct_start = loop {
        let found = lower[search..].find("[[footnoteblock")? + search;
        let after_name = found + 2 + "footnoteblock".len();
        match lower.as_bytes().get(after_name) {
            Some(b']') | Some(b' ') | Some(b'\t') => break found,
            Some(_) => search = after_name,
            None => return None,
        }
    };
    let construct_end = head[construct_start..].find("]]")? + construct_start + 2;
    let closer = head[construct_end..].find("]]")? + construct_end;
    let mut literal = String::new();
    literal.push_str(&head[..construct_start]);
    literal.push_str(&head[closer..closer + 2]);
    Some((std::borrow::Cow::Owned(literal), opener_start + closer + 2))
}

fn parse_tab<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Parsing tab block (name '{name}', in-head {in_head})");
    assert!(!flag_star, "Tab doesn't allow star flag");
    assert!(!flag_score, "Tab doesn't allow score flag");
    assert_block_name(&BLOCK_TAB, name);

    let legacy = parser.settings().layout.legacy();
    let leading_space = legacy
        && parser
            .full_text()
            .inner()
            .as_bytes()
            .get(opener_start + 2)
            .is_some_and(|byte| matches!(byte, b' ' | b'\t' | b'\n' | b'\r'));
    if legacy && leading_space {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if legacy
        && in_head
        && !leading_space
        && matches!(
            parser.wikidot_head_space_region(opener_start, false),
            WikidotHeadSpaceRegion::SingleSeparator
        )
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let head_has_elided_footnoteblock = legacy && in_head && {
        let head_start = parser.current().span_start();
        let mut end = head_start;
        for token in std::iter::once(parser.current()).chain(parser.remaining()) {
            if matches!(
                token.token,
                Token::RightBlock
                    | Token::RightLink
                    | Token::LineBreak
                    | Token::ParagraphBreak
                    | Token::InputEnd
            ) {
                end = token.span_start();
                break;
            }
        }
        parser.full_text().inner()[head_start..end]
            .to_ascii_lowercase()
            .contains("[[footnoteblock")
    };

    let mut leading_size_tab_break = false;
    let mut leading_ws_empty_raw_break = false;
    let (label, leftover, saw_title_unit) = if in_head {
        let checkpoint = parser.clone();
        let records_before = parser.degraded_title_record_count();
        match collect_tab_label(parser) {
            Ok(TabLabel {
                label,
                leftover,
                saw_unit,
            }) => {
                if leftover.is_none() {
                    if parser.current().token == Token::LineBreak {
                        parser.step()?;
                    } else if legacy
                        && parser.current().token == Token::Whitespace
                        && parser
                            .look_ahead(0)
                            .is_some_and(|token| token.token == Token::LineBreak)
                    {
                        if parser.in_wikidot_size_body() {
                            leading_size_tab_break = true;
                            parser.step()?;
                            parser.step()?;
                        } else if let Some(next_token) = parser.look_ahead(1) {
                            let rest =
                                &parser.full_text().inner()[next_token.span_start()..];
                            if rest.starts_with("@@@@\n") || rest.starts_with("@@@@\r\n")
                            {
                                leading_ws_empty_raw_break = true;
                                parser.step()?;
                                parser.step()?;
                            }
                        }
                    }
                }
                (Some(label), leftover, saw_unit)
            }
            Err(error) => {
                if legacy
                    && parser.degraded_title_record_count() > records_before
                    && let Some((literal, head_end)) = wikidot_degraded_tab_head_literal(
                        parser.full_text().inner(),
                        opener_start,
                    )
                {
                    parser.update(&checkpoint);
                    while parser.current().span_start() < head_end {
                        parser.step()?;
                    }
                    return ok!(true; Elements::Single(Element::Text(literal)), Vec::new());
                }
                return Err(error);
            }
        }
    } else {
        (None, None, false)
    };

    let label = if legacy {
        match label {
            None => std::borrow::Cow::Borrowed("untitled"),
            Some(value) => {
                if head_has_elided_footnoteblock {
                    value
                } else if saw_title_unit {
                    std::borrow::Cow::Owned(wikidot_tab_head_construct_label(&value))
                } else {
                    std::borrow::Cow::Owned(wikidot_tab_head_label(&value))
                }
            }
        }
    } else {
        match label {
            Some(value) => value,
            None => {
                return Err(parser.make_err(ParseErrorKind::BlockMissingArguments));
            }
        }
    };

    let quote_split = legacy && parser.wikidot_tab_quote_ejection();
    let tab_ordinal = quote_split.then(|| parser.wikidot_tabview_tab_ordinal());
    let late_anchor = tab_ordinal
        .filter(|_| parser.wikidot_tabview_ejected())
        .map(|_| parser.quote_escaped_units_len())
        .filter(|anchor| *anchor > 0);
    let leftover_gap = if legacy && leftover.is_some() {
        match parser.current().token {
            Token::LineBreak => Some(TabLeftoverGap::Line),
            Token::ParagraphBreak => Some(TabLeftoverGap::Paragraph),
            _ => None,
        }
    } else {
        None
    };

    let restore_literal_residuals = legacy
        && parser.wikidot_tab_quote_ejection()
        && parser.quote_body_literal_residuals() == Some(false);
    if restore_literal_residuals {
        parser.set_quote_body_literal_residuals(true);
    }
    // Live Wikidot re-parses the tab body as its own chunk, so a native
    // list, definition list, or same-line simple table starting on the opener
    // line is at a line start there even though the tab head precedes it
    // physically.
    if legacy
        && (matches!(
            parser.current().token,
            Token::BulletItem | Token::NumberedItem | Token::Colon
        ) || (leftover.is_none()
            && !parser.start_of_line()
            && is_table_column_token(parser.current().token)))
    {
        parser.mark_virtual_start_of_line();
    }
    let tab_body_start = parser.current().span_start();
    let previous_soft_ended = parser.take_wikidot_body_soft_ended();
    let body = if legacy
        && parser
            .shared
            .store
            .cursor
            .borrow()
            .tabview_yield_on_table_cell
            .get()
    {
        parser.push_body_end_boundary(BLOCK_TAB.accepts_names, true);
        let rule = parser.rule();
        let collected =
            gather_paragraphs(parser, rule, Some(wikidot_at_tab_or_table_cell_close));
        parser.pop_body_end_boundary();
        match collected {
            Ok(success) => {
                if wikidot_at_table_cell_close(parser) {
                    parser
                        .shared
                        .store
                        .cursor
                        .borrow()
                        .tabview_yielded_on_table_cell
                        .set(true);
                    Ok(success)
                } else {
                    if wikidot_at_block_closer_named(parser, BLOCK_TAB.accepts_names) {
                        parser.get_end_block().expect("verified tab closer");
                    }
                    Ok(success)
                }
            }
            Err(error) => Err(error),
        }
    } else {
        parser.get_body_elements(&BLOCK_TAB, true)
    };
    let tab_soft_ended = parser.take_wikidot_body_soft_ended();
    if previous_soft_ended {
        parser.set_wikidot_body_soft_ended(true);
    }
    if restore_literal_residuals {
        parser.set_quote_body_literal_residuals(false);
    }
    let (mut elements, mut errors, _) = body?.into();
    if parser.settings().layout.legacy()
        && parser.wikidot_tab_quote_ejection()
        && parser.quote_body_cursor().is_some()
        && let Some(required_depth) = parser.native_blockquote_depth()
    {
        let mut probe = parser.clone();
        if matches!(
            probe.prepare_quote_body_line(),
            Ok(QuoteBodyLineStatus::Boundary)
        ) {
            if tab_soft_ended {
                scan_tab_close_after_soft_end(parser, required_depth, &mut errors)?;
            } else if parser.current().token != Token::ParagraphBreak {
                parser.set_wikidot_tabview_ejected(true);
            }
        }
    }
    if let Some(leftover) = leftover {
        // Live keeps the residual closer of a malformed tab head in the tab
        // body's inline flow. When the body starts on the next physical line,
        // that newline survives as a break inside the same paragraph; when the
        // next line starts its own block, or a blank line follows, the residual
        // text becomes a paragraph of its own.
        let text = Element::Text(std::borrow::Cow::Borrowed(leftover));
        let mut joined = false;
        if legacy
            && matches!(leftover_gap, None | Some(TabLeftoverGap::Line))
            && let Some(Element::Container(paragraph)) = elements.first_mut()
            && paragraph.ctype() == ContainerType::Paragraph
        {
            if leftover_gap == Some(TabLeftoverGap::Line) {
                paragraph.elements_mut().insert(0, Element::LineBreak);
            }
            paragraph.elements_mut().insert(0, text.clone());
            joined = true;
        }
        if !joined {
            if leftover_gap.is_some() {
                elements.insert(
                    0,
                    Element::Container(Box::new(Container::new(
                        ContainerType::Paragraph,
                        vec![text],
                        AttributeMap::new(),
                    ))),
                );
            } else {
                elements.insert(0, text);
            }
        }
    } else if leading_size_tab_break {
        if let Some(Element::Container(paragraph)) = elements.first_mut()
            && paragraph.ctype() == ContainerType::Paragraph
        {
            paragraph.elements_mut().insert(0, Element::LineBreak);
        } else if !elements.is_empty() {
            elements.insert(0, Element::LineBreak);
        }
    } else if leading_ws_empty_raw_break {
        if let Some(Element::Container(paragraph)) = elements.first_mut()
            && paragraph.ctype() == ContainerType::Paragraph
        {
            paragraph.elements_mut().insert(0, Element::LineBreak);
        } else {
            elements.splice(
                0..0,
                (!elements.is_empty()).then(|| {
                    Element::Container(Box::new(Container::new(
                        ContainerType::Paragraph,
                        vec![Element::LineBreak],
                        AttributeMap::new(),
                    )))
                }),
            );
        }
    }
    if legacy && parser.wikidot_tab_quote_ejection() {
        trim_wikidot_quote_tab_body_break(&mut elements);
    }
    if legacy {
        trim_wikidot_trailing_explicit_list_break(&mut elements);
        normalize_wikidot_tab_leading_scored_anchor(
            parser.full_text().inner(),
            tab_body_start,
            &mut elements,
        );
    }
    let row_cut = if legacy {
        parser.wikidot_row_suffix_cut()
    } else {
        RowSuffixCut::None
    };
    let interior_cut = if legacy {
        parser.wikidot_render_interior_row_cut()
    } else {
        RowSuffixCut::None
    };
    let mut row_suffix = if legacy {
        crate::parsing::rule::impls::eject_wikidot_row_suffix(parser, &mut elements)
    } else {
        Vec::new()
    };
    let collapsible_cut =
        row_cut == RowSuffixCut::Collapsible || interior_cut == RowSuffixCut::Collapsible;
    if legacy
        && row_suffix.is_empty()
        && collapsible_cut
        && let Some(tail) = eject_collapsible_row_suffix_paragraph(&mut elements)
    {
        row_suffix = tail;
    }
    if legacy
        && row_suffix.is_empty()
        && collapsible_cut
        && let Some(mut tail) =
            crate::parsing::rule::impls::eject_wikidot_row_cut_marker(&mut elements)
    {
        ensure_leading_break_for_tab_foster(&mut tail);
        tail.insert(
            0,
            Element::Partial(PartialElement::WikidotFoster(Box::new(Vec::new()))),
        );
        row_suffix = tail;
    }
    if legacy {
        parser.clear_wikidot_render_interior_row_cut();
    }
    let tab_has_top_level_table = elements
        .iter()
        .any(|element| matches!(element, Element::Table(_)));
    let tab_row_cut = if collapsible_cut && tab_has_top_level_table {
        Some(WikidotRowCut::Collapsible)
    } else {
        None
    };

    // A tab whose opener sits in a later quote segment (after an ejection in
    // this view) renders its panel as a bare div in that segment, not inside
    // segment 1's navset. The scan that handled the ejection left that segment
    // as the trailing blockquote chain of the last escaped unit; the unit count
    // captured at the opener identifies it.
    let mut remote_tab = false;
    if let (Some(anchor), Some(ordinal)) = (late_anchor, tab_ordinal)
        && parser.quote_split_segment_available(anchor)
    {
        let panel =
            wikidot_split_tab_panel_element(ordinal, std::mem::take(&mut elements));
        let inserted = parser.append_quote_split_segment_element(anchor, panel);
        debug_assert!(
            inserted,
            "quote split segment availability was just checked"
        );
        remote_tab = inserted;
    }
    if let Some(ordinal) = tab_ordinal {
        parser.set_wikidot_tabview_tab_ordinal(ordinal + 1);
        if remote_tab {
            parser.push_wikidot_tabview_remote_ordinal(ordinal);
        }
    }

    if legacy && !row_suffix.is_empty() {
        row_suffix.retain(|element| {
            !matches!(
                element,
                Element::Partial(PartialElement::WikidotBlockClose(kind))
                    if elements.iter().any(|el| matches!(
                        el,
                        Element::Partial(PartialElement::WikidotBlockOpen(shell))
                            if shell.head_byte() == kind.head()
                    ))
            )
        });
    }

    let element = Element::Partial(PartialElement::Tab(Box::new(Tab {
        label,
        elements,
        wikidot_label_spans: Vec::new(),
        wikidot_row_cut: tab_row_cut,
    })));

    let trailing_size_tab_break = legacy
        && row_suffix.is_empty()
        && parser.in_wikidot_size_body()
        && parser.current().token == Token::Whitespace
        && parser
            .look_ahead(0)
            .is_some_and(|token| token.token == Token::LineBreak);
    if trailing_size_tab_break {
        parser.step()?;
        parser.step()?;
    }

    let leading_line_break = legacy
        && !parser.in_wikidot_size_body()
        && opener_start > 0
        && parser.full_text().inner()[..opener_start].ends_with('\n');

    if row_suffix.is_empty() && !trailing_size_tab_break && !leading_line_break {
        success_elements_with_paragraph_safety(false, element, errors)
    } else {
        let mut output = Vec::with_capacity(row_suffix.len() + 3);
        if leading_line_break {
            output.push(Element::LineBreak);
        }
        output.push(element);
        if trailing_size_tab_break {
            output.push(Element::LineBreaks(std::num::NonZeroU32::MIN));
        }
        output.extend(row_suffix);
        ok!(false; output, errors)
    }
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn render_wikidot(source: &str) -> (String, Vec<ParseError>) {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        (HtmlRender.render(&tree, &page_info, &settings).body, errors)
    }

    #[test]
    fn wikidot_named_tabview_and_untitled_tab_match_live_behavior() {
        let (html, errors) = render_wikidot(
            "NAME:\n[[tabview Foo]]\n[[tab Bar]].[[/tab]]\n[[/tabview]]\nNO LABEL:\n[[tabview]]\n[[tab]].[[/tab]]\n[[/tabview]]",
        );

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(
            html.starts_with("NAME:<br />\nFoo Foo\n<div id=\"wiki-tabview-"),
            "{html}",
        );
        assert!(html.contains("<em>Bar</em>"), "{html}");
        assert!(html.contains("NO LABEL:<br />\n"), "{html}");
        assert!(html.contains("<em>untitled</em>"), "{html}");
        assert!(!html.contains("<p>NAME:"), "{html}");
        assert!(!html.contains("<script"), "{html}");
    }

    #[test]
    fn wikidot_tab_zero_title_falls_back_to_untitled() {
        for source in [
            "[[tabview]]\n[[tab 0]]\nbody\n[[/tab]]\n[[/tabview]]",
            "[[tabview]]\n[[tab title=\"0\"]]\nbody\n[[/tab]]\n[[/tabview]]",
            "[[tabview]]\n[[tab  0 ]]\nbody\n[[/tab]]\n[[/tabview]]",
            "[[tabview]]\n[[tab title=\" 0 \"]]\nbody\n[[/tab]]\n[[/tabview]]",
            "[[tabview]]\n[[tab foo title=\"0\"]]\nbody\n[[/tab]]\n[[/tabview]]",
            "[[tabview]]\n[[tab 0 foo=\"bar\"]]\nbody\n[[/tab]]\n[[/tabview]]",
            "[[tabview]]\n[[tab [[span]]x[[/span]] title=\"0\"]]\nbody\n[[/tab]]\n[[/tabview]]",
        ] {
            let (html, errors) = render_wikidot(source);
            assert!(errors.is_empty(), "{source}: {errors:#?}");
            assert!(html.contains("<em>untitled</em>"), "{source}: {html}");
            assert!(!html.contains("<em>0</em>"), "{source}: {html}");
        }

        for (source, expected) in [
            (
                "[[tabview]]\n[[tab 00]]\nbody\n[[/tab]]\n[[/tabview]]",
                "<em>00</em>",
            ),
            (
                "[[tabview]]\n[[tab \"0\"]]\nbody\n[[/tab]]\n[[/tabview]]",
                "<em>&quot;0&quot;</em>",
            ),
            (
                "[[tabview]]\n[[tab 0 0]]\nbody\n[[/tab]]\n[[/tabview]]",
                "<em>0 0</em>",
            ),
            (
                "[[tabview]]\n[[tab @@0@@]]\nbody\n[[/tab]]\n[[/tabview]]",
                "<a href=\"javascript:;\"></a>",
            ),
        ] {
            let (html, errors) = render_wikidot(source);
            assert!(errors.is_empty(), "{source}: {errors:#?}");
            assert!(html.contains(expected), "{source}: {html}");
            assert!(!html.contains("<em>untitled</em>"), "{source}: {html}");
        }
    }

    #[test]
    fn underclosed_wikidot_tabviews_reuse_semantic_failure_cache() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = format!(
            "{}X{}",
            "[[tabview]]".repeat(128),
            "[[/tabview]]".repeat(64),
        );
        let tokenization = crate::tokenize(&source);
        crate::reset_work();
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(
            crate::work_within_linear_bound(256, 4096),
            "work {} exceeded linear bound for {} input bytes",
            crate::work_units(),
            crate::input_bytes(),
        );
        assert_eq!(errors.len(), 512);
        assert!(html.contains("[[tabview]]"), "{html}");
    }

    #[test]
    fn tabviews_reuse_unclosed_collapsible_failures() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = format!(
            "{}{}{}",
            "[[tabview]]".repeat(64),
            "[[collapsible]]".repeat(64),
            "[[/tabview]]".repeat(128),
        );
        let tokenization = crate::tokenize(&source);
        crate::reset_work();
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(
            crate::work_within_linear_bound(256, 4096),
            "work {} exceeded linear bound for {} input bytes",
            crate::work_units(),
            crate::input_bytes(),
        );
        assert!(!errors.is_empty());
        assert!(html.contains("[[tabview]]"), "{html}");
    }

    #[test]
    fn tab_title_token_block_name_variants() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for (source, expected) in [
            ("[[div]]", Some(BlockKind::Div)),
            ("[[ div]]", Some(BlockKind::Div)),
            ("[[span_]]", Some(BlockKind::Span)),
            ("[[notablock]]", None),
            ("[[a\nb]]", Some(BlockKind::Anchor)),
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            parser.step().expect("token should follow input start");
            let tokens: Vec<_> = std::iter::once(parser.current())
                .chain(parser.remaining())
                .collect();
            assert_eq!(
                tab_title_token_block_kind(source, &tokens, 0, Layout::Wikidot),
                expected,
                "mismatch for {source:?}",
            );
        }
    }

    #[test]
    fn crossed_div_closed_inside_tabview_does_not_leak_closer() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[div class=\"a\"]]\n[[tabview]]\n[[tab t1]]\nhello\n[[/div]]\n[[/tab]]\n[[/tabview]]",
            "[[div class=\"a\"]]\nbefore\n[[tabview]]\n[[tab t1]]\nhello\n[[/div]]\nafter\n[[/tab]]\n[[/tabview]]",
            "[[div class=\"a\"]]\n[[tabview]]\n[[tab t1]]\none\n[[/div]]\n[[/tab]]\n[[tab t2]]\ntwo\n[[/tab]]\n[[/tabview]]",
            "[[div class=\"a\"]]\n[[tabview]]\n[[tab t1]]\none\n[[/tab]]\n[[/div]]\n[[tab t2]]\ntwo\n[[/tab]]\n[[/tabview]]",
        ] {
            let mut text = source.to_owned();
            crate::preprocess_for_layout(&mut text, Layout::Wikidot);
            let tokenization = crate::tokenize(&text);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert!(errors.is_empty(), "{source:?}: {errors:#?}");
            assert!(!html.contains("[[/div]]"), "{source:?}: {html}");
            assert!(html.starts_with("<div class=\"a\">"), "{source:?}: {html}");
            assert!(html.contains("yui-navset"), "{source:?}: {html}");
        }
    }

    #[test]
    fn iftags_wrapping_tabs_keeps_tabview_intact() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[tabview]]\n[[iftags -foo]]\n[[tab T1]]hi[[/tab]]\n[[/iftags]]\n[[/tabview]]",
            "[[tabview]]\n[[tab T1]]ok[[/tab]]\n[[iftags +foo]]\n[[tab T2]]no[[/tab]]\n[[/iftags]]\n[[/tabview]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert!(errors.is_empty(), "{source:?}: {errors:#?}");
            assert!(html.contains("yui-navset"), "{source:?}: {html}");
            assert!(!html.contains("[[/tabview]]"), "{source:?}: {html}");
        }
    }

    #[test]
    fn wikidot_refcorr162_size_spanning_tab_trailing_whitespace() {
        let (html, _) = render_wikidot(
            "[[tabview]]\n[[tab A]]\n[[size 80%]]\na\n[[/tab]] \t\n[[tab B]] \t\n[[size 1.2em]]b[[/size]]\n[[/tab]]\n[[/tabview]]",
        );
        assert!(
            html.contains(
                "<div id=\"wiki-tab-0-0\"><p><span style=\"font-size:80%;\"><br />\na</span></p></div><span style=\"font-size:80%;\"><br /></span><div id=\"wiki-tab-0-1\" style=\"display:none\"><p><span style=\"font-size:80%;\"><br />\n[[size 1.2em]]b</span></p></div>"
            ),
            "i329-live-witness-size-spanning-tab-closers-ws: {html}",
        );

        let (html, _) = render_wikidot(
            "[[size 120%]]\n[[tabview]]\n[[tab T1]]  \n[[size smaller]]sm[[/size]]\n[[/tab]]\n[[/tabview]]\n[[/size]]",
        );
        assert!(
            html.contains(
                "<div id=\"wiki-tab-0-0\"><p><span style=\"font-size:120%;\"><br />\n<span style=\"font-size:smaller;\">sm</span></span></p></div>"
            ),
            "i329-live-witness-size-wrapping-tabview-tab-ws: {html}",
        );

        let (html, _) = render_wikidot(
            "[[tabview]]\n[[tab A]]\n[[size 80%]]\na\n[[/tab]]\n[[tab B]]\n[[size 1.2em]]b[[/size]]\n[[/tab]]\n[[/tabview]]",
        );
        assert!(
            html.contains(
                "<div id=\"wiki-tab-0-0\"><p><span style=\"font-size:80%;\"><br />\na</span></p></div><div id=\"wiki-tab-0-1\" style=\"display:none\"><p><span style=\"font-size:80%;\">[[size 1.2em]]b</span></p></div>"
            ),
            "ctrl-i329-size-spanning-tab-closers-no-ws: {html}",
        );
    }

    #[test]
    fn wikidot_refcorr59_tab_opener_trailing_ws_before_empty_raw() {
        for (label, source) in [
            (
                "T11-tabline-and-heading-trailing",
                "[[tabview]]\n[[tab T11]] \n@@@@\n+* Heading T11 \n@@@@\n\nbody T11\n[[/tab]]\n[[/tabview]]",
            ),
            (
                "T13-emptyraw-heading-no-trailing",
                "[[tabview]]\n[[tab T13]] \n@@@@\n+* Heading T13\n@@@@\n\nbody T13\n[[/tab]]\n[[/tabview]]",
            ),
        ] {
            let (html, _) = render_wikidot(source);
            assert!(
                html.contains("<div id=\"wiki-tab-0-0\"><p><br /></p><h1><span>"),
                "{label} must preserve leading break paragraph: {html}",
            );
        }

        for (label, source) in [
            (
                "T9-no-trailing-no-raw",
                "[[tabview]]\n[[tab T9]]\n+* Heading T9 \nbody T9\n[[/tab]]\n[[/tabview]]",
            ),
            (
                "T10-no-trailing-with-raw",
                "[[tabview]]\n[[tab T10]]\n@@@@\n+* Heading T10 \n@@@@\n\nbody T10\n[[/tab]]\n[[/tabview]]",
            ),
            (
                "ctrl-trailing-ws-without-raw",
                "[[tabview]]\n[[tab T]] \n+* Heading\nbody\n[[/tab]]\n[[/tabview]]",
            ),
        ] {
            let (html, _) = render_wikidot(source);
            assert!(
                !html.contains("<p><br /></p>"),
                "{label} control must not emit leading break paragraph: {html}",
            );
        }
    }

    #[test]
    fn wikidot_refcorr108_112_failed_tab_lead_parity() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "refcorr108-ak-038-same-line-failed-tab",
                "[[tabview]]\n[[tab ]] x [[/tab]][[tab G]] g [[/tab]]\n[[/tabview]]",
                "<div class=\"yui-content\">[[tab ]] x [[/tab]]<div id=\"wiki-tab-0-0\"><p>g</p></div></div>",
            ),
            (
                "refcorr112-newline-separated-failed-tab-control",
                "[[tabview]]\n[[tab ]] x [[/tab]]\n[[tab G]] g [[/tab]]\n[[/tabview]]",
                "<div class=\"yui-content\">[[tab ]] x [[/tab]]<br />\n<div id=\"wiki-tab-0-0\"><p>g</p></div></div>",
            ),
        ];

        for (label, source, expected_fragment) in cases {
            let (html, _) = render_wikidot(source);
            assert!(
                html.contains(expected_fragment),
                "{label}: expected {expected_fragment:?} in {html}",
            );
        }
    }

    #[test]
    fn wikidot_refcorr205_rc205_10_unclosed_nested_table_in_tab_cell() {
        let source = "[[table]]\n[[row]]\n[[cell]]\n[[tabview]]\n[[tab T1]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/tab]]\n[[/tabview]]\n[[/cell]]\n[[/row]]\n[[/table]]";
        let (html, _) = render_wikidot(source);
        assert!(
            html.starts_with("<br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td><div id=\"wiki-tabview-"),
            "rc205-10 must foster-parent outer cell/row closers before table: {html:?}",
        );
        assert!(
            html.ends_with("<div class=\"yui-content\"><div id=\"wiki-tab-0-0\"><p>[[table]]<br />\n[[row]]<br />\n[[cell]]a</p></div></div></div></td>\n</tr>\n</table>"),
            "rc205-10 tab body must stop before inner [[/cell]]: {html:?}",
        );

        // Control: properly closed nested table inside [[tabview]]/[[tab]] in [[cell]]
        // renders as a nested <table> without yielding.
        let closed_control = "[[table]]\n[[row]]\n[[cell]]\n[[tabview]]\n[[tab T1]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/table]]\n[[/tab]]\n[[/tabview]]\n[[/cell]]\n[[/row]]\n[[/table]]";
        let (closed_html, _) = render_wikidot(closed_control);
        assert!(
            closed_html.starts_with("<table>\n<tr>\n<td><div id=\"wiki-tabview-")
                && closed_html.contains("<div id=\"wiki-tab-0-0\"><table>\n<tr>\n<td>a</td>\n</tr>\n</table></div>"),
            "closed nested table control must render nested <table>: {closed_html:?}",
        );
    }

    #[test]
    fn wikidot_bibcite_before_tabview_preserves_paragraph_wrapper() {
        let unresolved =
            "((bibcite a))\n[[tabview]]\n[[tab T1]]\nx\n[[/tab]]\n[[/tabview]]";
        let (unresolved_html, _) = render_wikidot(unresolved);
        assert!(
            unresolved_html.starts_with(
                "<p><span class=\"error-inline\">Bibliography item <em>a</em> not found.</span><br /></p><div id=\"wiki-tabview-"
            ),
            "unresolved bibcite before tabview must keep <p>...<br /></p>: {unresolved_html:?}",
        );

        let resolved = "((bibcite a))\n[[tabview]]\n[[tab T1]]\nx\n[[/tab]]\n[[/tabview]]\n\n[[bibliography]]\n: a : Book\n[[/bibliography]]";
        let (resolved_html, _) = render_wikidot(resolved);
        assert!(
            resolved_html.starts_with("<p><a href=\"javascript:;\" class=\"bibcite\"")
                && resolved_html.contains("1</a><br /></p><div id=\"wiki-tabview-"),
            "resolved bibcite before tabview must keep <p>...<br /></p>: {resolved_html:?}",
        );

        let with_text =
            "((bibcite a)) x\n[[tabview]]\n[[tab T1]]\nx\n[[/tab]]\n[[/tabview]]";
        let (with_text_html, _) = render_wikidot(with_text);
        assert!(
            with_text_html.starts_with(
                "<span class=\"error-inline\">Bibliography item <em>a</em> not found.</span> x<br />\n<div id=\"wiki-tabview-"
            ),
            "bibcite with prose before tabview must stay unwrapped: {with_text_html:?}",
        );
    }

    #[test]
    fn wikidot_tab_leading_scored_anchor_unwraps_or_merges_by_follower() {
        for (name, body, expected_fragment) in [
            (
                "collapsible-nl",
                "[[a_ href=\"#x\"]]x[[/a]]\n[[collapsible]]\nin\n[[/collapsible]]",
                "<div id=\"wiki-tab-0-0\"><a href=\"#x\">x</a><div class=\"collapsible-block\">",
            ),
            (
                "collapsible-blank",
                "[[a_ href=\"#x\"]]x[[/a]]\n\n[[collapsible]]\nin\n[[/collapsible]]",
                "<div id=\"wiki-tab-0-0\"><a href=\"#x\">x</a><div class=\"collapsible-block\">",
            ),
            (
                "note",
                "[[a_ href=\"#x\"]]x[[/a]]\n[[note]]\nin\n[[/note]]",
                "<div id=\"wiki-tab-0-0\"><a href=\"#x\">x</a><div class=\"wiki-note\">",
            ),
            (
                "code",
                "[[a_ href=\"#x\"]]x[[/a]]\n[[code]]\nx\n[[/code]]",
                "<div id=\"wiki-tab-0-0\"><a href=\"#x\">x</a><div class=\"code\">",
            ),
            (
                "div",
                "[[a_ href=\"#x\"]]x[[/a]]\n[[div]]\nin\n[[/div]]",
                "<div id=\"wiki-tab-0-0\"><a href=\"#x\">x</a><div><p>in</p></div></div>",
            ),
            (
                "hr",
                "[[a_ href=\"#x\"]]x[[/a]]\n----",
                "<div id=\"wiki-tab-0-0\"><a href=\"#x\">x</a><hr></div>",
            ),
            (
                "heading",
                "[[a_ href=\"#x\"]]x[[/a]]\n+* H",
                "<div id=\"wiki-tab-0-0\"><a href=\"#x\">x</a><h1><span>H</span></h1></div>",
            ),
            (
                "blockquote",
                "[[a_ href=\"#x\"]]x[[/a]]\n> q",
                "<div id=\"wiki-tab-0-0\"><a href=\"#x\">x</a><blockquote><p>q</p></blockquote></div>",
            ),
            (
                "blank-para-merge",
                "[[a_ href=\"#x\"]]x[[/a]]\n\npara",
                "<div id=\"wiki-tab-0-0\"><p><a href=\"#x\">x</a>para</p></div>",
            ),
            (
                "ctrl-table-keeps-p",
                "[[a_ href=\"#x\"]]x[[/a]]\n[[table]]\n[[row]][[cell]]c[[/cell]][[/row]]\n[[/table]]",
                "<div id=\"wiki-tab-0-0\"><p><a href=\"#x\">x</a></p><table>",
            ),
            (
                "ctrl-ul-keeps-p",
                "[[a_ href=\"#x\"]]x[[/a]]\n[[ul]]\n[[li]]i[[/li]]\n[[/ul]]",
                "<div id=\"wiki-tab-0-0\"><p><a href=\"#x\">x</a></p><ul>",
            ),
            (
                "ctrl-unscored-anchor-keeps-p",
                "[[a href=\"#x\"]]x[[/a]]\n----",
                "<div id=\"wiki-tab-0-0\"><p><a href=\"#x\">x</a></p><hr></div>",
            ),
        ] {
            let input = format!("[[tabview]]\n[[tab T]]\n{body}\n[[/tab]]\n[[/tabview]]");
            let (html, _) = render_wikidot(&input);
            assert!(
                html.contains(expected_fragment),
                "{name}: expected {expected_fragment:?} in {html:?}",
            );
        }
    }

    #[test]
    fn wikidot_quote_scored_anchor_suppresses_following_tabview() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source =
            "> [[a_ href=\"https://example.com\"]]lk[[/a]]\n> [[tabview]]\n> [[tab T1]]\n> t\n> [[/tab]]\n> [[/tabview]]"
                .to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(
            html,
            "<blockquote><a href=\"https://example.com\">lk</a>[[tabview]]<br />\n[[tab T1]]<br />\nt<br />\n[[/tab]]<br />\n[[/tabview]]</blockquote>"
        );
    }

    #[test]
    fn wikidot_advanced_table_cell_wraps_lead_before_paragraph_list() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source =
            "[[table]]\n[[row]]\n[[cell]]\nlead\n[[ul_]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n[[/cell]]\n[[/row]]\n[[/table]]"
                .to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(
            html,
            "<table>\n<tr>\n<td><p>lead</p><ul>\n<li>a\n<p>b</p>\n</li>\n</ul></td>\n</tr>\n</table>"
        );
    }

    #[test]
    fn wikidot_tabview_after_underscore_line_break_stays_literal() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source =
            "a _\n[[tabview]]\n[[tab A]]\nt\n[[/tab]]\n[[/tabview]]".to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(
            !html.contains("yui-navset") && html.contains("[[tabview]]"),
            "tabview after underscore line break must remain literal: {html}"
        );

        let mut heading_src = "+* Hidden \\
~~~~> _
[[tabview]]
[[tab T]]
body
[[/tab]]
[[/tabview]]"
            .to_owned();
        crate::preprocess_for_layout(&mut heading_src, settings.layout);
        let tokens = crate::tokenize(&heading_src);
        let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
        let heading_html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(
            heading_html.contains("yui-navset"),
            "tabview after heading ending with trailing underscore must parse: {heading_html}"
        );

        let mut math_src = "[[math]]
a+b
[[/math]] _
[[tabview]]
[[tab T]]
body
[[/tab]]
[[/tabview]]"
            .to_owned();
        crate::preprocess_for_layout(&mut math_src, settings.layout);
        let tokens = crate::tokenize(&math_src);
        let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
        let math_html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(
            math_html.contains("yui-navset"),
            "tabview after math closer + space + underscore must parse: {math_html}"
        );
    }

    fn gate_tab<'t>(label: &'t str) -> TabViewItem<'t> {
        TabViewItem::Tab(Tab {
            label: std::borrow::Cow::Borrowed(label),
            elements: Vec::new(),
            wikidot_label_spans: Vec::new(),
            wikidot_row_cut: None,
        })
    }

    fn gate_text<'t>(text: &'t str) -> TabViewItem<'t> {
        TabViewItem::Content(vec![Element::Text(std::borrow::Cow::Borrowed(text))])
    }

    fn gate_link<'t>(link: LinkLocation<'t>, label: LinkLabel<'t>) -> Element<'t> {
        Element::Link {
            ltype: crate::tree::LinkType::Direct,
            link: Box::new(link),
            label: Box::new(label),
            target: None,
        }
    }

    fn gate_page(extra: Option<&str>) -> LinkLocation<'static> {
        LinkLocation::Page(crate::data::PageRef {
            site: None,
            page: "some-page".to_owned(),
            extra: extra.map(str::to_owned),
        })
    }

    #[test]
    fn failed_tab_gate_accepts_only_failed_tab_debris() {
        assert!(!wikidot_tabview_failed_content_gate(&[]));
        assert!(!wikidot_tabview_failed_content_gate(&[gate_text(
            "  \n\t "
        )]));
        assert!(wikidot_tabview_failed_content_gate(&[gate_text(
            "[[tab ]] x [[/tab]]"
        )]));
        assert!(!wikidot_tabview_failed_content_gate(&[gate_text(
            "[[tab ]] x [[/tab]] stray"
        )]));
        assert!(!wikidot_tabview_failed_content_gate(&[gate_text(
            "stray [[tab ]] x [[/tab]]"
        )]));
        assert!(wikidot_tabview_failed_content_gate(&[gate_text(
            "[[tab\n]] x [[/tab]]"
        )]));
        assert!(!wikidot_tabview_failed_content_gate(&[gate_text(
            "[[tab x] y [[/tab]]"
        )]));
        assert!(!wikidot_tabview_failed_content_gate(&[gate_text(
            "[[ tab Good]] g [[/tab]]"
        )]));
        assert!(wikidot_tabview_failed_content_gate(&[
            gate_tab("Good"),
            gate_text("[[ tab Good]] g [[/tab]]"),
        ]));
        assert!(!wikidot_tabview_failed_content_gate(&[gate_text(
            "[[ tab Good]] g"
        )]));
        assert!(!wikidot_tabview_failed_content_gate(&[
            gate_tab("Good"),
            gate_text("[[tab ]] x"),
        ]));
        assert!(wikidot_tabview_failed_content_gate(&[
            gate_text("[[tab ]] x"),
            gate_tab("Good"),
        ]));
        assert!(!wikidot_tabview_failed_content_gate(&[gate_text(
            "[[tab ]] x"
        )]));
        assert!(!wikidot_tabview_failed_content_gate(&[gate_text(
            "[[/tab]]"
        )]));
        assert!(wikidot_tabview_failed_content_gate(&[gate_text(
            "[[/tab]] [[tab ]] x [[/tab]]"
        )]));
        assert!(!wikidot_tabview_failed_content_gate(&[gate_text(
            "x [[/tab]]"
        )]));
        assert!(wikidot_tabview_failed_content_gate(&[gate_text(
            "[[tab ]] x [[/tab]] [[tab ]] y [[/tab]]"
        )]));
        assert!(!wikidot_tabview_failed_content_gate(&[gate_text(
            "[[/tab]] x [[tab ]] y"
        )]));
        assert!(!wikidot_tabview_failed_content_gate(&[gate_text(
            "ab [[/tab]] [[tab ]] x [[/tab]]"
        )]));
        assert!(!wikidot_tabview_failed_content_gate(&[gate_text(
            "[[ tab A]] [[tab ]] x [[/tab]]"
        )]));
        assert!(!wikidot_tabview_failed_content_gate(&[gate_text(
            " [[/tab]] "
        )]));
        assert!(!wikidot_tabview_failed_content_gate(&[gate_text(
            "[[tab ]] x [[/tab]] [[tab ]] y"
        )]));
    }

    #[test]
    fn failed_tab_gate_reconstructs_link_and_break_elements() {
        let with_break = TabViewItem::Content(vec![
            Element::LineBreak,
            Element::Text(std::borrow::Cow::Borrowed("[[tab ]] x [[/tab]]")),
        ]);
        assert!(wikidot_tabview_failed_content_gate(&[with_break]));

        let page_link_inside = TabViewItem::Content(vec![
            Element::Text(std::borrow::Cow::Borrowed("[[tab ]] ")),
            gate_link(gate_page(Some("#frag")), LinkLabel::Url),
            Element::Text(std::borrow::Cow::Borrowed(" [[/tab]]")),
        ]);
        assert!(wikidot_tabview_failed_content_gate(&[page_link_inside]));

        for label in [
            LinkLabel::Text(std::borrow::Cow::Borrowed("lbl")),
            LinkLabel::TextPreservingNul(std::borrow::Cow::Borrowed("lbl")),
            LinkLabel::Slug(std::borrow::Cow::Borrowed("lbl")),
            LinkLabel::Title(std::borrow::Cow::Borrowed("lbl")),
            LinkLabel::Page,
        ] {
            let item = TabViewItem::Content(vec![
                Element::Text(std::borrow::Cow::Borrowed("[[tab ]] ")),
                gate_link(gate_page(None), label),
                Element::Text(std::borrow::Cow::Borrowed(" [[/tab]]")),
            ]);
            assert!(wikidot_tabview_failed_content_gate(&[item]));
        }

        let url_link_before = TabViewItem::Content(vec![
            gate_link(
                LinkLocation::Url(std::borrow::Cow::Borrowed("https://example.com")),
                LinkLabel::Text(std::borrow::Cow::Borrowed("lbl")),
            ),
            Element::Text(std::borrow::Cow::Borrowed(" [[tab ]] x [[/tab]]")),
        ]);
        assert!(!wikidot_tabview_failed_content_gate(&[url_link_before]));

        let rule_before = TabViewItem::Content(vec![
            Element::HorizontalRule,
            Element::Text(std::borrow::Cow::Borrowed("[[tab ]] x [[/tab]]")),
        ]);
        assert!(!wikidot_tabview_failed_content_gate(&[rule_before]));
    }

    #[test]
    fn failed_tab_scan_helpers_match_fixture_shapes() {
        assert!(wikidot_failed_tab_gap_valid(b" \t\n\r", 0, 4));
        assert!(wikidot_failed_tab_gap_valid(b"", 0, 0));
        assert!(!wikidot_failed_tab_gap_valid(b" x ", 0, 3));

        assert_eq!(
            wikidot_find_failed_opener(b"xx[[tab ]]yy", 0),
            Some((2, 10))
        );
        assert_eq!(wikidot_find_failed_opener(b"[[tab\n]]", 0), Some((0, 8)));
        assert_eq!(
            wikidot_find_failed_opener(b"[[tab\n]] [[tab ]]", 0),
            Some((0, 8))
        );
        assert_eq!(
            wikidot_find_failed_opener(b"[[tab x] y [[/tab]]", 0),
            Some((0, 19))
        );
        assert_eq!(wikidot_find_failed_opener(b"[[tab]]", 0), None);
        assert_eq!(wikidot_find_failed_opener(b"[[tab", 0), None);
        assert_eq!(wikidot_find_failed_opener(b"plain", 0), None);

        assert_eq!(
            wikidot_find_leading_opener(b"[[ tab Good]]", 0),
            Some((0, 13))
        );
        assert_eq!(wikidot_find_leading_opener(b"[[tab Good]]", 0), None);
        assert_eq!(wikidot_find_leading_opener(b"[[ foo]]", 0), None);
        assert_eq!(wikidot_find_leading_opener(b"[[ tab Good]", 0), None);
        assert_eq!(wikidot_find_leading_opener(b"plain", 0), None);

        assert_eq!(wikidot_find_tab_closer(b"a[[/tab]]b", 0), Some(1));
        assert_eq!(wikidot_find_tab_closer(b"[[/tab]", 0), None);
        assert_eq!(wikidot_find_tab_closer(b"", 0), None);

        let mut joined = String::new();
        wikidot_failed_tab_push_link_target(
            &mut joined,
            &LinkLocation::Url(std::borrow::Cow::Borrowed("https://example.com")),
        );
        assert_eq!(joined, "https://example.com");
        let mut joined = String::new();
        wikidot_failed_tab_push_link_target(&mut joined, &gate_page(Some("/sub")));
        assert_eq!(joined, "some-page/sub");
        let mut joined = String::new();
        wikidot_failed_tab_push_link_target(&mut joined, &gate_page(None));
        assert_eq!(joined, "some-page");
    }

    #[test]
    fn unclosed_table_cell_yield_detection() {
        let source = concat!("[", "[table]] [[/cell]]");
        assert!(wikidot_tabview_has_unclosed_table_cell_yield(
            source,
            0,
            source.len()
        ));
        let source = concat!("[", "[table]] [[/cell]] [[/table]]");
        assert!(!wikidot_tabview_has_unclosed_table_cell_yield(
            source,
            0,
            source.len()
        ));
        assert!(!wikidot_tabview_has_unclosed_table_cell_yield(
            "[[/cell]]",
            0,
            9
        ));
        let source = concat!("[", "[table class=\"x\"]] [[/hcell]]");
        assert!(wikidot_tabview_has_unclosed_table_cell_yield(
            source,
            0,
            source.len()
        ));
        let source = concat!("[", "[table]] no closer");
        assert!(!wikidot_tabview_has_unclosed_table_cell_yield(
            source,
            0,
            source.len()
        ));
        let source = concat!("[", "[table]] [[cell]]");
        assert!(!wikidot_tabview_has_unclosed_table_cell_yield(
            source,
            0,
            source.len()
        ));
        assert!(!wikidot_tabview_has_unclosed_table_cell_yield(
            concat!("[", "[table"),
            0,
            7
        ));
        assert!(!wikidot_tabview_has_unclosed_table_cell_yield("abc", 5, 2));
    }

    #[test]
    fn quote_opener_at_row_start_detection() {
        assert!(wikidot_quote_opener_at_row_start("> [[tab]]", 2));
        assert!(wikidot_quote_opener_at_row_start(">> [[tab]]", 3));
        assert!(wikidot_quote_opener_at_row_start("a\n> [[tab]]", 4));
        assert!(!wikidot_quote_opener_at_row_start("x> [[tab]]", 3));
        assert!(!wikidot_quote_opener_at_row_start("> x [[tab]]", 4));
        assert!(!wikidot_quote_opener_at_row_start("[[tab]]", 0));
    }

    #[test]
    fn close_content_run_variants() {
        let mut items = Vec::new();
        let mut runs = 0usize;
        let mut run = Vec::new();
        close_content_run(&mut run, &mut items, &mut runs, true);
        assert!(items.is_empty());
        assert_eq!(runs, 0);

        let mut run = vec![Element::Text(std::borrow::Cow::Borrowed("a"))];
        close_content_run(&mut run, &mut items, &mut runs, true);
        assert_eq!(items.len(), 1);
        assert_eq!(runs, 1);

        let mut run = vec![
            Element::Text(std::borrow::Cow::Borrowed("a")),
            Element::LineBreak,
        ];
        close_content_run(&mut run, &mut items, &mut runs, true);
        assert_eq!(items.len(), 2);
        assert_eq!(runs, 2);
        assert!(matches!(
            &items[1],
            TabViewItem::Content(content) if content.len() == 1
        ));

        let mut items = Vec::new();
        let mut runs = 0usize;
        let mut run = vec![Element::LineBreak];
        close_content_run(&mut run, &mut items, &mut runs, false);
        assert_eq!(items.len(), 1);
        assert_eq!(runs, 0);

        let mut run = vec![Element::LineBreak];
        close_content_run(&mut run, &mut items, &mut runs, true);
        assert_eq!(items.len(), 1);
        assert_eq!(runs, 0);
    }

    #[test]
    fn plain_prose_and_prose_line_variants() {
        assert!(element_is_plain_prose(&Element::Text(
            std::borrow::Cow::Borrowed("a")
        )));
        assert!(element_is_plain_prose(&Element::LineBreak));
        assert!(element_is_plain_prose(&Element::LineBreaks(
            std::num::NonZeroU32::new(2).unwrap()
        )));
        assert!(!element_is_plain_prose(&Element::HorizontalRule));
        let paragraph = Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::Text(std::borrow::Cow::Borrowed("a"))],
            AttributeMap::new(),
        )));
        assert!(element_is_plain_prose(&paragraph));
        let paragraph_with_rule = Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::HorizontalRule],
            AttributeMap::new(),
        )));
        assert!(!element_is_plain_prose(&paragraph_with_rule));
        let div = Element::Container(Box::new(Container::new(
            ContainerType::Div,
            vec![Element::Text(std::borrow::Cow::Borrowed("a"))],
            AttributeMap::new(),
        )));
        assert!(!element_is_plain_prose(&div));

        assert!(prose_line(Vec::new()).is_empty());
        assert!(prose_line(vec![Element::LineBreak]).is_empty());
        let line = prose_line(vec![Element::Text(std::borrow::Cow::Borrowed("a"))]);
        assert_eq!(line.len(), 2);
        let line = prose_line(vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![
                Element::Text(std::borrow::Cow::Borrowed("a")),
                Element::LineBreak,
            ],
            AttributeMap::new(),
        )))]);
        assert_eq!(line.len(), 2);
    }

    #[test]
    fn relocate_ejected_tab_prose_variants() {
        let (kept, runs, splices) = relocate_ejected_tab_prose(
            vec![
                gate_tab("Good"),
                gate_text("p"),
                TabViewItem::Content(vec![Element::HorizontalRule]),
            ],
            &[0],
        );
        assert_eq!(kept.len(), 2);
        assert_eq!(runs, 1);
        assert_eq!(splices.len(), 1);
        assert_eq!(splices[0].0, 1);
        assert_eq!(splices[0].1.len(), 3);

        let (kept, runs, splices) =
            relocate_ejected_tab_prose(vec![gate_text("p"), gate_tab("Good")], &[]);
        assert_eq!(kept.len(), 1);
        assert_eq!(runs, 0);
        assert_eq!(splices.len(), 1);
        assert_eq!(splices[0].0, 0);
        assert_eq!(splices[0].1.len(), 2);

        let remote = TabViewItem::Remote(Tab {
            label: std::borrow::Cow::Borrowed("R"),
            elements: Vec::new(),
            wikidot_label_spans: Vec::new(),
            wikidot_row_cut: None,
        });
        let (kept, runs, splices) = relocate_ejected_tab_prose(vec![remote], &[0]);
        assert_eq!(kept.len(), 1);
        assert_eq!(runs, 0);
        assert!(splices.is_empty());
    }

    #[test]
    fn tabview_tail_and_scored_anchor_helpers() {
        let tail = tabview_tail_element(vec![
            Element::Text(std::borrow::Cow::Borrowed("a")),
            Element::LineBreak,
        ]);
        assert!(matches!(
            &tail,
            Element::Container(container)
                if container.ctype() == ContainerType::Div
                    && container.elements().len() == 1
        ));
        assert!(matches!(
            tabview_tail_element(Vec::new()),
            Element::Container(container) if container.elements().is_empty()
        ));

        assert!(wikidot_tab_starts_with_scored_anchor("[[a_ href]]", 0));
        assert!(wikidot_tab_starts_with_scored_anchor("[[a_]]", 0));
        assert!(wikidot_tab_starts_with_scored_anchor("x[[A_\t]]", 1));
        assert!(!wikidot_tab_starts_with_scored_anchor("[[ab ]]", 0));
        assert!(!wikidot_tab_starts_with_scored_anchor("[[a_ ]]", 100));
        assert!(!wikidot_tab_starts_with_scored_anchor("[[a", 0));

        assert!(wikidot_tab_scored_anchor_unwraps_before(
            &Element::HorizontalRule
        ));
        for ctype in [
            ContainerType::Note,
            ContainerType::Div,
            ContainerType::Blockquote,
        ] {
            let element = Element::Container(Box::new(Container::new(
                ctype,
                Vec::new(),
                AttributeMap::new(),
            )));
            assert!(wikidot_tab_scored_anchor_unwraps_before(&element));
        }
        let paragraph = Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            Vec::new(),
            AttributeMap::new(),
        )));
        assert!(!wikidot_tab_scored_anchor_unwraps_before(&paragraph));
        assert!(!wikidot_tab_scored_anchor_unwraps_before(&Element::Text(
            std::borrow::Cow::Borrowed("a")
        )));
    }

    #[test]
    fn single_scored_anchor_elements_variants() {
        let anchor = Element::Anchor {
            target: None,
            attributes: AttributeMap::new(),
            elements: Box::new(Vec::new()),
        };
        assert!(is_single_scored_anchor_elements(&[anchor]));
        assert!(!is_single_scored_anchor_elements(&[]));
        assert!(!is_single_scored_anchor_elements(&[Element::Text(
            std::borrow::Cow::Borrowed("a")
        )]));

        let mut scored = AttributeMap::new();
        scored.insert(
            crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE,
            cow!(""),
        );
        let open_scored =
            Element::Partial(PartialElement::InlineAnchorOpen(scored, None));
        let open_plain =
            Element::Partial(PartialElement::InlineAnchorOpen(AttributeMap::new(), None));
        let close = Element::Partial(PartialElement::InlineAnchorClose(Box::new(
            std::borrow::Cow::Borrowed("a"),
        )));
        let text = Element::Text(std::borrow::Cow::Borrowed("x"));
        assert!(is_single_scored_anchor_elements(&[
            open_scored.clone(),
            text.clone(),
            close.clone(),
        ]));
        assert!(!is_single_scored_anchor_elements(&[
            open_plain,
            text.clone(),
            close.clone(),
        ]));
        assert!(!is_single_scored_anchor_elements(&[
            open_scored.clone(),
            close.clone(),
            text.clone(),
        ]));
        assert!(is_single_scored_anchor_elements(&[
            open_scored.clone(),
            open_scored.clone(),
            close.clone(),
            close.clone(),
        ]));
        assert!(!is_single_scored_anchor_elements(&[
            open_scored,
            close.clone(),
            text,
            close,
        ]));
    }

    #[test]
    fn blockquote_nest_and_quote_depth_helpers() {
        assert!(empty_blockquote_nest(0).is_empty());
        let nest = empty_blockquote_nest(2);
        assert_eq!(nest.len(), 1);
        assert!(matches!(
            &nest[0],
            Element::Container(container)
                if container.ctype() == ContainerType::Blockquote
                    && container.elements().len() == 1
        ));

        let mut elements = vec![Element::Text(std::borrow::Cow::Borrowed("a"))];
        append_blockquote_tail(&mut elements, 1);
        assert_eq!(elements.len(), 2);

        let mut elements = vec![Element::Container(Box::new(Container::new(
            ContainerType::Blockquote,
            vec![Element::Text(std::borrow::Cow::Borrowed("a"))],
            AttributeMap::new(),
        )))];
        append_blockquote_tail(&mut elements, 1);
        assert_eq!(elements.len(), 1);
        assert!(matches!(
            &elements[0],
            Element::Container(container) if container.elements().len() == 2
        ));

        assert_eq!(quote_scan_segment_open_depth(&[]), 0);
        assert_eq!(
            quote_scan_segment_open_depth(&[Element::Text(std::borrow::Cow::Borrowed(
                "a"
            ))]),
            0
        );
        let nested = vec![Element::Container(Box::new(Container::new(
            ContainerType::Blockquote,
            vec![Element::Container(Box::new(Container::new(
                ContainerType::Blockquote,
                vec![Element::Text(std::borrow::Cow::Borrowed("a"))],
                AttributeMap::new(),
            )))],
            AttributeMap::new(),
        )))];
        assert_eq!(quote_scan_segment_open_depth(&nested), 2);

        assert_eq!(quote_scan_open_depth(&[]), 0);
        assert_eq!(
            quote_scan_open_depth(&[QuoteEscapedUnit::Row(3, Vec::new(), false)]),
            3
        );
        assert_eq!(
            quote_scan_open_depth(&[QuoteEscapedUnit::Elements(nested, false)]),
            2
        );
    }

    #[test]
    fn tab_head_argument_and_token_variants() {
        assert_eq!(
            wikidot_tab_head_argument_at("title=\"Hello\" ", 0),
            Some(("title", "Hello", 13))
        );
        assert_eq!(
            wikidot_tab_head_argument_at("title=\"v\"", 0),
            Some(("title", "v", 9))
        );
        assert_eq!(
            wikidot_tab_head_argument_at("a-b_c=\"v\" ", 0),
            Some(("a-b_c", "v", 9))
        );
        assert_eq!(wikidot_tab_head_argument_at("title=\"\" ", 0), None);
        assert_eq!(wikidot_tab_head_argument_at("foo=bar", 0), None);
        assert_eq!(wikidot_tab_head_argument_at("=x", 0), None);
        assert_eq!(wikidot_tab_head_argument_at("title=\"v\"x", 0), None);
        assert_eq!(wikidot_tab_head_argument_at("title=\"v", 0), None);

        let tokens = wikidot_tab_head_tokens("a  title=\"x y\" b");
        assert_eq!(tokens.len(), 3);
        assert_eq!(tokens[0].key, None);
        assert_eq!(tokens[1].key, Some(("title", "x y")));
        assert_eq!(tokens[2].key, None);
        assert!(wikidot_tab_head_tokens("").is_empty());
        assert!(wikidot_tab_head_tokens("  \t\n").is_empty());

        assert_eq!(wikidot_tab_head_normalize("  a   b\tc "), "a b c");
        assert_eq!(wikidot_tab_head_normalize(""), "");
    }

    #[test]
    fn tab_head_label_variants() {
        assert_eq!(wikidot_tab_head_label(""), "untitled");
        assert_eq!(wikidot_tab_head_label("title=\"Hello\""), "Hello");
        assert_eq!(wikidot_tab_head_label("foo=\"bar\""), "untitled");
        assert_eq!(wikidot_tab_head_label("Hello World"), "Hello World");
        assert_eq!(wikidot_tab_head_label("0"), "untitled");
        assert_eq!(wikidot_tab_head_label("00"), "00");
        assert_eq!(wikidot_tab_head_label("title=\"0\""), "untitled");
        assert_eq!(wikidot_tab_head_label("Hello title=\"T\""), "T");
        assert_eq!(wikidot_tab_head_label("Hello foo=\"x\""), "Hello");
        assert_eq!(wikidot_tab_head_label("@@x@@ y"), "");
        assert_eq!(wikidot_tab_head_label("\u{b}title=\"V\""), "V");

        assert_eq!(wikidot_tab_head_construct_label(""), "");
        assert_eq!(wikidot_tab_head_construct_label("Hello"), "");
        assert_eq!(
            wikidot_tab_head_construct_label(concat!(
                "[",
                "[span]]x[[/span]] title=\"B\""
            )),
            "B"
        );
        assert_eq!(wikidot_tab_head_construct_label("title=\"B\""), "B");
        assert_eq!(
            wikidot_tab_head_construct_label("foo title=\"B\" extra"),
            ""
        );

        assert_eq!(wikidot_tab_head_title_value("0"), "untitled");
        assert_eq!(wikidot_tab_head_title_value("  a  b "), "a b");
        assert_eq!(wikidot_tab_head_title_value("@@x@@"), "");

        assert!(wikidot_tab_head_has_raw_construct("@@x@@"));
        assert!(!wikidot_tab_head_has_raw_construct("@@x"));
        assert!(wikidot_tab_head_has_raw_construct("@<x>@"));
        assert!(!wikidot_tab_head_has_raw_construct("@<x"));
        assert!(!wikidot_tab_head_has_raw_construct("plain"));
        assert!(wikidot_tab_head_has_raw_construct("@@@@"));
    }

    #[test]
    fn trim_quote_tab_body_break_variants() {
        let mut elements: Vec<Element> = Vec::new();
        trim_wikidot_quote_tab_body_break(&mut elements);
        assert!(elements.is_empty());

        let mut elements = vec![Element::LineBreak, Element::LineBreak];
        trim_wikidot_quote_tab_body_break(&mut elements);
        assert!(elements.is_empty());

        let mut elements = vec![
            Element::Text(std::borrow::Cow::Borrowed("a")),
            Element::LineBreak,
        ];
        trim_wikidot_quote_tab_body_break(&mut elements);
        assert_eq!(elements.len(), 1);

        let mut elements = vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![
                Element::Text(std::borrow::Cow::Borrowed("a")),
                Element::LineBreak,
            ],
            AttributeMap::new(),
        )))];
        trim_wikidot_quote_tab_body_break(&mut elements);
        assert_eq!(elements.len(), 1);
        assert!(matches!(
            &elements[0],
            Element::Container(container) if container.elements().len() == 1
        ));

        let mut elements = vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::LineBreak],
            AttributeMap::new(),
        )))];
        trim_wikidot_quote_tab_body_break(&mut elements);
        assert!(elements.is_empty());

        let mut elements = vec![Element::Container(Box::new(Container::new(
            ContainerType::Div,
            vec![Element::LineBreak],
            AttributeMap::new(),
        )))];
        trim_wikidot_quote_tab_body_break(&mut elements);
        assert_eq!(elements.len(), 1);
    }

    #[test]
    fn degraded_tab_head_literal_variants() {
        let (literal, end) =
            wikidot_degraded_tab_head_literal("[[tab [[footnoteblock]]]]", 0)
                .expect("degraded head should produce a literal");
        assert_eq!(literal, "[[tab ]]");
        assert_eq!(end, 25);
        assert!(wikidot_degraded_tab_head_literal("[[tab plain]]", 0).is_none());
        assert!(
            wikidot_degraded_tab_head_literal("[[tab [[footnoteblockx]]]]", 0).is_none()
        );
        assert!(!tab_title_single_construct(&[]));
        assert!(!tab_title_single_construct(&[Element::Text(
            std::borrow::Cow::Borrowed("a")
        )]));
        assert!(tab_title_single_construct(&[Element::HorizontalRule]));
        assert!(!tab_title_single_construct(&[
            Element::Text(std::borrow::Cow::Borrowed("a")),
            Element::Text(std::borrow::Cow::Borrowed("b")),
        ]));
        let paragraph = Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::HorizontalRule],
            AttributeMap::new(),
        )));
        assert!(tab_title_single_construct(&[paragraph]));
    }

    #[test]
    fn wikidot_tabview_body_start_iftags_and_comment_variants() {
        const OB: &str = "[[";
        for source in [
            format!(
                "{OB}tabview]]\n{OB}iftags -zzz]]\n{OB}tab T1]]hi{OB}/tab]]\n{OB}/iftags]]\n{OB}/tabview]]"
            ),
            format!(
                "{OB}tabview]]\n{OB}/iftags]]\n{OB}tab T1]]hi{OB}/tab]]\n{OB}/tabview]]"
            ),
            format!(
                "{OB}tabview]]\n[!-- note --]\n{OB}tab T1]]hi{OB}/tab]]\n{OB}/tabview]]"
            ),
        ] {
            let (html, _) = render_wikidot(&source);
            assert!(html.contains("yui-navset"), "{source}: {html}");
        }
        let source = format!("{OB}tabview]]\n{OB}/iftags]]\nprose\n{OB}/tabview]]");
        let (html, _) = render_wikidot(&source);
        assert!(!html.contains("yui-navset"), "{html}");
        let source = format!(
            "{OB}tabview]]\n{OB}iftags +zzz]]\n{OB}tab T1]]hi{OB}/tab]]\n{OB}/iftags]]\n{OB}/tabview]]"
        );
        let (html, _) = render_wikidot(&source);
        assert!(!html.contains("yui-navset"), "{html}");
    }
}

#[cfg(test)]
mod targeted_tabs_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{AttributeMap, Container, ContainerType, Element, TabViewItem};
    use std::borrow::Cow;

    #[test]
    fn targeted_tab_helper_edges() {
        assert_eq!(
            wikidot_find_failed_opener(b"[[tab ]] [[tab\n]]", 0),
            Some((0, 8))
        );
        assert_eq!(wikidot_find_failed_opener(b"[[tab]]", 0), None);
        assert_eq!(wikidot_find_failed_opener(b"[[tab a]]", 0), None);

        let items = vec![
            TabViewItem::Content(vec![Element::Text(Cow::Borrowed("text"))]),
            TabViewItem::Content(vec![Element::Text(Cow::Borrowed("more"))]),
        ];
        let (kept, runs, splices) = relocate_ejected_tab_prose(items, &[]);
        assert!(kept.is_empty());
        assert_eq!(runs, 0);
        assert_eq!(splices.len(), 2);

        let mut elements = vec![Element::Text(Cow::Borrowed("tail"))];
        eject_collapsible_row_suffix_paragraph(&mut elements);
        let mut elements = vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![
                Element::Text(Cow::Borrowed("||")),
                Element::Text(Cow::Borrowed("x")),
            ],
            AttributeMap::new(),
        )))];
        let tail = eject_collapsible_row_suffix_paragraph(&mut elements);
        assert!(tail.is_some());
        assert!(elements.is_empty());
        let mut elements = vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![
                Element::Text(Cow::Borrowed("x")),
                Element::Text(Cow::Borrowed("||")),
                Element::Text(Cow::Borrowed("y")),
            ],
            AttributeMap::new(),
        )))];
        assert!(eject_collapsible_row_suffix_paragraph(&mut elements).is_some());

        let mut elements = vec![Element::Text(Cow::Borrowed("x"))];
        append_blockquote_tail(&mut elements, 2);
        assert!(
            matches!(elements.last(), Some(Element::Container(c)) if c.ctype() == ContainerType::Blockquote)
        );
        let mut elements = vec![Element::Container(Box::new(Container::new(
            ContainerType::Blockquote,
            vec![Element::Container(Box::new(Container::new(
                ContainerType::Blockquote,
                Vec::new(),
                AttributeMap::new(),
            )))],
            AttributeMap::new(),
        )))];
        append_blockquote_tail(&mut elements, 1);

        let mut units: Vec<QuoteEscapedUnit<'static>> = Vec::new();
        append_quote_scan_closer_nest(&mut units, 2);
        assert_eq!(units.len(), 1);

        assert_eq!(
            tab_label_finish("abcdef", 0, Some("x".to_owned()), 2, 4),
            Cow::<str>::Owned("xcd".to_owned())
        );
        assert_eq!(
            tab_label_finish("abcdef", 1, Some("x".to_owned()), 4, 2),
            Cow::<str>::Owned("x".to_owned())
        );
        assert_eq!(
            tab_label_finish("abcdef", 1, None, 0, 3),
            Cow::<str>::Borrowed("bc")
        );

        assert_eq!(wikidot_tab_head_label(""), "untitled");
        assert_eq!(wikidot_tab_head_label("title=\"A\""), "A");
        assert_eq!(wikidot_tab_head_label("foo=\"bar\""), "untitled");
        assert_eq!(wikidot_tab_head_label("a=\"1\" b=\"2\""), "untitled");
        assert_eq!(wikidot_tab_head_label("head title=\"A\""), "A");
        assert_eq!(wikidot_tab_head_label("head  "), "head");
        assert_eq!(wikidot_tab_head_label("  @@x@@"), "");
        assert_eq!(wikidot_tab_head_label("title=\"env @@x@@\""), "");
        assert_eq!(wikidot_tab_head_label("title=\"0\""), "untitled");
        assert_eq!(wikidot_tab_head_construct_label("title=\"A\""), "A");
        assert_eq!(wikidot_tab_head_construct_label("a=1"), "");

        let literal =
            wikidot_degraded_tab_head_literal("[[tab [[footnoteblock]]]]rest", 0);
        assert!(literal.is_some());
        let literal = wikidot_degraded_tab_head_literal("[[tab [[footnoteblockx]]]]", 0);
        assert!(literal.is_none());
        let literal = wikidot_degraded_tab_head_literal("[[tab [[footnoteblock", 0);
        assert!(literal.is_none());

        assert!(wikidot_quote_prev_line_closes_scored_anchor(
            "> [[a_]]x[[/a]]\n> ",
            18,
            1
        ));
        assert!(!wikidot_quote_prev_line_closes_scored_anchor(
            "> [[a_]]x[[/a]]\n> ",
            18,
            2
        ));
        assert!(wikidot_quote_prev_line_closes_scored_anchor(
            "> [[*a_]]x[[/a]]\n> ",
            19,
            1
        ));
        assert!(!wikidot_quote_prev_line_closes_scored_anchor("x", 0, 1));

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[tab]]x[[/tab]]",
            "[[tabview]]\n[[tab]]x[[/tab]]\n[[/tabview]]",
            "[[tab [[footnote]]x[[/footnote]]]]x[[/tab]]",
            "[[tab =]]",
            "[[tab \"a]\"]",
            "[[tab a || b]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            let tokens: Vec<_> = tokenization.tokens().iter().collect();
            let _ = tab_title_footnote_closes(source, &tokens, Layout::Wikidot);
            let _ = tab_title_footnote_closes(source, &tokens, Layout::Wikijump);
            while parser.current().token != Token::InputEnd {
                let _ = wikidot_tabview_body_starts_with_tab_head(&parser);
                let _ = div_closer_line(&parser);
                let mut probe = parser.clone();
                let _ = absorb_yielded_div_tail(&mut probe);
                let _ = tab_title_remainder_empty(&parser);
                let _ = tab_title_scoped_block_unit(&parser, BlockKind::Footnote);
                let _ = tab_title_scoped_block_unit(&parser, BlockKind::Tab);
                let _ = tab_title_link_unit(&parser);
                let _ = tab_title_footnote_construct(&parser, false);
                let _ = tab_title_footnote_construct(&parser, true);
                let mut probe = parser.clone();
                let _ = finish_tab_label_at_construct(
                    &mut probe,
                    source,
                    parser.current().span_start(),
                    Some(String::new()),
                    parser.current().span_start(),
                    false,
                );
                let mut probe = parser.clone();
                probe.set_bibliography_split_tail(true);
                let _ = take_bibliography_split_tail(&mut probe);
                parser.step().expect("advance");
            }
        }
    }
    #[test]
    fn targeted_tab_and_tabview_parse_shapes() {
        let page_info = PageInfo::dummy();
        for layout in [Layout::Wikidot, Layout::Wikijump] {
            let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
            for source in [
                "[[tabview]]\n[[tab]]x[[/tab]]\n[[/tabview]]",
                "[[tabview]]\n[[tab a]]x[[/tab]]\n[[tab b]]y[[/tab]]\n[[/tabview]]",
                "[[tabview]] prose [[/tabview]]",
                "[[tabview]] [[/tab]] [[/tabview]]",
                "[[tabview]]\n[[tab]]\n[[/tab]]\n[[/tabview]]",
                "[[tabview]]\n[[tab title=\"A\"]]x[[/tab]]\n[[/tabview]]",
                "[[tabview]]\n[[tab [[span]]x[[/span]]]]y[[/tab]]\n[[/tabview]]",
                "[[tabview]]\n[[tab x]]y[[/tab]]\n[[/tabview]]\nz",
                "[[tabs]]\n[[tab]]x[[/tab]]\n[[/tabs]]",
                "[[tabview]]\n[[tab]]x[[/tab]]",
                "\n[[tabview]]\n[[tab]]x[[/tab]]\n[[/tabview]]",
                "> [[tabview]]\n> [[tab]]x[[/tab]]\n> [[/tabview]]",
                "[[tabview]]\n[[tab a=1 b=2]]x[[/tab]]\n[[/tabview]]",
                "[[tabview]]\n[[tab *a]]x[[/tab]]\n[[/tabview]]",
                "[[tabview]]\n[[tab_]]x[[/tab]]\n[[/tabview]]",
                "[[tab]]x[[/tab]]",
                "[[tab [[footnote]]x[[/footnote]]]]y[[/tab]]",
                "[[tab [[footnoteblock]]]]y[[/tab]]",
            ] {
                let mut preprocessed = source.to_owned();
                crate::preprocess_for_layout(&mut preprocessed, layout);
                let tokenization = crate::tokenize(&preprocessed);
                let _ = crate::parse(&tokenization, &page_info, &settings);
            }
        }
    }
}

#[cfg(test)]
mod targeted_tabs_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        AttributeMap, Container, ContainerType, Element, FloatAlignment, ImageElement,
        ImageSource, Tab, TabViewItem,
    };
    use std::borrow::Cow;

    fn wiki(source: &str) -> String {
        source.replace("<<", "\u{5b}\u{5b}")
    }

    fn tab<'t>(label: &'t str) -> Tab<'t> {
        Tab {
            label: Cow::Borrowed(label),
            elements: Vec::new(),
            wikidot_label_spans: Vec::new(),
            wikidot_row_cut: None,
        }
    }

    #[test]
    fn tabs_batch4_direct_helpers() {
        let head_source =
            wiki("<<tabview]]\n<<tab T]]x\u{5b}\u{5b}/tab]]\n\u{5b}\u{5b}/tabview]]");
        let tokenization = crate::tokenize(&head_source);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        assert!(!wikidot_tabview_body_starts_with_tab_head(&Parser::new(
            &tokenization,
            &page_info,
            &settings,
        )));

        let anchor_source = wiki("<<a_]]x");
        let mut elements = vec![Element::Text(Cow::Borrowed(anchor_source.as_str()))];
        normalize_wikidot_tab_leading_scored_anchor(&anchor_source, 0, &mut elements);
        assert_eq!(elements.len(), 1);

        let mut elements = vec![
            Element::Text(Cow::Borrowed("a")),
            Element::Text(Cow::Borrowed("b")),
        ];
        normalize_wikidot_tab_leading_scored_anchor(&anchor_source, 0, &mut elements);
        assert_eq!(elements.len(), 2);

        let non_paragraph = Element::Container(Box::new(Container::new(
            ContainerType::Note,
            Vec::new(),
            AttributeMap::new(),
        )));
        let mut elements = vec![non_paragraph, Element::Text(Cow::Borrowed("x"))];
        normalize_wikidot_tab_leading_scored_anchor(&anchor_source, 0, &mut elements);
        assert_eq!(elements.len(), 2);

        let non_single_paragraph = Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::Text(Cow::Borrowed("x"))],
            AttributeMap::new(),
        )));
        let mut elements = vec![non_single_paragraph, Element::Text(Cow::Borrowed("y"))];
        normalize_wikidot_tab_leading_scored_anchor(&anchor_source, 0, &mut elements);
        assert_eq!(elements.len(), 2);

        let anchor = Element::Anchor {
            target: None,
            attributes: AttributeMap::new(),
            elements: Box::new(Vec::new()),
        };
        let first = Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![anchor.clone()],
            AttributeMap::new(),
        )));
        let second = Element::Container(Box::new(Container::new(
            ContainerType::Note,
            vec![Element::Text(Cow::Borrowed("x"))],
            AttributeMap::new(),
        )));
        let mut elements = vec![first.clone(), second];
        normalize_wikidot_tab_leading_scored_anchor(&anchor_source, 0, &mut elements);
        assert!(matches!(elements.first(), Some(Element::Anchor { .. })));

        let second = Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::Text(Cow::Borrowed("x"))],
            AttributeMap::new(),
        )));
        let mut elements = vec![first, second];
        normalize_wikidot_tab_leading_scored_anchor(&anchor_source, 0, &mut elements);
        assert_eq!(elements.len(), 1);
        let container = crate::test::element_container(&elements[0]).expect("paragraph");
        assert!(matches!(
            container.elements().first(),
            Some(Element::Anchor { .. })
        ));

        let image = Element::Image(Box::new(ImageElement {
            source: ImageSource::FirstAttachment { size: None },
            link: None,
            alignment: Some(FloatAlignment::parse("=").expect("center alignment")),
            attributes: AttributeMap::new(),
            target: None,
        }));
        let mut elements = vec![image];
        normalize_wikidot_tab_leading_scored_anchor("x", 0, &mut elements);
        assert_eq!(elements.len(), 1);

        let (kept, runs, splices) = relocate_ejected_tab_prose(
            vec![
                TabViewItem::Tab(tab("A")),
                TabViewItem::Content(vec![Element::LineBreak]),
                TabViewItem::Content(vec![Element::Text(Cow::Borrowed("p"))]),
            ],
            &[0],
        );
        assert_eq!(kept.len(), 1);
        assert_eq!(runs, 0);
        assert_eq!(splices.len(), 1);
        assert_eq!(
            splices[0].1.first(),
            Some(&Element::Text(Cow::Borrowed("\n")))
        );

        let tokenization = crate::tokenize("x");
        let tokens: Vec<_> = tokenization.tokens().iter().collect();
        assert!(!tab_title_footnote_closes("x", &tokens, Layout::Wikidot));
        assert!(!tab_title_footnote_closes("x", &tokens, Layout::Wikijump));

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for source in [
            wiki("\n<</tabview]]\n"),
            wiki("<</tabview]]\n"),
            wiki("> <</tabview]]\n"),
        ] {
            let tokenization = crate::tokenize(&source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while matches!(parser.current().token, Token::InputStart) {
                parser.step().expect("advance");
            }
            if source.starts_with('>') {
                parser.set_native_blockquote_depth(Some(1));
                parser.install_quote_body_cursor(1);
            }
            if source == "[[/tabview]]\n" {
                parser.set_wikidot_tabview_ejected(true);
            }
            let mut errors = Vec::new();
            let _ = consume_degraded_tabview_close(&mut parser, &mut errors);
        }
    }

    #[test]
    fn tabs_batch4_soft_end_and_remainder_helpers() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for (source, depth) in [
            (wiki("> <</tabview]]\n"), 1usize),
            (wiki("> <</tab]]\n"), 1usize),
            (wiki("> body\n> <</tab]]\n"), 1),
            (wiki("> body\n> more\n> <</tab]]\n"), 2),
            (wiki("> <</div]]\n"), 1),
            (wiki("x\n"), 1),
        ] {
            let tokenization = crate::tokenize(&source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while matches!(parser.current().token, Token::InputStart) {
                parser.step().expect("advance");
            }
            if source.starts_with('>') {
                parser.set_native_blockquote_depth(Some(depth));
                parser.install_quote_body_cursor(depth);
            }
            let mut errors = Vec::new();
            let _ = scan_tab_close_after_soft_end(&mut parser, depth, &mut errors);
        }

        let tokenization = crate::tokenize(">x\n");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::Quote {
            parser.step().expect("advance to quote");
        }
        let mut errors = Vec::new();
        let _ = scan_tab_close_after_soft_end(&mut parser, 1, &mut errors);

        for source in [
            wiki("<<tab]]"),
            wiki("<<tab T]]x\u{5b}\u{5b}/tab]]"),
            wiki("<<tab T]]<<footnote]]x\u{5b}\u{5b}/footnote]]\u{5b}\u{5b}/tab]]"),
            wiki("<<tab T]] "),
        ] {
            let tokenization = crate::tokenize(&source);
            let parser = Parser::new(&tokenization, &page_info, &settings);
            let _ = tab_title_remainder_empty(&parser);
        }
    }

    #[test]
    fn tabs_batch4_scoped_unit_and_label_helpers() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let source = wiki("<<span]]<<span]]x<</span]]<</span]]");
        let tokenization = crate::tokenize(&source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlock {
            parser.step().expect("left block");
        }
        assert!(tab_title_scoped_block_unit(&parser, BlockKind::Span).is_some());
        let source = wiki("<<span]]x<</span]]");
        let tokenization = crate::tokenize(&source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlock {
            parser.step().expect("left block");
        }
        assert!(tab_title_scoped_block_unit(&parser, BlockKind::Span).is_some());

        let tokens: Vec<&crate::parsing::ExtractedToken> = Vec::new();
        assert!(!tab_title_footnote_closes("", &tokens, Layout::Wikidot));

        let base = crate::tokenize("x");
        let tokenization = base.with_tokens(vec![
            crate::parsing::ExtractedToken::new(Token::InputStart, "", 0..0),
            crate::parsing::ExtractedToken::new(Token::GeneratedPageLink, "x", 0..1),
            crate::parsing::ExtractedToken::new(Token::InputEnd, "", 1..1),
        ]);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("generated token");
        let label = collect_tab_label(&mut parser);
        assert!(label.is_err());
    }

    #[test]
    fn tabs_batch4_raw_parse_shapes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "+ <<tabview]]\n<<tab T]]x\u{5b}\u{5b}/tab]]\n<</tabview]]",
            "<< tabview]]\n<<tab T]]x\u{5b}\u{5b}/tab]]\n<</tabview]]",
            "<<\ttabview]]\n<<tab T]]x\u{5b}\u{5b}/tab]]\n<</tabview]]",
            "<<bibliography]]\n: a : Book\n<<tabview]]\n<<tab T]]x\u{5b}\u{5b}/tab]]\n<</tabview]]\n<</bibliography]]",
            "<<tabview]]\n<<tab T]]x\u{5b}\u{5b}/tab]]\n<</div]]\n<</tabview]]",
            "<<tabview]]\n<<tab T]]x\n<</tabview]]",
            "<<tabview]]\n<<tab T]] \n@@@@\n+* Heading\n@@@@\n\nbody\n\u{5b}\u{5b}/tab]]\n<</tabview]]",
            "<<tabview]]\n<<tab T]] \n@@@@\nbody\n\u{5b}\u{5b}/tab]]\n<</tabview]]",
            "<<size 120%]]\n<<tabview]]\n<<tab T]] \nsmall\n\u{5b}\u{5b}/tab]]\n<</tabview]]\n<</size]]",
            "<<table]]\n<<row]]\n<<cell]]\n<<tabview]]\n<<tab T]]\n<<table]]\n<<row]]\n<<cell]]a\u{5b}\u{5b}/cell]]\n\u{5b}\u{5b}/row]]\n\u{5b}\u{5b}/tab]]\n<</tabview]]\n\u{5b}\u{5b}/cell]]\n\u{5b}\u{5b}/row]]\n<</table]]",
        ] {
            let input = wiki(source);
            let tokenization = crate::tokenize(&input);
            let _ = crate::parse(&tokenization, &page_info, &settings);
        }
    }

    #[test]
    fn tabs_batch4_parse_shapes() {
        let page_info = PageInfo::dummy();
        for layout in [Layout::Wikidot, Layout::Wikijump] {
            let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
            for source in [
                "<< tab A]]\nbody\n<</tab]]",
                "<<tabview]]\n<<tab T]] \n@@@@\nbody\n<</tab]]\n<</tabview]]",
                "<<tabview]]\n<<tab T]] body\n<</tab]]\n<</tabview]]",
                "<<tabview]]\n<<tab T]]\n<<tab U]]body<</tab]]\n<</tabview]]",
                "<<tabview]]\n<<iftags -x]]\n<<tab T]]x<</tab]]\n<</iftags]]\n<</tabview]]",
                "<<tabview]]\n<<iftags +x]]\n<<tab T]]x<</tab]]\n<</iftags]]\n<</tabview]]",
                "<<tabview]]\n<<div]]x<</div]]\n<</tabview]]",
                "<<tabview]]\n[!-- c --]\n<<tab T]]x<</tab]]\n<</tabview]]",
                "<<table]]\n<<row]]\n<<cell]]\n<<tabview]]\n<<tab T]]\n<<table]]\n<<row]]\n<<cell]]a<</cell]]\n<</row]]\n<</tab]]\n<</tabview]]\n<</cell]]\n<</row]]\n<</table]]",
                "<<bibliography]]\n<<tabview]]\n<<tab T]]x<</tab]]\n<</tabview]]\n<</bibliography]]",
                "a _\n<<tabview]]\n<<tab T]]x<</tab]]\n<</tabview]]",
                "> <<tabview]]\n> <<tab T]]x<</tab]]\n> <</tabview]]",
                "> <<tabview]]\n> <<tab T]]x\n> <</tab]]\n> y\n> <</tabview]]",
                "<<size 120%]]\n<<tabview]]\n<<tab T]]  \nsmall\n<</tab]]\n<</tabview]]\n<</size]]",
                "<<tabview]]\n<<tab T]] \n@@@@\n+* Heading\n@@@@\n\nbody\n<</tab]]\n<</tabview]]",
                "<<tabview]]\n<<tab T]] \n@@@@\nbody\n<</tab]]\n<</tabview]]",
                "<<tabview]]\n<<tab]]x<</tab]]\n<</tabview]]",
                "<<tabview]]\n<<tab T]]x<</tab]]\n<</tabview]]\n<<tabview]]\n<<tab U]]y<</tab]]\n<</tabview]]",
            ] {
                let mut preprocessed = wiki(source);
                crate::preprocess_for_layout(&mut preprocessed, layout);
                let tokenization = crate::tokenize(&preprocessed);
                let _ = crate::parse(&tokenization, &page_info, &settings);
            }
        }
    }
}

#[cfg(test)]
mod targeted_tabs_batch4_more_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::ExtractedToken;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn tok(token: Token, slice: &str, span: std::ops::Range<usize>) -> ExtractedToken {
        ExtractedToken::new(token, slice, span)
    }

    fn custom_from_token<'a>(
        source: &'a str,
        wanted: Token,
        keep_right: bool,
    ) -> crate::Tokenization<'a> {
        let base = crate::tokenize(source);
        let start = base
            .tokens()
            .iter()
            .position(|token| token.token == wanted)
            .expect("wanted token");
        let tokens: Vec<ExtractedToken> = base.tokens()[start..]
            .iter()
            .take_while(|token| {
                token.token != Token::InputEnd
                    && (keep_right
                        || !matches!(token.token, Token::RightBlock | Token::RightLink))
            })
            .cloned()
            .collect();
        base.with_tokens(tokens)
    }

    #[test]
    fn tabs_batch4_body_head_synthetic_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let base = crate::tokenize(" ");
        let custom = base.with_tokens(vec![tok(Token::Whitespace, " ", 0..1)]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!wikidot_tabview_body_starts_with_tab_head(&parser));

        let base = crate::tokenize("[!-- --]");
        let custom = base.with_tokens(vec![tok(Token::LeftComment, "[!--", 0..4)]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!wikidot_tabview_body_starts_with_tab_head(&parser));

        let source = "\u{5b}\u{5b}iftags";
        let custom = custom_from_token(source, Token::LeftBlock, false);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!wikidot_tabview_body_starts_with_tab_head(&parser));

        let source = "\u{5b}\u{5b}iftags -x]]";
        let custom = custom_from_token(source, Token::LeftBlock, true);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!wikidot_tabview_body_starts_with_tab_head(&parser));

        let source = "\u{5b}\u{5b}/iftags]]";
        let base = crate::tokenize(source);
        let start = base
            .tokens()
            .iter()
            .position(|token| token.token == Token::LeftBlockEnd)
            .expect("left block end");
        let one = base.tokens()[start..start + 1].to_vec();
        let custom = base.with_tokens(one);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!wikidot_tabview_body_starts_with_tab_head(&parser));

        let custom = custom_from_token(source, Token::LeftBlockEnd, true);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!wikidot_tabview_body_starts_with_tab_head(&parser));
    }

    #[test]
    fn tabs_batch4_parse_early_rejections() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}tabview]]\n\u{5b}\u{5b}tab T]]x\u{5b}\u{5b}/tab]]\n\u{5b}\u{5b}/tabview]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlock {
            parser.step().expect("left block");
        }
        parser.set_wikidot_heading_line_tail(true);
        assert!(parse_tabview(&mut parser, "tabview", 0, false, false, false).is_err());

        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlock {
            parser.step().expect("left block");
        }
        parser.enter_wikidot_bibliography_body();
        assert!(parse_tabview(&mut parser, "tabview", 0, false, false, false).is_err());

        for source in [
            "\u{5b}\u{5b} tabview]]\nx",
            "\u{5b}\u{5b}\ttabview]]\nx",
            "\u{5b}\u{5b}\ntabview]]\nx",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token != Token::LeftBlock {
                parser.step().expect("left block");
            }
            assert!(
                parse_tabview(&mut parser, "tabview", 0, false, false, false).is_err()
            );
        }

        let tokenization = crate::tokenize("\u{5b}\u{5b} tab]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlock {
            parser.step().expect("left block");
        }
        assert!(parse_tab(&mut parser, "tab", 0, false, false, false).is_err());
    }

    #[test]
    fn tabs_batch4_close_remainder_and_label_terminal_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\n\u{5b}\u{5b}/tabview]]\n\n",
            "\n\u{5b}\u{5b}/tabview]]\n\u{5b}\u{5b}tab T]]x\u{5b}\u{5b}/tab]]",
            "\n\u{5b}\u{5b}/tabview]]\nx",
            "> \u{5b}\u{5b}/tabview]]\n> x",
            "> \u{5b}\u{5b}/tabview]]\n>",
            "> \u{5b}\u{5b}/tabview]]\n\n",
            "\u{5b}\u{5b}/tabview]]\n\u{5b}\u{5b}tab T]]x\u{5b}\u{5b}/tab]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while matches!(parser.current().token, Token::InputStart) {
                parser.step().expect("advance");
            }
            if source.starts_with('>') {
                parser.set_native_blockquote_depth(Some(1));
                parser.install_quote_body_cursor(1);
            }
            if source.starts_with("\u{5b}\u{5b}/tabview]]") {
                parser.set_wikidot_tabview_ejected(true);
            }
            let mut errors = Vec::new();
            let _ = consume_degraded_tabview_close(&mut parser, &mut errors);
        }

        let base = crate::tokenize("[!-- --]");
        let custom = base.with_tokens(vec![tok(Token::LeftComment, "[!--", 0..4)]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!tab_title_remainder_empty(&parser));

        let base = crate::tokenize("]");
        let custom = base.with_tokens(vec![tok(Token::RightBracket, "]", 0..1)]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let result = finish_tab_label_at_construct(&mut parser, "]", 0, None, 0, false);
        assert!(result.is_err());

        let base = crate::tokenize("\u{5b}\u{5b}/div]] ");
        let custom = base.with_tokens(vec![
            tok(Token::LeftBlockEnd, "\u{5b}\u{5b}/", 0..3),
            tok(Token::Identifier, "div", 3..6),
            tok(Token::RightBlock, "]]", 6..8),
            tok(Token::Whitespace, " ", 8..9),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!div_closer_line(&parser));

        for source in [
            "\u{5b}\u{5b}tabview]]\n\u{5b}\u{5b}tab T]]x\u{5b}\u{5b}/tab]]\n\u{5b}\u{5b}/tabview]]",
            "\u{5b}\u{5b}tabview]]\n\u{5b}\u{5b}tab T]]x\n\u{5b}\u{5b}/tabview]]",
            "\u{5b}\u{5b}tabview]]\n\u{5b}\u{5b}tab T]]x\u{5b}\u{5b}/tab]]\nbody\n\u{5b}\u{5b}/tabview]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token != Token::LeftBlock {
                parser.step().expect("left block");
            }
            parser.set_wikidot_row_suffix_at(0);
            parser.push_body_end_boundary(&["tab"], false);
            let _ = parse_tabview(&mut parser, "tabview", 0, false, false, false);
        }
    }

    #[test]
    fn tabs_batch4_title_construct_candidates() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\u{5b}\u{5b}tabview]]\n\u{5b}\u{5b}tab \u{5b}\u{5b}b]]x\u{5b}\u{5b}/b]]]]body\u{5b}\u{5b}/tab]]\n\u{5b}\u{5b}/tabview]]",
            "\u{5b}\u{5b}tabview]]\n\u{5b}\u{5b}tab \u{5b}\u{5b}footnote]]x\n\u{5b}\u{5b}/footnote]]]]body\u{5b}\u{5b}/tab]]\n\u{5b}\u{5b}/tabview]]",
            "\u{5b}\u{5b}tabview]]\n\u{5b}\u{5b}tab \u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]]]body\u{5b}\u{5b}/tab]]\n\u{5b}\u{5b}/tabview]]",
            "\u{5b}\u{5b}tabview]]\n\u{5b}\u{5b}tab \u{5b}\u{5b}footnoteblock]]]]\n\u{5b}\u{5b}/tabview]]",
            "\u{5b}\u{5b}tabview]]\n\u{5b}\u{5b}tab \u{5b}\u{5b}div]]x\u{5b}\u{5b}/div]]]]body\u{5b}\u{5b}/tab]]\n\u{5b}\u{5b}/tabview]]",
            "\u{5b}\u{5b}tabview]]\n\u{5b}\u{5b}tab \u{5b}\u{5b}tab]]x\u{5b}\u{5b}/tab]]]]body\u{5b}\u{5b}/tab]]\n\u{5b}\u{5b}/tabview]]",
            "\u{5b}\u{5b}tabview]]\n\u{5b}\u{5b}tab \u{5b}\u{5b}iftags +x]]a\u{5b}\u{5b}/iftags]]]]body\u{5b}\u{5b}/tab]]\n\u{5b}\u{5b}/tabview]]",
            "\u{5b}\u{5b}tabview]]\n\u{5b}\u{5b}tab \u{5b}\u{5b}size 1]]x\u{5b}\u{5b}/size]]]]body\u{5b}\u{5b}/tab]]\n\u{5b}\u{5b}/tabview]]",
        ] {
            let tokenization = crate::tokenize(source);
            let _ = crate::parse(&tokenization, &page_info, &settings);
        }
    }
}

#[cfg(test)]
mod targeted_tabs_batch5_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::ExtractedToken;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn tok(token: Token, slice: &str, span: std::ops::Range<usize>) -> ExtractedToken {
        ExtractedToken::new(token, slice, span)
    }

    #[test]
    fn tabs_batch5_helper_and_custom_token_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let source = "\u{5b}\u{5b}iftags +missing]]\n\u{5b}\u{5b}tab T]]x\u{5b}\u{5b}/tab]]\n\u{5b}\u{5b}/iftags]]";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!wikidot_tabview_body_starts_with_tab_head(&parser));

        let tokens: Vec<_> = tokenization
            .tokens()
            .iter()
            .filter(|token| token.token != Token::InputEnd)
            .cloned()
            .collect();
        let custom = tokenization.with_tokens(tokens);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!wikidot_tabview_body_starts_with_tab_head(&parser));

        let source = ">";
        let custom =
            crate::tokenize(source).with_tokens(vec![tok(Token::Quote, ">", 0..1)]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let mut errors = Vec::new();
        assert!(scan_tab_close_after_soft_end(&mut parser, 1, &mut errors).is_err());

        let source = "\u{5b}\u{5b}/tab]]\n";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("advance to tab closer");
        }
        let mut errors = Vec::new();
        let _ = scan_tab_close_after_soft_end(&mut parser, 1, &mut errors);

        let source = "[!-- c --]]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftComment {
            parser.step().expect("advance to comment");
        }
        assert!(tab_title_remainder_empty(&parser));

        let source = "\u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new_with_recursion_limit_and_user_info(
            &tokenization,
            &page_info,
            &settings,
            0,
            &crate::render::SHARED_HANDLE,
        );
        while parser.current().token != Token::LeftBlock {
            parser.step().expect("advance to footnote");
        }
        let _ = tab_title_footnote_construct(&parser, true);

        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlock {
            parser.step().expect("advance to footnote");
        }
        assert!(collect_tab_label(&mut parser).is_err());

        let modern = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let mut parser = Parser::new(&tokenization, &page_info, &modern);
        while parser.current().token != Token::LeftBlock {
            parser.step().expect("advance to footnote");
        }
        assert!(collect_tab_label(&mut parser).is_err());
    }

    #[test]
    fn tabs_batch5_tabview_state_and_yield_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for source in [
            "\u{5b}\u{5b}tabview]]\n\u{5b}\u{5b}tab T]]x||\n\u{5b}\u{5b}/tab]]\n\u{5b}\u{5b}/tabview]]",
            "\u{5b}\u{5b}tabview]]\n\u{5b}\u{5b}tab T]]\u{5b}\u{5b}/tab]]\n\u{5b}\u{5b}/tabview]]",
            "\u{5b}\u{5b}tabview]]\n\u{5b}\u{5b}tab T]]x\u{5b}\u{5b}/tab]]\n||\n\u{5b}\u{5b}/tabview]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().span_start() < 11 {
                parser.step().expect("advance past opener");
            }
            parser.set_wikidot_row_suffix_at(u32::MAX as usize - 1);
            let _ = parse_tabview(&mut parser, "tabview", 0, false, false, false);
        }

        let source = "\u{5b}\u{5b}tabview]]\n\u{5b}\u{5b}tab T]]x\u{5b}\u{5b}/tab]]\n[!--\u{5b}\u{5b}table]]\u{5b}\u{5b}/cell]]--]\n\u{5b}\u{5b}/tabview]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new_with_recursion_limit_and_user_info(
            &tokenization,
            &page_info,
            &settings,
            0,
            &crate::render::SHARED_HANDLE,
        );
        while parser.current().span_start() < 11 {
            parser.step().expect("advance past opener");
        }
        parser.set_in_wikidot_advanced_table_cell_body(true);
        let result = parse_tabview(&mut parser, "tabview", 0, false, false, false);
        assert!(result.is_err());

        let source = "\u{5b}\u{5b}tab T]]x";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 6 {
            parser.step().expect("advance to tab head");
        }
        parser
            .shared
            .store
            .cursor
            .borrow()
            .tabview_yield_on_table_cell
            .set(true);
        let _ = parse_tab(&mut parser, "tab", 0, false, false, true);

        let mut parser = Parser::new_with_recursion_limit_and_user_info(
            &tokenization,
            &page_info,
            &settings,
            0,
            &crate::render::SHARED_HANDLE,
        );
        while parser.current().span_start() < 6 {
            parser.step().expect("advance to tab head");
        }
        parser
            .shared
            .store
            .cursor
            .borrow()
            .tabview_yield_on_table_cell
            .set(true);
        let result = parse_tab(&mut parser, "tab", 0, false, false, true);
        assert!(result.is_err());
    }

    #[test]
    fn tabs_batch5_parse_tab_leading_break_and_row_cut_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let source = "\u{5b}\u{5b}tab T]] \n";
        let tokenization = crate::tokenize(source);
        let tokens: Vec<_> = tokenization
            .tokens()
            .iter()
            .take_while(|token| token.token != Token::InputEnd)
            .cloned()
            .collect();
        let custom = tokenization.with_tokens(tokens);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        while parser.current().span_start() < 6 {
            parser.step().expect("advance to tab head");
        }
        let _ = parse_tab(&mut parser, "tab", 0, false, false, true);

        for source in [
            "\u{5b}\u{5b}size 120%]]\n\u{5b}\u{5b}tabview]]\n\u{5b}\u{5b}tab T]] \n* item\n\u{5b}\u{5b}/tab]]\n\u{5b}\u{5b}/tabview]]\n\u{5b}\u{5b}/size]]",
            "\u{5b}\u{5b}size 120%]]\n\u{5b}\u{5b}tabview]]\n\u{5b}\u{5b}tab T]] \n\u{5b}\u{5b}/tab]]\n\u{5b}\u{5b}/tabview]]\n\u{5b}\u{5b}/size]]",
            "\u{5b}\u{5b}tabview]]\n\u{5b}\u{5b}tab T]] \n@@@@\n* item\n\u{5b}\u{5b}/tab]]\n\u{5b}\u{5b}/tabview]]",
            "\u{5b}\u{5b}tabview]]\n\u{5b}\u{5b}tab T]] \n@@@@\n\u{5b}\u{5b}div]]x\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/tab]]\n\u{5b}\u{5b}/tabview]]",
            "\u{5b}\u{5b}tabview]]\n\u{5b}\u{5b}tab \u{5b}\u{5b}footnoteblock]] \u{5b}\u{5b}iftags +x]]a\u{5b}\u{5b}/iftags]]]]body\u{5b}\u{5b}/tab]]\n\u{5b}\u{5b}/tabview]]",
            "\u{5b}\u{5b}tabview]]\n\u{5b}\u{5b}tab \u{5b}\u{5b}footnoteblock]]\u{5b}\u{5b}iftags +x]]a\u{5b}\u{5b}/iftags]]]]body\u{5b}\u{5b}/tab]]\n\u{5b}\u{5b}/tabview]]",
            "\u{5b}\u{5b}tabview]]\n\u{5b}\u{5b}tab \u{5b}\u{5b}iftags +x]]a\u{5b}\u{5b}/iftags]]]x]]body\u{5b}\u{5b}/tab]]\n\u{5b}\u{5b}/tabview]]",
        ] {
            let tokenization = crate::tokenize(source);
            let _ = crate::parse(&tokenization, &page_info, &settings);
        }
    }

    #[test]
    fn tabs_batch5_close_remainder_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\n\u{5b}\u{5b}/tabview]]\nX",
            "\n\u{5b}\u{5b}/tabview]]\n",
            "\n\u{5b}\u{5b}/tabview]]\n\nX",
            "> \u{5b}\u{5b}/tabview]]\n> \n",
            "> \u{5b}\u{5b}/tabview]]\n> X",
            "> \u{5b}\u{5b}/tabview]]\n>",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while matches!(parser.current().token, Token::InputStart) {
                parser.step().expect("advance");
            }
            if source.starts_with('>') {
                parser.set_native_blockquote_depth(Some(1));
                parser.install_quote_body_cursor(1);
            }
            let mut errors = Vec::new();
            let _ = consume_degraded_tabview_close(&mut parser, &mut errors);
        }

        let source = "\u{5b}\u{5b}tab T]]x\u{5b}\u{5b}/tab]]\n\u{5b}\u{5b}/tabview]]\nX";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while !(parser.current().token == Token::LineBreak
            && parser
                .look_ahead(0)
                .is_some_and(|token| token.token == Token::LeftBlockEnd))
        {
            parser.step().expect("advance to tabview closer line");
        }
        let mut errors = Vec::new();
        let _ = consume_degraded_tabview_close(&mut parser, &mut errors);

        let source =
            "> \u{5b}\u{5b}tab T]]x\u{5b}\u{5b}/tab]]\n> \u{5b}\u{5b}/tabview]]\n> X";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let tabview_line = source
            .find("\n> \u{5b}\u{5b}/tabview]]")
            .expect("tabview line")
            + 1;
        while parser.current().span_start() < tabview_line {
            parser.step().expect("advance to quoted tabview closer");
        }
        parser.set_native_blockquote_depth(Some(1));
        parser.install_quote_body_cursor(1);
        let mut errors = Vec::new();
        let _ = consume_degraded_tabview_close(&mut parser, &mut errors);
    }
    #[test]
    fn tabs_batch6_yield_fused_closer_row_suffix_and_title_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let modern = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);

        let source = "\u{5b}\u{5b}tabview]]\n\u{5b}\u{5b}tab T]]x\u{5b}\u{5b}/tab]]\n[!--\u{5b}\u{5b}table]]\u{5b}\u{5b}/cell]]--]\n\u{5b}\u{5b}/tabview]]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 11 {
            parser.step().expect("advance past opener");
        }
        parser.set_in_wikidot_advanced_table_cell_body(true);
        let result = parse_tabview(&mut parser, "tabview", 0, false, false, false);
        assert!(result.is_ok());
        assert_eq!(parser.current().token, Token::InputEnd);
        let debug = format!("{:?}", result.expect("tabview parse").item);
        assert!(debug.contains("TabView"), "{debug}");
        assert!(debug.contains("Text(\"]\")"), "{debug}");

        let source = "\u{5b}\u{5b}tabview]]\nfoo||\n\n\u{5b}\u{5b}/tabview]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &modern);
        while parser.current().span_start() < 11 {
            parser.step().expect("advance past opener");
        }
        parser.set_wikidot_row_suffix_at(u32::MAX as usize - 1);
        let result = parse_tabview(&mut parser, "tabview", 0, false, false, false);
        assert!(result.is_err());
        assert_eq!(parser.wikidot_row_suffix_at(), None);

        let source = "\u{5b}\u{5b}/tab]]\nX";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("advance to tab closer");
        }
        let mut errors = Vec::new();
        scan_tab_close_after_soft_end(&mut parser, 1, &mut errors)
            .expect("scan tab close");
        assert_eq!(parser.current().token, Token::Identifier);
        assert_eq!(parser.current().span_start(), 9);

        let source = "\u{5b}\u{5b}footnote]]x[!--\u{5b}\u{5b}/footnote]]--]\ny\u{5b}\u{5b}/footnote]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlock {
            parser.step().expect("advance to footnote");
        }
        assert!(matches!(
            tab_title_footnote_construct(&parser, true),
            TabTitleFootnote::NotFootnote
        ));

        let source = "\u{5b}\u{5b}tab \u{5b}\u{5b}footnoteblock]]\u{5b}\u{5b}iftags +x]]a\u{5b}\u{5b}/iftags]]]]";
        let base = crate::tokenize(source);
        let rl_idx = base
            .tokens()
            .iter()
            .position(|token| token.token == Token::RightLink)
            .expect("fused closer");
        let start_byte = base.tokens()[rl_idx].span_start();
        let mut tokens: Vec<_> = base.tokens()[..rl_idx].to_vec();
        tokens.push(tok(
            Token::RightBlock,
            &source[start_byte..start_byte + 2],
            start_byte..start_byte + 2,
        ));
        tokens.push(tok(
            Token::RightBlock,
            &source[start_byte + 2..start_byte + 4],
            start_byte + 2..start_byte + 4,
        ));
        tokens.push(tok(Token::InputEnd, "", source.len()..source.len()));
        let custom = base.with_tokens(tokens);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let label_start = source.find("footnoteblock").expect("label start") - 2;
        while parser.current().span_start() < label_start {
            parser.step().expect("advance to label");
        }
        let before = parser.degraded_title_record_count();
        let result = collect_tab_label(&mut parser);
        assert!(result.is_err());
        assert_eq!(parser.degraded_title_record_count(), before + 1);

        let source = "\u{5b}\u{5b}tab \u{5b}\u{5b}footnoteblock]]\u{5b}\u{5b}iftags +x]]a\u{5b}\u{5b}/iftags]]]]]";
        let base = crate::tokenize(source);
        let rl_idx = base
            .tokens()
            .iter()
            .position(|token| token.token == Token::RightLink)
            .expect("fused closer");
        let start_byte = base.tokens()[rl_idx].span_start();
        let mut tokens: Vec<_> = base.tokens()[..rl_idx].to_vec();
        tokens.push(tok(
            Token::RightBlock,
            &source[start_byte..start_byte + 2],
            start_byte..start_byte + 2,
        ));
        tokens.push(tok(
            Token::RightLink,
            &source[start_byte + 2..start_byte + 5],
            start_byte + 2..start_byte + 5,
        ));
        tokens.push(tok(Token::InputEnd, "", source.len()..source.len()));
        let custom = base.with_tokens(tokens);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let label_start = source.find("footnoteblock").expect("label start") - 2;
        while parser.current().span_start() < label_start {
            parser.step().expect("advance to label");
        }
        let before = parser.degraded_title_record_count();
        let result = collect_tab_label(&mut parser);
        assert!(result.is_err());
        assert_eq!(parser.degraded_title_record_count(), before + 1);

        let source = "\u{5b}\u{5b}tab \u{5b}\u{5b}footnoteblock]]\u{5b}\u{5b}iftags +x]]a\u{5b}\u{5b}/iftags]]]body";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let label_start = source.find("footnoteblock").expect("label start") - 2;
        while parser.current().span_start() < label_start {
            parser.step().expect("advance to label");
        }
        assert!(collect_tab_label(&mut parser).is_err());

        let source = "\u{5b}\u{5b}tab T]] \n@@@@\n* item\n\u{5b}\u{5b}/tab]]";
        let base = crate::tokenize(source);
        let custom_tokens: Vec<_> = base
            .tokens()
            .iter()
            .map(|token| {
                if token.slice_in(source) == "@@" {
                    tok(Token::Whitespace, token.slice_in(source), token.span())
                } else {
                    token.clone()
                }
            })
            .collect();
        let custom = base.with_tokens(custom_tokens);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        while parser.current().span_start() < 6 {
            parser.step().expect("advance to tab head");
        }
        let success = parse_tab(&mut parser, "tab", 0, false, false, true)
            .expect("tab parse failed");
        assert!(
            matches!(
                &success.item,
                Elements::Single(Element::Partial(PartialElement::Tab(tab)))
                    if matches!(
                        tab.elements.first(),
                        Some(Element::Container(container))
                            if container.ctype() == ContainerType::Paragraph
                                && matches!(container.elements(), [Element::LineBreak])
                    )
            ),
            "expected tab with paragraph line break, got {:?}",
            success.item
        );

        let source = "\u{5b}\u{5b}tab T]]\n||\u{5b}\u{5b}collapsible]]\nx\n\u{5b}\u{5b}/collapsible]]\n\u{5b}\u{5b}/tab]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 6 {
            parser.step().expect("advance to tab head");
        }
        let success = parse_tab(&mut parser, "tab", 0, false, false, true)
            .expect("tab parse failed");
        assert!(
            matches!(
                &success.item,
                Elements::Multiple(items)
                    if matches!(
                        items.first(),
                        Some(Element::Partial(PartialElement::Tab(tab)))
                            if tab.wikidot_row_cut == Some(WikidotRowCut::Collapsible)
                    ) && items.iter().any(|element| matches!(
                        element,
                        Element::Partial(PartialElement::WikidotFoster(foster))
                            if foster.is_empty()
                    )) && items
                        .iter()
                        .any(|element| matches!(element, Element::LineBreak))
            ),
            "expected row suffix elements with empty foster and line break, got {:?}",
            success.item
        );
        let source = "\u{5b}\u{5b}tab T]] \n* item\n\u{5b}\u{5b}/tab]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.enter_wikidot_size_body();
        while parser.current().span_start() < 6 {
            parser.step().expect("advance to tab head");
        }
        let success = parse_tab(&mut parser, "tab", 0, false, false, true)
            .expect("tab parse failed");
        assert!(
            matches!(
                &success.item,
                Elements::Single(Element::Partial(PartialElement::Tab(tab)))
                    if matches!(tab.elements.first(), Some(Element::LineBreak))
                        && matches!(tab.elements.get(1), Some(Element::List { .. }))
            ),
            "expected tab with line break and list, got {:?}",
            success.item
        );

        let source = "> \u{5b}\u{5b}tabview]]\n> \u{5b}\u{5b}tab A]]x\nplain\n> \u{5b}\u{5b}/tab]]\n> \u{5b}\u{5b}tab ]] **x**\n> \u{5b}\u{5b}tab B]]y\u{5b}\u{5b}/tab]]\n> \u{5b}\u{5b}/tabview]]";
        let tokenization = crate::tokenize(source);
        let opener = source
            .find("\u{5b}\u{5b}tabview]]")
            .expect("tabview opener");
        let body = opener + 11;
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < body {
            parser.step().expect("advance to tabview body");
        }
        parser.set_native_blockquote_depth(Some(1));
        parser.install_quote_body_cursor_with_literal_residuals(1);
        parser.push_quote_escaped_unit(QuoteEscapedUnit::Elements(
            vec![Element::Container(Box::new(Container::new(
                ContainerType::Blockquote,
                Vec::new(),
                AttributeMap::new(),
            )))],
            false,
        ));
        let success = parse_tabview(&mut parser, "tabview", opener, false, false, false)
            .expect("quoted tabview parse failed");
        let debug = format!("{:?}", success.item);
        assert!(debug.contains("Content("), "{debug}");
        assert!(debug.contains("Remote("), "{debug}");
    }

    #[test]
    fn tabs_append_blockquote_tail_nested() {
        let mut elements = vec![Element::Container(Box::new(Container::new(
            ContainerType::Blockquote,
            Vec::new(),
            AttributeMap::new(),
        )))];
        append_blockquote_tail(&mut elements, 1);
        assert_eq!(elements.len(), 1);
    }

    #[test]
    fn tabs_row_suffix_split_handles_empty_and_prefixed_content() {
        let mut empty = vec![TabViewItem::Content(vec![Element::Text(
            std::borrow::Cow::Borrowed("||"),
        )])];
        assert!(split_tabview_row_suffix(&mut empty));
        assert_eq!(empty.len(), 1);

        let mut prefixed = vec![TabViewItem::Content(vec![
            Element::Text(std::borrow::Cow::Borrowed("x")),
            Element::Text(std::borrow::Cow::Borrowed("||")),
        ])];
        assert!(split_tabview_row_suffix(&mut prefixed));
        assert_eq!(prefixed.len(), 2);
        assert_eq!(
            prefixed.first(),
            Some(&TabViewItem::Content(vec![Element::Text(
                std::borrow::Cow::Borrowed("x"),
            )])),
        );

        let mut plain = vec![TabViewItem::Content(vec![Element::Text(
            std::borrow::Cow::Borrowed("x"),
        )])];
        assert!(!split_tabview_row_suffix(&mut plain));
        assert_eq!(plain.len(), 1);
    }

    #[test]
    fn tabs_tail_break_helpers_cover_all_branches() {
        let mut tail = vec![
            Element::Text(std::borrow::Cow::Borrowed("a")),
            Element::LineBreak,
        ];
        pop_trailing_tab_tail_break(&mut tail);
        assert_eq!(tail, vec![Element::Text(std::borrow::Cow::Borrowed("a"))]);
        pop_trailing_tab_tail_break(&mut tail);
        assert_eq!(tail, vec![Element::Text(std::borrow::Cow::Borrowed("a"))]);

        let mut foster = vec![Element::Text(std::borrow::Cow::Borrowed("x"))];
        ensure_leading_break_for_tab_foster(&mut foster);
        assert_eq!(
            foster,
            vec![
                Element::LineBreak,
                Element::Text(std::borrow::Cow::Borrowed("x")),
            ]
        );
        ensure_leading_break_for_tab_foster(&mut foster);
        assert_eq!(foster.len(), 2);
    }

    #[test]
    fn tabs_failure_helpers_restore_and_record_degraded_title() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("x");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let err = fail_degraded_tab_title(&mut parser, 0);
        assert_eq!(err.kind(), ParseErrorKind::RuleFailed);
    }

    #[test]
    fn tab_title_double_elided_footnoteblock_fails_degraded() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[tabview]]\n[[tab [[footnoteblock]][[footnoteblock]]]]\nbody\n[[/tab]]\n[[/tabview]]";
        let end_brackets = source.find("]]]]").unwrap();
        let base = crate::tokenize(source);
        let mut tokens = Vec::new();
        for tok in base.tokens() {
            if tok.span_start() >= end_brackets && tok.span_end() <= end_brackets + 4 {
                if tok.span_start() == end_brackets {
                    tokens.push(crate::parsing::ExtractedToken::new(
                        Token::RightLink,
                        &source[end_brackets..end_brackets + 3],
                        end_brackets..end_brackets + 3,
                    ));
                    tokens.push(crate::parsing::ExtractedToken::new(
                        Token::RightBracket,
                        &source[end_brackets + 3..end_brackets + 4],
                        end_brackets + 3..end_brackets + 4,
                    ));
                }
                continue;
            }
            tokens.push(tok.clone());
        }
        let tokenization = base.with_tokens(tokens);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let title_start = source.find("[[footnoteblock]]").unwrap();
        while parser.current().span_start() < title_start {
            parser.step().unwrap();
        }
        let result = collect_tab_label(&mut parser);
        assert_eq!(
            result.err().map(|e| e.kind()),
            Some(ParseErrorKind::RuleFailed)
        );
    }

    #[test]
    fn parse_tabview_unpaired_inside_tab_boundary_fails_and_restores() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[tabview]]\n[[tab A]]x[[/tab]]\n";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let body = "[[tabview]]".len();
        while parser.current().span_start() < body {
            parser.step().unwrap();
        }
        parser.push_body_end_boundary(&["tab"], false);
        let result = parse_tabview(&mut parser, "tabview", 0, false, false, false);
        assert_eq!(
            result.err().map(|e| e.kind()),
            Some(ParseErrorKind::RuleFailed)
        );
        parser.pop_body_end_boundary();
    }

    #[test]
    fn tabs_batch49_soft_end_close_consumes_trailing_linebreak() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[/tab]]\n";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().unwrap();
        }
        let mut errors = Vec::new();
        let result = scan_tab_close_after_soft_end(&mut parser, 1, &mut errors);
        assert!(result.is_ok(), "unexpected error: {result:?}");
        assert_eq!(parser.current().token, Token::InputEnd);
    }

    #[test]
    fn tabs_batch49_yield_on_table_cell_closes_tab_on_non_cell_closer() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[tab A]]\nbody\n[[/tab]]\n";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let head = "[[tab ".len();
        while parser.current().span_start() < head {
            parser.step().unwrap();
        }
        parser
            .shared
            .store
            .cursor
            .borrow()
            .tabview_yield_on_table_cell
            .set(true);
        let result = parse_tab(&mut parser, "tab", 0, false, false, true);
        assert!(result.is_ok());
        assert_eq!(parser.current().token, Token::LineBreak);
    }

    #[test]
    fn tabs_batch49_yield_on_table_cell_stops_at_quote_boundary_without_tab_close() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[tab A]]\n> body\nplain\n";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let head = "[[tab ".len();
        while parser.current().span_start() < head {
            parser.step().unwrap();
        }
        parser
            .shared
            .store
            .cursor
            .borrow()
            .tabview_yield_on_table_cell
            .set(true);
        parser.install_quote_body_cursor(1);
        parser.set_quote_boundary_closes_body(true);
        let result = parse_tab(&mut parser, "tab", 0, false, false, true);
        assert!(result.is_ok(), "unexpected error: {result:?}");
        assert_eq!(parser.current_slice(), "plain");
    }

    #[test]
    fn tabs_batch52_soft_end_close_without_linebreak_and_yield_eof() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let source = "[[/tab]]\n";
        let base = crate::tokenize(source);
        let tokens: Vec<_> = base
            .tokens()
            .iter()
            .filter(|tok| tok.token != Token::InputEnd)
            .cloned()
            .collect();
        let tokenization = base.with_tokens(tokens);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().unwrap();
        }
        let mut errors = Vec::new();
        let result = scan_tab_close_after_soft_end(&mut parser, 1, &mut errors);
        assert!(result.is_err(), "expected EndOfInput: {result:?}");
    }
}
