/*
 * parsing/rule/impls/block/blocks/div/list_crossing.rs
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

use crate::parsing::consume::consume;
use crate::parsing::wikidot_block_shapes::{
    contains_ascii_case_insensitive, find_ascii_case_insensitive,
    starts_with_ascii_case_insensitive,
};
use crate::parsing::wikidot_scan::SourceCursor;
use crate::parsing::{ParseError, Parser, Token};
use crate::tree::{AttributeMap, Container, ContainerType, Element, ListItem};
use std::borrow::Cow;

pub(super) fn flatten_wikidot_scored_div_breached_list<'t>(
    list: Element<'t>,
    out: &mut Vec<Element<'t>>,
) {
    let Element::List {
        ltype,
        items,
        attributes,
        wikidot_explicit_block,
        wikidot_marker_head_spawn,
        wikidot_unclosed,
    } = list
    else {
        out.push(list);
        return;
    };
    let mut pending_items: Vec<ListItem<'t>> = Vec::new();
    let flush = |pending: &mut Vec<ListItem<'t>>, out: &mut Vec<Element<'t>>| {
        if !pending.is_empty() {
            out.push(Element::List {
                ltype,
                items: Box::new(std::mem::take(pending)),
                attributes: attributes.clone(),
                wikidot_explicit_block,
                wikidot_marker_head_spawn,
                wikidot_unclosed,
            });
        }
    };
    for item in items.into_iter() {
        match item {
            ListItem::SubList { element } => {
                flush(&mut pending_items, out);
                flatten_wikidot_scored_div_breached_list(*element, out);
            }
            ListItem::Elements {
                attributes: item_attrs,
                elements,
            } => {
                let mut cur_elems = Vec::new();
                for el in elements.into_iter() {
                    if matches!(el, Element::List { .. }) {
                        if !cur_elems.is_empty() {
                            pending_items.push(ListItem::Elements {
                                attributes: item_attrs.clone(),
                                elements: Box::new(std::mem::take(&mut cur_elems)),
                            });
                        }
                        flush(&mut pending_items, out);
                        flatten_wikidot_scored_div_breached_list(el, out);
                    } else {
                        cur_elems.push(el);
                    }
                }
                if !cur_elems.is_empty() {
                    pending_items.push(ListItem::Elements {
                        attributes: item_attrs,
                        elements: Box::new(cur_elems),
                    });
                }
            }
        }
    }
    flush(&mut pending_items, out);
}

pub(super) fn consume_wikidot_crossed_scored_list_tail<'r, 't>(
    parser: &mut Parser<'r, 't>,
    body_start_byte: usize,
    closer_byte: usize,
) -> Result<Option<Vec<Element<'t>>>, ParseError>
where
    'r: 't,
{
    let source = parser.full_text().inner();
    let Some(raw_body) = source.get(body_start_byte..closer_byte) else {
        return Ok(None);
    };
    let list_name = if contains_ascii_case_insensitive(raw_body, "[[ul_") {
        "ul"
    } else if contains_ascii_case_insensitive(raw_body, "[[ol_") {
        "ol"
    } else {
        return Ok(None);
    };
    if !contains_ascii_case_insensitive(raw_body, "[[li") {
        return Ok(None);
    }
    let list_close_tag = if list_name == "ul" {
        "[[/ul]]"
    } else {
        "[[/ol]]"
    };
    if contains_ascii_case_insensitive(raw_body, list_close_tag) {
        return Ok(None);
    }
    let rest = source.get(parser.current().span_start()..).unwrap_or("");
    let Some(li_close_pos) = find_ascii_case_insensitive(rest, "[[/li]]") else {
        return Ok(None);
    };
    if rest[..li_close_pos].trim().is_empty() {
        return Ok(None);
    }
    let Some(list_close_pos) =
        find_ascii_case_insensitive(&rest[li_close_pos + 7..], list_close_tag)
    else {
        return Ok(None);
    };
    let target_close = parser.current().span_start() + li_close_pos + 7 + list_close_pos;
    let mut scan = parser.clone();
    if scan.current().token == Token::LineBreak {
        scan.step()?;
    }
    let mut collected = Vec::new();
    let mut saw_li_close = false;
    while scan.current().token != Token::InputEnd
        && scan.current().span_start() <= target_close
    {
        if scan.current().token == Token::LeftBlockEnd {
            let mut close = scan.clone();
            if let Ok(end_name) = close.get_end_block() {
                if end_name.eq_ignore_ascii_case("li") {
                    saw_li_close = true;
                    scan.update(&close);
                    if scan.current().token == Token::LineBreak {
                        scan.step()?;
                    }
                    continue;
                }
                if saw_li_close && end_name.eq_ignore_ascii_case(list_name) {
                    scan.update(&close);
                    if scan.current().token == Token::LineBreak {
                        let mut after_nl = scan.clone();
                        after_nl.step()?;
                        if after_nl.current().token == Token::LeftBlockEnd {
                            scan.update(&after_nl);
                        }
                    }
                    while matches!(collected.last(), Some(Element::LineBreak)) {
                        collected.pop();
                    }
                    if scan.current().token == Token::LeftBlockEnd {
                        let closer_start = scan.current().span_start();
                        let mut trailing_close = scan.clone();
                        if trailing_close
                            .get_end_block()
                            .is_ok_and(|name| name.eq_ignore_ascii_case("div"))
                        {
                            let closer_end = trailing_close.current().span_start();
                            let raw_closer = &source[closer_start..closer_end];
                            let closer_element = Element::Text(Cow::Borrowed(raw_closer));
                            if matches!(collected.last(), Some(Element::Table(_))) {
                                collected.push(Element::Container(Box::new(Container::new(
                                    ContainerType::Paragraph,
                                    vec![closer_element],
                                    AttributeMap::new(),
                                ))));
                            } else {
                                collected.push(closer_element);
                            }
                            scan.update(&trailing_close);
                        }
                    }
                    parser.update(&scan);
                    return Ok(Some(collected));
                }
            }
        }
        let before = scan.current().span_start();
        match scan.current().token {
            Token::LineBreak => {
                collected.push(Element::LineBreak);
                scan.step()?;
            }
            _ => {
                let (part, _, _) = consume(&mut scan)?.into();
                collected.extend(part);
            }
        }
        if scan.current().span_start() <= before {
            return Ok(None);
        }
    }
    Ok(None)
}

pub(super) fn mark_wikidot_scored_div_crossed_list_table_tail(
    elements: &mut [Element<'_>],
    body: &str,
) -> bool {
    let Some(Element::List {
        items,
        wikidot_unclosed,
        ..
    }) = elements.last_mut()
    else {
        return false;
    };
    let Some(ListItem::Elements {
        elements: item_elements,
        ..
    }) = items.last_mut()
    else {
        return false;
    };
    let Some(Element::Table(table)) = item_elements.iter().rev().find(|element| {
        !matches!(
            element,
            Element::Partial(crate::tree::PartialElement::WikidotBlockClose(_))
        )
    }) else {
        return false;
    };
    if table.table_type != crate::tree::TableType::Simple
        || table.rows.iter().any(|row| {
            row.cells.iter().any(|cell| {
                matches!(
                    cell.elements.as_slice(),
                    [Element::Text(text)] if text.eq_ignore_ascii_case("[[/li]]")
                )
            })
        })
        || !wikidot_body_has_row_tail_list_close(body)
    {
        return false;
    }
    *wikidot_unclosed = true;
    true
}

fn wikidot_body_has_row_tail_list_close(body: &str) -> bool {
    let lines: Vec<&str> = body.lines().collect();
    lines.iter().enumerate().any(|(index, line)| {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if !line.starts_with("||") {
            return false;
        }
        let pipe = line.rfind("||").unwrap_or(0);
        if pipe < 2 || line[2..pipe].trim().is_empty() {
            return false;
        }
        let tail = line[pipe + 2..].trim_start_matches([' ', '\t']);
        if !tail.eq_ignore_ascii_case("[[/li]][[/ul]]")
            && !tail.eq_ignore_ascii_case("[[/li]][[/ol]]")
        {
            return false;
        }
        lines[index + 1..].iter().all(|rest| {
            let rest = rest.strip_suffix('\r').unwrap_or(rest);
            rest.trim().is_empty() || rest.starts_with("||")
        })
    })
}

pub(super) fn wrap_wikidot_crossed_list_table_div_tail(element: &mut Element<'_>) {
    let Element::Container(div) = element else {
        return;
    };
    for child in div.elements_mut() {
        if let Element::List { items, .. } = child {
            for item in items.iter_mut() {
                if let crate::tree::ListItem::Elements { elements, .. } = item
                    && let Some(table_idx) = elements
                        .iter()
                        .rposition(|e| matches!(e, Element::Table(_)))
                    && table_idx + 1 < elements.len()
                    && matches!(
                        &elements[table_idx + 1],
                        Element::Text(text)
                            if starts_with_ascii_case_insensitive(text, "[[div")
                    )
                {
                    let tail: Vec<_> = elements.drain(table_idx + 1..).collect();
                    elements.push(Element::Container(Box::new(Container::new(
                        ContainerType::Paragraph,
                        tail,
                        AttributeMap::new(),
                    ))));
                }
            }
        }
    }
}

fn wikidot_li_open_is_attributed_or_scored(rest: &str) -> bool {
    rest.get(..5).is_some_and(|head| {
        head.eq_ignore_ascii_case("[[li ")
            || head.eq_ignore_ascii_case("[[li\t")
            || head.eq_ignore_ascii_case("[[li_")
    })
}

pub(super) fn consume_wikidot_crossed_scored_list_nested_div_tail<'r, 't>(
    parser: &mut Parser<'r, 't>,
    body_start_byte: usize,
    closer_byte: usize,
) -> Result<Option<Vec<Element<'t>>>, ParseError>
where
    'r: 't,
{
    let source = parser.full_text().inner();
    let effective_end = parser.current().span_start().min(closer_byte);
    let Some(raw_body) = source.get(body_start_byte..effective_end) else {
        return Ok(None);
    };
    let (list_name, scored_list) = if contains_ascii_case_insensitive(raw_body, "[[ul_") {
        ("ul", true)
    } else if contains_ascii_case_insensitive(raw_body, "[[ol_") {
        ("ol", true)
    } else if contains_ascii_case_insensitive(raw_body, "[[ul]]")
        || contains_ascii_case_insensitive(raw_body, "[[ul ")
    {
        ("ul", false)
    } else if contains_ascii_case_insensitive(raw_body, "[[ol]]")
        || contains_ascii_case_insensitive(raw_body, "[[ol ")
    {
        ("ol", false)
    } else {
        return Ok(None);
    };
    let has_expected_li = if scored_list {
        contains_ascii_case_insensitive(raw_body, "[[li")
    } else {
        contains_ascii_case_insensitive(raw_body, "[[li]]")
            || contains_ascii_case_insensitive(raw_body, "[[li ")
    };
    if !has_expected_li || !contains_ascii_case_insensitive(raw_body, "[[div") {
        return Ok(None);
    }
    let list_close_tag = if list_name == "ul" {
        "[[/ul]]"
    } else {
        "[[/ol]]"
    };
    if contains_ascii_case_insensitive(raw_body, list_close_tag) {
        return Ok(None);
    }
    let start_pos = parser.current().span_start();
    let rest = source.get(start_pos..).unwrap_or("");
    let trimmed_offset =
        rest.len() - rest.trim_start_matches([' ', '\t', '\r', '\n']).len();
    if !starts_with_ascii_case_insensitive(&rest[trimmed_offset..], "[[/li]]") {
        return Ok(None);
    }
    let after_li = trimmed_offset + 7;
    let Some(list_close_rel) =
        find_ascii_case_insensitive(&rest[after_li..], list_close_tag)
    else {
        return Ok(None);
    };
    let target_close = start_pos + after_li + list_close_rel;
    let mut scan = parser.clone();
    while matches!(
        scan.current().token,
        Token::Whitespace | Token::LineBreak | Token::ParagraphBreak
    ) {
        scan.step()?;
    }
    if scan.current().token != Token::LeftBlockEnd {
        return Ok(None);
    }
    let mut li_close = scan.clone();
    if !li_close
        .get_end_block()
        .is_ok_and(|name| name.eq_ignore_ascii_case("li"))
    {
        return Ok(None);
    }
    scan.update(&li_close);
    while matches!(
        scan.current().token,
        Token::Whitespace | Token::LineBreak | Token::ParagraphBreak
    ) {
        scan.step()?;
    }
    let mut collected = Vec::new();
    let mut sibling_li_items: Vec<Vec<Element<'t>>> = Vec::new();
    let mut tail_after_sibling_li: Vec<Element<'t>> = Vec::new();
    while scan.current().token != Token::InputEnd
        && scan.current().span_start() <= target_close
    {
        if collected.is_empty()
            && scan.current().token == Token::LeftBlock
            && SourceCursor::new(source, scan.current().span_start())
                .is_some_and(|cursor| cursor.starts_with_ci("[[li]]"))
        {
            let mut li_open = scan.clone();
            let li_open_end = scan.current().span_start() + 6;
            while li_open.current().token != Token::InputEnd
                && li_open.current().span_start() < li_open_end
            {
                li_open.step()?;
            }
            if li_open.current().span_start() == li_open_end {
                let mut item_elems = Vec::new();
                let mut closed_li = false;
                while li_open.current().token != Token::InputEnd
                    && li_open.current().span_start() < target_close
                {
                    if li_open.current().token == Token::LeftBlockEnd {
                        let mut li_end = li_open.clone();
                        if li_end
                            .get_end_block()
                            .is_ok_and(|name| name.eq_ignore_ascii_case("li"))
                        {
                            li_open.update(&li_end);
                            closed_li = true;
                            break;
                        }
                    }
                    let before_li = li_open.current().span_start();
                    let (part, _, _) = consume(&mut li_open)?.into();
                    item_elems.extend(part);
                    if li_open.current().span_start() <= before_li {
                        break;
                    }
                }
                if closed_li {
                    sibling_li_items.push(item_elems);
                    scan.update(&li_open);
                    while matches!(
                        scan.current().token,
                        Token::Whitespace | Token::LineBreak | Token::ParagraphBreak
                    ) {
                        scan.step()?;
                    }
                    continue;
                }
            }
        }
        if !sibling_li_items.is_empty()
            && scan.current().token == Token::LeftBlock
            && SourceCursor::new(source, scan.current().span_start()).is_some_and(
                |cursor| wikidot_li_open_is_attributed_or_scored(cursor.rest()),
            )
        {
            return Ok(None);
        }
        if scan.current().token == Token::LeftBlockEnd {
            let mut close = scan.clone();
            if close
                .get_end_block()
                .is_ok_and(|name| name.eq_ignore_ascii_case(list_name))
            {
                scan.update(&close);
                if matches!(
                    scan.current().token,
                    Token::LineBreak | Token::ParagraphBreak
                ) {
                    let mut after_nl = scan.clone();
                    after_nl.step()?;
                    if after_nl.current().token == Token::LeftBlockEnd {
                        scan.update(&after_nl);
                    }
                }
                while matches!(collected.last(), Some(Element::LineBreak)) {
                    collected.pop();
                }
                if sibling_li_items.is_empty() && collected.is_empty() {
                    let snapshot = scan.snapshot_shared_registries();
                    let mut tail_scan = scan.clone();
                    let trial = consume_wikidot_crossed_div_pure_tail(
                        &mut tail_scan,
                        list_name,
                        scored_list,
                        source,
                    );
                    let accepted = matches!(trial, Ok(Some(_)));
                    if !accepted {
                        scan.restore_shared_registries(snapshot);
                    }
                    if let Some(tail) = trial? {
                        parser.update(&tail_scan);
                        parser.wikidot_li_cross_clear();
                        return Ok(Some(tail));
                    }
                }
                let div_closer_ahead = scan.current().token == Token::LeftBlockEnd
                    && scan
                        .clone()
                        .get_end_block()
                        .is_ok_and(|name| name.eq_ignore_ascii_case("div"));
                if !div_closer_ahead && !sibling_li_items.is_empty() {
                    let mut siblings = std::mem::take(&mut sibling_li_items);
                    let tail = std::mem::take(&mut tail_after_sibling_li);
                    let mut last_li = siblings.pop().expect("siblings is non-empty here");
                    last_li.extend(tail);
                    siblings.push(last_li);
                    let list_items = Box::new(
                        siblings
                            .into_iter()
                            .map(|li_elems| crate::tree::ListItem::Elements {
                                elements: Box::new(li_elems),
                                attributes: AttributeMap::new(),
                            })
                            .collect(),
                    );
                    collected.push(Element::List {
                        ltype: crate::tree::ListType::Bullet,
                        items: list_items,
                        attributes: AttributeMap::new(),
                        wikidot_explicit_block: false,
                        wikidot_marker_head_spawn: false,
                        wikidot_unclosed: false,
                    });
                }
                if scan.current().token == Token::LeftBlockEnd {
                    let closer_start = scan.current().span_start();
                    let mut trailing_close = scan.clone();
                    if trailing_close
                        .get_end_block()
                        .is_ok_and(|name| name.eq_ignore_ascii_case("div"))
                    {
                        let closer_end = trailing_close.current().span_start();
                        let raw_closer = &source[closer_start..closer_end];
                        if list_name == "ol" {
                            let in_cell_close = trailing_close.current().token
                                == Token::LeftBlockEnd
                                && trailing_close.clone().get_end_block().is_ok_and(
                                    |name| {
                                        name.eq_ignore_ascii_case("cell")
                                            || name.eq_ignore_ascii_case("hcell")
                                    },
                                );
                            if in_cell_close && sibling_li_items.is_empty() {
                                collected.push(text!(" "));
                                collected.push(Element::Text(Cow::Borrowed(raw_closer)));
                            } else {
                                let mut list_items = Vec::new();
                                if !sibling_li_items.is_empty() {
                                    if let Some(last_li) = sibling_li_items.last_mut() {
                                        last_li.extend(tail_after_sibling_li);
                                    } else {
                                        unreachable!();
                                    }
                                    for li_elems in sibling_li_items {
                                        list_items.push(
                                            crate::tree::ListItem::Elements {
                                                elements: Box::new(li_elems),
                                                attributes: AttributeMap::new(),
                                            },
                                        );
                                    }
                                }
                                let mut item_attrs = AttributeMap::new();
                                item_attrs.insert("style", cow!("list-style: none"));
                                list_items.push(crate::tree::ListItem::Elements {
                                    elements: Box::new(vec![Element::Text(Cow::Borrowed(
                                        raw_closer,
                                    ))]),
                                    attributes: item_attrs,
                                });
                                collected.push(Element::List {
                                    ltype: crate::tree::ListType::Bullet,
                                    items: Box::new(list_items),
                                    attributes: AttributeMap::new(),
                                    wikidot_explicit_block: false,
                                    wikidot_marker_head_spawn: false,
                                    wikidot_unclosed: false,
                                });
                            }
                        } else if !sibling_li_items.is_empty() {
                            let mut list_items = Vec::new();
                            let mut last_li = sibling_li_items
                                .pop()
                                .expect("sibling items are non-empty here");
                            last_li.extend(tail_after_sibling_li);
                            sibling_li_items.push(last_li);
                            for li_elems in sibling_li_items {
                                list_items.push(crate::tree::ListItem::Elements {
                                    elements: Box::new(li_elems),
                                    attributes: AttributeMap::new(),
                                });
                            }
                            collected.push(Element::List {
                                ltype: crate::tree::ListType::Bullet,
                                items: Box::new(list_items),
                                attributes: AttributeMap::new(),
                                wikidot_explicit_block: false,
                                wikidot_marker_head_spawn: false,
                                wikidot_unclosed: false,
                            });
                            collected.push(Element::Text(Cow::Borrowed(raw_closer)));
                        } else {
                            collected.push(Element::Text(Cow::Borrowed(raw_closer)));
                        }
                        scan.update(&trailing_close);
                    }
                }
                parser.update(&scan);
                parser.wikidot_li_cross_clear();
                return Ok(Some(collected));
            }
        }
        let before = scan.current().span_start();
        match scan.current().token {
            Token::LineBreak | Token::ParagraphBreak => {
                if sibling_li_items.is_empty() {
                    collected.push(Element::LineBreak);
                }
                scan.step()?;
            }
            _ => {
                let (part, _, _) = consume(&mut scan)?.into();
                if sibling_li_items.is_empty() {
                    collected.extend(part);
                } else {
                    tail_after_sibling_li.extend(part);
                }
            }
        }
        if scan.current().span_start() <= before {
            return Ok(None);
        }
    }
    Ok(None)
}

pub(super) fn consume_wikidot_crossed_scored_div_unscored_list_tail<'r, 't>(
    parser: &mut Parser<'r, 't>,
    body_start_byte: usize,
    closer_byte: usize,
    flag_score: bool,
) -> Result<Option<Vec<Element<'t>>>, ParseError>
where
    'r: 't,
{
    let source = parser.full_text().inner();
    let Some(raw_body) = source.get(body_start_byte..closer_byte) else {
        return Ok(None);
    };
    let (is_ol, list_close_tag) = if contains_ascii_case_insensitive(raw_body, "[[ul]]")
        || contains_ascii_case_insensitive(raw_body, "[[ul ")
    {
        (false, "[[/ul]]")
    } else if contains_ascii_case_insensitive(raw_body, "[[ol]]")
        || contains_ascii_case_insensitive(raw_body, "[[ol ")
    {
        (true, "[[/ol]]")
    } else {
        return Ok(None);
    };
    if !flag_score && (!is_ol || !contains_ascii_case_insensitive(raw_body, "[[li_")) {
        return Ok(None);
    }
    if contains_ascii_case_insensitive(raw_body, list_close_tag)
        || !contains_ascii_case_insensitive(raw_body, "[[div")
    {
        return Ok(None);
    }
    let start_pos = parser.current().span_start();
    let rest = source.get(start_pos..).unwrap_or("");
    if !starts_with_ascii_case_insensitive(
        rest.trim_start_matches([' ', '\t', '\r', '\n']),
        "[[/li]]",
    ) {
        return Ok(None);
    }
    let Some(list_close_rel) = find_ascii_case_insensitive(rest, list_close_tag) else {
        return Ok(None);
    };
    let Some(div_close_rel) =
        find_ascii_case_insensitive(&rest[list_close_rel + 7..], "[[/div]]")
    else {
        return Ok(None);
    };
    let list_close_abs = start_pos + list_close_rel;
    let div_close_end = start_pos + list_close_rel + 7 + div_close_rel + 8;
    let mut scan = parser.clone();
    let mut drop_leading_li_blank = false;
    let mut probe = parser.clone();
    while matches!(
        probe.current().token,
        Token::Whitespace | Token::LineBreak | Token::ParagraphBreak
    ) {
        probe.step()?;
    }
    if probe.current().token == Token::LeftBlockEnd
        && probe
            .get_end_block()
            .is_ok_and(|name| name.eq_ignore_ascii_case("li"))
        && (probe.current().token == Token::ParagraphBreak
            || (!is_ol
                && !contains_ascii_case_insensitive(raw_body, "[[li_")
                && probe.current().token == Token::LineBreak))
    {
        probe.step()?;
        if probe.current().span_start() < list_close_abs
            && (is_ol || probe.current().token != Token::LeftBlock)
        {
            scan.update(&probe);
            drop_leading_li_blank = true;
        }
    }
    let mut prefix: Vec<Element<'t>> = Vec::new();
    let mut suffix: Vec<Element<'t>> = Vec::new();
    let mut after_list_close = false;
    while scan.current().token != Token::InputEnd
        && scan.current().span_start() < div_close_end
    {
        let cur_start = scan.current().span_start();
        if !after_list_close && cur_start == list_close_abs {
            while matches!(prefix.last(), Some(Element::LineBreak)) {
                prefix.pop();
            }
            while scan.current().token != Token::InputEnd
                && scan.current().span_start() < list_close_abs + 7
            {
                scan.step()?;
            }
            if scan.current().token == Token::LineBreak {
                scan.step()?;
            }
            after_list_close = true;
            continue;
        }
        let target = if after_list_close {
            &mut suffix
        } else {
            &mut prefix
        };
        if scan.current().token == Token::LineBreak {
            target.push(Element::LineBreak);
            scan.step()?;
        } else if matches!(scan.current().token, Token::LeftBlock | Token::LeftBlockEnd) {
            let tok_start = cur_start;
            scan.step()?;
            while scan.current().token != Token::InputEnd
                && scan.current().token != Token::RightBlock
                && scan.current().token != Token::LineBreak
            {
                scan.step()?;
            }
            if scan.current().token == Token::RightBlock {
                let tok_end = scan.current().span_end();
                scan.step()?;
                target.push(Element::Text(Cow::Borrowed(&source[tok_start..tok_end])));
            } else {
                target.push(Element::Text(Cow::Borrowed(
                    &source[tok_start..scan.current().span_start()],
                )));
            }
        } else {
            let tok_end = scan.current().span_end();
            scan.step()?;
            target.push(Element::Text(Cow::Borrowed(&source[cur_start..tok_end])));
        }
    }
    let wrap_literal_li_blank_para = flag_score
        && is_ol
        && contains_ascii_case_insensitive(raw_body, "[[li_")
        && !drop_leading_li_blank
        && parser.current().token == Token::ParagraphBreak;
    parser.update(&scan);
    parser.wikidot_li_cross_clear();
    if wrap_literal_li_blank_para {
        while matches!(
            prefix.first(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        ) || matches!(prefix.first(), Some(Element::Text(t)) if t.trim().is_empty())
        {
            prefix.remove(0);
        }
        join_wrapped_li_blank_para(&mut prefix, suffix);
        return Ok(Some(vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            prefix,
            AttributeMap::new(),
        )))]));
    }
    if is_ol {
        let mut item_attrs = AttributeMap::new();
        item_attrs.insert("style", cow!("list-style: none"));
        prefix.push(Element::List {
            ltype: crate::tree::ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(suffix),
                attributes: item_attrs,
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: !drop_leading_li_blank,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: !drop_leading_li_blank,
        });
    } else {
        prefix.extend(suffix);
    }
    Ok(Some(prefix))
}

pub(super) fn wikidot_scored_div_has_close<'r, 't>(
    parser: &Parser<'r, 't>,
    opener_start: usize,
) -> bool
where
    'r: 't,
{
    const CACHE_NAME: &str = "wikidot-scored-div-close";
    if let Some(outcome) =
        parser.block_end_scan_outcome((CACHE_NAME, opener_start, false))
    {
        return outcome;
    }
    let mut scan = parser.clone();
    let mut seen_openers = vec![(opener_start, false)];
    loop {
        crate::work::record_work(1);
        if scan.skip_line_raw_segment() {
            continue;
        }
        if scan.current().token == Token::LeftComment {
            let mut comment = scan.clone();
            if crate::parsing::collect::consume_valid_comment(&mut comment).is_ok() {
                scan.update(&comment);
                continue;
            }
        }
        if matches!(scan.current().token, Token::LeftBlock | Token::LeftBlockEnd)
            && scan.module_body_literal_region_contains(scan.current().span_start())
        {
            scan.step().expect("missing input end");
            continue;
        }
        match scan.current().token {
            Token::InputEnd => {
                parser.cache_block_end_scan_outcomes(CACHE_NAME, &seen_openers, false);
                return false;
            }
            Token::LeftBlock => {
                let start = scan.current().span_start();
                let tail = &scan.full_text().inner()[start..];
                if SourceCursor::from_start(tail).starts_with_ci("[[div_")
                    && tail.as_bytes().get(6).is_some_and(|byte| {
                        matches!(byte, b']' | b' ' | b'\t' | b'\r' | b'\n')
                    })
                {
                    if let Some(cached) =
                        parser.block_end_scan_outcome((CACHE_NAME, start, false))
                    {
                        parser.cache_block_end_scan_outcomes(
                            CACHE_NAME,
                            &seen_openers,
                            cached,
                        );
                        return cached;
                    }
                    seen_openers.push((start, false));
                }
            }
            Token::LeftBlockEnd => {
                let close_start = scan.current().span_start();
                let mut close = scan.clone();
                if let Ok(name) = close.get_end_block() {
                    let close_end = close.current().span_start();
                    let raw_close = &scan.full_text().inner()[close_start..close_end];
                    if name.eq_ignore_ascii_case("div")
                        && (matches!(name, Cow::Owned(_))
                            || raw_close.eq_ignore_ascii_case("[[/div]]"))
                    {
                        parser.cache_block_end_scan_outcomes(
                            CACHE_NAME,
                            &seen_openers,
                            true,
                        );
                        return true;
                    }
                    scan.update(&close);
                    continue;
                }
            }
            _ => {}
        }
        if scan.step().is_err() {
            unreachable!();
        }
    }
}

/// Builds the tail of a crossed div/list construct whose list body held no
/// sibling items: a line break, the bare `[[/li]]` for scored lists, and then
/// the post-list remainder. Ordered lists shell the remainder like the
/// crossed-note tail (an empty remainder at EOF leaves an item-less shell
/// for scored lists and a break-only shell item otherwise); unordered lists
/// leave the remainder bare. Returns `None` when the remainder belongs to a
/// table-cell tail, or when a paragraph break follows a consumed `[[/div]]`
/// (content after a blank line means the closer ended the div normally);
/// the caller's existing handling owns both shapes.
fn consume_wikidot_crossed_div_pure_tail<'r, 't>(
    scan: &mut Parser<'r, 't>,
    list_name: &str,
    scored: bool,
    source: &'t str,
) -> Result<Option<Vec<Element<'t>>>, ParseError>
where
    'r: 't,
{
    let mut tail = vec![Element::LineBreak];
    if scored {
        tail.push(text!("[[/li]]"));
    }
    if list_name == "ul" {
        if scan.current().token == Token::LineBreak {
            scan.step()?;
        }
        let prefix_len = tail.len();
        let mut consumed_div_close = false;
        let mut progressed = true;
        while progressed {
            match scan.current().token {
                Token::ParagraphBreak => {
                    if consumed_div_close {
                        return Ok(None);
                    }
                    break;
                }
                Token::InputEnd => break,
                Token::LineBreak => {
                    tail.push(Element::LineBreak);
                    scan.step()?;
                }
                Token::LeftBlockEnd => {
                    let mut close_probe = scan.clone();
                    let close_name = close_probe.get_end_block().ok();
                    match close_name.as_deref() {
                        Some(name) if name.eq_ignore_ascii_case("div") => {
                            let closer_start = scan.current().span_start();
                            let closer_end = close_probe.current().span_start();
                            let raw_closer = &source[closer_start..closer_end];
                            tail.push(Element::Text(Cow::Borrowed(raw_closer)));
                            scan.update(&close_probe);
                            consumed_div_close = true;
                        }
                        Some(name)
                            if name.eq_ignore_ascii_case("cell")
                                || name.eq_ignore_ascii_case("hcell") =>
                        {
                            return Ok(
                                (scored && tail.len() == prefix_len).then_some(tail)
                            );
                        }
                        _ => {
                            let closable =
                                close_name.is_some() && !scan.at_body_end_boundary();
                            closable.then(|| {
                                let closer_start = scan.current().span_start();
                                let closer_end = close_probe.current().span_start();
                                let raw_closer = &source[closer_start..closer_end];
                                tail.push(Element::Text(Cow::Borrowed(raw_closer)));
                                scan.update(&close_probe);
                            });
                            progressed = closable;
                        }
                    }
                }
                _ => {
                    if scan.start_of_line()
                        && super::super::note::wikidot_crossed_tail_line_starts_block(
                            scan,
                        )
                    {
                        break;
                    }
                    let before = scan.current().span_start();
                    let (part, _, _) = consume(scan)?.into();
                    tail.extend(part);
                    progressed = scan.current().span_start() != before;
                }
            }
        }
        while tail.len() > prefix_len && matches!(tail.last(), Some(Element::LineBreak)) {
            tail.pop();
        }
        return Ok(Some(tail));
    }
    if scan.current().token == Token::LineBreak {
        scan.step()?;
    }
    let mut remainder: Vec<Element<'t>> = Vec::new();
    if scan.current().token == Token::ParagraphBreak {
        let mut probe = scan.clone();
        probe.step()?;
        if probe.current().token == Token::InputEnd {
            scan.step()?;
        } else if super::super::note::wikidot_crossed_tail_line_starts_block(&probe) {
            return Ok(Some(tail));
        } else {
            scan.step()?;
        }
    }
    let mut ended_at_block_start = false;
    let mut consumed_div_close = false;
    let mut progressed = true;
    while progressed {
        match scan.current().token {
            Token::ParagraphBreak => {
                if consumed_div_close {
                    return Ok(None);
                }
                break;
            }
            Token::InputEnd => break,
            Token::LineBreak => {
                remainder.push(Element::LineBreak);
                scan.step()?;
            }
            Token::LeftBlockEnd => {
                let mut close_probe = scan.clone();
                let close_name = close_probe.get_end_block().ok();
                match close_name.as_deref() {
                    Some(name) if name.eq_ignore_ascii_case("div") => {
                        let closer_start = scan.current().span_start();
                        let closer_end = close_probe.current().span_start();
                        let raw_closer = &source[closer_start..closer_end];
                        remainder.push(Element::Text(Cow::Borrowed(raw_closer)));
                        scan.update(&close_probe);
                        consumed_div_close = true;
                    }
                    Some(name)
                        if name.eq_ignore_ascii_case("cell")
                            || name.eq_ignore_ascii_case("hcell") =>
                    {
                        return Ok((scored && remainder.is_empty()).then_some(tail));
                    }
                    _ => {
                        let before = scan.current().span_start();
                        let (part, _, _) = consume(scan)?.into();
                        remainder.extend(part);
                        progressed = scan.current().span_start() != before;
                    }
                }
            }
            _ => {
                if scan.start_of_line()
                    && super::super::note::wikidot_crossed_tail_line_starts_block(scan)
                {
                    ended_at_block_start = true;
                    break;
                }
                let before = scan.current().span_start();
                let (part, _, _) = consume(scan)?.into();
                remainder.extend(part);
                progressed = scan.current().span_start() != before;
            }
        }
    }
    if ended_at_block_start {
        while matches!(remainder.last(), Some(Element::LineBreak)) {
            remainder.pop();
        }
    }
    let at_eof = scan.current().token == Token::InputEnd;
    if remainder.is_empty() && at_eof {
        if scored {
            tail.push(Element::List {
                ltype: crate::tree::ListType::Bullet,
                items: Box::new(Vec::new()),
                attributes: AttributeMap::new(),
                wikidot_explicit_block: false,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: true,
            });
        } else {
            tail.push(crate::parsing::consume::wikidot_crossed_ol_tail_shell(
                Vec::new(),
                true,
            ));
        }
    } else if !remainder.is_empty() {
        tail.push(crate::parsing::consume::wikidot_crossed_ol_tail_shell(
            remainder, at_eof,
        ));
    }
    Ok(Some(tail))
}

fn join_wrapped_li_blank_para<'t>(
    prefix: &mut Vec<Element<'t>>,
    suffix: Vec<Element<'t>>,
) {
    if !prefix.is_empty() && !suffix.is_empty() {
        prefix.push(text!(" "));
    }
    prefix.extend(suffix);
}

#[cfg(test)]
mod tests {
    use super::{
        mark_wikidot_scored_div_crossed_list_table_tail,
        wikidot_body_has_row_tail_list_close, wikidot_li_open_is_attributed_or_scored,
    };
    use crate::tree::{AttributeMap, Element, ListItem, ListType};
    use std::borrow::Cow;

    fn bullet_list(items: Vec<ListItem<'static>>) -> Element<'static> {
        Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(items),
            wikidot_explicit_block: true,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }
    }

    #[test]
    fn crossed_list_table_tail_rejects_sublist_and_empty_tails() {
        let mut sublist_tail = vec![bullet_list(vec![ListItem::SubList {
            element: Box::new(bullet_list(vec![])),
        }])];
        assert!(!mark_wikidot_scored_div_crossed_list_table_tail(
            &mut sublist_tail,
            "|| h ||[[/li]][[/ul]]",
        ));
        let mut empty_tail = vec![bullet_list(vec![])];
        assert!(!mark_wikidot_scored_div_crossed_list_table_tail(
            &mut empty_tail,
            "|| h ||[[/li]][[/ul]]",
        ));
        let mut text_tail = vec![Element::Text(Cow::Borrowed("x"))];
        assert!(!mark_wikidot_scored_div_crossed_list_table_tail(
            &mut text_tail,
            "|| h ||[[/li]][[/ul]]",
        ));
    }

    #[test]
    fn row_tail_list_close_rejects_leading_triple_pipe() {
        assert!(!wikidot_body_has_row_tail_list_close(
            "|||il/[[/li]][[/ul]]"
        ));
        assert!(wikidot_body_has_row_tail_list_close(
            "|| h ||[[/li]][[/ul]]"
        ));
    }

    #[test]
    fn li_open_with_attributes_or_a_score_marker_is_recognized() {
        assert!(wikidot_li_open_is_attributed_or_scored(
            "[[li class=\"x\"]]"
        ));
        assert!(wikidot_li_open_is_attributed_or_scored(
            "[[li\tclass=\"x\"]]"
        ));
        assert!(wikidot_li_open_is_attributed_or_scored("[[li_]]"));
        assert!(wikidot_li_open_is_attributed_or_scored("[[LI item"));
    }

    #[test]
    fn plain_or_unrelated_li_open_is_rejected() {
        assert!(!wikidot_li_open_is_attributed_or_scored("[[li]]"));
        assert!(!wikidot_li_open_is_attributed_or_scored("[[li"));
        assert!(!wikidot_li_open_is_attributed_or_scored("[[div]]"));
        assert!(!wikidot_li_open_is_attributed_or_scored(""));
    }
}

#[cfg(test)]
mod targeted_list_crossing_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::{Parser, Token};
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        AttributeMap, Container, ContainerType, Element, ListItem, ListType,
    };
    use std::borrow::Cow;

    fn list(items: Vec<ListItem<'static>>) -> Element<'static> {
        Element::List {
            ltype: ListType::Bullet,
            items: Box::new(items),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }
    }

    fn item(elements: Vec<Element<'static>>) -> ListItem<'static> {
        ListItem::Elements {
            elements: Box::new(elements),
            attributes: AttributeMap::new(),
        }
    }

    #[test]
    fn flatten_breached_list_covers_sublist_and_nested_list_elements() {
        let nested = list(vec![item(vec![Element::Text(Cow::Borrowed("nested"))])]);
        let outer = list(vec![
            item(vec![
                Element::Text(Cow::Borrowed("a")),
                nested,
                Element::Text(Cow::Borrowed("b")),
            ]),
            ListItem::SubList {
                element: Box::new(list(vec![item(vec![Element::Text(Cow::Borrowed(
                    "sub",
                ))])])),
            },
            item(vec![Element::Text(Cow::Borrowed("c"))]),
        ]);
        let mut out = Vec::new();
        flatten_wikidot_scored_div_breached_list(outer, &mut out);
        assert!(out.len() >= 3);
        let mut out = Vec::new();
        flatten_wikidot_scored_div_breached_list(
            Element::Text(Cow::Borrowed("plain")),
            &mut out,
        );
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn wrap_crossed_list_table_div_tail_handles_non_container_and_tail() {
        let mut plain = Element::Text(Cow::Borrowed("x"));
        wrap_wikidot_crossed_list_table_div_tail(&mut plain);
        assert!(matches!(plain, Element::Text(_)));

        let table = Element::Table(Box::new(crate::tree::Table {
            table_type: crate::tree::TableType::Simple,
            attributes: AttributeMap::new(),
            rows: Vec::new(),
        }));
        let mut div = Element::Container(Box::new(Container::new(
            ContainerType::Div,
            vec![list(vec![item(vec![
                table,
                Element::Text(Cow::Borrowed("[[div x]]tail")),
            ])])],
            AttributeMap::new(),
        )));
        wrap_wikidot_crossed_list_table_div_tail(&mut div);
        assert!(matches!(
            &div,
            Element::Container(container)
                if matches!(
                    &container.elements()[0],
                    Element::List { items, .. }
                        if matches!(
                            &items[0],
                            ListItem::Elements { elements, .. }
                                if matches!(
                                    elements.last(),
                                    Some(Element::Container(c))
                                        if c.ctype() == ContainerType::Paragraph
                                )
                        )
                )
        ));
    }

    #[test]
    fn scored_div_has_close_reuses_cached_nested_outcome() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[div_]][[div_]]x[[/div]][[/div]]";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let first = wikidot_scored_div_has_close(&parser, 0);
        let second = wikidot_scored_div_has_close(&parser, 1);
        assert_eq!(first, second);
        let source = "[[div_]]x";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!wikidot_scored_div_has_close(&parser, 0));
    }

    #[test]
    fn crossed_list_tail_helpers_cover_invalid_bodies() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "plain";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(
            consume_wikidot_crossed_scored_list_tail(&mut parser, 10, 2)
                .expect("invalid range")
                .is_none()
        );
        assert!(
            consume_wikidot_crossed_scored_list_nested_div_tail(&mut parser, 10, 2)
                .expect("invalid range")
                .is_none()
        );
        assert!(
            consume_wikidot_crossed_scored_div_unscored_list_tail(
                &mut parser,
                10,
                2,
                false
            )
            .expect("invalid range")
            .is_none()
        );

        let source = "[[ul_]]x[[/ul]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(
            consume_wikidot_crossed_scored_list_tail(&mut parser, 0, source.len())
                .expect("valid range")
                .is_none()
        );
        let source = "[[ul]]x[[/ul]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(
            consume_wikidot_crossed_scored_list_nested_div_tail(
                &mut parser,
                0,
                source.len()
            )
            .expect("valid range")
            .is_none()
        );
        assert!(
            consume_wikidot_crossed_scored_div_unscored_list_tail(
                &mut parser,
                0,
                source.len(),
                false
            )
            .expect("valid range")
            .is_none()
        );
    }

    #[test]
    fn scored_list_tail_helpers_cover_closers_and_cell_branches() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[ul_]][[li]]item[[/li]][[/ul]]\n[[/div]]";
        let closer = source.find("[[/ul]]").expect("list closer");
        let item = source.find("item").expect("item text");
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < item {
            parser.step().expect("advance to item");
        }
        assert!(
            consume_wikidot_crossed_scored_list_tail(&mut parser, 0, closer)
                .expect("tail parse")
                .is_some()
        );

        for source in [
            "[[ul]][[div]][[li]]first[[/li]]\ntail\n[[/ul]]\n[[/div]]",
            "[[ul]][[div]][[li]]first[[/li]][[li]]second[[/li]][[/ul]][[/div]]",
            "[[ol]][[div]][[li_]]first[[/li]]\n\ntail[[/ol]]\n[[/div]]",
            "[[ol]][[div]][[li]]first[[/li]]\n\n[[/ol]]\n[[/hcell]]",
            "[[ol]][[div]][[li]]first[[/li]]\n[[/ol]]\n[[/cell]]",
            "[[ol]][[div]][[li_]]x[[/li]]\n\ntail[[/ol]]\n[[/div]]",
            "[[ul]][[div]][[li]]first[[/li]][[/ul]][[/div]]",
            "[[ul]][[div]][[li]]first[[/li]]\n[[/ul]]\n[[/div]]",
        ] {
            let target = source.find("[[/li]]").expect("li closer");
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().span_start() < target {
                parser.step().expect("advance to tail");
            }
            let _ = consume_wikidot_crossed_scored_list_nested_div_tail(
                &mut parser,
                0,
                source.len(),
            );
        }
    }

    #[test]
    fn unscored_list_tail_helpers_cover_blank_para_and_raw_tokens() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[ol]][[div]][[li_]]x[[/li]]\n\n[[/ol]]\n[[/div]]",
            "[[ol]][[div]][[li]]x[[/li]]\n[[/ol]]\n[[/div]]",
            "[[ol]][[div]][[li]]x[[/li]]\n[[/ol]]\n[[/div]]",
            "[[ul]][[div]][[li_]]x[[/li]]\n[[/ul]]\n[[/div]]",
            "[[ol]][[div]][[li_]]x[[/li]]\n\ntail[[/ol]]\n[[/div]]",
            "[[ol]][[div]][[li_]]x[[/li]]\n\n[[/ol]]\n[[/div]]",
        ] {
            let target = source.find("[[/li]]").expect("li closer");
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().span_start() < target {
                parser.step().expect("advance to tail");
            }
            let _ = consume_wikidot_crossed_scored_div_unscored_list_tail(
                &mut parser,
                0,
                source.len(),
                true,
            );
        }
        let source = "\n\n[[ol]][[div]][[li_]]x[[/li]]\n[[/ol]]\ntail[[/div]]";
        let li_close = source.find("[[/li]]").expect("li closer");
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < li_close {
            parser.step().expect("advance to li closer");
        }
        let _ = consume_wikidot_crossed_scored_div_unscored_list_tail(
            &mut parser,
            0,
            source.len(),
            true,
        );
        let source = "[[ol]][[div]][[li_]]x[[/li]]\n[[/ol]]\n[[/div]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::ParagraphBreak
            && parser.current().token != Token::InputEnd
        {
            parser.step().expect("advance to break");
        }
        let _ = consume_wikidot_crossed_scored_div_unscored_list_tail(
            &mut parser,
            0,
            source.len(),
            true,
        );
    }

    #[test]
    fn flatten_breached_list_handles_leading_nested_list() {
        let nested = list(vec![item(vec![Element::Text(Cow::Borrowed("nested"))])]);
        let mut out = Vec::new();
        flatten_wikidot_scored_div_breached_list(
            list(vec![item(vec![nested])]),
            &mut out,
        );
        assert_eq!(out.len(), 1);
        assert!(matches!(out[0], Element::List { .. }));
    }

    #[test]
    fn crossed_list_tail_helpers_cover_line_end_and_comment_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\u{5b}\u{5b}ul_]]\u{5b}\u{5b}li]]item\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\nplain",
            "\u{5b}\u{5b}ul_]]\u{5b}\u{5b}li]]item\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}ul_]]\u{5b}\u{5b}li]]item\u{5b}\u{5b}/li]] \u{5b}\u{5b}span_]]]x\u{5b}\u{5b}/span]]\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/div]]",
        ] {
            let closer = source.find("\u{5b}\u{5b}/ul]]").expect("list closer");
            let item = source.find("item").expect("item text");
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().span_start() < item {
                parser.step().expect("advance to item");
            }
            let _ = consume_wikidot_crossed_scored_list_tail(&mut parser, 0, closer)
                .expect("tail parse");
        }

        for source in [
            "\u{5b}\u{5b}ul]]\u{5b}\u{5b}div]]\u{5b}\u{5b}li]]first\u{5b}\u{5b}/li]]\u{5b}\u{5b}li]]\u{5b}\u{5b}span]]x\u{5b}\u{5b}/span]]\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}ul]]\u{5b}\u{5b}div]]\u{5b}\u{5b}li]]first\u{5b}\u{5b}/li]]\u{5b}\u{5b}li]]unclosed\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}ul]]\u{5b}\u{5b}div]]\u{5b}\u{5b}li]]first\u{5b}\u{5b}/li]]\u{5b}\u{5b}li]]]x\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}ul]]\u{5b}\u{5b}div]]\u{5b}\u{5b}li]]first\u{5b}\u{5b}/li]] [!-- \u{5b}\u{5b}/ul]] --] \u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}ul]]\u{5b}\u{5b}div]]\u{5b}\u{5b}li]]first\u{5b}\u{5b}/li]]]\n\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}ul]]\u{5b}\u{5b}div]]\u{5b}\u{5b}li]]first\u{5b}\u{5b}/li]]\u{5b}\u{5b}li]]\u{5b}\u{5b}span_]]]x\u{5b}\u{5b}/span]]\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/div]]",
        ] {
            let target = source.find("\u{5b}\u{5b}/li]]").expect("li closer");
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().span_start() < target {
                parser.step().expect("advance to tail");
            }
            let _ = consume_wikidot_crossed_scored_list_nested_div_tail(
                &mut parser,
                0,
                source.len(),
            );
        }

        for source in [
            "\u{5b}\u{5b}ol]]\u{5b}\u{5b}div]]\u{5b}\u{5b}li_]]x\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ol]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}ul]]\u{5b}\u{5b}div]]\u{5b}\u{5b}li]]x\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}span]]y\u{5b}\u{5b}/span]]\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}ol]]\u{5b}\u{5b}div]]\u{5b}\u{5b}li_]]x\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ol]]\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}ul]]\u{5b}\u{5b}div]]\u{5b}\u{5b}li_]]x\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}span\n\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}ol]]\u{5b}\u{5b}div]]\u{5b}\u{5b}li_]]x\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ol]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}ol]]\u{5b}\u{5b}div]]\u{5b}\u{5b}li_]]x\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}span_]]]y\u{5b}\u{5b}/span]]\u{5b}\u{5b}/ol]]\n\u{5b}\u{5b}/div]]",
        ] {
            let target = source.find("\u{5b}\u{5b}/li]]").expect("li closer");
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().span_start() < target {
                parser.step().expect("advance to tail");
            }
            let _ = consume_wikidot_crossed_scored_div_unscored_list_tail(
                &mut parser,
                0,
                source.len(),
                true,
            );
        }

        for source in [
            "\u{5b}\u{5b}ol]]\u{5b}\u{5b}div]]\u{5b}\u{5b}li_]]x\n\n\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ol]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}ol]]\u{5b}\u{5b}div]]\u{5b}\u{5b}li_]]x\n\n\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ol]]\ntail\u{5b}\u{5b}/div]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token != Token::ParagraphBreak
                && parser.current().token != Token::InputEnd
            {
                parser.step().expect("advance to paragraph break");
            }
            let _ = consume_wikidot_crossed_scored_div_unscored_list_tail(
                &mut parser,
                0,
                source.len(),
                true,
            );
        }
    }

    #[test]
    fn crossed_list_tail_helpers_cover_no_progress_residuals() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let source = "\u{5b}\u{5b}ul_]]\u{5b}\u{5b}li]]xtail\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/div]]";
        let text_pos = source.find("xtail").expect("tail");
        let closer = source.find("\u{5b}\u{5b}/ul]]").expect("list closer");
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < text_pos {
            parser.step().expect("advance to tail");
        }
        parser.note_fused_name_residual(text_pos);
        assert!(
            consume_wikidot_crossed_scored_list_tail(&mut parser, 0, closer)
                .expect("tail parse")
                .is_none()
        );
        assert!(parser.fused_name_residual().is_none());

        let source = "\u{5b}\u{5b}ul]]\u{5b}\u{5b}div]]\u{5b}\u{5b}li]]first\u{5b}\u{5b}/li]]tail\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/div]]";
        let target = source.find("\u{5b}\u{5b}/li]]").expect("li closer");
        let tail_pos = source.find("tail").expect("tail");
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < target {
            parser.step().expect("advance to li closer");
        }
        parser.note_fused_name_residual(tail_pos);
        assert!(
            consume_wikidot_crossed_scored_list_nested_div_tail(
                &mut parser,
                0,
                source.len(),
            )
            .expect("nested tail parse")
            .is_none()
        );

        let source = "\u{5b}\u{5b}ul]]\u{5b}\u{5b}div]]\u{5b}\u{5b}li]]first\u{5b}\u{5b}/li]]\u{5b}\u{5b}li]]tail\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/div]]";
        let target = source.find("\u{5b}\u{5b}/li]]").expect("li closer");
        let tail_pos = source.find("tail").expect("tail");
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < target {
            parser.step().expect("advance to li closer");
        }
        parser.note_fused_name_residual(tail_pos);
        let _ = consume_wikidot_crossed_scored_list_nested_div_tail(
            &mut parser,
            0,
            source.len(),
        );
    }

    #[test]
    fn crossed_tail_helpers_cover_cell_siblings_and_blank_paragraphs() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let sources = [
            "[[ol]][[div]][[li]]first[[/li]][[/ol]]\n[[/div]][[/hcell]]",
            "[[ol]][[div]][[li]]first[[/li]][[/ol]]\n[[/div]][[/cell]]",
            "[[ol]][[div]][[li]]first[[/li]][[li]]second[[/li]]tail\n[[/ol]]\n[[/div]]",
            "[[ul]][[div]][[li]]first[[/li]][[li]]second[[/li]]tail\n[[/ul]]\n[[/div]]",
            "[[ul]][[div]][[li]]first[[/li]]\n[[span]]x[[/span]]\n[[/ul]]\n[[/div]]",
            "[[ul]][[div]][[li]]first[[/li]]\n[[span\n[[/ul]]\n[[/div]]",
            "[[ul]][[div]][[li]]first[[/li]]\nplain\n[[/ul]]\n[[/div]]",
        ];
        for source in sources {
            let target = source.find("[[/li]]").expect("li closer");
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().span_start() < target {
                parser.step().expect("advance to tail");
            }
            let _ = consume_wikidot_crossed_scored_list_nested_div_tail(
                &mut parser,
                0,
                source.len(),
            );
        }
        let sources = [
            "[[ol]][[div]][[li_]]x[[/li]]\n\ntail[[/ol]]\n[[/div]]",
            "[[ol]][[div]][[li_]]x[[/li]]\n[[/ol]]\n[[/div]]",
            "[[ul]][[div]][[li_]]x[[/li]]\n[[/ul]]\n[[/div]]",
            "[[ol]][[div]][[li_]]x[[/li]]\n\n[[/ol]]\n[[/div]]",
            "[[ol]][[div]][[li_]]x[[/li]]\n[[/ol]]\n[[/div]]tail",
            "[[ul]][[div]][[li_]]x[[/li]]\n[[/ul]]\n[[/div]]tail",
            "[[ol]][[div]][[li_]]x[[/li]]\n[[/ol]]\ntail[[/div]]",
            "[[ul]][[div]][[li_]]x[[/li]]\n[[/ul]]\ntail[[/div]]",
        ];
        for source in sources {
            let target = source.find("[[/li]]").expect("li closer");
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().span_start() < target {
                parser.step().expect("advance to tail");
            }
            let _ = consume_wikidot_crossed_scored_div_unscored_list_tail(
                &mut parser,
                0,
                source.len(),
                true,
            );
        }
        let source = "[[ol]][[div]][[li_]]x\n\n[[/li]]\n[[/ol]]\ntail[[/div]]";
        let closer_byte = source.find("[[/ol]]").expect("ol closer");
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::ParagraphBreak {
            parser.step().expect("advance to paragraph break");
        }
        let _ = consume_wikidot_crossed_scored_div_unscored_list_tail(
            &mut parser,
            0,
            closer_byte,
            true,
        );
    }
    #[test]
    fn unscored_list_tail_helpers_cover_crossed_div_shapes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}ol]]\u{5b}\u{5b}li_]]x\u{5b}\u{5b}/li]]\n\n\u{5b}\u{5b}/div]]\u{5b}\u{5b}/ol]]\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}ul]]\u{5b}\u{5b}li]]x\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}span]]\n\u{5b}\u{5b}/div]]\u{5b}\u{5b}/ul]]\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}ul]]\u{5b}\u{5b}li_]]x\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}span\n\u{5b}\u{5b}/div]]\u{5b}\u{5b}/ul]]\u{5b}\u{5b}/div]]",
        ] {
            let target = source.find("\u{5b}\u{5b}/li]]").expect("li closer");
            let closer_byte = source.find("\u{5b}\u{5b}/div]]").expect("div closer");
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().span_start() < target {
                parser.step().expect("advance to li closer");
            }
            assert!(
                consume_wikidot_crossed_scored_div_unscored_list_tail(
                    &mut parser,
                    0,
                    closer_byte,
                    true,
                )
                .expect("unscored tail parse")
                .is_some(),
                "{source}"
            );
        }
    }

    #[test]
    fn join_wrapped_li_blank_para_inserts_space_only_between_non_empty() {
        let mut both = vec![text!("a")];
        super::join_wrapped_li_blank_para(&mut both, vec![text!("b")]);
        assert_eq!(both, vec![text!("a"), text!(" "), text!("b")]);

        let mut empty_prefix = Vec::new();
        super::join_wrapped_li_blank_para(&mut empty_prefix, vec![text!("b")]);
        assert_eq!(empty_prefix, vec![text!("b")]);

        let mut empty_suffix = vec![text!("a")];
        super::join_wrapped_li_blank_para(&mut empty_suffix, Vec::new());
        assert_eq!(empty_suffix, vec![text!("a")]);
    }

    #[test]
    fn crossed_scored_list_nested_div_tail_returns_none_for_non_end_token() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}ul]]\u{5b}\u{5b}li]]\u{5b}\u{5b}div]]x\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]";
        let start = source.find("\u{5b}\u{5b}/li]]").expect("li closer");
        let base = crate::tokenize(source);
        let synthetic = base.with_tokens(vec![
            crate::parsing::ExtractedToken::new(
                Token::Identifier,
                "\u{5b}\u{5b}/li]]",
                start..start + 7,
            ),
            crate::parsing::ExtractedToken::new(
                Token::InputEnd,
                "",
                source.len()..source.len(),
            ),
        ]);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        let result = consume_wikidot_crossed_scored_list_nested_div_tail(
            &mut parser,
            0,
            source.len(),
        );
        assert!(matches!(result, Ok(None)));
    }
}
