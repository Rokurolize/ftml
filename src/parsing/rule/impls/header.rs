/*
 * parsing/rule/impls/header.rs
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

use super::block::blocks::parse_collapsible_head;
use super::prelude::*;
use crate::parsing::ParseSuccess;
use crate::parsing::parser::block_pairs::WikidotBlockKind;
use crate::tree::{
    ColorElement, Container, Heading, HeadingReopen, PartialElement,
    WIKIDOT_HEADING_BARRIER_MARKER, WIKIDOT_HEADING_EMPTIED_MARKER,
    WIKIDOT_HEADING_REOPEN_MARKER,
};
use std::borrow::Cow;
use std::convert::TryInto;
use std::mem;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum WikidotHeadingContent {
    Empty,
    FootnoteFirst,
    WrappedFootnoteFirst,
    Other,
}

pub const RULE_HEADER: Rule = Rule {
    name: "header",
    position: LineRequirement::StartOfLine,
    try_consume_fn,
};

fn step_expected<'r, 't>(
    parser: &mut Parser<'r, 't>,
    token: Token,
) -> Result<&'r ExtractedToken, ParseError> {
    let current = parser.current();
    if current.token != token {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    parser.step()?;
    Ok(current)
}

fn heading_from_token(parser: &Parser<'_, '_>, token: &ExtractedToken) -> Heading {
    parser
        .token_slice(token)
        .try_into()
        .expect("Received invalid heading length token slice")
}

fn wikidot_control_before_unlabeled_footnote(source: &str, start: usize) -> bool {
    let line_start = source[..start.min(source.len())]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let line_end = source[line_start..]
        .find('\n')
        .map_or(source.len(), |index| line_start + index);
    let line = &source[line_start..line_end];
    let lowered = line.to_ascii_lowercase();
    let Some(opener) = lowered.find("[[footnote]]") else {
        return false;
    };
    let prefix = line[..opener]
        .trim_start_matches('+')
        .trim_start_matches([' ', '\t']);
    let mut saw_control = false;
    for character in prefix.chars() {
        if matches!(
            character,
            '\u{0000}' | '\u{0001}' | '\u{0008}' | '\u{001f}' | '\u{0085}'
        ) {
            saw_control = true;
        } else if !character.is_whitespace() {
            return false;
        }
    }
    saw_control
}

fn wikidot_crossed_heading_close_on_line(parser: &Parser<'_, '_>) -> bool {
    let source = parser.full_text().inner();
    let start = parser.current().span_start().min(source.len());
    let end = source[start..]
        .find('\n')
        .map_or(source.len(), |offset| start + offset);
    source[start..end].contains(crate::preproc::WIKIDOT_CROSSED_HEADING_CLOSE_SENTINEL)
}

#[inline(never)]
fn wikidot_heading_ends_with_spaced_empty_inline(
    source: &str,
    content_start: usize,
) -> bool {
    let Some(rest) = source.get(content_start..) else {
        return false;
    };
    let line_end = rest.find(['\r', '\n']).unwrap_or(rest.len());
    let mut slice = &rest[..line_end];

    // Strip trailing horizontal whitespace and Wikidot comments `[!-- ... --]`.
    loop {
        let trimmed = slice.trim_end_matches([' ', '\t']);
        if trimmed.len() != slice.len() {
            slice = trimmed;
            continue;
        }
        if let Some(before_close) = slice.strip_suffix("--]")
            && let Some(open_idx) = before_close.rfind("[!--")
        {
            slice = &slice[..open_idx];
            continue;
        }
        break;
    }

    // Strip one or more trailing empty inline directives:
    // `[[span...]][[/span]]`, `[[a...]][[/a]]`, `[[size...]][[/size]]`.
    let mut stripped_any = false;
    while let Some(before_close) = slice.strip_suffix("]]") {
        let Some(close_open) = before_close.rfind("[[/") else {
            break;
        };
        let close_name = &before_close[close_open + 3..];
        let valid_name = close_name.eq_ignore_ascii_case("span")
            || close_name.eq_ignore_ascii_case("a")
            || close_name.eq_ignore_ascii_case("size");
        if !valid_name {
            break;
        }
        let before_closer = &slice[..close_open];
        let Some(before_open_end) = before_closer.strip_suffix("]]") else {
            break;
        };
        let Some(open_start) = before_open_end.rfind("[[") else {
            break;
        };
        let head = &before_open_end[open_start + 2..];
        if head.contains(']') || head.contains('[') {
            break;
        }
        let name_end = head
            .find(|ch: char| !(ch.is_ascii_alphabetic() || ch == '_'))
            .unwrap_or(head.len());
        let raw_open_name = &head[..name_end];
        let base_open_name = raw_open_name.strip_suffix('_').unwrap_or(raw_open_name);
        if !base_open_name.eq_ignore_ascii_case(close_name) {
            break;
        }
        let after_name = &head[name_end..];
        if !after_name.is_empty() && !after_name.starts_with([' ', '\t']) {
            break;
        }
        slice = &slice[..open_start];
        stripped_any = true;
    }

    if !stripped_any {
        return false;
    }
    let before_ws = slice.trim_end_matches([' ', '\t']);
    before_ws.len() < slice.len() && !before_ws.is_empty()
}

fn wikidot_heading_line_is_whitespace_only(source: &str, start: usize) -> bool {
    let start = start.min(source.len());
    let end = source[start..]
        .find('\n')
        .map_or(source.len(), |offset| start + offset);
    source[start..end]
        .bytes()
        .all(|byte| matches!(byte, b' ' | b'\t' | b'\r'))
}

pub(super) fn consume_header_once<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Trying to create header container");

    let heading_token = step_expected(parser, Token::Heading)?;
    let heading = heading_from_token(parser, heading_token);

    step_expected(parser, Token::Whitespace)?;
    while parser.current().token == Token::DiscardedControl {
        parser.step()?;
    }
    let content_start = parser.current().span_start();

    let close = [
        ParseCondition::current(Token::InputEnd),
        ParseCondition::current(Token::LineBreak),
        ParseCondition::current(Token::ParagraphBreak),
    ];
    let ctype = ContainerType::Header(heading);
    let restore_line = if parser.settings().layout.legacy() {
        let previous = (
            parser.in_wikidot_single_line_content(),
            parser.in_wikidot_heading_line(),
        );
        parser.set_in_wikidot_single_line_content(true);
        parser.set_in_wikidot_heading_line(true);
        Some(previous)
    } else {
        None
    };
    let crossed_close_on_line = parser.settings().layout.legacy()
        && wikidot_crossed_heading_close_on_line(parser);
    let collected = if parser.settings().layout.legacy()
        && parser.in_native_blockquote_line()
        && parser.current().token == Token::Other
        && parser.current_slice() == "`"
        && crate::parsing::rule::impls::backtick_starts_rawold(parser)
    {
        let output = crate::parsing::rule::impls::RULE_RAWOLD.try_consume(parser)?;
        let (item, errors, _) = output.into();
        let body = match item {
            Elements::Single(element) => vec![element],
            Elements::Multiple(elements) => elements,
            Elements::None => Vec::new(),
        };
        let heading = Elements::Single(Element::Container(Box::new(Container::new(
            ctype,
            body,
            AttributeMap::new(),
        ))));
        Ok(ParseSuccess::new((heading, None), errors, false))
    } else {
        collect_wikidot_heading_with_barriers(parser, ctype, heading, &close)
    };
    if let Some((single_line, heading_line)) = restore_line {
        parser.set_in_wikidot_single_line_content(single_line);
        parser.set_in_wikidot_heading_line(heading_line);
    }
    let ((elements, toc_elements), mut all_errors, _) = collected?.into();
    let mut elements = elements;

    let (content, ends_before_next_line_content) = match &elements {
        Elements::Single(Element::Container(container)) => (
            wikidot_heading_content(container.elements()),
            parser.settings().layout.legacy()
                && container.elements().last().is_some_and(is_explicit_list),
        ),
        _ => unreachable!("header collection always returns one container"),
    };

    let control_owned_footnote = parser.settings().layout.legacy()
        && wikidot_control_before_unlabeled_footnote(
            parser.full_text().inner(),
            content_start,
        );
    if parser.settings().layout.legacy()
        && content == WikidotHeadingContent::FootnoteFirst
    {
        if !control_owned_footnote {
            return ok!(
                wikidot_literal_heading(parser.token_slice(heading_token), elements),
                all_errors,
            );
        }
        let Elements::Single(Element::Container(container)) = &mut elements else {
            unreachable!();
        };
        retain_non_whitespace_elements(container.elements_mut());
    }

    if parser.settings().layout.legacy()
        && content == WikidotHeadingContent::Empty
        && !ends_before_next_line_content
        && parser.current().token == Token::LeftBlock
        && parser.look_ahead(0).is_some_and(|token| {
            parser.token_slice(token).eq_ignore_ascii_case("footnote")
        })
    {
        let mut candidate = parser.clone_with_rule(RULE_HEADER);
        if let Ok(footnote) = super::RULE_BLOCK.try_consume(&mut candidate)
            && let Elements::Single(Element::Footnote(index)) = footnote.item
        {
            if control_owned_footnote
                && let Elements::Single(Element::Container(container)) = &mut elements
            {
                retain_non_whitespace_elements(container.elements_mut());
                container.elements_mut().push(Element::Footnote(index));
                all_errors.extend(footnote.errors);
                parser.update(&candidate);
            } else {
                let mut literal =
                    wikidot_literal_heading(parser.token_slice(heading_token), elements);
                literal.push(Element::Footnote(index));
                all_errors.extend(footnote.errors);
                parser.update(&candidate);
                return ok!(literal, all_errors);
            }
        }
    }

    if parser.settings().layout.legacy()
        && content == WikidotHeadingContent::Empty
        && toc_elements.is_none()
        && !crossed_close_on_line
        && wikidot_heading_line_is_whitespace_only(
            parser.full_text().inner(),
            content_start,
        )
    {
        if heading.has_toc && parser.settings().register_headings_in_toc {
            parser.push_table_of_contents_entry(heading.level, &[]);
            let empty_heading = Element::Container(Box::new(Container::new(
                ctype,
                Vec::new(),
                AttributeMap::new(),
            )));
            return ok!(false; Elements::Single(empty_heading), all_errors);
        }
        let heading_line_start = parser.source_line_start_at(heading_token.span_start());
        if parser.wikidot_break_join_head(heading_line_start) {
            let empty_heading = Element::Container(Box::new(Container::new(
                ctype,
                Vec::new(),
                AttributeMap::new(),
            )));
            return ok!(false; Elements::Single(empty_heading), all_errors);
        }
        parser.mark_wikidot_empty_list_marker_boundary();
        parser.mark_wikidot_empty_heading_boundary();
        return ok!(true; Elements::None, all_errors);
    }

    if parser.settings().layout.legacy()
        && let Elements::Single(Element::Container(container)) = &mut elements
        && !container.elements().is_empty()
        && wikidot_heading_ends_with_spaced_empty_inline(
            parser.full_text().inner(),
            content_start,
        )
    {
        let already_trailing_space = match container.elements().last() {
            Some(Element::Text(text)) => text.ends_with([' ', '\t']),
            Some(Element::Partial(
                crate::tree::PartialElement::WikidotEmptyInlineOwner
                | crate::tree::PartialElement::WikidotEmptyRawSpan,
            )) => true,
            _ => false,
        };
        if !already_trailing_space {
            container
                .elements_mut()
                .push(Element::Text(Cow::Borrowed(" ")));
            container.elements_mut().push(Element::Partial(
                crate::tree::PartialElement::WikidotEmptyInlineOwner,
            ));
        }
    }

    if heading.has_toc && parser.settings().register_headings_in_toc {
        match &toc_elements {
            Some(toc) => parser.push_table_of_contents_entry(heading.level, toc),
            None => {
                let Elements::Single(Element::Container(container)) = &elements else {
                    unreachable!();
                };
                let entry_elements = container.elements();
                if parser.settings().layout.legacy()
                    && let Some(pos) = entry_elements
                        .iter()
                        .position(|el| matches!(el, Element::FootnoteBlock { .. }))
                {
                    let mut prefix = entry_elements[..pos].to_vec();
                    if let Some(Element::Text(text)) = prefix.last_mut() {
                        let trimmed = text.trim_end_matches([' ', '\t']);
                        if trimmed.is_empty() {
                            prefix.pop();
                        } else if trimmed.len() != text.len() {
                            *text = Cow::Owned(trimmed.to_owned());
                        }
                    }
                    parser.push_table_of_contents_entry(heading.level, &prefix);
                } else {
                    parser.push_table_of_contents_entry(heading.level, entry_elements);
                }
            }
        }
    }

    if parser.settings().layout.legacy()
        && content == WikidotHeadingContent::Other
        && !ends_before_next_line_content
        && parser.current().token == Token::LeftBlock
        && parser.look_ahead(0).is_some_and(|token| {
            parser.token_slice(token).eq_ignore_ascii_case("footnote")
        })
    {
        let mut candidate = parser.clone_with_rule(RULE_HEADER);
        if let Ok(footnote) = super::RULE_BLOCK.try_consume(&mut candidate)
            && let Elements::Single(Element::Footnote(index)) = footnote.item
            && let Elements::Single(Element::Container(container)) = &mut elements
        {
            container.elements_mut().push(Element::Footnote(index));
            all_errors.extend(footnote.errors);
            parser.update(&candidate);
        }
    }

    if parser.settings().layout.legacy() {
        elements = hoist_heading_explicit_lists(elements);
        let toc_id = (heading.has_toc && parser.settings().register_headings_in_toc)
            .then(|| Cow::Owned(format!("toc{}", parser.table_of_contents_len() - 1)));
        elements = split_wikidot_heading_error_blocks(elements, heading, &toc_id);
        elements = split_wikidot_heading_aligned_images(elements, heading, toc_id);
    }
    if crossed_close_on_line
        && toc_elements.is_none()
        && let Elements::Single(Element::Container(container)) = &mut elements
        && container.elements().is_empty()
    {
        container
            .attributes_mut()
            .insert(WIKIDOT_HEADING_EMPTIED_MARKER, cow!(""));
    }

    ok!(false; elements, all_errors)
}

type CollectedHeading<'t> = (Elements<'t>, Option<Vec<Element<'t>>>);

fn collect_wikidot_heading_with_barriers<'r, 't>(
    parser: &mut Parser<'r, 't>,
    ctype: ContainerType,
    heading: Heading,
    close: &[ParseCondition],
) -> ParseResult<'r, 't, CollectedHeading<'t>> {
    let replacement_merge = {
        let rest = &parser.full_text().inner()[parser.current().span_start()..];
        let line_end = rest.find('\n').unwrap_or(rest.len());
        rest[..line_end].contains('\u{0001}')
    };
    if parser.settings().layout.legacy()
        && !parser.discarding_hidden_body()
        && replacement_merge
    {
        return collect_wikidot_replacement_merged_heading(parser, ctype, close);
    }
    if parser.settings().layout.legacy() && !parser.discarding_hidden_body() {
        let from = parser.current().span_start();
        let collapsible_head = parser.wikidot_heading_collapsible_head(from);
        let closers = if collapsible_head.is_some() {
            Vec::new()
        } else {
            parser.wikidot_heading_flat_closers(from)
        };
        if collapsible_head.is_some() || !closers.is_empty() {
            return collect_split_wikidot_heading(
                parser,
                ctype,
                heading,
                close,
                collapsible_head,
                &closers,
            );
        }
        let list_closers = parser.wikidot_heading_list_closers(from);
        if !list_closers.is_empty() {
            let collected =
                collect_deleting_list_closers(parser, heading, close, &list_closers)?;
            let ((elements, errors), _, _) = collected.into();
            let content = Elements::Single(Element::Container(Box::new(Container::new(
                ctype,
                elements,
                AttributeMap::new(),
            ))));
            return Ok(crate::parsing::ParseSuccess::new(
                (content, None),
                errors,
                false,
            ));
        }
    }

    let start = parser.current().span_start();
    if parser.settings().layout.legacy()
        && let Some(line_end) = parser.full_text().inner()[start..].find('\n')
    {
        let next_line = start + line_end + 1;
        let mut conditions = close.to_vec();
        conditions.push(ParseCondition::AtSourceByte(next_line));
        let line = collect_consume_before(parser, RULE_HEADER, &conditions, &[], None)?;
        let ((mut elements, _), mut errors, mut paragraph_safe) = line.into();
        if parser.current().span_start() < next_line
            || !elements.last().is_some_and(is_explicit_list)
        {
            let rest = collect_container(parser, RULE_HEADER, ctype, close, &[], None)?;
            let (rest, rest_errors, rest_safe) = rest.into();
            let Elements::Single(Element::Container(rest)) = rest else {
                unreachable!("header collection always returns one container");
            };
            elements.extend(Vec::<Element>::from(*rest));
            errors.extend(rest_errors);
            paragraph_safe &= rest_safe;
        }
        let heading = Element::Container(Box::new(Container::new(
            ctype,
            elements,
            AttributeMap::new(),
        )));
        return Ok(ParseSuccess::new(
            (heading.into(), None),
            errors,
            paragraph_safe,
        ));
    }

    let collected = collect_container(parser, RULE_HEADER, ctype, close, &[], None)?;
    let (elements, errors, paragraph_safe) = collected.into();
    Ok(ParseSuccess::new((elements, None), errors, paragraph_safe))
}

fn collect_wikidot_replacement_merged_heading<'r, 't>(
    parser: &mut Parser<'r, 't>,
    ctype: ContainerType,
    close: &[ParseCondition],
) -> ParseResult<'r, 't, CollectedHeading<'t>> {
    let first = collect_container(parser, RULE_HEADER, ctype, close, &[], None)?;
    let (first_elements, mut errors, paragraph_safe) = first.into();
    let Elements::Single(Element::Container(container)) = first_elements else {
        unreachable!("header collection always returns one container");
    };
    let mut elements = Vec::<Element>::from(*container);
    let second = collect_container(parser, RULE_HEADER, ctype, close, &[], None)?;
    let (second_elements, second_errors, _) = second.into();
    errors.extend(second_errors);
    let Elements::Single(Element::Container(container)) = second_elements else {
        unreachable!();
    };
    elements.extend(Vec::<Element>::from(*container));
    elements.push(Element::LineBreak);
    elements.push(Element::LineBreak);
    let content = Elements::Single(Element::Container(Box::new(Container::new(
        ctype,
        elements,
        AttributeMap::new(),
    ))));
    Ok(ParseSuccess::new((content, None), errors, paragraph_safe))
}

/// Collect heading text across `[[/li]]` stops on the heading line: the
/// closer is deleted mid-text and the heading continues (j1/j2/j6/x1 live
/// probes: `h[[/li]]` renders as `h`, a same-line ` y` joins the heading,
/// following item lines stay bare). No barrier marker, no split.
fn collect_deleting_list_closers<'r, 't>(
    parser: &mut Parser<'r, 't>,
    heading: Heading,
    close: &[ParseCondition],
    closers: &[(usize, bool)],
) -> ParseResult<'r, 't, (Vec<Element<'t>>, Vec<crate::parsing::ParseError>)> {
    let mut elements: Vec<Element<'t>> = Vec::new();
    let mut errors = Vec::new();
    let mut paragraph_safe = true;
    for &(byte, is_ol_or_ul) in closers {
        let mut conditions: Vec<ParseCondition> = close.to_vec();
        conditions.push(ParseCondition::AtSourceByte(byte));
        let collected =
            collect_consume_before(parser, RULE_HEADER, &conditions, &[], None)?;
        let ((chunk, _last), mut step_errors, chunk_safe) = collected.into();
        errors.append(&mut step_errors);
        paragraph_safe &= chunk_safe;
        elements.extend(chunk);
        if is_ol_or_ul {
            let _ = heading;
            return Ok(crate::parsing::ParseSuccess::new(
                (elements, errors),
                Vec::new(),
                paragraph_safe,
            ));
        }
        let start = parser.current().span_start();
        if start >= byte {
            // Delete the closer (zero-width in the heading like it is in
            // live: h1 `h[[/li]] y` renders `h y`) and keep collecting.
            let mut probe = parser.clone();
            if probe.get_end_block().is_ok() {
                parser.update(&probe);
                parser.set_wikidot_consumed_li_close(byte);
            }
        }
    }
    let collected = collect_consume_before(parser, RULE_HEADER, close, &[], None)?;
    let ((chunk, _last), mut step_errors, chunk_safe) = collected.into();
    errors.append(&mut step_errors);
    elements.extend(chunk);
    paragraph_safe &= chunk_safe;
    if !matches!(
        parser.current().token,
        Token::InputEnd | Token::BulletItem | Token::NumberedItem
    ) {
        parser.step()?;
    }
    let _ = heading;
    crate::delayed::trim_trailing_ascii_space(&mut elements);
    Ok(crate::parsing::ParseSuccess::new(
        (elements, errors),
        Vec::new(),
        paragraph_safe,
    ))
}

fn retain_non_whitespace_elements(elements: &mut Vec<Element<'_>>) {
    elements.retain(|element| {
        !matches!(
            element,
            Element::Text(text) | Element::Raw(text)
                if text.chars().all(char::is_whitespace)
        )
    });
}

fn apply_collapsible_heading_toc<'t>(
    toc: &mut Vec<Element<'t>>,
    source: &'t str,
    head: usize,
    label_empty: bool,
    label_had_trailing_space: bool,
    same_line_closer: Option<usize>,
    collapsible_toc: Option<Vec<Element<'t>>>,
) {
    if let Some(collapsible_toc) = collapsible_toc {
        if label_empty && same_line_closer.is_some() {
            toc.clear();
        }
        if label_had_trailing_space {
            toc.push(Element::Text(Cow::Borrowed(" ")));
        }
        toc.extend(collapsible_toc);
    } else if label_empty && let Some(closer) = same_line_closer {
        toc.clear();
        toc.push(Element::Text(Cow::Borrowed(&source[head..closer])));
    }
}

fn collect_collapsible_toc<'r, 't>(
    parser: &Parser<'r, 't>,
    closer: Option<usize>,
) -> Option<Vec<Element<'t>>> {
    let mut scan = parser.clone();
    scan.step().ok()?;
    if scan.current().token != Token::Identifier
        || !scan
            .token_slice(scan.current())
            .eq_ignore_ascii_case("collapsible")
    {
        return None;
    }
    scan.step().ok()?;
    let (head, _) = parse_collapsible_head(&mut scan, "collapsible", true).ok()?;
    let mut conditions = vec![
        ParseCondition::current(Token::LineBreak),
        ParseCondition::current(Token::ParagraphBreak),
        ParseCondition::current(Token::InputEnd),
    ];
    if let Some(closer) = closer {
        conditions.push(ParseCondition::AtSourceByte(closer));
    }
    let collected =
        collect_consume_before(&mut scan, RULE_HEADER, &conditions, &[], None).ok()?;
    let ((body, _last), _, _) = collected.into();

    let mut elements = Vec::new();
    for (text, show) in [(head.show_text(), true), (head.hide_text(), false)] {
        let label = crate::tree::normalize_wikidot_collapsible_label(
            crate::tree::wikidot_collapsible_label_text(text, show),
        )
        .replace('\u{00a0}', crate::tree::WIKIDOT_TOC_COLLAPSIBLE_NBSP_MARKER);
        if !label.is_empty() {
            elements.push(Element::Text(Cow::Owned(label)));
        }
    }
    elements.extend(body);
    Some(elements)
}

fn collect_split_wikidot_heading<'r, 't>(
    parser: &mut Parser<'r, 't>,
    ctype: ContainerType,
    heading: Heading,
    close: &[ParseCondition],
    collapsible_head: Option<usize>,
    closers: &[(usize, usize, WikidotBlockKind)],
) -> ParseResult<'r, 't, CollectedHeading<'t>> {
    let source = parser.full_text().inner();
    let mut stops: Vec<usize> = closers.iter().map(|(byte, ..)| *byte).collect();
    if let Some(head) = collapsible_head {
        stops.push(head);
    }

    let mut label: Vec<Element<'t>> = Vec::new();
    let mut tail: Vec<Element<'t>> = Vec::new();
    let mut toc: Vec<Element<'t>> = Vec::new();
    let mut errors = Vec::new();
    let mut label_done = false;

    for (index, &byte) in stops.iter().enumerate() {
        let mut conditions: Vec<ParseCondition> = close.to_vec();
        conditions.push(ParseCondition::AtSourceByte(byte));
        parser.set_wikidot_heading_barrier(Some(byte));
        let collected =
            collect_consume_before(parser, RULE_HEADER, &conditions, &[], None);
        parser.set_wikidot_heading_barrier(None);
        let success = collected?;
        let ((mut elements, _last), mut step_errors, _) = success.into();
        errors.append(&mut step_errors);

        if label_done {
            toc.extend(elements.iter().cloned());
            tail.append(&mut elements);
        } else {
            toc.extend(elements.iter().cloned());
            label = elements;
            label_done = true;
        }

        if Some(byte) == collapsible_head {
            break;
        }
        if parser.current().span_start() < byte {
            break;
        }

        let kind = closers[index].2;
        let start = parser.current().span_start();
        let mut probe = parser.clone();
        if probe.get_end_block().is_err() {
            break;
        }
        parser.update(&probe);
        let end = parser.current().span_start();
        let raw: Cow<'t, str> = Cow::Borrowed(&source[start..end]);
        toc.push(Element::Text(raw));
        if kind == WikidotBlockKind::Collapsible
            && parser.current().token == Token::Whitespace
            && parser.current_slice() == " "
        {
            parser.step()?;
        }
    }

    if collapsible_head.is_none() {
        let success = collect_consume_before(parser, RULE_HEADER, close, &[], None)?;
        let ((mut elements, _last), mut step_errors, _) = success.into();
        errors.append(&mut step_errors);
        toc.extend(elements.iter().cloned());
        tail.append(&mut elements);
        if !matches!(
            parser.current().token,
            Token::InputEnd | Token::BulletItem | Token::NumberedItem
        ) {
            parser.step()?;
        }
    }

    if let Some(head) = collapsible_head {
        crate::delayed::trim_trailing_ascii_space(&mut label);
        let label_empty = label.iter().all(
            |element| matches!(element, Element::Text(text) if text.trim().is_empty()),
        );
        let label_had_trailing_space = !label_empty
            && source[..head]
                .bytes()
                .last()
                .is_some_and(|byte| matches!(byte, b' ' | b'\t'));
        let same_line_closer = parser.wikidot_heading_pair_same_line_closer(head);
        apply_collapsible_heading_toc(
            &mut toc,
            source,
            head,
            label_empty,
            label_had_trailing_space,
            same_line_closer,
            collect_collapsible_toc(parser, same_line_closer),
        );
        let id = (heading.has_toc && parser.settings().register_headings_in_toc)
            .then(|| Cow::Owned(format!("toc{}", parser.table_of_contents_len())));
        parser.set_wikidot_heading_reopen(Some((
            head,
            HeadingReopen {
                level: heading.level,
                id,
                label_empty,
                label_had_trailing_space,
            },
        )));
    }

    if collapsible_head.is_none()
        && label.is_empty()
        && tail.is_empty()
        && !closers.is_empty()
        && closers.iter().all(|(closer_byte, _, kind)| {
            *kind == WikidotBlockKind::Collapsible
                || parser
                    .wikidot_block_pair_at_closer_byte(*closer_byte)
                    .is_some_and(|pair| {
                        parser.wikidot_byte_on_list_item_line(pair.head_byte)
                    })
        })
    {
        let mut attributes = AttributeMap::new();
        attributes.insert(crate::tree::WIKIDOT_HEADING_EMPTIED_MARKER, cow!(""));
        let element =
            Element::Container(Box::new(Container::new(ctype, label, attributes)));
        let mut success =
            ParseSuccess::new((Elements::Single(element), Some(toc)), errors, false);
        success.split_close_leftover = None;
        return Ok(success);
    }

    let mut content: Vec<Element<'t>> = Vec::with_capacity(tail.len() + 1);
    content.push(Element::Container(Box::new(Container::new(
        ContainerType::HeadingLabel,
        label,
        AttributeMap::new(),
    ))));
    content.extend(tail);

    let mut attributes = AttributeMap::new();
    attributes.insert(WIKIDOT_HEADING_BARRIER_MARKER, cow!(""));
    let element =
        Element::Container(Box::new(Container::new(ctype, content, attributes)));
    let mut success =
        ParseSuccess::new((Elements::Single(element), Some(toc)), errors, false);
    success.split_close_leftover = None;
    Ok(success)
}

/// Live hoists an explicit list out of a heading line: the heading keeps only
/// the content before the list, and the list (with whatever followed it on the
/// line) renders after the heading shell.
fn hoist_heading_explicit_lists<'t>(elements: Elements<'t>) -> Elements<'t> {
    match elements {
        Elements::Single(Element::Container(mut container)) => {
            let list_at = container.elements().iter().position(is_explicit_list);
            let Some(list_at) = list_at else {
                return Element::Container(container).into();
            };
            let mut hoisted = container.elements_mut().split_off(list_at);
            if let Some(Element::Text(text)) = hoisted.get_mut(1) {
                *text = Cow::Owned(text.trim_start_matches([' ', '\t']).to_owned());
            }
            trim_heading_prefix_space(&mut container);
            if container.elements().is_empty() {
                container
                    .attributes_mut()
                    .insert(WIKIDOT_HEADING_EMPTIED_MARKER, cow!(""));
            }
            let mut output = Vec::with_capacity(hoisted.len() + 1);
            output.push(Element::Container(container));
            output.extend(hoisted);
            Elements::Multiple(output)
        }
        other => other,
    }
}

fn is_explicit_list(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::List {
            wikidot_explicit_block: true,
            ..
        }
    )
}

fn is_wikidot_error_block(element: &Element<'_>) -> bool {
    let Element::Container(container) = element else {
        return false;
    };
    let attributes = container.attributes().get();
    attributes.contains_key(crate::tree::WIKIDOT_BUTTON_ERROR_MARKER)
        || (container.ctype() == ContainerType::Div
            && attributes
                .get("class")
                .is_some_and(|class| class == "error-block"))
}

fn heading_error_block_index(heading: &Element<'_>) -> Option<usize> {
    let Element::Container(container) = heading else {
        return None;
    };
    let elements = container.elements();
    let index = elements.iter().position(is_wikidot_error_block)?;
    let embedded = elements[..index]
        .iter()
        .any(|element| matches!(element, Element::Iframe { .. }));
    (!embedded).then_some(index)
}

fn container_mut<'a, 't>(element: &'a mut Element<'t>) -> Option<&'a mut Container<'t>> {
    match element {
        Element::Container(container) => Some(container),
        _ => None,
    }
}

fn split_wikidot_heading_error_blocks<'t>(
    elements: Elements<'t>,
    heading: Heading,
    toc_id: &Option<Cow<'t, str>>,
) -> Elements<'t> {
    let first = elements
        .as_ref()
        .first()
        .and_then(heading_error_block_index);
    let Some(first) = first else {
        return elements;
    };
    let mut siblings: Vec<_> = elements.into_iter().collect();
    let mut blocks = siblings
        .first_mut()
        .and_then(container_mut)
        .map(|container| {
            let blocks = container.elements_mut().split_off(first);
            trim_heading_prefix_space(container);
            let label = mem::take(container.elements_mut());
            container
                .elements_mut()
                .push(Element::Container(Box::new(Container::new(
                    ContainerType::HeadingLabel,
                    label,
                    AttributeMap::new(),
                ))));
            container
                .attributes_mut()
                .insert(WIKIDOT_HEADING_BARRIER_MARKER, cow!(""));
            blocks
        })
        .unwrap_or_default();

    let mut nested: Option<Element<'t>> = None;
    while let Some(index) = blocks.iter().rposition(is_wikidot_error_block) {
        let mut tail = blocks.split_off(index);
        let mut label = tail
            .first_mut()
            .and_then(container_mut)
            .map(|error| mem::take(error.elements_mut()))
            .unwrap_or_default();
        label.extend(tail.drain(1..));
        crate::delayed::trim_trailing_ascii_space(&mut label);
        let mut attributes = AttributeMap::new();
        attributes.insert(WIKIDOT_HEADING_REOPEN_MARKER, cow!(""));
        if let Some(id) = toc_id {
            attributes.insert("id", id.clone());
        }
        let mut body = vec![Element::Container(Box::new(Container::new(
            ContainerType::Header(Heading {
                level: heading.level,
                has_toc: false,
            }),
            label,
            attributes,
        )))];
        body.extend(nested.take());
        let mut attributes = AttributeMap::new();
        attributes.insert("class", cow!("error-block"));
        nested = Some(Element::Container(Box::new(Container::new(
            ContainerType::Div,
            body,
            attributes,
        ))));
    }
    siblings.splice(1..1, nested);
    Elements::Multiple(siblings)
}

fn build_reopened_heading_image_div<'t>(
    image: Element<'t>,
    heading: Heading,
    toc_id: &Option<Cow<'t, str>>,
) -> Element<'t> {
    let Element::Image(mut img) = image else {
        return image;
    };
    let Some(align) = img.alignment.take() else {
        return Element::Image(img);
    };
    let mut reopen_attrs = AttributeMap::new();
    reopen_attrs.insert(WIKIDOT_HEADING_REOPEN_MARKER, cow!(""));
    if let Some(id) = toc_id {
        reopen_attrs.insert("id", id.clone());
    }
    let unaligned = Element::Image(img);
    let reopened = Element::Container(Box::new(Container::new(
        ContainerType::Header(Heading {
            level: heading.level,
            has_toc: false,
        }),
        vec![unaligned],
        reopen_attrs,
    )));
    let mut div_attrs = AttributeMap::new();
    div_attrs.insert("class", align.wikidot_image_container_class());
    Element::Container(Box::new(Container::new(
        ContainerType::Div,
        vec![reopened],
        div_attrs,
    )))
}

fn trim_heading_tail_run(run: &mut Vec<Element<'_>>) {
    let mut index = 0;
    while index < run.len()
        && matches!(
            run[index],
            Element::Partial(
                PartialElement::InlineSpanClose(_) | PartialElement::InlineSizeClose(_)
            )
        )
    {
        index += 1;
    }
    while index < run.len() {
        if let Element::Text(text) = &mut run[index] {
            let trimmed = text.trim_start_matches([' ', '\t']);
            if trimmed.len() == text.len() {
                break;
            }
            if trimmed.is_empty() {
                run.remove(index);
            } else {
                *text = Cow::Owned(trimmed.to_owned());
                break;
            }
        } else {
            break;
        }
    }
    while let Some(Element::Text(text)) = run.last_mut() {
        let trimmed = text.trim_end_matches([' ', '\t']);
        if trimmed.len() == text.len() {
            break;
        }
        if trimmed.is_empty() {
            run.pop();
        } else {
            *text = Cow::Owned(trimmed.to_owned());
            break;
        }
    }
}

fn flush_heading_aligned_image_tail<'t>(
    run: &mut Vec<Element<'t>>,
    output: &mut Vec<Element<'t>>,
) {
    trim_heading_tail_run(run);
    if !run.is_empty() {
        output.push(Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            mem::take(run),
            AttributeMap::new(),
        ))));
    }
}

fn split_wikidot_heading_aligned_images<'t>(
    elements: Elements<'t>,
    heading: Heading,
    toc_id: Option<Cow<'t, str>>,
) -> Elements<'t> {
    let Elements::Single(Element::Container(mut container)) = elements else {
        return elements;
    };
    let Some(first_image) = container.elements().iter().position(|element| {
        matches!(
            element,
            Element::Image(image) if image.alignment.is_some()
        )
    }) else {
        return Element::Container(container).into();
    };
    let rest = container.elements_mut().split_off(first_image);
    trim_heading_prefix_space(&mut container);
    let label = mem::take(container.elements_mut());
    let mut header_attrs = container.attributes().clone();
    header_attrs.insert(WIKIDOT_HEADING_BARRIER_MARKER, cow!(""));
    let header = Element::Container(Box::new(Container::new(
        ContainerType::Header(heading),
        vec![Element::Container(Box::new(Container::new(
            ContainerType::HeadingLabel,
            label,
            AttributeMap::new(),
        )))],
        header_attrs,
    )));

    let mut output = vec![header];
    let mut iter = rest.into_iter().peekable();
    let first_div = build_reopened_heading_image_div(
        iter.next().expect("checked aligned image at first_image"),
        heading,
        &toc_id,
    );
    output.push(first_div);

    let mut tail_run: Vec<Element<'t>> = Vec::new();
    let mut in_reopen_chain = true;
    while let Some(element) = iter.next() {
        let is_aligned = matches!(
            &element,
            Element::Image(image) if image.alignment.is_some()
        );
        if in_reopen_chain {
            if matches!(&element, Element::Text(text) if text.bytes().all(|b| matches!(b, b' ' | b'\t')))
            {
                if iter.peek().is_some_and(|next| {
                    matches!(
                        next,
                        Element::Image(image) if image.alignment.is_some()
                    )
                }) {
                    continue;
                }
            } else if is_aligned {
                let nested_div =
                    build_reopened_heading_image_div(element, heading, &toc_id);
                let mut target = output.last_mut().expect("first div pushed");
                while let Element::Container(div) = target {
                    if matches!(
                        div.elements().last(),
                        Some(Element::Container(child)) if child.ctype() == ContainerType::Div
                    ) {
                        target = div.elements_mut().last_mut().expect("checked last");
                    } else {
                        div.elements_mut().push(nested_div);
                        break;
                    }
                }
                continue;
            }
            in_reopen_chain = false;
        }
        if is_aligned {
            flush_heading_aligned_image_tail(&mut tail_run, &mut output);
            output.push(element);
        } else {
            tail_run.push(element);
        }
    }
    flush_heading_aligned_image_tail(&mut tail_run, &mut output);
    Elements::Multiple(output)
}

fn trim_heading_prefix_space(container: &mut crate::tree::Container<'_>) {
    let Some(Element::Text(text)) = container.elements_mut().last_mut() else {
        return;
    };
    let trimmed = text.trim_end_matches([' ', '\t']);
    if trimmed.is_empty() {
        container.elements_mut().pop();
    } else if trimmed.len() != text.len() {
        *text = Cow::Owned(trimmed.to_owned());
    }
}

fn wikidot_literal_heading<'t>(
    marker: &'t str,
    elements: Elements<'t>,
) -> Vec<Element<'t>> {
    let Elements::Single(Element::Container(container)) = elements else {
        unreachable!("header collection always returns one container");
    };
    let mut literal = Vec::with_capacity(container.elements().len() + 1);
    literal.push(text!(marker));
    literal.extend(Vec::from(*container));
    literal
}

fn wikidot_heading_content(elements: &[Element<'_>]) -> WikidotHeadingContent {
    wikidot_heading_content_inner(elements, 0)
}

fn wikidot_heading_content_inner(
    elements: &[Element<'_>],
    mut wrapper_depth: usize,
) -> WikidotHeadingContent {
    for element in elements {
        let content = match element {
            Element::Text(text) | Element::Raw(text)
                if text.chars().all(char::is_whitespace) =>
            {
                WikidotHeadingContent::Empty
            }
            Element::Container(container) => {
                let depth = wrapper_depth
                    + usize::from(super::footnote_first::closed_inline_wrapper(
                        container.ctype(),
                    ));
                wikidot_heading_content_inner(container.elements(), depth)
            }
            Element::Anchor { elements, .. } => {
                wikidot_heading_content_inner(elements, wrapper_depth)
            }
            Element::Color(color) => {
                let ColorElement { elements, .. } = color.as_ref();
                wikidot_heading_content_inner(elements, wrapper_depth)
            }
            Element::Footnote(_) => {
                if wrapper_depth > 0 {
                    WikidotHeadingContent::WrappedFootnoteFirst
                } else {
                    WikidotHeadingContent::FootnoteFirst
                }
            }
            Element::LineBreak => WikidotHeadingContent::Empty,
            Element::Partial(partial)
                if super::footnote_first::closed_inline_wrapper_open(partial) =>
            {
                wrapper_depth += 1;
                WikidotHeadingContent::Empty
            }
            Element::Partial(partial)
                if super::footnote_first::closed_inline_wrapper_close(partial) =>
            {
                wrapper_depth = wrapper_depth.saturating_sub(1);
                WikidotHeadingContent::Empty
            }
            Element::Partial(partial) if partial.is_inline_format_control() => {
                WikidotHeadingContent::Empty
            }
            _ => WikidotHeadingContent::Other,
        };
        if content != WikidotHeadingContent::Empty {
            return content;
        }
    }
    WikidotHeadingContent::Empty
}

fn indented_after_quote_marker(parser: &Parser<'_, '_>) -> bool {
    let source = parser.full_text().inner();
    let start = parser.current().span_start();
    let line_start = source[..start].rfind('\n').map_or(0, |offset| offset + 1);
    let prefix = &source[line_start..start];
    let Some(marker) = prefix.rfind('>') else {
        return false;
    };
    if !prefix[..marker]
        .chars()
        .all(|c| matches!(c, '>' | ' ' | '\t'))
    {
        return false;
    }
    let tail = &prefix[marker + 1..];
    tail.len() >= 2 && tail.chars().all(|c| matches!(c, ' ' | '\t'))
}

fn try_consume_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    if parser.wikidot_footnote_zone_blocks(parser.current().span_start()) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.settings().layout.legacy()
        && parser.in_native_blockquote_line()
        && indented_after_quote_marker(parser)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let success = consume_header_once(parser)?;
    if success.paragraph_safe {
        return Ok(success);
    }
    let (elements, mut all_errors, _) = success.into();
    let mut all_elements: Vec<_> = elements.into_iter().collect();

    if parser.native_blockquote_depth().is_some() {
        return ok!(false; all_elements, all_errors);
    }

    while parser.start_of_line() {
        let parser_state = parser.get_mutable_state();
        let mut sub_parser = parser.clone_with_rule(RULE_HEADER);

        let success = match consume_header_once(&mut sub_parser) {
            Ok(success) => success,
            Err(_) => {
                parser.reset_mutable_state(parser_state);
                return ok!(false; all_elements, all_errors);
            }
        };

        if success.paragraph_safe {
            parser.reset_mutable_state(parser_state);
            return ok!(false; all_elements, all_errors);
        }

        parser.update(&sub_parser);

        let (elements, mut errors, _) = success.into();
        all_elements.extend(elements);
        all_errors.append(&mut errors);
    }
    ok!(false; all_elements, all_errors)
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{ContainerType, HeadingLevel};

    #[test]
    fn header_rule_collects_adjacent_headings_and_toc_flags() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("+ One\n++* Two\nplain");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(tree.table_of_contents.len(), 1);
        assert_eq!(tree.elements.len(), 3);

        let first =
            crate::test::element_container(&tree.elements[0]).expect("first heading");
        assert_eq!(
            first.ctype(),
            ContainerType::Header(Heading {
                level: HeadingLevel::One,
                has_toc: true,
            }),
        );

        let second =
            crate::test::element_container(&tree.elements[1]).expect("second heading");
        assert_eq!(
            second.ctype(),
            ContainerType::Header(Heading {
                level: HeadingLevel::Two,
                has_toc: false,
            }),
        );
    }

    #[test]
    fn empty_no_toc_heading_matches_post_tidy_output() {
        use crate::render::{Render, html::HtmlRender};

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in ["+* ", "+* [!-- comment --]", "+* \\"] {
            let mut source = source.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();

            assert!(errors.is_empty(), "{source:?}: {errors:?}");
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert_eq!(html, "", "{source:?}");
        }
    }

    #[test]
    fn tidy_visible_no_toc_heading_content_survives() {
        use crate::render::{Render, html::HtmlRender};

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for (source, expected) in [
            ("+* \u{a0}", "<h1><span>&nbsp;</span></h1>"),
            ("+* \u{2003}", "<h1><span>\u{2003}</span></h1>"),
            (
                "+* \u{2003}\u{2003}",
                "<h1><span>\u{2003}\u{2003}</span></h1>",
            ),
            (
                "+* [[span id=\"anchored\"]][[/span]]",
                "<h1><span><span id=\"u-anchored\"></span></span></h1>",
            ),
        ] {
            let mut source = source.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();

            assert!(errors.is_empty(), "{source:?}: {errors:?}");
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert_eq!(html, expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_heading_absorbs_footnote_from_next_line() {
        use crate::render::{Render, html::HtmlRender};

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization =
            crate::tokenize("+ Secret heading\n[[footnote]]secret[[/footnote]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(
            html.contains("Secret heading<sup class=\"footnoteref\""),
            "{html}",
        );
        assert!(!html.contains("</h1><p><sup"), "{html}");
    }

    #[test]
    fn wikidot_heading_error_block_split_needs_a_heading_container() {
        let heading = Heading {
            level: HeadingLevel::One,
            has_toc: false,
        };
        let split = split_wikidot_heading_error_blocks(text!("a").into(), heading, &None);
        assert_eq!(split.as_ref(), [text!("a")]);
        assert!(container_mut(&mut text!("a")).is_none());
    }

    #[test]
    fn wikidot_heading_splits_aligned_images_into_reopened_heading_containers() {
        use crate::render::{Render, html::HtmlRender};

        let render = |source: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut source = source.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(errors.is_empty(), "{source:?}: {errors:?}");
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        assert_eq!(
            render("+ [[=image a.jpg]]"),
            "<h1 id=\"toc0\"></h1><div class=\"image-container aligncenter\"><h1 id=\"toc0\"><img src=\"/local--files/some-page/a.jpg\" alt=\"a.jpg\" class=\"image\"></h1></div>",
        );
        assert_eq!(
            render("+* [[=image a.jpg]]"),
            "<div class=\"image-container aligncenter\"><h1><img src=\"/local--files/some-page/a.jpg\" alt=\"a.jpg\" class=\"image\"></h1></div>",
        );
        assert_eq!(
            render("+ hello [[=image a.jpg]] world"),
            "<h1 id=\"toc0\"><span>hello</span></h1><div class=\"image-container aligncenter\"><h1 id=\"toc0\"><img src=\"/local--files/some-page/a.jpg\" alt=\"a.jpg\" class=\"image\"></h1></div><p><span>world</span></p>",
        );
        assert_eq!(
            render("+ [[image a.jpg]]"),
            "<h1 id=\"toc0\"><span><img src=\"/local--files/some-page/a.jpg\" alt=\"a.jpg\" class=\"image\"></span></h1>",
        );
    }

    #[test]
    fn wikidot_empty_headings_preserve_surrounding_paragraph_wrappers() {
        use crate::render::{Render, html::HtmlRender};
        let render = |source: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut source = source.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(errors.is_empty(), "{source:?}: {errors:?}");
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        // #2726: empty heading lines between paragraphs keep surrounding <p> wrappers.
        assert_eq!(render("+*\n++* \nx"), "<p>+*</p><p>x</p>");
        assert_eq!(
            render("+\n++\n+++ \nx"),
            "<p>+<br />\n++</p><h3 id=\"toc0\"></h3><p>x</p>"
        );
    }

    #[test]
    fn wikidot_refcorr194_i431_empty_headings() {
        use crate::render::{Render, html::HtmlRender};
        let render = |source: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut source = source.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(errors.is_empty(), "{source:?}: {errors:?}");
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        // REFCORR194 #431: empty numbered headings (`+ `) emit `<hN id="tocN"></hN>` in
        // `#page-content` and `<a href="#tocN"></a>` in `[[toc]]`, while empty unnumbered
        // headings (`+* `) remain omitted.
        let cases: &[(&str, &str, &str)] = &[
            (
                "i431-ctrl-empty-notoc",
                "+* \n+ A",
                "<h1 id=\"toc0\"><span>A</span></h1>",
            ),
            (
                "i431-empty-h1-between-headings",
                "+ A\n+ \n+ B",
                "<h1 id=\"toc0\"><span>A</span></h1><h1 id=\"toc1\"></h1><h1 id=\"toc2\"><span>B</span></h1>",
            ),
            (
                "i431-empty-h1-after-bare-plus",
                "+\n+ \n+ H",
                "<p>+</p><h1 id=\"toc0\"></h1><h1 id=\"toc1\"><span>H</span></h1>",
            ),
            (
                "i431-empty-h1-between-paragraphs",
                "before\n+ \nafter",
                "<p>before</p><h1 id=\"toc0\"></h1><p>after</p>",
            ),
            (
                "i431-empty-h1-in-div",
                "[[div class=\"case-ak-001\"]]\n+ \n _\n[[/div]]",
                "<div class=\"case-ak-001\"><h1 id=\"toc0\"></h1><p><br /></p></div>",
            ),
            (
                "i452-consecutive-empty-h1-h2",
                "+ \n++ \nx",
                "<h1 id=\"toc0\"></h1><h2 id=\"toc1\"></h2><p>x</p>",
            ),
            (
                "i452-consecutive-empty-h1-unnumbered-h2",
                "+ \n+* \n++ \nx",
                "<h1 id=\"toc0\"></h1><h2 id=\"toc1\"></h2><p>x</p>",
            ),
            (
                "i452-five-empty-h1-refcorr85",
                "+ \n+ ****\n+ ////\n+ {{}}\n+ [[span]][[/span]]",
                "<h1 id=\"toc0\"></h1><h1 id=\"toc1\"></h1><h1 id=\"toc2\"></h1><h1 id=\"toc3\"></h1><h1 id=\"toc4\"></h1>",
            ),
            (
                "i452-ctrl-empty-then-nonempty-heading",
                "+ \n++ Title",
                "<h1 id=\"toc0\"></h1><h2 id=\"toc1\"><span>Title</span></h2>",
            ),
            (
                "i452-ctrl-two-nonempty-headings",
                "+ Alpha\n++ Beta",
                "<h1 id=\"toc0\"><span>Alpha</span></h1><h2 id=\"toc1\"><span>Beta</span></h2>",
            ),
        ];
        for (id, input, expected) in cases {
            assert_eq!(render(input), *expected, "case {id}");
        }
        let toc_html = render("[[toc]]\n\n+ A\n+ \n+ B");
        assert!(
            toc_html.contains("<a href=\"#toc0\">A</a>")
                && toc_html.contains("<a href=\"#toc1\"></a>")
                && toc_html.contains("<a href=\"#toc2\">B</a>")
                && toc_html.ends_with(
                    "<h1 id=\"toc0\"><span>A</span></h1><h1 id=\"toc1\"></h1><h1 id=\"toc2\"><span>B</span></h1>"
                ),
            "case i431-empty-h1-with-toc: {toc_html}"
        );
        let i452_toc = render("[[toc]]\n\n+ \n+++ \n++++++ \nx");
        assert!(
            i452_toc.contains(
                "<div style=\"margin-left: 1em;\"><a href=\"#toc0\"></a></div>"
            ) && i452_toc.contains(
                "<div style=\"margin-left: 3em;\"><a href=\"#toc1\"></a></div>"
            ) && i452_toc.contains(
                "<div style=\"margin-left: 6em;\"><a href=\"#toc2\"></a></div>"
            ) && i452_toc.ends_with(
                "<h1 id=\"toc0\"></h1><h3 id=\"toc1\"></h3><h6 id=\"toc2\"></h6><p>x</p>"
            ),
            "case i452-empty-h1-h3-h6-with-toc: {i452_toc}"
        );
    }

    #[test]
    fn wikidot_underscore_break_before_empty_unnumbered_heading() {
        let render = |source: &str| {
            let mut preprocessed = source.to_string();
            crate::preprocess(&mut preprocessed);
            let tokens = crate::tokenize(&preprocessed);
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        };
        assert_eq!(render("hello _\n+* "), "hello<br />\n<br />\n");
        assert_eq!(render("^^sup^^ _\n+* "), "<sup>sup</sup><br />\n<br />\n");
        assert_eq!(render("hello _\n++* "), "hello<br />\n<br />\n");
        assert_eq!(
            render("hello _\n+* \nafter"),
            "hello<br />\n<br />\n<p>after</p>"
        );
    }

    #[test]
    fn wikidot_heading_preserves_trailing_space_before_empty_inline_directives() {
        let render = |source: &str| {
            let mut preprocessed = source.to_string();
            crate::preprocess(&mut preprocessed);
            let tokens = crate::tokenize(&preprocessed);
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        };
        assert_eq!(
            render("+ Head [[span]][[/span]]"),
            "<h1 id=\"toc0\"><span>Head </span></h1>",
        );
        assert_eq!(
            render("+ Head [[span]][[/span]][!-- c --]"),
            "<h1 id=\"toc0\"><span>Head </span></h1>",
        );
        assert_eq!(
            render("+ Head [[span]][[a]][[/a]][[/span]]"),
            "<h1 id=\"toc0\"><span>Head <span><a href=\"\"></a></span></span></h1>",
        );
        assert_eq!(
            render("+ Plain   "),
            "<h1 id=\"toc0\"><span>Plain</span></h1>",
        );
    }
}

#[cfg(test)]
mod targeted_header_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{AttributeMap, Container, ContainerType};

    #[test]
    fn targeted_header_helper_edges() {
        assert!(!wikidot_control_before_unlabeled_footnote(
            "+ x[[footnote]]",
            0
        ));
        assert!(wikidot_control_before_unlabeled_footnote(
            "+\u{0008}[[footnote]]",
            0
        ));
        assert!(!wikidot_control_before_unlabeled_footnote("+ x", 2));
        assert!(!wikidot_heading_ends_with_spaced_empty_inline("x", 5));
        assert!(!wikidot_heading_ends_with_spaced_empty_inline(
            "foo [[span!x]][[/span]] ",
            0
        ));
        assert!(wikidot_heading_ends_with_spaced_empty_inline(
            "foo [[span]][[/span]] ",
            0
        ));
        assert!(wikidot_heading_ends_with_spaced_empty_inline(
            "foo [[span]][[/span]]",
            0
        ));
        let mut run = vec![Element::LineBreak];
        trim_heading_tail_run(&mut run);
        let mut run = vec![Element::Text(Cow::Borrowed(" x"))];
        trim_heading_tail_run(&mut run);
        assert_eq!(run, vec![Element::Text(Cow::Borrowed("x"))]);
        let mut run = vec![Element::Text(Cow::Borrowed("x "))];
        trim_heading_tail_run(&mut run);
        assert_eq!(run, vec![Element::Text(Cow::Borrowed("x"))]);
        let mut run = vec![Element::Text(Cow::Borrowed(" x "))];
        trim_heading_tail_run(&mut run);
        assert_eq!(run, vec![Element::Text(Cow::Borrowed("x"))]);

        let mut container = Container::new(
            ContainerType::Paragraph,
            vec![Element::Text(Cow::Borrowed("x "))],
            AttributeMap::new(),
        );
        trim_heading_prefix_space(&mut container);
        assert_eq!(container.elements().len(), 1);
        let mut container = Container::new(
            ContainerType::Paragraph,
            vec![Element::Text(Cow::Borrowed("  "))],
            AttributeMap::new(),
        );
        trim_heading_prefix_space(&mut container);
        assert!(container.elements().is_empty());
        let mut container = Container::new(
            ContainerType::Paragraph,
            vec![Element::LineBreak],
            AttributeMap::new(),
        );
        trim_heading_prefix_space(&mut container);
        assert_eq!(container.elements().len(), 1);

        assert!(matches!(
            hoist_heading_explicit_lists(Elements::None),
            Elements::None
        ));

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(">  + x");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::InputEnd {
            let _ = indented_after_quote_marker(&parser);
            parser.step().expect("token remains");
        }
        for source in ["x>  ", ">  ", ">>  ", "> x", "> ", ">  + x"] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            loop {
                let _ = indented_after_quote_marker(&parser);
                if parser.current().token == Token::InputEnd {
                    break;
                }
                parser.step().expect("advance");
            }
        }
        let tokenization = crate::tokenize("+\u{0008}[[footnote]]x[[/footnote]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let _ = RULE_HEADER.try_consume(&mut parser);
        let tokenization = crate::tokenize("+ [[footnote]]x[[/footnote]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let _ = RULE_HEADER.try_consume(&mut parser);
        for source in [
            "+ ",
            "+* ",
            "++* ",
            "+ [[span]][[/span]] ",
            "+ [[span!x]][[/span]] ",
            ": [[/li]]",
            "+ [[collapsible]]x[[/collapsible]]",
            "+ [[collapsible]][[/collapsible]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            let mut steps = 0;
            while parser.current().token != Token::Heading && steps < 8 {
                if parser.step().is_err() {
                    break;
                }
                steps += 1;
            }
            let _ = RULE_HEADER.try_consume(&mut parser);
        }
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_header_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        AttributeMap, Element, FloatAlignment, Heading, HeadingLevel, ImageElement,
        ImageSource,
    };

    fn wiki(source: &str) -> String {
        source.replace("<<", "\u{5b}\u{5b}")
    }

    fn parse_render(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        crate::preprocess_for_layout(&mut source, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn header_control_footnote_and_empty_heading_variants() {
        for source in [
            "+\u{0008}<<footnote]]x<</footnote]]",
            "+\u{0008} <<footnote]]x<</footnote]]",
            "+ <<footnote]]x<</footnote]]",
            "+ \n<<footnote]]x<</footnote]]",
            "+\n<<footnote]]x<</footnote]]",
            "+\u{0008}\n<<footnote]]x<</footnote]]",
            "++\u{0008} <<footnote]]x<</footnote]]",
            "+ <<collapsible]]<</collapsible]]",
            "+ <<collapsible]]x<</collapsible]]",
            "+ <<collapsible]] <</collapsible]]",
            "+ <<collapsible show=\"a\"]] <</collapsible]]",
            "+* <<collapsible]]<</collapsible]]",
        ] {
            let html = parse_render(&wiki(source));
            assert!(
                !html.is_empty() || source.contains("collapsible"),
                "{source:?}"
            );
        }
    }

    #[test]
    fn header_spaced_empty_inline_and_reopened_image_edges() {
        for source in [
            "+ Head \t<<span]]<</span]]",
            "+ Head <<span]]<</span]]",
            "+ Head <<a]]<</a]]",
            "+ Head <<size 100%]]<</size]]",
            "+ Head <<span id=\"x\"]]<</span]] ",
            "+ <<=image a.jpg]] <<=image b.jpg]] <<=image c.jpg]]",
            "+ hello <<=image a.jpg]] <<=image b.jpg]] world",
            ">  + heading",
            "> >  + heading",
        ] {
            let html = parse_render(&wiki(source));
            assert!(!html.is_empty(), "{source:?}");
        }

        let heading = Heading {
            level: HeadingLevel::One,
            has_toc: false,
        };
        let text = Element::Text(cow!("plain"));
        let result = build_reopened_heading_image_div(text.clone(), heading, &None);
        assert_eq!(result, text);
        let image = Element::Image(Box::new(ImageElement {
            source: ImageSource::FirstAttachment { size: None },
            link: None,
            alignment: None,
            attributes: AttributeMap::new(),
            target: None,
        }));
        let result = build_reopened_heading_image_div(image.clone(), heading, &None);
        assert_eq!(result, image);
        let aligned = Element::Image(Box::new(ImageElement {
            source: ImageSource::FirstAttachment { size: None },
            link: None,
            alignment: Some(FloatAlignment::parse("=").expect("center alignment")),
            attributes: AttributeMap::new(),
            target: None,
        }));
        let result = build_reopened_heading_image_div(aligned, heading, &None);
        assert!(matches!(
            result,
            Element::Container(container)
                if container.ctype() == ContainerType::Div
        ));
    }

    #[test]
    fn header_collect_collapsible_toc_rejects_non_collapsible_head() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("\u{5b}\u{5b}div]]x\u{5b}\u{5b}/div]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlock {
            parser.step().expect("left block");
        }
        assert!(collect_collapsible_toc(&parser, None).is_none());
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_header_batch4_extra_tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn wiki(source: &str) -> String {
        source.replace("<<", "\u{5b}\u{5b}")
    }

    fn parse_raw(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn header_batch4_raw_heading_variants() {
        for source in [
            "+\u{0008}<<footnote]]x<</footnote]]",
            "+\u{0008} <<footnote]]x<</footnote]]",
            "+ <<footnote]]x<</footnote]]",
            "+ \n<<footnote]]x<</footnote]]",
            "+\n<<footnote]]x<</footnote]]",
            "+\u{0008}\n<<footnote]]x<</footnote]]",
            "++\u{0008} <<footnote]]x<</footnote]]",
            "+ <<collapsible]]<</collapsible]]",
            "+ <<collapsible]]x<</collapsible]]",
            "+ <<collapsible]] <</collapsible]]",
            "+ <<collapsible show=\"a\"]] <</collapsible]]",
            "+* <<collapsible]]<</collapsible]]",
            "+ <<collapsible]]\n",
            "+ <<collapsible]]x",
            "+ Head \t<<span]]<</span]]",
            "+ Head <<span]]<</span]]",
            "+ Head <<a]]<</a]]",
            "+ Head <<size 100%]]<</size]]",
            "+ Head <<span id=\"x\"]]\u{5b}\u{5b}/span]] ",
            "+ <<=image a.jpg]] <<=image b.jpg]] <<=image c.jpg]]",
            "+ hello <<=image a.jpg]] <<=image b.jpg]] world",
            ">  + heading",
            "> >  + heading",
        ] {
            let input = wiki(source);
            let html = parse_raw(&input);
            assert!(!html.is_empty() || source.contains("collapsible"));
        }
    }
}

#[cfg(test)]
mod targeted_header_batch4_more_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn at_heading<'r, 't>(
        tokenization: &'r crate::Tokenization<'t>,
        page_info: &'r PageInfo<'t>,
        settings: &'r WikitextSettings,
    ) -> Parser<'r, 't> {
        let mut parser = Parser::new(tokenization, page_info, settings);
        while parser.current().token != Token::Heading {
            assert_ne!(parser.current().token, Token::InputEnd);
            parser.step().expect("heading token");
        }
        parser
    }

    #[test]
    fn header_batch4_control_footnote_and_quote_indent() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "+ \u{0008}\u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]",
            "+ \u{0008} \u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]",
            "+\u{0008}\u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]",
            "+ \u{001f}\u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]",
            "+ \u{0000}\u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]",
            "+ \u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = at_heading(&tokenization, &page_info, &settings);
            let _ = RULE_HEADER.try_consume(&mut parser);
        }

        for source in [">  + heading", "> >  + heading", ">  + heading\n"] {
            let tokenization = crate::tokenize(source);
            let mut parser = at_heading(&tokenization, &page_info, &settings);
            parser.set_native_blockquote_depth(Some(1));
            let result = try_consume_fn(&mut parser);
            assert!(result.is_err(), "{source:?}");
        }
    }

    #[test]
    fn header_batch4_collapsible_empty_and_spaced_inline_sources() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "+ \u{5b}\u{5b}collapsible]]\u{5b}\u{5b}/collapsible]]",
            "+ \u{5b}\u{5b}collapsible]] \u{5b}\u{5b}/collapsible]]",
            "+ \u{5b}\u{5b}collapsible]]  \u{5b}\u{5b}/collapsible]]",
            "+ \u{5b}\u{5b}collapsible]]\t\u{5b}\u{5b}/collapsible]]",
            "+ \u{5b}\u{5b}collapsible show=\"\"]]\u{5b}\u{5b}/collapsible]]",
            "+ \u{5b}\u{5b}collapsible]]x\u{5b}\u{5b}/collapsible]]",
            "+ \u{5b}\u{5b}span]]\u{5b}\u{5b}/span]] \u{5b}\u{5b}collapsible]]\u{5b}\u{5b}/collapsible]]",
            "+ Head \u{5b}\u{5b}span]]\u{5b}\u{5b}/span]]",
            "+ Head \u{5b}\u{5b}span]]\u{5b}\u{5b}/span]] ",
            "+ Head \u{5b}\u{5b}size 1%]]\u{5b}\u{5b}/size]]",
            "+ Head \u{5b}\u{5b}span]]x\u{5b}\u{5b}/span]] \u{5b}\u{5b}span]]\u{5b}\u{5b}/span]]",
            "+ Head \u{5b}\u{5b}span id=\"x\"]]\u{5b}\u{5b}/span]]",
            "+ Head \u{5b}\u{5b}a href=\"#\"]]\u{5b}\u{5b}/a]]",
        ] {
            let tokenization = crate::tokenize(source);
            let _ = crate::parse(&tokenization, &page_info, &settings);
            let mut processed = source.to_owned();
            crate::preprocess_for_layout(&mut processed, Layout::Wikidot);
            let tokenization = crate::tokenize(&processed);
            let _ = crate::parse(&tokenization, &page_info, &settings);
        }
    }
}

#[cfg(test)]
mod targeted_header_batch5_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::ExtractedToken;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{ContainerType, Heading, HeadingLevel};

    fn tok(token: Token, slice: &str, span: std::ops::Range<usize>) -> ExtractedToken {
        ExtractedToken::new(token, slice, span)
    }

    #[test]
    fn header_batch5_trim_prefix_space_without_change() {
        let mut container = Container::new(
            ContainerType::Paragraph,
            vec![Element::Text(Cow::Borrowed("x"))],
            AttributeMap::new(),
        );
        trim_heading_prefix_space(&mut container);
        assert_eq!(container.elements().len(), 1);
        let mut container = Container::new(
            ContainerType::Paragraph,
            vec![Element::Text(Cow::Borrowed(" x"))],
            AttributeMap::new(),
        );
        trim_heading_prefix_space(&mut container);
        assert_eq!(container.elements(), &[text!(" x")]);
    }

    #[test]
    fn header_batch5_list_closer_and_split_closer_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let close = [
            ParseCondition::current(Token::InputEnd),
            ParseCondition::current(Token::LineBreak),
            ParseCondition::current(Token::ParagraphBreak),
        ];
        let heading = Heading {
            level: HeadingLevel::One,
            has_toc: true,
        };
        let tokenization = crate::tokenize("+ h\n");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("heading");
        parser.step().expect("whitespace");
        let result =
            collect_deleting_list_closers(&mut parser, heading, &close, &[(100, false)]);
        assert!(result.is_ok());

        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("heading");
        parser.step().expect("whitespace");
        let result = collect_split_wikidot_heading(
            &mut parser,
            ContainerType::Header(heading),
            heading,
            &close,
            None,
            &[(100, 100, WikidotBlockKind::Collapsible)],
        );
        assert!(result.is_ok());
    }

    #[test]
    fn header_batch5_empty_heading_control_footnote() {
        let source = "+ \u{0008}\u{5b}\u{5b}footnote]]\n\u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]";
        let base = crate::tokenize(source);
        let custom = base.with_tokens(vec![
            tok(Token::Heading, "+", 0..1),
            tok(Token::Whitespace, " ", 1..2),
            tok(Token::DiscardedControl, "\u{0008}", 2..3),
            tok(Token::LineBreak, "]\n", 14..16),
            tok(Token::LeftBlock, "\u{5b}\u{5b}", 16..18),
            tok(Token::Identifier, "footnote", 18..26),
            tok(Token::RightBlock, "]]", 26..28),
            tok(Token::Identifier, "x", 28..29),
            tok(Token::LeftBlockEnd, "\u{5b}\u{5b}/", 29..32),
            tok(Token::Identifier, "footnote", 32..40),
            tok(Token::RightBlock, "]]", 40..42),
            tok(Token::InputEnd, "", 42..42),
        ]);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let success = consume_header_once(&mut parser).expect("heading");
        let elements: &[Element] = success.item.as_ref();
        let container = crate::test::element_container(&elements[0])
            .expect("expected heading container");
        assert!(
            container
                .elements()
                .iter()
                .any(|element| matches!(element, Element::Footnote(_))),
            "{:?}",
            container.elements()
        );
    }

    #[test]
    fn header_batch5_spaced_inline_trailing_space_and_owner() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "+ Head \u{5b}\u{5b}span]]\u{5b}\u{5b}/span]]";
        let base = crate::tokenize(source);
        let custom = base.with_tokens(vec![
            tok(Token::Heading, "+", 0..1),
            tok(Token::Whitespace, " ", 1..2),
            tok(Token::Identifier, "Head ", 2..7),
            tok(Token::InputEnd, "", source.len()..source.len()),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let success = consume_header_once(&mut parser).expect("heading");
        let elements: &[Element] = success.item.as_ref();
        let container = crate::test::element_container(&elements[0])
            .expect("expected heading container");
        assert!(
            matches!(
                container.elements().last(),
                Some(Element::Text(text)) if text.ends_with(' ')
            ),
            "{:?}",
            container.elements()
        );

        let source = "+ Head @@@@ \u{5b}\u{5b}span]]\u{5b}\u{5b}/span]]";
        let base = crate::tokenize(source);
        let mut tokens: Vec<_> = base
            .tokens()
            .iter()
            .filter(|token| token.token != Token::InputStart && token.span_start() < 11)
            .cloned()
            .collect();
        tokens.push(tok(Token::InputEnd, "", source.len()..source.len()));
        let custom = base.with_tokens(tokens);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let success = consume_header_once(&mut parser).expect("heading");
        let elements: &[Element] = success.item.as_ref();
        let container = crate::test::element_container(&elements[0])
            .expect("expected heading container");
        assert!(
            matches!(
                container.elements().last(),
                Some(Element::Partial(
                    crate::tree::PartialElement::WikidotEmptyRawSpan
                ))
            ),
            "{:?}",
            container.elements()
        );
    }

    #[test]
    fn header_batch5_spaced_inline_and_collapsible_variants() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "+ Head \u{5b}\u{5b}span]]\u{5b}\u{5b}/span]]",
            "+ Head  \u{5b}\u{5b}span]]\u{5b}\u{5b}/span]]",
            "+ Head\t\u{5b}\u{5b}span]]\u{5b}\u{5b}/span]]",
            "+ Head \t \u{5b}\u{5b}span]]\u{5b}\u{5b}/span]]",
            "+ Head \u{5b}\u{5b}span id=\"x\"]]\u{5b}\u{5b}/span]]",
            "+ Head \u{5b}\u{5b}a]]\u{5b}\u{5b}/a]]",
            "+ Head \u{5b}\u{5b}size 1%]]\u{5b}\u{5b}/size]]",
            "+ Head @@@@ \u{5b}\u{5b}span]]\u{5b}\u{5b}/span]]",
            "+ Head \u{5b}\u{5b}span]]\u{5b}\u{5b}/span]] \u{5b}\u{5b}span]]\u{5b}\u{5b}/span]]",
            "+ \u{5b}\u{5b}collapsible_]]\u{5b}\u{5b}/collapsible]]",
            "+ \u{5b}\u{5b}collapsible show=\"unclosed]]\u{5b}\u{5b}/collapsible]]",
            "+ \u{5b}\u{5b}collapsible]]\u{5b}\u{5b}/collapsible]]",
            "+ Head \u{5b}\u{5b}span]]\u{5b}\u{5b}/span]] ",
            "+ Head \u{5b}\u{5b}span]]\u{5b}\u{5b}/span]][!--c--]",
            "+ Head \u{5b}\u{5b}span id=\"x\"]]\u{5b}\u{5b}/span]] ",
            "+ Head \u{5b}\u{5b}a]]\u{5b}\u{5b}/a]] ",
            "+ Head \u{5b}\u{5b}size 1%]]\u{5b}\u{5b}/size]] ",
            "+ Head \u{5b}\u{5b}span bad\\ value]]\u{5b}\u{5b}/span]]",
            "+ Head \u{5b}\u{5b}span =]]\u{5b}\u{5b}/span]]",
            "+ Head \u{5b}\u{5b}a bad]]\u{5b}\u{5b}/a]]",
            "+ Head \u{5b}\u{5b}size bad]]\u{5b}\u{5b}/size]]",
            "+ Head \u{5b}\u{5b}size]]\u{5b}\u{5b}/size]]",
            "+ Head \u{5b}\u{5b}span_]]\u{5b}\u{5b}/span]]",
            "+ Head \u{5b}\u{5b}span ]]\u{5b}\u{5b}/span]]",
            "+ Head \u{5b}\u{5b}span id=x]]\u{5b}\u{5b}/span]]",
            "+ Head \u{5b}\u{5b}span]]\u{5b}\u{5b}/span]]@@@@",
            "+ Head \u{5b}\u{5b}span]]@@@@\u{5b}\u{5b}/span]]",
            "+ \u{000b}\u{5b}\u{5b}footnote]]note\u{5b}\u{5b}/footnote]]",
            "+ \u{5b}\u{5b}collapsible show=\"\"]]\u{5b}\u{5b}/collapsible]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(!tree.elements.is_empty(), "{source:?}");
        }
    }

    #[test]
    fn apply_collapsible_heading_toc_falls_back_to_source_slice_when_empty() {
        let source = "+ \u{5b}\u{5b}collapsible]]\u{5b}\u{5b}/collapsible]]";
        let head = source.find("\u{5b}\u{5b}collapsible").expect("head");
        let closer = source.find("\u{5b}\u{5b}/collapsible]]").expect("closer");
        let mut toc = vec![Element::Text(Cow::Borrowed("stale"))];
        apply_collapsible_heading_toc(
            &mut toc,
            source,
            head,
            true,
            false,
            Some(closer),
            None,
        );
        assert_eq!(
            toc,
            vec![Element::Text(Cow::Borrowed("\u{5b}\u{5b}collapsible]]"))]
        );
        apply_collapsible_heading_toc(
            &mut toc,
            source,
            head,
            false,
            false,
            Some(closer),
            None,
        );
        assert_eq!(
            toc,
            vec![Element::Text(Cow::Borrowed("\u{5b}\u{5b}collapsible]]"))]
        );
    }
}
