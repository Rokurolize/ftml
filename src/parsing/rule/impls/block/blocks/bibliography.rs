/*
 * parsing/rule/impls/block/blocks/bibliography.rs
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
use crate::parsing::consume::wikidot_flat_close_kind_at_byte;
use crate::parsing::parse_boolean;
use crate::parsing::rule::impls::block::parser::parse_wikidot_attributes;
use crate::parsing::wikidot_block_shapes::find_ascii_case_insensitive;
use crate::tree::{
    AcceptsPartial, AttributeMap, Bibliography, Container, ContainerType,
    DefinitionListItem, Element, LinkLabel, LinkLocation, LinkType, PartialElement,
    WikidotBlockCloseKind,
};
use std::borrow::Cow;

use super::collapsible::{HideLocation, parse_hide_location};

pub const BLOCK_BIBLIOGRAPHY: BlockRule = BlockRule {
    kind: BlockKind::Bibliography,
    name: "block-bibliography",
    accepts_names: &["bibliography"],
    accepts_star: false,
    accepts_score: false,
    accepts_newlines_outside_body: true,
    parse_fn,
};

const BIBLIOGRAPHY_CLOSER: &str = "[[/bibliography]]";

fn bibliography_hide_argument<'r, 't>(
    parser: &Parser<'r, 't>,
    arguments: &mut crate::parsing::rule::impls::block::Arguments<'t>,
) -> Result<bool, ParseError> {
    if parser.settings().layout.legacy() {
        return Ok(arguments
            .get("hide")
            .map(|value| parse_boolean(value.as_ref()).unwrap_or(false))
            .unwrap_or(false));
    }
    Ok(arguments.get_bool(parser, "hide")?.unwrap_or(false))
}

fn parse_same_line_bibliography_entry_source(
    source: &str,
    body_start: usize,
) -> Option<(String, usize)> {
    let bytes = source.as_bytes();
    let line_end = bytes[body_start..]
        .iter()
        .position(|byte| *byte == b'\n')
        .map_or(bytes.len(), |offset| body_start + offset);
    let mut index = body_start;
    if bytes.get(index) != Some(&b':') {
        return None;
    }
    index += 1;
    if bytes
        .get(index)
        .is_some_and(|byte| byte.is_ascii_whitespace())
    {
        index += 1;
    }
    let label_start = index;
    while index < line_end && bytes[index].is_ascii_alphanumeric() {
        index += 1;
    }
    if index == label_start {
        return None;
    }
    let label = source[label_start..index].to_owned();
    if bytes.get(index) == Some(&b':') {
        index += 1;
    } else if bytes
        .get(index)
        .is_some_and(|byte| byte.is_ascii_whitespace())
        && bytes.get(index + 1) == Some(&b':')
    {
        index += 2;
    } else {
        return None;
    }
    while index < line_end && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    Some((label, index))
}

fn lift_same_line_bibliography_entry<'t>(
    source: &str,
    body_start: usize,
    elements: &mut Vec<Element<'t>>,
) {
    let Some((label, value_byte)) =
        parse_same_line_bibliography_entry_source(source, body_start)
    else {
        return;
    };
    let mut byte = body_start;
    let mut prefix_len = 0;
    while byte < value_byte {
        let Some(Element::Text(text)) = elements.get(prefix_len) else {
            return;
        };
        byte += text.len();
        if byte > value_byte {
            return;
        }
        prefix_len += 1;
    }
    let mut value_len = 0;
    while elements
        .get(prefix_len + value_len)
        .is_some_and(|element| !matches!(element, Element::LineBreak))
    {
        value_len += 1;
    }
    let mut drained: Vec<_> = elements.drain(..prefix_len + value_len).collect();
    let value_elements = drained.split_off(prefix_len);
    elements.insert(
        0,
        Element::DefinitionList(vec![crate::tree::DefinitionListItem {
            key_string: label.into(),
            key_elements: Vec::new(),
            value_elements,
        }]),
    );
}

fn find_bibliography_closer(source: &str, start: usize) -> Option<usize> {
    let mut offset = start;

    while let Some(rel) = source[offset..].find("[[/") {
        let candidate = offset + rel;
        offset = candidate + 1;
        let end = candidate + BIBLIOGRAPHY_CLOSER.len();

        if end <= source.len()
            && source.as_bytes()[candidate..end]
                .eq_ignore_ascii_case(BIBLIOGRAPHY_CLOSER.as_bytes())
        {
            return Some(candidate);
        }
    }

    None
}

fn wikidot_bib_item_has_underscore_continuation(body_source: &str, label: &str) -> bool {
    for line in body_source.lines() {
        let Some(trimmed) = line.strip_prefix(':') else {
            continue;
        };
        let rest = trimmed
            .strip_prefix(|ch: char| ch.is_ascii_whitespace())
            .unwrap_or(trimmed);
        let Some(after_label) = rest.strip_prefix(label) else {
            continue;
        };
        let after_label = after_label
            .strip_prefix(|ch: char| ch.is_ascii_whitespace())
            .unwrap_or(after_label);
        if !after_label.starts_with(':') {
            continue;
        }
        if line
            .strip_suffix('_')
            .is_some_and(|before| before.ends_with([' ', '\t']))
        {
            return true;
        }
    }
    false
}

fn crossing_format(
    marker: &str,
) -> Option<(ContainerType, crate::tree::InlineFormatKind)> {
    use crate::tree::InlineFormatKind as Kind;
    match marker {
        "--" => Some((ContainerType::Strikethrough, Kind::Strikethrough)),
        ",," => Some((ContainerType::Subscript, Kind::Subscript)),
        "**" => Some((ContainerType::Bold, Kind::Bold)),
        "//" => Some((ContainerType::Italics, Kind::Italics)),
        "__" => Some((ContainerType::Underline, Kind::Underline)),
        "^^" => Some((ContainerType::Superscript, Kind::Superscript)),
        _ => None,
    }
}

fn wikidot_joined_marker_literal(container: &Container<'_>) -> Option<String> {
    let (opener, closer) = match container.ctype() {
        ContainerType::Bold => ("**", "**"),
        ContainerType::Italics => ("//", "//"),
        ContainerType::Underline => ("__", "__"),
        ContainerType::Superscript => ("^^", "^^"),
        ContainerType::Subscript => (",,", ",,"),
        ContainerType::Strikethrough => ("\u{2014}", "\u{2014}"),
        _ => return None,
    };
    let [Element::LineBreak, Element::Text(content)] = container.elements() else {
        return None;
    };
    if content.is_empty() || content.contains(['\n', '\r']) {
        return None;
    }
    Some(format!("{opener} {content}{closer}"))
}

fn literalize_wikidot_joined_marker_lines(elements: &mut Vec<Element<'_>>) {
    for element in elements.iter_mut() {
        crate::parsing::inline_scope::visit_children_mut(element, &mut |children| {
            literalize_wikidot_joined_marker_lines(children);
        });
        let replacement = match element {
            Element::Container(container) => wikidot_joined_marker_literal(container),
            _ => None,
        };
        if let Some(replacement) = replacement {
            *element = Element::Text(Cow::Owned(replacement));
        }
    }
}

fn wikidot_close_shaped_text_before(elements: &[Element<'_>], index: usize) -> bool {
    let mut cursor = index;
    let mut text = String::new();
    while cursor > 0 {
        let Element::Text(part) = &elements[cursor - 1] else {
            break;
        };
        text.insert_str(0, part);
        cursor -= 1;
    }
    text.contains("[[/") && text.ends_with("]]")
}

fn repair_wikidot_close_code_spacing(elements: &mut Vec<Element<'_>>) {
    let mut index = 0;
    while index < elements.len() {
        if !matches!(elements[index], Element::Code(_))
            || !wikidot_close_shaped_text_before(elements, index)
        {
            index += 1;
            continue;
        }
        elements.insert(index, Element::Text(Cow::Borrowed(" \n")));
        index += 2;
        elements.insert(index, Element::Text(Cow::Borrowed("\n\n")));
        index += 1;
    }
}

fn pair_formats_across_code<'t>(elements: &mut Vec<Element<'t>>) {
    let mut output = Vec::with_capacity(elements.len());
    let mut index = 0;
    while index < elements.len() {
        let Some((ctype, kind)) = (match &elements[index] {
            Element::Text(value) => crossing_format(value),
            _ => None,
        }) else {
            output.push(elements[index].clone());
            index += 1;
            continue;
        };
        let marker = match &elements[index] {
            Element::Text(value) => value.clone(),
            _ => unreachable!(),
        };
        let mut cursor = index + 1;
        let mut lead = Vec::new();
        let mut tail = Vec::new();
        let mut current = Vec::new();
        let mut codes = Vec::new();
        let mut between = Vec::new();
        while cursor < elements.len() {
            match &elements[cursor] {
                Element::Code(code) => {
                    if codes.is_empty() {
                        lead = std::mem::take(&mut current);
                    } else {
                        between.push(std::mem::take(&mut current));
                    }
                    current.clear();
                    let mut code = code.clone();
                    if !code.wikidot_code_format_wrappers.contains(&kind) {
                        code.wikidot_code_format_wrappers.push(kind);
                    }
                    codes.push(Element::Code(code));
                    cursor += 1;
                }
                Element::Text(value) if *value == marker => {
                    tail = current;
                    break;
                }
                Element::Text(_) | Element::LineBreak => {
                    current.push(elements[cursor].clone());
                    cursor += 1;
                }
                _ => break,
            }
        }
        if codes.is_empty() || cursor == elements.len() {
            output.push(elements[index].clone());
            index += 1;
            continue;
        }
        let mut preceding = Vec::new();
        for element in lead {
            if !matches!(element, Element::LineBreak)
                && !matches!(&element, Element::Text(text) if text.trim().is_empty())
            {
                preceding.push(element);
            }
        }
        output.push(Element::Container(Box::new(Container::new(
            ctype,
            preceding,
            AttributeMap::new(),
        ))));
        for (position, code) in codes.into_iter().enumerate() {
            output.push(text!("\n"));
            output.push(code);
            if let Some(more) = between.get(position) {
                for element in more {
                    if !matches!(element, Element::LineBreak)
                        && !matches!(&element, Element::Text(text) if text.trim().is_empty())
                    {
                        output.push(element.clone());
                    }
                }
            }
        }
        output.push(text!("\n"));
        let mut following = Vec::new();
        for element in tail {
            if !matches!(element, Element::LineBreak)
                && !matches!(&element, Element::Text(text) if text.trim().is_empty())
            {
                following.push(element);
            }
        }
        output.push(Element::Container(Box::new(Container::new(
            ctype,
            following,
            AttributeMap::new(),
        ))));
        index = cursor + 1;
    }
    *elements = output;
}

fn parse_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Parsing bibliography block {name}, in-head {in_head}, score {flag_score}");
    assert!(!flag_star, "Bibliography doesn't allow star flag");
    assert!(!flag_score, "Bibliography doesn't allow score flag");
    assert_block_name(&BLOCK_BIBLIOGRAPHY, name);
    if parser.settings().layout.legacy() && name != "bibliography" {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy() && parser.native_blockquote_depth().is_some() {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && !parser.discarding_hidden_body()
        && parser.has_bibliography()
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let wikidot_candidate =
        parser.settings().layout.legacy() && !parser.discarding_hidden_body();
    let nested_wikidot_opener =
        wikidot_candidate && parser.in_wikidot_bibliography_body();
    let source = parser.full_text().inner();
    if wikidot_candidate
        && !nested_wikidot_opener
        && source[..opener_start].ends_with([' ', '\t', '\0'])
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let (mut arguments, _) =
        parser.get_head_map_with_body_start_wikidot(&BLOCK_BIBLIOGRAPHY, in_head)?;
    let opener_end = opener_start
        + source[opener_start..]
            .find("]]")
            .expect("parsed bibliography opener has closing brackets")
        + "]]".len();
    if wikidot_candidate
        && find_bibliography_closer(source, opener_end).is_some_and(|closer| {
            crate::parsing::rule::impls::wikidot_code_token_contains(source, closer)
        })
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if wikidot_candidate && wikidot_crossed_footnote_close(source, opener_end) {
        let title = arguments.get("title");
        let hide = bibliography_hide_argument(parser, &mut arguments)?;
        let footnote = crate::tree::FootnoteRef::new(parser.push_footnote(Vec::new()));
        let mut bibliography = Bibliography::new();
        bibliography.add_residual(Element::Footnote(footnote));
        bibliography.add_residual(text!(" "));
        bibliography.add_residual(Element::FootnoteBlock {
            title: None,
            hide: false,
            wikidot_wrappers: Box::new(Vec::new()),
            wikidot_inline_suffix: false,
            wikidot_inline_prefix: false,
            wikidot_tail_attached: false,
            wikidot_head_attached: false,
        });
        parser.set_footnote_block();
        let index = parser.push_bibliography(bibliography);
        while parser.current().token != Token::InputEnd && parser.step().is_ok() {}
        return ok!(
            Element::BibliographyBlock {
                index,
                title: title.map(Box::new),
                hide
            },
            Vec::new()
        );
    }

    if parser.settings().layout.legacy()
        && parser.in_footnote()
        && parser.wikidot_footnote_zone_blocks(opener_start)
    {
        let body_start = parser.current().span_start();
        let body = parser.get_body_elements(&BLOCK_BIBLIOGRAPHY, true)?;
        let (mut elements, errors, _) = body.into();
        if let Some(Element::Container(container)) = elements.first()
            && container.ctype() == ContainerType::Paragraph
        {
            let first = elements.remove(0);
            let Element::Container(container) = first else {
                unreachable!();
            };
            elements.splice(0..0, Vec::from(*container));
        }
        let line_start = source[..opener_start]
            .rfind('\n')
            .map_or(0, |index| index + 1);
        let quoted = source[line_start..opener_start]
            .trim_end_matches([' ', '\t'])
            .ends_with('>');
        let closer = find_bibliography_closer(source, body_start).map(|start| {
            let end = start + BIBLIOGRAPHY_CLOSER.len();
            let mut probe = parser.clone();
            while probe.current().span_start() < end && probe.step().is_ok() {}
            parser.update(&probe);
            (start, end)
        });
        if let Some((closer_start, closer_end)) = closer
            && source
                .get(opener_end..closer_start)
                .is_some_and(|body| !body.contains(['\n', '\r']))
        {
            let mut inline: Vec<Element<'_>> = Vec::with_capacity(elements.len() + 3);
            if quoted && source[..opener_start].ends_with([' ', '\t']) {
                inline.push(text!(" "));
            }
            inline.push(Element::Text(cow!(&source[opener_start..opener_end])));
            inline.append(&mut elements);
            inline.push(Element::Text(cow!(&source[closer_start..closer_end])));
            let mut coalesced: Vec<Element<'_>> = Vec::with_capacity(inline.len());
            for element in inline {
                match (coalesced.last_mut(), element) {
                    (Some(Element::Text(previous)), Element::Text(text)) => {
                        previous.to_mut().push_str(&text);
                    }
                    (_, element) => coalesced.push(element),
                }
            }
            return ok!(false; coalesced, errors);
        }
        elements.insert(0, Element::LineBreak);
        elements.insert(0, Element::Text(cow!(&source[opener_start..opener_end])));
        if quoted && source[..opener_start].ends_with([' ', '\t']) {
            elements.insert(0, text!(" "));
        }
        if let Some((closer_start, closer_end)) = closer {
            if quoted {
                elements.push(Element::Text(cow!(&source[closer_start..closer_end])));
            } else if elements.iter().all(Element::paragraph_safe)
                && source
                    .get(opener_end..closer_start)
                    .and_then(|body| body.strip_suffix('\n'))
                    .is_some_and(|before| {
                        !before.trim_end_matches([' ', '\t', '\r']).ends_with('\n')
                    })
            {
                if !matches!(elements.last(), Some(Element::LineBreak)) {
                    elements.push(Element::LineBreak);
                }
                elements.push(Element::Text(cow!(&source[closer_start..closer_end])));
            } else {
                elements.push(Element::Container(Box::new(Container::new(
                    ContainerType::Paragraph,
                    vec![Element::Text(cow!(&source[closer_start..closer_end]))],
                    AttributeMap::new(),
                ))));
            }
        }
        return ok!(false; elements, errors);
    }

    if nested_wikidot_opener {
        let opener = &source[opener_start..opener_end];
        if opener != "[[bibliography]]" {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }

        let mut elements = Vec::new();
        if source[..opener_start].ends_with('\n') {
            elements.push(text!(" "));
        }
        elements.push(Element::Text(cow!(opener)));
        let separator = &source[opener_end..parser.current().span_start()];
        if separator == "\n"
            || (!separator.is_empty()
                && separator.chars().all(|ch| matches!(ch, ' ' | '\t')))
        {
            elements.push(text!(" "));
        }
        return success_elements(elements);
    }

    let title_explicit_empty = arguments.is_explicit_empty("title");
    let title = arguments.get("title").map(|title| {
        if wikidot_candidate
            && (title_explicit_empty
                || (!title.is_empty()
                    && title
                        .bytes()
                        .all(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n')))
                || crate::parsing::rule::impls::contains_wikidot_code_token(&title))
        {
            Cow::Borrowed(crate::tree::WIKIDOT_EXPLICIT_EMPTY_LABEL_MARKER)
        } else {
            title
        }
    });
    let title_token =
        title.as_deref() == Some(crate::tree::WIKIDOT_EXPLICIT_EMPTY_LABEL_MARKER);
    let hide = bibliography_hide_argument(parser, &mut arguments)?;

    if wikidot_candidate && !parser.has_body_end_block(&BLOCK_BIBLIOGRAPHY) {
        return Err(parser.make_end_of_input_err());
    }

    let body_start = parser.current().span_start();
    if wikidot_candidate {
        parser.enter_wikidot_bibliography_body();
    }
    parser.enter_bibliography_parse_body();
    let body = parser.get_body_elements(&BLOCK_BIBLIOGRAPHY, false);
    parser.leave_bibliography_parse_body();
    if wikidot_candidate {
        parser.leave_wikidot_bibliography_body();
    }
    let body = body?;
    let body_end = parser.current().span_start();
    let footnote_tail = if !parser.discarding_hidden_body() {
        wikidot_skip_orphan_closers_after_bibliography_body(parser);
        wikidot_consume_collapsible_opened_in_body(parser, body_start);
        wikidot_consume_footnote_opened_in_body(parser, source, body_start)
    } else {
        None
    };
    let (elements, errors, _) = body.into();
    let mut elements = elements;
    if wikidot_candidate {
        literalize_wikidot_joined_marker_lines(&mut elements);
        pair_formats_across_code(&mut elements);
        repair_wikidot_close_code_spacing(&mut elements);
    }
    let crossed_residual = wikidot_candidate
        .then(|| {
            wikidot_crossed_bibliography_residual(
                source,
                body_start,
                parser.current().span_start(),
            )
        })
        .flatten();

    if wikidot_candidate && body_start == opener_end {
        lift_same_line_bibliography_entry(source, body_start, &mut elements);
    }

    let mut bibliography = Bibliography::new();
    if title_token {
        bibliography.set_wikidot_empty_title(true);
    }
    let mut in_residual = false;
    let mut seen_definition = false;
    let mut crossed_residual_inserted = false;
    let mut crossed_residual_done = false;

    for element in elements {
        match element {
            Element::DefinitionList(items) => {
                if seen_definition && crossed_residual_inserted {
                    crossed_residual_done = true;
                }
                for mut item in items {
                    if wikidot_candidate
                        && let Some(br_pos) = item
                            .value_elements
                            .iter()
                            .position(|el| matches!(el, Element::LineBreak))
                        && wikidot_bib_item_has_underscore_continuation(
                            &source[body_start..body_end.min(source.len())],
                            item.key_string.as_ref(),
                        )
                    {
                        let remainder = item.value_elements.split_off(br_pos + 1);
                        item.value_elements.pop();
                        item.value_elements.push(text!(" _"));
                        bibliography.add(item.key_string, item.value_elements);
                        for mut residual in remainder {
                            if matches!(residual, Element::LineBreak) {
                                residual = text!(" ");
                            }
                            fold_bibliography_residual_line_breaks(&mut residual);
                            bibliography.add_residual(residual);
                        }
                    } else {
                        bibliography.add(item.key_string, item.value_elements);
                    }
                }
                seen_definition = true;
                in_residual = false;
            }

            _ if crossed_residual.is_some()
                && seen_definition
                && !crossed_residual_done =>
            {
                if !crossed_residual_inserted {
                    for residual in crossed_residual.as_ref().unwrap() {
                        bibliography.add_residual(residual.clone());
                    }
                    crossed_residual_inserted = true;
                }
                in_residual = true;
            }

            _ if element.is_whitespace() && !in_residual => continue,

            mut element => {
                if wikidot_candidate && matches!(element, Element::LineBreak) {
                    element = text!(" ");
                }
                if wikidot_candidate {
                    fold_bibliography_residual_line_breaks(&mut element);
                    convert_nested_bibliography_items(&mut element, &mut bibliography);
                }
                bibliography.add_residual(element);
                in_residual = true;
            }
        }
    }

    if wikidot_candidate {
        for (label, residual) in bibliography.slice_mut() {
            if Bibliography::is_residual(label) {
                rebuild_bibliography_residual_bracket_links(residual);
            }
        }
    }

    if let Some(line) = footnote_tail {
        if !line.is_empty() {
            bibliography.add_residual(Element::Text(line));
        }
        bibliography.add_residual(text!(" "));
        bibliography.add_residual(Element::FootnoteBlock {
            title: None,
            hide: false,
            wikidot_wrappers: Box::new(Vec::new()),
            wikidot_inline_suffix: false,
            wikidot_inline_prefix: false,
            wikidot_tail_attached: false,
            wikidot_head_attached: false,
        });
        parser.set_footnote_block();
    }

    if wikidot_candidate {
        for (_, elements) in bibliography.slice_mut() {
            for element in elements.iter_mut() {
                let Element::Partial(PartialElement::WikidotBlockClose(
                    WikidotBlockCloseKind::Collapsible { head },
                )) = element
                else {
                    continue;
                };
                let head_usize = usize::try_from(*head).unwrap_or(usize::MAX);
                if head_usize >= body_start {
                    continue;
                }
                let Some(hide_text) =
                    wikidot_crossed_collapsible_bottom(source, parser, head_usize)
                else {
                    continue;
                };
                *element = Element::Partial(PartialElement::WikidotBlockClose(
                    WikidotBlockCloseKind::CollapsibleCrossedBottom {
                        head: *head,
                        hide_text: hide_text.map(Box::new),
                    },
                ));
            }
        }
    }

    if wikidot_candidate {
        let after_bib = parser.current().span_start();
        if let Some(list_body) =
            find_adjacent_preceding_scored_list_body(source, opener_start)
        {
            let mut list_seg =
                crate::parsing::inline_format::split_wikidot_inline_marker_text(
                    list_body,
                );
            let mut segments: Vec<&mut Vec<Element<'t>>> =
                Vec::with_capacity(bibliography.slice().len() + 1);
            segments.push(&mut list_seg);
            for (_, els) in bibliography.slice_mut() {
                segments.push(els);
            }
            crate::parsing::inline_format::normalize_wikidot_cross_segments(
                &mut segments,
            );
        }
        if let Some(list_body) =
            find_adjacent_following_scored_list_body(source, after_bib)
        {
            let mut list_seg =
                crate::parsing::inline_format::split_wikidot_inline_marker_text(
                    list_body,
                );
            let mut segments: Vec<&mut Vec<Element<'t>>> =
                Vec::with_capacity(bibliography.slice().len() + 1);
            for (_, els) in bibliography.slice_mut() {
                segments.push(els);
            }
            segments.push(&mut list_seg);
            crate::parsing::inline_format::normalize_wikidot_cross_segments(
                &mut segments,
            );
        }
    }

    let index = parser.push_bibliography(bibliography);
    let block = Element::BibliographyBlock {
        index,
        title: title.map(Box::new),
        hide,
    };
    let frames = if wikidot_candidate {
        wikidot_crossed_frames(parser, body_start)
    } else {
        0
    };
    if frames == 0 {
        return ok!(block, errors);
    }
    let close = WikidotBlockCloseKind::BibliographyCrossed {
        head: crate::tree::byte_index_u32(opener_start),
        frames: crate::tree::byte_index_u32(frames),
    };
    ok!(
        vec![
            block,
            Element::Partial(PartialElement::WikidotBlockClose(close))
        ],
        errors
    )
}

fn find_adjacent_following_scored_list_body(source: &str, after: usize) -> Option<&str> {
    let rest = source.get(after..)?;
    let trimmed = rest.trim_start_matches([' ', '\t', '\r', '\n']);
    let after_open = trimmed.strip_prefix("[[")?;
    let name_len = after_open
        .bytes()
        .take_while(|b| b.is_ascii_alphabetic() || *b == b'_')
        .count();
    let name = &after_open[..name_len];
    let base = name.strip_suffix('_')?;
    let close_tag = if base.eq_ignore_ascii_case("ul") {
        "[[/ul]]"
    } else if base.eq_ignore_ascii_case("ol") {
        "[[/ol]]"
    } else {
        return None;
    };
    let next_byte = after_open.as_bytes().get(name_len).copied();
    if !matches!(next_byte, Some(b']' | b' ' | b'\t')) {
        return None;
    }
    let head_end = after_open.find("]]")?;
    let body_start = head_end + 2;
    let body_rest = &after_open[body_start..];
    let close_pos = find_ascii_case_insensitive(body_rest, close_tag)?;
    let body = &body_rest[..close_pos];
    if body.contains("\n\n") {
        return None;
    }
    Some(body)
}

fn find_adjacent_preceding_scored_list_body(source: &str, before: usize) -> Option<&str> {
    let prefix = source.get(..before)?;
    let trimmed = prefix.trim_end_matches([' ', '\t', '\r', '\n']);
    let trimmed_bytes = trimmed.as_bytes();
    let kind = if trimmed_bytes.len() >= 7
        && trimmed_bytes
            .get(trimmed_bytes.len() - 7..)
            .is_some_and(|tail| tail.eq_ignore_ascii_case(b"[[/ul]]"))
    {
        "ul"
    } else if trimmed_bytes.len() >= 7
        && trimmed_bytes
            .get(trimmed_bytes.len() - 7..)
            .is_some_and(|tail| tail.eq_ignore_ascii_case(b"[[/ol]]"))
    {
        "ol"
    } else {
        return None;
    };
    let close_start = trimmed.len() - 7;
    let before_close = &trimmed[..close_start];
    let lower = before_close.to_ascii_lowercase();
    let needle = format!("[[{kind}_");
    let open_start = lower.rfind(&needle)?;
    let after_name = lower.as_bytes().get(open_start + needle.len()).copied();
    if !matches!(after_name, Some(b']' | b' ' | b'\t')) {
        return None;
    }
    let head_end_rel = before_close[open_start..].find("]]")?;
    let body_start = open_start + head_end_rel + 2;
    let body = &before_close[body_start..];
    if body.contains("\n\n") {
        return None;
    }
    Some(body)
}

/// Live Bibitem (position 22) runs on the whole body text before the later line
/// rules, so a `: label : text` line becomes a bibitem token even when a table,
/// list or collapsible later wraps the line. Such an item is rendered from its
/// nested tree position: replace the nested definition list with the bibitem
/// element live produces and number it in source order.
pub(crate) fn wikidot_split_tail_bibitems<'r, 't>(
    parser: &mut Parser<'r, 't>,
    items: Vec<DefinitionListItem<'t>>,
) -> Vec<Element<'t>> {
    items
        .into_iter()
        .map(|item| {
            let citation = parser.allocate_bibliography_split_citation();
            let mut contents = Vec::with_capacity(item.value_elements.len() + 1);
            if item.value_elements.is_empty() {
                contents.push(Element::Text(Cow::Owned(format!("{citation}."))));
            } else {
                contents.push(Element::Text(Cow::Owned(format!("{citation}. "))));
                contents.extend(item.value_elements);
            }
            let mut attributes = AttributeMap::new();
            attributes.insert("class", Cow::Borrowed("bibitem"));
            attributes.insert("id", Cow::Owned(format!("bibitem-{citation}")));
            Element::Container(Box::new(Container::new(
                ContainerType::Div,
                contents,
                attributes,
            )))
        })
        .collect()
}

fn fold_bibliography_residual_line_breaks<'t>(element: &mut Element<'t>) {
    crate::parsing::inline_scope::visit_children_mut(element, &mut |children| {
        let mut output = Vec::with_capacity(children.len());
        for mut child in children.drain(..) {
            fold_bibliography_residual_line_breaks(&mut child);
            match child {
                Element::LineBreak | Element::LineBreaks(_) => output.push(text!(" ")),
                other => output.push(other),
            }
        }
        *children = output;
    });
}

fn rebuild_bibliography_residual_bracket_links<'t>(elements: &mut Vec<Element<'t>>) {
    for element in elements.iter_mut() {
        crate::parsing::inline_scope::visit_children_mut(element, &mut |children| {
            rebuild_bibliography_residual_bracket_links(children);
        });
    }

    let mut index = 0;
    while index + 2 < elements.len() {
        let bracket_open = matches!(
            &elements[index],
            Element::Text(text) if text.as_ref() == "["
        );
        let Some(Element::Link {
            ltype: LinkType::Direct,
            link,
            label,
            ..
        }) = elements.get(index + 1)
        else {
            index += 1;
            continue;
        };
        let LinkLocation::Url(target) = link.as_ref() else {
            index += 1;
            continue;
        };
        if !matches!(label.as_ref(), LinkLabel::Url) {
            index += 1;
            continue;
        }
        if !bracket_open {
            index += 1;
            continue;
        }
        let target = target.to_string();
        let mut label = String::new();
        let mut cursor = index + 2;
        let mut close = None;
        while let Some(Element::Text(text)) = elements.get(cursor) {
            if let Some(before) = text.strip_suffix(']') {
                label.push_str(before);
                close = Some(cursor);
                break;
            }
            if text.contains(']') {
                break;
            }
            label.push_str(text);
            cursor += 1;
        }
        let Some(close) = close else {
            index += 1;
            continue;
        };
        let Some(label) = label.strip_prefix(' ').filter(|label| !label.is_empty())
        else {
            index += 1;
            continue;
        };
        let link = Element::Link {
            ltype: LinkType::Direct,
            link: Box::new(LinkLocation::Url(Cow::Owned(target))),
            label: Box::new(LinkLabel::Text(Cow::Owned(label.to_owned()))),
            target: None,
        };
        elements.splice(index..=close, [link]);
        index += 1;
    }
}

fn convert_nested_bibliography_items<'t>(
    element: &mut Element<'t>,
    bibliography: &mut Bibliography<'t>,
) {
    crate::parsing::inline_scope::visit_children_mut(element, &mut |children| {
        let mut output = Vec::with_capacity(children.len());
        for child in children.drain(..) {
            let items = match child {
                Element::DefinitionList(items) => items,
                mut other => {
                    convert_nested_bibliography_items(&mut other, bibliography);
                    output.push(other);
                    continue;
                }
            };
            for item in items {
                let citation = bibliography.add_nested(item.key_string);
                let mut contents = Vec::with_capacity(item.value_elements.len() + 1);
                if item.value_elements.is_empty() {
                    contents.push(Element::Text(Cow::Owned(format!("{citation}."))));
                } else {
                    contents.push(Element::Text(Cow::Owned(format!("{citation}. "))));
                    contents.extend(item.value_elements);
                }
                let mut attributes = AttributeMap::new();
                attributes.insert("class", Cow::Borrowed("bibitem"));
                attributes.insert("id", Cow::Owned(format!("bibitem-{citation}")));
                output.push(Element::Container(Box::new(Container::new(
                    ContainerType::Div,
                    contents,
                    attributes,
                ))));
            }
        }
        *children = output;
    });
}

fn wikidot_crossed_frames<'r, 't>(parser: &Parser<'r, 't>, body_start: usize) -> usize {
    parser
        .wikidot_block_pairs_closed_between(body_start, parser.current().span_start())
        .iter()
        .filter(|(_, pair)| pair.head_byte < body_start)
        .filter_map(|(closer, _)| wikidot_flat_close_kind_at_byte(parser, *closer))
        .map(|kind| kind.rendered_frames())
        .sum()
}

fn wikidot_crossed_collapsible_bottom<'r, 't>(
    source: &'t str,
    parser: &Parser<'r, 't>,
    head_byte: usize,
) -> Option<Option<Cow<'t, str>>> {
    let rest = source.get(head_byte..)?.strip_prefix("[[")?;
    let head_end = rest.find("]]")?;
    let head_text = &rest[..head_end];
    if head_text.contains("[!--") || head_text.contains("[[") {
        return None;
    }
    let (name, field) = head_text
        .find([' ', '\t', '\n', '\r'])
        .map(|split| head_text.split_at(split))
        .unwrap_or((head_text, ""));
    if !name.eq_ignore_ascii_case("collapsible") {
        return None;
    }
    let mut arguments = parse_wikidot_attributes(field);
    let hide_location = arguments
        .get("hideLocation")
        .map(|value| parse_hide_location(&value, parser))
        .transpose()
        .ok()?
        .unwrap_or(HideLocation::TOP);
    if !hide_location.show_bottom {
        return None;
    }
    Some(arguments.get("hide"))
}

fn wikidot_crossed_bibliography_residual<'t>(
    source: &'t str,
    body_start: usize,
    owner_end: usize,
) -> Option<Vec<Element<'t>>> {
    let body = source.get(body_start..owner_end)?;
    let close = find_ascii_case_insensitive(body, "[[/bibliography]]")?;
    let first_close_end = close + "[[/bibliography]]".len();
    let second = &body[first_close_end..];
    if !second.starts_with("[[/") {
        return None;
    }
    let second_close = second.find("]]")? + 2;
    let target = &body[close + 2..first_close_end + second_close];
    let after_second = &body[first_close_end + second_close..];
    let nested_relative = find_ascii_case_insensitive(after_second, "[[bibliography")?;
    let nested_start = first_close_end + second_close + nested_relative;
    let nested_end = nested_start + body[nested_start..].find("]]")?;
    let label = &body[nested_start..nested_end];
    if label.eq_ignore_ascii_case("[[bibliography") {
        return None;
    }

    Some(vec![
        text!("[ "),
        Element::Link {
            ltype: LinkType::Direct,
            link: Box::new(LinkLocation::Url(Cow::Borrowed(target))),
            label: Box::new(LinkLabel::Text(Cow::Borrowed(label))),
            target: None,
        },
        text!("]"),
    ])
}

fn wikidot_crossed_footnote_close(source: &str, opener_end: usize) -> bool {
    const FOOTNOTE: &str = "[[footnote]]";
    const BIBLIOGRAPHY_CLOSE: &str = "[[/bibliography]]";
    const FOOTNOTE_CLOSE: &str = "[[/footnote]]";
    let Some(rest) = source.get(opener_end..) else {
        return false;
    };
    let Some(rest) = rest.strip_prefix(FOOTNOTE) else {
        return false;
    };
    let Some(rest) = rest.strip_prefix(BIBLIOGRAPHY_CLOSE) else {
        return false;
    };
    rest.trim_start_matches([' ', '\t'])
        .starts_with(FOOTNOTE_CLOSE)
}

fn wikidot_consume_footnote_opened_in_body<'r, 't>(
    parser: &mut Parser<'r, 't>,
    source: &'t str,
    body_start: usize,
) -> Option<Cow<'t, str>> {
    if !parser.settings().layout.legacy() || parser.discarding_hidden_body() {
        return None;
    }
    let mut probe = parser.clone();
    if matches!(
        probe.current().token,
        Token::LineBreak | Token::ParagraphBreak
    ) && probe.step().is_err()
    {
        return None;
    }
    if matches!(
        probe.current().token,
        Token::Quote | Token::BulletItem | Token::NumberedItem
    ) {
        while matches!(
            probe.current().token,
            Token::Quote | Token::BulletItem | Token::NumberedItem | Token::Whitespace
        ) && probe.step().is_ok()
        {}
    }
    if probe.current().token == Token::LeftBlockEnd {
        parser.update(&probe);
    }
    if parser.current().token != Token::LeftBlockEnd {
        return None;
    }
    let closer_byte = parser.current().span_start();
    if !wikidot_footnote_opener_unclosed(source, body_start, closer_byte) {
        return None;
    }
    let mut probe = parser.clone();
    let Ok(name) = probe.get_end_block() else {
        return None;
    };
    if !name.eq_ignore_ascii_case("footnote") {
        return None;
    }
    let line = wikidot_take_plain_tail_line(&mut probe, source);
    parser.update(&probe);
    Some(line.unwrap_or(Cow::Borrowed("")))
}

fn wikidot_footnote_opener_unclosed(
    source: &str,
    body_start: usize,
    closer_byte: usize,
) -> bool {
    let Some(region) = source.get(body_start..closer_byte) else {
        return false;
    };
    let mut opens = 0usize;
    let mut closes = 0usize;
    let mut index = 0usize;
    while index < region.len() {
        let Some(rest) = region.get(index..) else {
            index += 1;
            continue;
        };
        if rest
            .get(..13)
            .is_some_and(|head| head.eq_ignore_ascii_case("[[/footnote]]"))
        {
            closes += 1;
            index += 13;
            continue;
        }
        if rest
            .get(..12)
            .is_some_and(|head| head.eq_ignore_ascii_case("[[footnote]]"))
        {
            opens += 1;
            index += 12;
            continue;
        }
        index += 1;
    }
    opens > closes
}

fn wikidot_take_plain_tail_line<'r, 't>(
    parser: &mut Parser<'r, 't>,
    source: &'t str,
) -> Option<Cow<'t, str>> {
    if parser.current().token != Token::LineBreak {
        return None;
    }
    let mut line = parser.clone();
    if line.step().is_err() {
        return None;
    }
    let start = line.current().span_start();
    if matches!(
        line.current().token,
        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
    ) {
        return None;
    }
    let mut end = start;
    loop {
        let token = line.current().token;
        if matches!(
            token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        ) {
            break;
        }
        if !wikidot_plain_tail_token(token) {
            return None;
        }
        end = line.current().span_end();
        if line.step().is_err() {
            break;
        }
    }
    let text = source.get(start..end).filter(|text| !text.is_empty())?;
    parser.update(&line);
    Some(Cow::Borrowed(text))
}

fn wikidot_plain_tail_token(token: Token) -> bool {
    matches!(
        token,
        Token::Identifier
            | Token::Other
            | Token::Whitespace
            | Token::Email
            | Token::Url
            | Token::UrlStar
    )
}

fn wikidot_consume_collapsible_opened_in_body<'r, 't>(
    parser: &mut Parser<'r, 't>,
    body_start: usize,
) {
    if !parser.settings().layout.legacy() || parser.discarding_hidden_body() {
        return;
    }
    if parser.current().token != Token::LeftBlockEnd {
        return;
    }
    let closer_byte = parser.current().span_start();
    let Some(pair) = parser.wikidot_block_pair_at_closer_byte(closer_byte) else {
        return;
    };
    if pair.kind != crate::parsing::parser::block_pairs::WikidotBlockKind::Collapsible
        || pair.head_byte < body_start
    {
        return;
    }
    let mut probe = parser.clone();
    if probe.get_end_block().is_err() {
        return;
    }
    parser.update(&probe);
    parser.set_crossed_collapsible_tail(true);
}

fn wikidot_skip_orphan_closers_after_bibliography_body<'r, 't>(
    parser: &mut Parser<'r, 't>,
) {
    if parser.discarding_hidden_body() {
        return;
    }
    if matches!(
        parser.accepts_partial(),
        AcceptsPartial::TableRow | AcceptsPartial::TableCell | AcceptsPartial::ListItem,
    ) {
        return;
    }
    loop {
        while matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::Whitespace
        ) {
            if parser.current().token == Token::Whitespace
                && parser
                    .look_ahead(0)
                    .is_some_and(|next| next.token == Token::Underscore)
            {
                return;
            }
            if parser.step().is_err() {
                break;
            }
        }
        if parser.current().token != Token::LeftBlockEnd {
            return;
        }
        let mut probe = parser.clone();
        let Ok(name) = probe.get_end_block() else {
            return;
        };
        let name = name.strip_suffix('_').unwrap_or(&name);
        if !name.eq_ignore_ascii_case("cell")
            && !name.eq_ignore_ascii_case("hcell")
            && !name.eq_ignore_ascii_case("row")
            && !name.eq_ignore_ascii_case("table")
            && !name.eq_ignore_ascii_case("li")
            && !name.eq_ignore_ascii_case("ul")
            && !name.eq_ignore_ascii_case("ol")
        {
            return;
        }
        parser.update(&probe);
    }
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::Container;

    #[test]
    fn wikidot_bibliography_closer_accepts_trailing_line_blanks() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for blanks in ["", " ", "\t", "  ", " \t"] {
            let source = format!(
                "[[bibliography]]\n: alpha : Alpha reference\n[[/bibliography]]{blanks}\n\nafter"
            );
            let tokenization = crate::tokenize(&source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(errors.is_empty(), "{blanks:?}: {errors:?}");
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert_eq!(html.matches("bibitems").count(), 1, "{blanks:?}: {html}");
            assert!(!html.contains("[[bibliography"), "{blanks:?}: {html}");
        }
    }

    #[test]
    fn wikidot_bibliography_closes_after_nested_flat_block_markers() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = concat!(
            "[[bibliography]]\n",
            ": alpha : Alpha reference\n",
            "[[table]]\n",
            "[[row]]\n",
            "[[cell]]x[[/cell]]\n",
            "[[/row]]\n",
            "[[/table]]\n",
            "[[/bibliography]]",
        );
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{errors:?}");
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(html.matches("bibitems").count(), 1, "{html}");
        assert!(!html.contains("[[/bibliography"), "{html}");
    }

    #[test]
    fn wikidot_bibliography_closes_before_table_cell_closer() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = concat!(
            "[[bibliography]]\n",
            ": a : A\n",
            "[[table]]\n",
            "[[row]]\n",
            "[[cell]]\n",
            ": b : B\n",
            "[[/bibliography]]\n",
            "[[/cell]]\n",
            "[[/row]]\n",
            "[[/table]]\n",
            "after",
        );
        let mut prepped = source.to_owned();
        crate::preprocess_for_layout(&mut prepped, Layout::Wikidot);
        let tokenization = crate::tokenize(&prepped);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{errors:?}");
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(!html.contains("[[/bibliography]]"), "{html}");
        assert!(html.contains("after"), "{html}");
    }

    #[test]
    fn bibliography_block_collects_definition_items_and_options() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(
            "[[bibliography title=\"Works\" hide=\"true\"]]\n: alpha : Alpha reference\n[[/bibliography]]",
        );
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty());
        assert!(matches!(
            &tree.elements[0],
            Element::BibliographyBlock { index, title, hide }
                if *index == 0
                    && title.as_deref().map(Cow::as_ref) == Some("Works")
                    && *hide
        ));

        let (reference_index, reference_elements) = tree
            .bibliographies
            .get_reference("alpha")
            .expect("bibliography reference should be stored");
        assert_eq!(reference_index, 1);
        assert_eq!(
            reference_elements,
            [text!("Alpha"), text!(" "), text!("reference")]
        );
    }

    #[test]
    fn bibliography_block_preserves_non_definition_body() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization =
            crate::tokenize("[[bibliography]]\nnot a definition\n[[/bibliography]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:#?}");
        let bibliography = tree.bibliographies.get_bibliography(0);
        assert_eq!(bibliography.slice().len(), 1, "{:#?}", bibliography.slice(),);
        assert!(Bibliography::is_residual(&bibliography.slice()[0].0));
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(
            html,
            "<div class=\"bibitems\"><div class=\"title\">Bibliography</div>\nnot a definition</div>",
        );
    }

    #[test]
    fn wikidot_bibliography_renders_legacy_dom_and_self_citations() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = concat!(
            "[[bibliography title=\"Works\" hide=\"true\"]]\n",
            ": alpha : ((bibcite alpha))\n",
            "[[/bibliography]]\n",
            "((bibcite alpha))",
        )
        .to_owned();
        crate::preprocess(&mut source);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(html.contains(r#"<div class="bibitems">"#), "{html}");
        assert!(html.contains(r#"<div class="title">Works</div>"#), "{html}");
        assert!(
            html.contains(r#"<div class="bibitem" id="bibitem-1">1. "#),
            "{html}",
        );
        assert_eq!(html.matches(r#"class="bibcite""#).count(), 2, "{html}");
        assert!(!html.contains("wj-bibliography"), "{html}");
        assert!(!html.contains("error-inline"), "{html}");
    }

    #[test]
    fn wikidot_unclosed_bibliography_opener_remains_literal() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[bibliography]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(
            errors.iter().any(|error| {
                error.rule() == "block-bibliography"
                    && error.kind() == ParseErrorKind::EndOfInput
            }),
            "{errors:#?}",
        );
        assert_eq!(html, "<p>[[bibliography]]</p>");
    }

    #[test]
    fn wikidot_unclosed_bibliography_after_footnote_remains_literal() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(
            "A claim[[footnote]]with a note[[/footnote]].\n\n[[bibliography]]",
        );
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(
            errors.iter().any(|error| {
                error.rule() == "block-bibliography"
                    && error.kind() == ParseErrorKind::EndOfInput
            }),
            "{errors:#?}",
        );
        assert_eq!(
            html,
            "<p>A claim<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup>.</p><p>[[bibliography]]</p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. with a note</div></div>",
        );
    }

    #[test]
    fn wikidot_footnote_opened_in_body_keeps_tail_inside() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[bibliography]]\n: a : A\n[[footnote]]\n: b : B\n[[/bibliography]]\n[[/footnote]]\nafter";
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(!html.contains("[[/footnote]]"), "{html}");
        assert_eq!(html.matches("footnotes-footer").count(), 1, "{html}");
        let tail = html.find("after").expect("after");
        let footer = html.find("footnotes-footer").expect("footer");
        let bibitems_close = html.rfind("</div>").expect("close");
        assert!(tail < footer && footer < bibitems_close, "{html}");
        assert!(!tree.needs_footnote_block);
    }

    #[test]
    fn wikidot_footnote_closed_in_body_keeps_footer_outside() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[bibliography]]\n: a : A\n[[footnote]]\n: b : B\n[[/footnote]]\n[[/bibliography]]\nafter";
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(!html.contains("[[/footnote]]"), "{html}");
        let after = html.find("<p>after</p>").expect("after");
        let bibitems_close = html.find("</div><p>after</p>").expect("bibitems");
        let footer = html.find("footnotes-footer").expect("footer");
        assert!(bibitems_close < after && after < footer, "{html}");
        assert!(tree.needs_footnote_block);
    }

    #[test]
    fn wikidot_bibliography_does_not_form_inside_footnote_body() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = concat!(
            "[[footnote]]\n",
            "[[bibliography]]\n",
            ": a : A\n",
            "[[/bibliography]]\n",
            "[[/footnote]]\n",
            "after",
        );
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{errors:#?}");
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(!html.contains("bibitems"), "{html}");
        assert!(html.contains("[[bibliography]]"), "{html}");
        assert!(html.contains("<dl>"), "{html}");
        assert!(html.contains("<p>[[/bibliography]]</p>"), "{html}");
        let _ = tree;
    }

    #[test]
    fn bibliography_closer_search_matches_a_lowercased_tail() {
        for source in [
            "body[[/bibliography]]tail",
            "body[[/BIBLIOGRAPHY]]tail",
            "body[[/Bibliography]]tail",
            "body[[/bibliography",
            "body[[/other]][[/bibliography]]",
            "body[[/bibliographyx]]",
            "no closer here",
            "",
            "[[[/bibliography]]",
            "x[[/[/BIBLIOGRAPHY]]",
            "[[/[[/bibliography]]",
            "[[[[/bibliography]]",
            "[[/x[[/bibliography]]",
            "[[/[[/[[/bibliography]]",
            "[[/[[/[[/[[/BIBLIOGRAPHY]]]]",
        ] {
            let expected = source.to_ascii_lowercase().find("[[/bibliography]]");
            assert_eq!(
                find_bibliography_closer(source, 0),
                expected,
                "closer search differs for {source:?}",
            );
        }

        for (source, start) in [
            ("body[[/bibliography]]tail", 5),
            ("[[[/bibliography]]", 1),
            ("x[[/[/BIBLIOGRAPHY]]", 2),
            ("[[/[[/bibliography]]", 3),
        ] {
            let expected = source[start..]
                .to_ascii_lowercase()
                .find("[[/bibliography]]")
                .map(|index| index + start);
            assert_eq!(
                find_bibliography_closer(source, start),
                expected,
                "closer search differs for {source:?} at {start}",
            );
        }
    }

    #[test]
    fn wikidot_anchor_spanning_bibliography_closes_with_ghost() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = concat!(
            "[[a href=\"/x\"]]\n",
            "[[bibliography]]\n",
            ": a : A\n",
            "[[/bibliography]]\n",
            "[[/a]]\n",
            "after",
        );
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{errors:#?}");
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(html.contains("<p><a href=\"/x\"></a></p>"), "{html}");
        assert!(
            html.contains("<div class=\"bibitems\"><a href=\"/x\"></a>"),
            "{html}"
        );
        assert!(html.contains("1. A</div>"), "{html}");
        assert!(!html.contains("1. <a href=\"/x\">A</a>"), "{html}");
    }

    #[test]
    fn wikidot_bibliography_entry_head_accepts_php_pcre_whitespace() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let valid_cases = [
            ":\na : A",
            ":\ra : A",
            ":\r\na : A",
            ":\x0ba : A",
            ":\x0ca : A",
            ": a\x0b: A",
            ": a\x0c: A",
            ": a :\x0bA",
            ": a :\x0cA",
            ":\na\n: A",
            ":\na\n:\nA",
            ":\na\x0b:\x0cA",
            ": a :\x0b**A**",
        ];
        for entry in valid_cases {
            let mut source = format!(
                "Cite ((bibcite a)).\n\n[[bibliography]]\n{entry}\n[[/bibliography]]"
            );
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(errors.is_empty(), "{entry:?}: {errors:#?}");
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert!(
                html.contains("class=\"bibcite\""),
                "{entry:?} should resolve bibcite: {html}"
            );
            assert!(
                html.contains("<div class=\"bibitem\" id=\"bibitem-1\">1. "),
                "{entry:?} should render bibitem: {html}"
            );
            assert!(
                !html.contains("not found"),
                "{entry:?} should not emit missing-item error: {html}"
            );
        }

        for sep in ['\x0b', '\x0c'] {
            let mut source = format!(
                "Cite ((bibcite a)).\n\n[[bibliography]]\n: a :{sep}\nA\n[[/bibliography]]"
            );
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(errors.is_empty(), "{sep:?}: {errors:#?}");
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert!(
                html.contains(
                    "<div class=\"bibitem\" id=\"bibitem-1\">1.</div>\nA</div>"
                ),
                "{sep:?} followed by newline should leave empty bibitem + residual A: {html}"
            );
        }

        let invalid_cases = [
            ":\0a : A",
            ":\u{00a0}a : A",
            ": a\0: A",
            ": a\u{00a0}: A",
            ": a :\0A",
            ": a :\u{00a0}A",
            ":\ta : A",
            ": a\t: A",
            ":\na\t: A",
            ":\x0ba\t: A",
            ":\ta\x0b: A",
            ":\ta :\x0bA",
        ];
        for entry in invalid_cases {
            let mut source = format!(
                "Cite ((bibcite a)).\n\n[[bibliography]]\n{entry}\n[[/bibliography]]"
            );
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(errors.is_empty(), "{entry:?}: {errors:#?}");
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert!(
                html.contains("Bibliography item <em>a</em> not found."),
                "{entry:?} should remain invalid: {html}"
            );
        }

        let mut outside = ":\na : A".to_owned();
        crate::preprocess_for_layout(&mut outside, settings.layout);
        let outside_tok = crate::tokenize(&outside);
        let (outside_tree, _) = crate::parse(&outside_tok, &page_info, &settings).into();
        let outside_html = HtmlRender.render(&outside_tree, &page_info, &settings).body;
        assert_eq!(outside_html, "<p>:<br />\na : A</p>");
    }

    #[test]
    fn wikidot_footnote_multiline_firstline_bibliography_keeps_inline_closer() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source =
            "[[footnote]]\n[[bibliography]]\nitemone\n[[/bibliography]]\n[[/footnote]]"
                .to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{errors:#?}");
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(
            html.contains(
                "[[bibliography]]<br />\nitemone<br />\n[[/bibliography]]</div>"
            ),
            "{html}",
        );
    }

    #[test]
    fn wikidot_bibliography_after_same_line_horizontal_ws_stays_literal() {
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };
        let tabbed =
            render("[[footnoteblock]]\t[[bibliography]]\n: k1 : Ref\n[[/bibliography]]");
        assert!(
            !tabbed.contains("class=\"bibitems\"") && tabbed.contains("[[bibliography]]"),
            "tab after [[footnoteblock]] keeps [[bibliography]] literal: {tabbed}"
        );
        let tight =
            render("[[footnoteblock]][[bibliography]]\n: k1 : Ref\n[[/bibliography]]");
        assert!(
            tight.contains("class=\"bibitems\""),
            "adjacent [[footnoteblock]][[bibliography]] still parses: {tight}"
        );
    }

    #[test]
    fn wikidot_bibliography_closer_preserves_following_underscore_break() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut text = "[[bibliography]]\n: k1 : x\n[[/bibliography]]\n _\na".to_owned();
        crate::preprocess_for_layout(&mut text, settings.layout);
        let tokenization = crate::tokenize(&text);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = crate::render::Render::render(
            &crate::render::html::HtmlRender,
            &tree,
            &page_info,
            &settings,
        )
        .body;
        assert!(
            html.ends_with("</div><p><br />\na</p>"),
            "underscore break after [[/bibliography]] should not lose its leading space: {html}"
        );
    }
    #[test]
    fn bibliography_same_line_entry_and_underscore_helpers_cover_rejections() {
        assert_eq!(
            parse_same_line_bibliography_entry_source(": alpha: text", 0),
            Some(("alpha".to_owned(), 9)),
        );
        assert_eq!(
            parse_same_line_bibliography_entry_source(": alpha : text", 0),
            Some(("alpha".to_owned(), 10)),
        );
        assert_eq!(
            parse_same_line_bibliography_entry_source(":  alpha: text", 0),
            None,
        );
        assert_eq!(
            parse_same_line_bibliography_entry_source(": : text", 0),
            None
        );
        assert_eq!(
            parse_same_line_bibliography_entry_source(": alpha text", 0),
            None,
        );
        assert_eq!(parse_same_line_bibliography_entry_source("x", 0), None);

        let mut elements = Vec::new();
        lift_same_line_bibliography_entry(": alpha: value", 0, &mut elements);
        assert!(elements.is_empty());

        let mut elements = vec![text!(": alpha: value long")];
        lift_same_line_bibliography_entry(": alpha: value", 0, &mut elements);
        assert_eq!(elements, vec![text!(": alpha: value long")]);

        let mut elements = vec![text!(": alpha: "), text!("value")];
        lift_same_line_bibliography_entry(": alpha: value", 0, &mut elements);
        assert!(matches!(
            elements.as_slice(),
            [Element::DefinitionList(items)]
                if items.len() == 1 && items[0].value_elements == vec![text!("value")]
        ));

        assert!(!wikidot_bib_item_has_underscore_continuation(
            ": alpha text\n",
            "alpha"
        ));
        assert!(wikidot_bib_item_has_underscore_continuation(
            ": alpha : text _\n",
            "alpha"
        ));
    }

    #[test]
    fn bibliography_format_and_marker_helpers_cover_edge_shapes() {
        use crate::tree::{CodeBlock, InlineFormatKind};

        let joined = Container::new(
            ContainerType::Bold,
            vec![Element::LineBreak, text!("")],
            AttributeMap::new(),
        );
        assert_eq!(wikidot_joined_marker_literal(&joined), None);
        let joined = Container::new(
            ContainerType::Bold,
            vec![Element::LineBreak, text!("x\ny")],
            AttributeMap::new(),
        );
        assert_eq!(wikidot_joined_marker_literal(&joined), None);
        let joined = Container::new(
            ContainerType::Div,
            vec![Element::LineBreak, text!("x")],
            AttributeMap::new(),
        );
        assert_eq!(wikidot_joined_marker_literal(&joined), None);
        let joined = Container::new(
            ContainerType::Bold,
            vec![Element::LineBreak, text!("x")],
            AttributeMap::new(),
        );
        assert_eq!(
            wikidot_joined_marker_literal(&joined),
            Some("** x**".to_owned())
        );

        let mut first = CodeBlock::default();
        first
            .wikidot_code_format_wrappers
            .push(InlineFormatKind::Bold);
        let second = CodeBlock::default();
        let mut elements = vec![
            text!("**"),
            Element::Code(Box::new(first)),
            text!("\n"),
            text!(" "),
            text!("mid"),
            Element::Code(Box::new(second)),
            text!("**"),
        ];
        pair_formats_across_code(&mut elements);
        assert!(elements.iter().any(|element| matches!(
            element,
            Element::Text(text) if text.as_ref() == "mid"
        )));
        assert_eq!(
            elements
                .iter()
                .filter(|element| matches!(element, Element::Code(_)))
                .count(),
            2,
        );

        let mut residual = vec![text!("!"), text!("x")];
        rebuild_bibliography_residual_bracket_links(&mut residual);
        assert_eq!(residual, vec![text!("!"), text!("x")]);
    }

    #[test]
    fn bibliography_bracket_link_and_nested_item_helpers_cover_empty_values() {
        let link = Element::Link {
            ltype: LinkType::Direct,
            link: Box::new(LinkLocation::Url(cow!("https://example.com"))),
            label: Box::new(LinkLabel::Url),
            target: None,
        };
        let mut elements = vec![text!("["), link, text!("label]x")];
        rebuild_bibliography_residual_bracket_links(&mut elements);
        assert_eq!(elements.len(), 3);

        let mut item = DefinitionListItem {
            key_string: cow!("k"),
            key_elements: Vec::new(),
            value_elements: Vec::new(),
        };
        let mut element = Element::Container(Box::new(Container::new(
            ContainerType::Div,
            vec![Element::DefinitionList(vec![item.clone()])],
            AttributeMap::new(),
        )));
        let mut bibliography = Bibliography::new();
        convert_nested_bibliography_items(&mut element, &mut bibliography);
        item.value_elements.push(text!("value"));
        let mut element = Element::Container(Box::new(Container::new(
            ContainerType::Div,
            vec![Element::DefinitionList(vec![item])],
            AttributeMap::new(),
        )));
        convert_nested_bibliography_items(&mut element, &mut bibliography);
        assert_eq!(bibliography.slice().len(), 2);
    }

    #[test]
    fn bibliography_split_items_and_list_body_helpers_cover_edges() {
        use crate::parsing::Parser;

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("x");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let split = wikidot_split_tail_bibitems(
            &mut parser,
            vec![DefinitionListItem {
                key_string: cow!("empty"),
                key_elements: Vec::new(),
                value_elements: Vec::new(),
            }],
        );
        assert_eq!(split.len(), 1);

        assert_eq!(
            find_adjacent_following_scored_list_body("[[ul_!]]body[[/ul]]", 0),
            None,
        );
        assert_eq!(
            find_adjacent_following_scored_list_body("[[ul_]]a\n\nb[[/ul]]", 0),
            None,
        );
        assert_eq!(
            find_adjacent_following_scored_list_body("[[ul_]]body[[/ul]]", 0),
            Some("body"),
        );
        assert_eq!(
            find_adjacent_preceding_scored_list_body("[[ul_!]]body[[/ul]]", 24),
            None,
        );
        assert_eq!(
            find_adjacent_preceding_scored_list_body("[[ul_]]body[[/ul]]", 18),
            Some("body"),
        );
    }

    #[test]
    fn bibliography_footnote_and_collapsible_helpers_cover_short_sources() {
        use crate::parsing::Parser;
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("x");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!wikidot_crossed_footnote_close("x", 100));
        assert!(!wikidot_footnote_opener_unclosed("abc", 10, 20));
        assert_eq!(
            wikidot_crossed_collapsible_bottom("[[div]]", &parser, 0),
            None,
        );
        let non_legacy =
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tokenization = crate::tokenize("x");
        let parser = Parser::new(&tokenization, &page_info, &non_legacy);
        assert_eq!(
            wikidot_crossed_collapsible_bottom(
                "[[collapsible hideLocation=\"invalid\"]]",
                &parser,
                0,
            ),
            None,
        );
        assert_eq!(
            wikidot_crossed_collapsible_bottom(
                "[[collapsible hideLocation=\"bottom\"]]",
                &parser,
                0,
            ),
            Some(None),
        );

        let legacy = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("\n[[div]]");
        let mut parser = Parser::new(&tokenization, &page_info, &legacy);
        while parser.current().token != Token::LineBreak {
            parser.step().expect("line break token");
        }
        assert_eq!(wikidot_take_plain_tail_line(&mut parser, "\n[[div]]"), None);

        let tokenization = crate::tokenize("\nplain line");
        let mut parser = Parser::new(&tokenization, &page_info, &legacy);
        while parser.current().token != Token::LineBreak {
            parser.step().expect("line break token");
        }
        assert_eq!(
            wikidot_take_plain_tail_line(&mut parser, "\nplain line").as_deref(),
            Some("plain line"),
        );
    }

    #[test]
    fn wikidot_bibliography_footnote_and_continuation_parse_branches() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[footnote]]\n> [[bibliography]]text[[/bibliography]][[/footnote]]",
            "[[footnote]]\n> [[bibliography]]\ntext\n[[/bibliography]][[/footnote]]",
            "[[footnote]]\n[[bibliography]]\ntext\n[[/bibliography]][[/footnote]]",
            "[[footnote]]\n[[bibliography]]\ntext[[/bibliography]][[/footnote]]",
            "[[bibliography]]\n: alpha : first _\nsecond\n[[/bibliography]]",
            "[[bibliography]]\n: alpha : first _\n: beta : other\n[[/bibliography]]",
        ] {
            let mut prepped = source.to_owned();
            crate::preprocess_for_layout(&mut prepped, Layout::Wikidot);
            let tokenization = crate::tokenize(&prepped);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            let _ = (html, errors);
        }
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::{ExtractedToken, Parser, Token};
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn token(kind: Token, slice: &str, span: std::ops::Range<usize>) -> ExtractedToken {
        ExtractedToken::new(kind, slice, span)
    }

    #[test]
    fn bibliography_same_line_and_footnote_quoted_shapes() {
        assert_eq!(
            parse_same_line_bibliography_entry_source(":label:value", 0),
            Some(("label".to_owned(), 7))
        );
        assert_eq!(
            find_adjacent_preceding_scored_list_body("[[ul_x]][[/ul]]", 15),
            None
        );
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[footnote]]\n> [[bibliography]]text[[/bibliography]][[/footnote]]",
            "[[footnote]]\n> [[bibliography]]\ntext\n[[/bibliography]][[/footnote]]",
            "[[footnote]]\n[[bibliography]]\ntext\n[[/bibliography]][[/footnote]]",
            "[[footnote]]\n[[bibliography]]\ntext[[/bibliography]][[/footnote]]",
            "[[bibliography]]\n: alpha : first _\nsecond\n[[/bibliography]]",
            "[[bibliography]]\n: alpha : first _\nsecond _\n[[/bibliography]]",
            "[[bibliography]][[bibliography]]\n: a : A\n[[/bibliography]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let _ = HtmlRender.render(&tree, &page_info, &settings);
        }
    }

    #[test]
    fn bibliography_tail_and_orphan_helper_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\n";
        let tokenization = crate::tokenize(source).with_tokens(vec![token(
            Token::LineBreak,
            "\n",
            0..1,
        )]);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(
            wikidot_consume_footnote_opened_in_body(&mut parser, source, 0).is_none()
        );
        assert!(wikidot_take_plain_tail_line(&mut parser, source).is_none());

        let source = "\nx";
        let tokenization = crate::tokenize(source).with_tokens(vec![
            token(Token::LineBreak, "\n", 0..1),
            token(Token::Other, "x", 1..2),
        ]);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        assert_eq!(
            wikidot_take_plain_tail_line(&mut parser, source).as_deref(),
            Some("x")
        );

        let source = "\n";
        let tokenization = crate::tokenize(source).with_tokens(vec![token(
            Token::LineBreak,
            "\n",
            0..1,
        )]);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        wikidot_skip_orphan_closers_after_bibliography_body(&mut parser);

        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.set_discarding_hidden_body(true);
        wikidot_skip_orphan_closers_after_bibliography_body(&mut parser);
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_batch5_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::Parser;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn bibliography_quoted_footnote_zone_inline_and_multiline_shapes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\u{5b}\u{5b}footnote]]\n> \u{5b}\u{5b}bibliography]]text\u{5b}\u{5b}/bibliography]]\n\u{5b}\u{5b}/footnote]]",
            "\u{5b}\u{5b}footnote]]\n> \u{5b}\u{5b}bibliography]]\ntext\n\u{5b}\u{5b}/bibliography]]\n\u{5b}\u{5b}/footnote]]",
            "\u{5b}\u{5b}footnote]]\n> \u{5b}\u{5b}bibliography]]\ntext\n\u{5b}\u{5b}/footnote]]",
        ] {
            let mut prepped = source.to_owned();
            crate::preprocess_for_layout(&mut prepped, Layout::Wikidot);
            for input in [source.to_owned(), prepped] {
                let tokenization = crate::tokenize(&input);
                let (tree, _errors) =
                    crate::parse(&tokenization, &page_info, &settings).into();
                let _ = HtmlRender.render(&tree, &page_info, &settings);
            }
        }
    }

    #[test]
    fn bibliography_quoted_footnote_zone_forced_state_paths() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "> \u{5b}\u{5b}bibliography]]text\u{5b}\u{5b}/bibliography]]",
            "> \u{5b}\u{5b}bibliography]]\ntext\n\u{5b}\u{5b}/bibliography]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().span_start() < 16 {
                parser.step().unwrap();
            }
            parser.set_footnote_flag(true);
            parser.set_wikidot_footnote_zone_until(Some(source.len()));
            parser.enter_wikidot_bibliography_body();
            assert!(parse_fn(&mut parser, "bibliography", 2, false, false, true).is_ok());
        }
        let source = "> \u{5b}\u{5b}bibliography]]\ntext";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 16 {
            parser.step().unwrap();
        }
        parser.set_footnote_flag(true);
        parser.set_wikidot_footnote_zone_until(Some(source.len()));
        parser.enter_wikidot_bibliography_body();
        let _ = parse_fn(&mut parser, "bibliography", 2, false, false, true);
        let source = "x\u{5b}\u{5b}bibliography]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 15 {
            parser.step().unwrap();
        }
        parser.enter_wikidot_bibliography_body();
        assert!(parse_fn(&mut parser, "bibliography", 1, false, false, true).is_ok());
    }

    #[test]
    fn bibliography_nested_opener_after_non_newline() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\u{5b}\u{5b}bibliography]]x\u{5b}\u{5b}bibliography]]\n\u{5b}\u{5b}/bibliography]]",
            "\u{5b}\u{5b}bibliography]]\n: a : A \u{5b}\u{5b}bibliography]]\n\u{5b}\u{5b}/bibliography]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let _ = HtmlRender.render(&tree, &page_info, &settings);
        }
    }

    #[test]
    fn bibliography_collapsible_closer_malformed_returns_early() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}collapsible]]\n: a : A\n\u{5b}\u{5b}/collapsible]]]";
        let closer_start = source.rfind("\u{5b}\u{5b}/").unwrap();
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd
            || parser.current().span_start() != closer_start
        {
            assert_ne!(parser.current().token, Token::InputEnd);
            parser.step().unwrap();
        }
        assert!(matches!(
            parser.wikidot_block_pair_at_closer_byte(closer_start),
            Some(pair)
                if pair.kind
                    == crate::parsing::parser::block_pairs::WikidotBlockKind::Collapsible
        ));
        wikidot_consume_collapsible_opened_in_body(&mut parser, 0);
        assert_eq!(parser.current().token, Token::LeftBlockEnd);
    }

    #[test]
    fn bibliography_footnote_zone_underscore_closer_hits_none_branch() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}footnote]]\n\u{5b}\u{5b}bibliography]]\nx\n\u{5b}\u{5b}/bib[!--c--]liography]]\n\u{5b}\u{5b}/footnote]]";
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let _ = HtmlRender.render(&tree, &page_info, &settings);
    }
}
