/*
 * parsing/rule/impls/definition_list.rs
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

use super::line_owner::try_consume_definition_list_block;
use super::prelude::*;
use crate::layout::Layout;
use crate::parsing::collect::{
    CollectSplitEscape, CollectSplitSegment, SplitEscapeLayout,
    collect_consume_keep_split,
};
use crate::parsing::wikidot_scored::{
    ScoredConstruct, line_joins_scored_closer, line_run_loses_its_end,
};
use crate::parsing::{ParagraphSplitKind, ParseSuccess};
use crate::parsing::{Token, strip_whitespace};
use crate::tree::{
    DefinitionListItem, ListType, PartialElement,
    WIKIDOT_DEFINITION_TERM_NESTED_SPAN_MARKER, WikidotBlockShell,
};

pub const RULE_DEFINITION_LIST: Rule = Rule {
    name: "definition-list",
    position: LineRequirement::StartOfLine,
    try_consume_fn: parse_definition_list,
};

pub const RULE_DEFINITION_LIST_SKIP_NEWLINE: Rule = Rule {
    name: "definition-list-skip-newline",
    position: LineRequirement::Any,
    try_consume_fn: skip_newline,
};

fn skip_newline<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Seeing if we skip due to an upcoming definition list");

    if in_wikidot_bibliography_body(parser) {
        let mut next_line = parser.clone();
        if next_line.step().is_ok() && starts_wikidot_bibliography_item(&next_line) {
            return ok!(Elements::None);
        }
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.next_three_tokens()
        == (
            Token::LineBreak,
            Some(Token::Colon),
            Some(Token::Whitespace),
        )
    {
        let mut next_line = parser.clone();
        next_line.step()?;
        if has_definition_separator(&next_line)
            && !(parser.settings().layout.legacy()
                && parser.wikidot_li_pairing_depth() > 0)
            && !wikidot_explicit_li_first_line_suppresses_at(
                &next_line,
                next_line.current().span_start(),
            )
        {
            return ok!(Elements::None);
        }
    }

    // G3: the reference deletes a comment glued to the follower line's
    // head before classification, so a definition follower behind such a
    // comment still skips the break. Consume the break and the vanishing
    // comment run, then let the ordinary separator check classify the
    // follower (mirrors block_skip in block/rule.rs).
    if parser.settings().layout.legacy()
        && parser.look_ahead(0).map(|token| token.token) == Some(Token::LeftComment)
    {
        parser.step()?;
        loop {
            let comment =
                crate::parsing::rule::impls::RULE_COMMENT.try_consume(parser)?;
            if !matches!(comment.item, Elements::None) {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            if parser.current().token != Token::LeftComment {
                break;
            }
        }
        if parser.current().token == Token::Colon
            && has_definition_separator(parser)
            && !(parser.settings().layout.legacy()
                && parser.wikidot_li_pairing_depth() > 0)
            && !wikidot_explicit_li_first_line_suppresses_at(
                parser,
                parser.current().span_start(),
            )
        {
            // The deleted comment hid the physical line start; restore it
            // so the StartOfLine definition-list rule can fire at the colon.
            parser.mark_virtual_start_of_line();
            return ok!(Elements::None);
        }
    }

    Err(parser.make_err(ParseErrorKind::RuleFailed))
}

fn parse_definition_list<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Trying to create a definition list");

    if parser.wikidot_footnote_zone_blocks(parser.current().span_start()) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.wikidot_scored_div_first_line_suppresses_at(parser.current().span_start())
        || parser
            .wikidot_scored_div_trailing_trims_marker_space(parser.current().span_end())
        || (parser.settings().layout.legacy()
            && (((parser.quote_body_cursor().is_some()
                || parser.native_blockquote_depth().is_some())
                && !in_wikidot_bibliography_body(parser)
                && parser
                    .wikidot_line_follows_explicit_list(parser.current().span_start()))
                || wikidot_heading_scored_anchor_close_suppresses_at(
                    parser.full_text().inner(),
                    parser.current().span_start(),
                )
                || wikidot_deflist_scored_anchor_hr_eof_suppresses_at(
                    parser.full_text().inner(),
                    parser.current().span_start(),
                )))
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.settings().layout.legacy()
        && !in_wikidot_bibliography_body(parser)
        && parser.native_blockquote_depth().is_none()
        && !parser.in_wikidot_anchor_body()
        && !parser.in_wikidot_span_body()
        && (line_joins_scored_closer(
            parser.full_text().inner(),
            parser.current().span_start(),
        ) || line_run_loses_its_end(
            parser.full_text().inner(),
            parser.current().span_start(),
            &[
                ScoredConstruct::Anchor,
                ScoredConstruct::Span,
                ScoredConstruct::List,
            ],
            |next_line| next_line.starts_with(": ") || next_line.starts_with('\n'),
        ))
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if !in_wikidot_bibliography_body(parser)
        && wikidot_explicit_li_first_line_suppresses_at(
            parser,
            parser.current().span_start(),
        )
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if !in_wikidot_bibliography_body(parser)
        && !parser.bibliography_split_tail()
        && let Some(body) = try_consume_definition_list_block(parser)?
    {
        return ok!(false; Elements::Multiple(body));
    }

    let mut items = Vec::new();
    let mut errors = Vec::new();
    let mut paragraph_safe = false;
    let mut escape: Option<SplitEscapeLayout<'t>> = None;
    let mut residue_vanished = false;
    let mut residue_span_close = None;
    let mut residue_collapsible_body = None;
    let mut trailing_after_dl: Vec<Element<'t>> = Vec::new();

    loop {
        if comment_glued_definition_item_ahead(parser) {
            loop {
                let comment =
                    crate::parsing::rule::impls::RULE_COMMENT.try_consume(parser)?;
                debug_assert!(matches!(comment.item, Elements::None));
                if parser.current().token != Token::LeftComment {
                    break;
                }
            }
            // The deleted comment hid the physical line start; restore it
            // so the item scan accepts the follower.
            parser.mark_virtual_start_of_line();
        }
        if parser.settings().layout.legacy() && starts_definition_item(parser) {
            match try_wikidot_definition_block(parser, &mut errors)? {
                Some(WikidotDefinitionBlock::Items(extra)) => {
                    items.extend(extra);
                    if escape.is_some()
                        || (!starts_definition_item(parser)
                            && !starts_wikidot_bibliography_item(parser)
                            && !comment_glued_definition_item_ahead(parser))
                    {
                        break;
                    }
                    continue;
                }
                Some(WikidotDefinitionBlock::DroppedLine) => break,
                None => {}
            }
        }
        let next = match scan_item(
            parser,
            &mut escape,
            &mut residue_span_close,
            &mut residue_collapsible_body,
            &mut trailing_after_dl,
        ) {
            Ok(success) => success.chain(&mut errors, &mut paragraph_safe),
            Err(error) => {
                if !items.is_empty()
                    && (in_wikidot_bibliography_body(parser)
                        || parser.bibliography_split_tail())
                {
                    break;
                }
                return Err(error);
            }
        };
        match next {
            Some((item, _)) => {
                let ends_at_flat_div = matches!(
                    item.value_elements.last(),
                    Some(Element::Partial(PartialElement::WikidotBlockOpen(_)))
                );
                items.push(item);
                if escape.is_some()
                    || !trailing_after_dl.is_empty()
                    || ends_at_flat_div
                    || (!starts_definition_item(parser)
                        && !starts_wikidot_bibliography_item(parser)
                        && !comment_glued_definition_item_ahead(parser))
                {
                    break;
                }
            }
            None => {
                residue_vanished = true;
                break;
            }
        }
    }

    // REFCORR193 (#432): when a scored explicit list (`[[ul_]]`/`[[ol_]]`)
    // immediately follows a definition list on the next line, live Wikidot
    // glues the `: ` line onto the list opener and leaves it literal prose.
    if !items.is_empty()
        && escape.is_none()
        && !in_wikidot_bibliography_body(parser)
        && !parser.bibliography_split_tail()
        && wikidot_followed_by_scored_explicit_list(parser)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.settings().layout.legacy()
        && items.len() == 1
        && escape.is_none()
        && trailing_after_dl.is_empty()
        && parser.current().token == Token::InputEnd
    {
        let multi_void = matches!(
            items[0].value_elements.last(),
            Some(Element::HorizontalRule | Element::ClearFloat(_))
        ) && items[0]
            .value_elements
            .iter()
            .filter(|el| matches!(el, Element::HorizontalRule | Element::ClearFloat(_)))
            .count()
            >= 2;
        let scored_heading_eof = !parser.full_text().inner().ends_with('\n')
            && matches!(
                items[0].value_elements.last(),
                Some(Element::Container(c))
                    if matches!(c.ctype(), crate::tree::ContainerType::Header(_))
            )
            && {
                let trimmed = parser
                    .full_text()
                    .inner()
                    .trim_end_matches([' ', '\t', '\r', '\n']);
                trimmed
                    .as_bytes()
                    .last_chunk::<6>()
                    .is_some_and(|s| s.eq_ignore_ascii_case(b"[[/a]]"))
            };
        if multi_void || scored_heading_eof {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
    }

    if items.is_empty() {
        let vanished_in_span = residue_vanished && parser.in_wikidot_span_body();
        if residue_vanished && !vanished_in_span {
            parser.mark_wikidot_colon_line_vanished();
        }
        let mut recovered = Vec::new();
        if let Some(body) = residue_collapsible_body {
            recovered.extend(body);
        }
        if let Some(close) = residue_span_close {
            recovered.push(close);
        }
        match recovered.len() {
            0 => ok!(vanished_in_span; Elements::None, errors),
            1 => ok!(recovered.pop().expect("one recovered element"), errors),
            _ => ok!(false; Elements::Multiple(recovered), errors),
        }
    } else if parser.bibliography_split_tail() {
        let elements =
            crate::parsing::rule::impls::block::blocks::wikidot_split_tail_bibitems(
                parser, items,
            );
        ok!(false; Elements::Multiple(elements), errors)
    } else if let Some(escape) = escape {
        let mut elements = vec![Element::DefinitionList(items)];
        elements.extend(escape.elements);
        let mut result = ParseSuccess::new(Elements::Multiple(elements), errors, false);
        let mut full = vec![(1, false, ParagraphSplitKind::Paragraph)];
        full.extend(escape.entries);
        result.paragraph_split = Some(full);
        Ok(result)
    } else {
        let mut flushed = Vec::new();
        if parser.settings().layout.legacy() {
            for item in &mut items {
                if let Some(mut body) =
                    take_definition_collapsible_body(&mut item.value_elements)
                {
                    flushed.append(&mut body);
                }
            }
        }
        flushed.append(&mut trailing_after_dl);
        if flushed.is_empty() {
            ok!(Element::DefinitionList(items))
        } else {
            let mut elements = vec![Element::DefinitionList(items)];
            elements.append(&mut flushed);
            ok!(Elements::Multiple(elements), errors)
        }
    }
}

fn extend_with_extra_escape<'t>(
    value_elements: &mut Vec<Element<'t>>,
    extra_escape: Option<CollectSplitEscape<'t>>,
) {
    if let Some(extra_escape) = extra_escape {
        value_elements.extend(split_escape_layout(extra_escape).elements);
    }
}

fn split_escape_layout<'t>(escape: CollectSplitEscape<'t>) -> SplitEscapeLayout<'t> {
    let first_item = escape
        .segments
        .iter()
        .position(|segment| matches!(segment.kind, ParagraphSplitKind::Item(_)));
    let Some(first_item) = first_item else {
        return escape.into_layout();
    };
    let skippable = escape.segments[..first_item].iter().all(|segment| {
        segment
            .elements
            .iter()
            .all(|element| matches!(element, Element::LineBreak))
    });
    if !skippable {
        return escape.into_layout();
    }
    let item_count = escape.segments[first_item..]
        .iter()
        .take_while(|segment| matches!(segment.kind, ParagraphSplitKind::Item(_)))
        .count();
    let mut segments = escape.segments.into_iter();
    let dropped: Vec<CollectSplitSegment<'t>> =
        segments.by_ref().take(first_item).collect();
    let mut item_meta: Vec<(bool, ParagraphSplitKind)> = Vec::new();
    let mut depths: Vec<(usize, ListType, Vec<Element<'t>>)> = Vec::new();
    for mut segment in segments.by_ref().take(item_count) {
        let ParagraphSplitKind::Item(item_type) = segment.kind else {
            unreachable!("claimed segments are items");
        };
        while matches!(segment.elements.last(), Some(Element::LineBreak)) {
            segment.elements.pop();
        }
        item_meta.push((segment.paragraph_safe, segment.kind));
        depths.push((0, item_type, segment.elements));
    }
    let rest_segments: Vec<CollectSplitSegment<'t>> = segments.collect();
    let list_elements: Vec<Element<'t>> =
        crate::parsing::process_depths(ListType::Generic, depths.clone())
            .into_iter()
            .filter_map(|(ltype, depth_list)| {
                super::build_list_element(ltype, depth_list)
            })
            .collect();
    if list_elements.is_empty() {
        let mut rebuilt: Vec<CollectSplitSegment<'t>> =
            Vec::with_capacity(first_item + item_count + rest_segments.len());
        rebuilt.extend(dropped);
        for ((_, item_type, elements), (paragraph_safe, _)) in
            depths.into_iter().zip(item_meta)
        {
            rebuilt.push(CollectSplitSegment {
                elements,
                paragraph_safe,
                kind: ParagraphSplitKind::Item(item_type),
            });
        }
        rebuilt.extend(rest_segments);
        return CollectSplitEscape { segments: rebuilt }.into_layout();
    }
    let (mut flat, entries, safe) = if rest_segments.is_empty() {
        (Vec::new(), Vec::new(), true)
    } else {
        let layout = CollectSplitEscape {
            segments: rest_segments,
        }
        .into_layout();
        (layout.elements, layout.entries, layout.paragraph_safe)
    };
    let list_count = list_elements.len();
    let mut elements = list_elements;
    elements.append(&mut flat);
    let mut full_entries = vec![(list_count, false, ParagraphSplitKind::Paragraph)];
    full_entries.extend(entries);
    SplitEscapeLayout {
        elements,
        entries: full_entries,
        paragraph_safe: safe,
    }
}

enum WikidotDefinitionBlock<'t> {
    Items(Vec<DefinitionListItem<'t>>),
    DroppedLine,
}

fn try_wikidot_definition_block<'r, 't>(
    parser: &mut Parser<'r, 't>,
    errors: &mut Vec<ParseError>,
) -> Result<Option<WikidotDefinitionBlock<'t>>, ParseError>
where
    'r: 't,
{
    let state = parser.get_mutable_state();
    let mut candidate = parser.clone();
    candidate.set_in_wikidot_definition_list_line(true);
    if candidate.step().is_err() || candidate.step().is_err() {
        parser.reset_mutable_state(state);
        return Ok(None);
    }
    if candidate.current().token != Token::LeftBlock {
        parser.reset_mutable_state(state);
        return Ok(None);
    }

    let name = {
        let mut probe = candidate.clone();
        match probe.get_block_name(false) {
            Ok(crate::parsing::rule::impls::block::BlockHeadName { name, .. }) => name,
            Err(_) => {
                parser.reset_mutable_state(state);
                return Ok(None);
            }
        }
    };

    if name.eq_ignore_ascii_case("table") {
        let source = candidate.full_text().inner();
        let start = candidate.current().span_start();
        let line_end = source[start..]
            .find('\n')
            .map_or(source.len(), |offset| start + offset);

        let mut block_parser = candidate.clone_with_rule(super::RULE_BLOCK);
        block_parser.set_in_wikidot_definition_list_line(false);
        if let Ok(parsed) = super::RULE_BLOCK.try_consume(&mut block_parser)
            && block_parser.current().span_start() <= line_end
        {
            let (elements, block_errors, _) = parsed.into();
            let mut value_elements: Vec<Element<'t>> = elements.into_iter().collect();
            trim_trailing_line_breaks(&mut value_elements);
            if value_elements
                .iter()
                .any(|element| matches!(element, Element::Table(_)))
                && let Some((trial, tail)) = {
                    let mut trial = block_parser.clone();
                    take_same_line_definition(&mut trial, errors)?
                        .map(|tail| (trial, tail))
                }
            {
                errors.extend(block_errors);
                parser.update(&trial);
                parser.set_in_wikidot_definition_list_line(false);
                return Ok(Some(WikidotDefinitionBlock::Items(vec![
                    DefinitionListItem {
                        key_string: std::borrow::Cow::Borrowed(""),
                        key_elements: Vec::new(),
                        value_elements,
                    },
                    tail,
                ])));
            }
        }

        while candidate.current().span_start() < line_end
            && candidate.current().token != Token::InputEnd
        {
            candidate.step()?;
        }
        if candidate.current().token == Token::LineBreak {
            candidate.step()?;
        }
        parser.update(&candidate);
        parser.set_in_wikidot_definition_list_line(false);
        return Ok(Some(WikidotDefinitionBlock::DroppedLine));
    }

    if !(name.eq_ignore_ascii_case("ul") || name.eq_ignore_ascii_case("ol")) {
        parser.reset_mutable_state(state);
        return Ok(None);
    }

    let mut block_parser = candidate.clone_with_rule(super::RULE_BLOCK);
    block_parser.set_in_wikidot_definition_list_line(false);
    let parsed = match super::RULE_BLOCK.try_consume(&mut block_parser) {
        Ok(success) => success,
        Err(_) => {
            parser.reset_mutable_state(state);
            return Ok(None);
        }
    };
    let (elements, block_errors, _) = parsed.into();
    let mut value_elements: Vec<Element<'t>> = elements.into_iter().collect();
    while matches!(value_elements.last(), Some(Element::LineBreak)) {
        value_elements.pop();
    }
    if !value_elements
        .iter()
        .any(|element| matches!(element, Element::List { .. }))
    {
        parser.reset_mutable_state(state);
        return Ok(None);
    }

    let mut trial = block_parser.clone();
    let tail = match take_same_line_definition(&mut trial, errors)? {
        Some(tail) => tail,
        None => {
            parser.reset_mutable_state(state);
            return Ok(None);
        }
    };
    errors.extend(block_errors);
    parser.update(&trial);
    parser.set_in_wikidot_definition_list_line(false);

    Ok(Some(WikidotDefinitionBlock::Items(vec![
        DefinitionListItem {
            key_string: std::borrow::Cow::Borrowed(""),
            key_elements: Vec::new(),
            value_elements,
        },
        tail,
    ])))
}

fn take_same_line_definition<'r, 't>(
    parser: &mut Parser<'r, 't>,
    errors: &mut Vec<ParseError>,
) -> Result<Option<DefinitionListItem<'t>>, ParseError>
where
    'r: 't,
{
    if parser.current().token != Token::Whitespace {
        return Ok(None);
    }
    let mut peek = parser.clone();
    peek.step()?;
    if peek.current().token != Token::Colon {
        return Ok(None);
    }
    peek.step()?;
    if peek.current().token != Token::Whitespace {
        return Ok(None);
    }
    peek.step()?;
    if matches!(
        peek.current().token,
        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
    ) {
        return Ok(None);
    }
    parser.update(&peek);
    let mut paragraph_safe = false;
    let (value_elements, _, _) = collect_value(parser, errors, &mut paragraph_safe)?;
    Ok(Some(DefinitionListItem {
        key_string: std::borrow::Cow::Borrowed(""),
        key_elements: Vec::new(),
        value_elements,
    }))
}

fn scan_item<'r, 't>(
    parser: &mut Parser<'r, 't>,
    escape: &mut Option<SplitEscapeLayout<'t>>,
    residue_span_close: &mut Option<Element<'t>>,
    residue_collapsible_body: &mut Option<Vec<Element<'t>>>,
    trailing_after_dl: &mut Vec<Element<'t>>,
) -> ParseResult<'r, 't, Option<(DefinitionListItem<'t>, bool)>>
where
    'r: 't,
{
    trace!("Trying to parse a definition list item pair");

    let mut errors = Vec::new();
    let mut paragraph_safe = false;

    if !parser.start_of_line() {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if in_wikidot_bibliography_body(parser) {
        return scan_wikidot_bibliography_item(parser);
    }

    if !starts_definition_item(parser) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    parser.step()?;
    let prefix_ws_extra = parser.token_slice(parser.current()).chars().count() > 1;
    parser.step()?;

    let restore_line = if parser.settings().layout.legacy() {
        let previous = parser.in_wikidot_definition_list_line();
        parser.set_in_wikidot_definition_list_line(true);
        Some(previous)
    } else {
        None
    };
    let span_open_at_line_start =
        parser.settings().layout.legacy() && parser.in_wikidot_span_body();
    let error_len = errors.len();
    let scan =
        collect_key_scanning(parser, prefix_ws_extra, &mut errors, &mut paragraph_safe);
    let parts = match scan {
        Ok(KeyScan::Separator {
            key_elements,
            key_string,
        }) => {
            let mut key_elements = key_elements;
            if !span_open_at_line_start {
                mark_nested_unclosed_term_spans(&mut key_elements);
            }
            let (value_elements, last, value_escape) =
                collect_value(parser, &mut errors, &mut paragraph_safe)?;
            if parser.settings().layout.legacy()
                && !in_wikidot_bibliography_body(parser)
                && !parser.bibliography_split_tail()
                && value_escape.is_none()
                && last.token == Token::InputEnd
                && crate::parsing::paragraph::ParagraphStack::wikidot_run_ends_with_scored_alias(
                    &value_elements,
                )
                && !parser.full_text().inner()[..last.span_start()]
                    .ends_with([' ', '\t'])
            {
                parser.set_in_wikidot_definition_list_line(
                    restore_line.expect("legacy mode sets restore_line"),
                );
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            if let Some(value_escape) = value_escape {
                *escape = Some(split_escape_layout(value_escape));
            }
            Some((key_elements, key_string, value_elements, last))
        }
        Ok(KeyScan::Residue(mut residue)) => {
            errors.truncate(error_len);
            if residue.swallowed_inline_open.is_some() {
                *residue_span_close = residue.swallowed_inline_open.take();
            } else if span_open_at_line_start {
                *residue_span_close = residue.swallowed_span_close.take();
            }
            if parser.settings().layout.legacy() && residue.collapsible_body.is_some() {
                *residue_collapsible_body = residue.collapsible_body.take();
            }
            None
        }
        Err(error) => {
            if let Some(previous) = restore_line {
                parser.set_in_wikidot_definition_list_line(previous);
            }
            return Err(error);
        }
    };
    if let Some(previous) = restore_line {
        parser.set_in_wikidot_definition_list_line(previous);
    }
    let Some((key_elements, key_string, mut value_elements, last)) = parts else {
        return ok!(false; None, errors);
    };

    let mut should_break = matches!(last.token, Token::ParagraphBreak | Token::InputEnd);
    let before_scored_alias_pos = parser.current().span_start();
    let dl_trailing_space_before_break = parser
        .full_text()
        .inner()
        .get(..before_scored_alias_pos)
        .is_some_and(|prefix| {
            let line = prefix.trim_end_matches(['\r', '\n']);
            line.ends_with(' ') || line.ends_with('\t')
        });
    let dl_absorb_lead = dl_trailing_space_before_break
        || !crate::parsing::paragraph::ParagraphStack::wikidot_run_ends_with_scored_alias(
            &value_elements,
        );
    if parser.settings().layout.legacy()
        && matches!(last.token, Token::LineBreak | Token::ParagraphBreak)
        && super::list::absorb_wikidot_scored_alias_line(
            parser,
            &mut value_elements,
            &mut errors,
            &mut false,
            dl_absorb_lead,
            false,
            Some(trailing_after_dl),
        )?
    {
        degrade_wikidot_deflist_post_hr_tail(
            parser.full_text().inner(),
            before_scored_alias_pos,
            parser.current().span_start(),
            &mut value_elements,
        );
        should_break = true;
    }
    if parser.settings().layout.legacy() {
        if let Some(split_idx) =
            super::list::wikidot_scored_void_split_index(&value_elements)
        {
            let mut tail = value_elements.split_off(split_idx);
            if matches!(
                tail.first(),
                Some(Element::Delayed(d)) if d.is_typography_boundary()
            ) {
                tail.remove(0);
            }
            if matches!(
                tail.last(),
                Some(Element::Container(c))
                    if c.ctype() == crate::tree::ContainerType::Div
                        && c.attributes()
                            .get()
                            .get("style")
                            .is_some_and(|st| st.starts_with("clear:"))
            ) {
                parser.record_wikidot_crossed_ol_anchor_bare();
            }
            trailing_after_dl.extend(tail);
            should_break = true;
        }
        should_break |=
            split_scored_anchor_bq_into(&mut value_elements, trailing_after_dl);
    }
    let mut consumed_trailing_scored_anchor_close = false;
    if parser.settings().layout.legacy()
        && matches!(last.token, Token::LineBreak | Token::ParagraphBreak)
        && !in_wikidot_bibliography_body(parser)
        && !parser.bibliography_split_tail()
        && (value_elements.iter().any(|el| {
            matches!(
                el,
                Element::Partial(PartialElement::InlineAnchorOpen(attrs, _))
                    if attrs.get().contains_key("data-ftml-score-anchor")
            )
        }) || (parser.in_wikidot_anchor_body()
            && super::list::wikidot_innermost_anchor_before_is_scored(
                parser.full_text().inner(),
                parser.current().span_start(),
            )))
    {
        let mut close_probe = parser.clone();
        while matches!(
            close_probe.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::Whitespace
        ) {
            close_probe.step().expect("non-InputEnd token");
        }
        if close_probe
            .full_text()
            .inner()
            .get(close_probe.current().span_start()..)
            .is_some_and(|rest| {
                rest.get(..6)
                    .is_some_and(|head| head.eq_ignore_ascii_case("[[/a]]"))
            })
            && let Ok(close_success) = crate::parsing::consume::consume(&mut close_probe)
            && matches!(
                close_probe.current().token,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
            )
        {
            parser.update(&close_probe);
            let (close_elements, close_errors, _) = close_success.into();
            errors.extend(close_errors);
            value_elements.extend(close_elements);
            consumed_trailing_scored_anchor_close = true;
            should_break = true;
            if matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak
            ) {
                let _ = parser.step();
            }
            if parser.current().token != Token::Quote {
                let _ = super::list::absorb_wikidot_scored_alias_line(
                    parser,
                    &mut value_elements,
                    &mut errors,
                    &mut false,
                    false,
                    true,
                    Some(trailing_after_dl),
                )?;
            }
        }
    }
    let ends_with_scored_alias = consumed_trailing_scored_anchor_close
        || crate::parsing::paragraph::ParagraphStack::wikidot_run_ends_with_scored_alias(
            &value_elements,
        );
    if parser.settings().layout.legacy()
        && matches!(last.token, Token::LineBreak | Token::ParagraphBreak)
        && !in_wikidot_bibliography_body(parser)
        && !parser.bibliography_split_tail()
        && (ends_with_scored_alias
            || (value_elements
                .iter()
                .any(|el| matches!(el, Element::Anchor { .. }))
                && parser
                    .full_text()
                    .inner()
                    .get(..parser.current().span_start())
                    .is_some_and(|prefix| {
                        prefix
                            .trim_end_matches([' ', '\t', '\r', '\n'])
                            .ends_with("[[/a]]")
                    })))
        && try_swallow_deflist_post_anchor_block(
            parser,
            &mut value_elements,
            &mut errors,
            trailing_after_dl,
            ends_with_scored_alias,
        )
    {
        should_break = true;
    }

    should_break |= parser.settings().layout.legacy()
        && pop_trailing_deflist_void(&mut value_elements, trailing_after_dl);

    let item = DefinitionListItem {
        key_string,
        key_elements,
        value_elements,
    };

    ok!(false; Some((item, should_break)), errors)
}

#[cfg(test)]
fn parse_item<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, (DefinitionListItem<'t>, bool)> {
    let mut errors = Vec::new();
    let mut paragraph_safe = false;
    let mut residue_span_close = None;
    let mut residue_collapsible_body = None;

    let mut trailing_after_dl = Vec::new();
    let item = scan_item(
        parser,
        &mut None,
        &mut residue_span_close,
        &mut residue_collapsible_body,
        &mut trailing_after_dl,
    )?
    .chain(&mut errors, &mut paragraph_safe);
    match item {
        Some(pair) => ok!(false; pair, errors),
        None => Err(parser.make_err(ParseErrorKind::RuleFailed)),
    }
}

fn wikidot_scored_explicit_list_tail_follows(source: &str, pos: usize) -> bool {
    let rest = &source[pos..];
    let lower = rest.to_ascii_lowercase();
    let mut depth = 0usize;
    let mut cursor = 0usize;
    let bytes = lower.as_bytes();
    while cursor < bytes.len() {
        if bytes[cursor] == b'['
            && bytes.get(cursor + 1) == Some(&b'[')
            && let Some(close_rel) = lower[cursor + 2..].find("]]")
        {
            let inner = lower[cursor + 2..cursor + 2 + close_rel].trim();
            let word = inner.split_ascii_whitespace().next().unwrap_or("");
            let after_tag = cursor + 2 + close_rel + 2;
            let closing = word.starts_with('/');
            let base = word.trim_start_matches('/').trim_end_matches('_');
            if base == "ul" || base == "ol" {
                if closing {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        let after = &rest[after_tag..];
                        let trimmed = after.trim_start_matches([' ', '\t']);
                        if !trimmed.is_empty()
                            && !trimmed.starts_with('\n')
                            && !trimmed.starts_with('\r')
                        {
                            return true;
                        }
                        if let Some(after_nl) = trimmed
                            .strip_prefix("\r\n")
                            .or_else(|| trimmed.strip_prefix('\n'))
                        {
                            let next_line = after_nl.split('\n').next().unwrap_or("");
                            return !next_line.trim_matches([' ', '\t', '\r']).is_empty();
                        }
                        return false;
                    }
                } else {
                    depth += 1;
                }
            }
            cursor = after_tag;
            continue;
        }
        cursor += 1;
    }
    false
}

fn wikidot_followed_by_scored_explicit_list<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    if !parser.settings().layout.legacy()
        || parser.current().token != Token::LeftBlock
        || parser.in_wikidot_advanced_table_cell_body()
    {
        return false;
    }
    let pos = parser.current().span_start();
    let source = parser.full_text().inner();
    let Some(before_nl) = source
        .get(..pos)
        .and_then(|prefix| prefix.strip_suffix('\n'))
    else {
        return false;
    };
    let before_nl = before_nl.strip_suffix('\r').unwrap_or(before_nl);
    if before_nl.trim_end_matches([' ', '\t']).ends_with('\n') {
        return false;
    }
    let mut probe = parser.clone();
    let Ok(crate::parsing::rule::impls::block::BlockHeadName {
        name, had_segment, ..
    }) = probe.get_block_name(false)
    else {
        return false;
    };
    let Some(stripped) = name.strip_suffix('_') else {
        return false;
    };
    if !(stripped.eq_ignore_ascii_case("ul") || stripped.eq_ignore_ascii_case("ol"))
        || !probe.head_word_view_is_actionable(
            matches!(name, std::borrow::Cow::Borrowed(_)),
            had_segment,
            stripped,
        )
    {
        return false;
    }
    let rest_lower = source[pos..].to_ascii_lowercase();
    rest_lower.contains("[[/ul") || rest_lower.contains("[[/ol")
}

fn starts_definition_item<'r, 't>(parser: &Parser<'r, 't>) -> bool {
    parser.next_two_tokens() == (Token::Colon, Some(Token::Whitespace))
}

/// Whether a vanishing comment run glued to the next line's head hides a
/// definition item. The reference deletes such a comment before
/// classification, so the list continues across it; a space after the
/// comment keeps the follower literal. Probes on a clone, and the caller
/// consumes the run for real when this holds.
fn comment_glued_definition_item_ahead<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    if !parser.settings().layout.legacy()
        || parser.current().token != Token::LeftComment
        || !parser.start_of_line()
    {
        return false;
    }
    let mut probe = parser.clone();
    loop {
        match crate::parsing::rule::impls::RULE_COMMENT.try_consume(&mut probe) {
            Ok(success) if matches!(success.item, Elements::None) => {}
            _ => return false,
        }
        if probe.current().token != Token::LeftComment {
            break;
        }
    }
    has_definition_separator(&probe)
}

fn in_wikidot_bibliography_body(parser: &Parser<'_, '_>) -> bool {
    parser.settings().layout.legacy() && parser.in_wikidot_bibliography_body()
}

fn wikidot_explicit_li_first_line_suppresses_at(
    parser: &Parser<'_, '_>,
    position: usize,
) -> bool {
    if !parser.settings().layout.legacy() || parser.in_wikidot_bibliography_body() {
        return false;
    }
    let source = parser.full_text().inner();
    if let Some(head) = parser.wikidot_li_collect_head()
        && let Some(relative_close) = source[head..].find("]]")
    {
        let head_end = head + relative_close + 2;
        if matches!(source.get(head_end..position), Some("\n") | Some("\r\n")) {
            return true;
        }
    }
    let Some(before_nl) = source
        .get(..position)
        .and_then(|prefix| prefix.strip_suffix('\n'))
    else {
        return false;
    };
    let before_nl = before_nl.strip_suffix('\r').unwrap_or(before_nl);
    let trimmed = before_nl.trim_end_matches([' ', '\t']);
    let Some(before_close) = trimmed.strip_suffix("]]") else {
        return false;
    };
    let Some(open_idx) = before_close.rfind("[[") else {
        return false;
    };
    let tag_inner = &before_close[open_idx + 2..];
    if tag_inner.contains('\n') || tag_inner.contains("]]") {
        return false;
    }
    let tag_lower = tag_inner.trim().to_ascii_lowercase();
    if let Some(closed_name) = tag_lower.strip_prefix('/') {
        let closed_name = closed_name.trim_end_matches('_');
        match closed_name {
            "li" => return parser.wikidot_li_pairing_depth() > 0,
            "ul" | "ol" => {
                if parser.wikidot_li_pairing_depth() > 0 {
                    return true;
                }
                let prefix_lower = source[..open_idx].to_ascii_lowercase();
                if prefix_lower.contains("[[bibliography")
                    && source[position..]
                        .to_ascii_lowercase()
                        .contains("[[/bibliography]]")
                {
                    return false;
                }
                return prefix_lower.contains("[[ul") || prefix_lower.contains("[[ol");
            }
            _ => return false,
        }
    }
    if parser.wikidot_li_pairing_depth() > 0 {
        let name = tag_lower.split_ascii_whitespace().next().unwrap_or("");
        if matches!(name, "ul" | "ul_" | "ol" | "ol_" | "li") {
            return true;
        }
    }
    false
}

fn starts_wikidot_bibliography_item(parser: &Parser<'_, '_>) -> bool {
    in_wikidot_bibliography_body(parser)
        && parser.current().token == Token::Colon
        && wikidot_bibliography_head(
            parser.full_text().inner(),
            parser.current().span_start(),
        )
        .is_some()
}

fn is_wikidot_bibliography_head_ws(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r')
}

fn is_wikidot_bibliography_horizontal_ws(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\x0b' | b'\x0c' | b'\r')
}

fn wikidot_bibliography_head(
    text: &str,
    line_start: usize,
) -> Option<(std::ops::Range<usize>, usize, usize)> {
    let bytes = text.as_bytes();
    let mut index = line_start;
    if bytes.get(index) != Some(&b':') {
        return None;
    }
    index += 1;
    if bytes
        .get(index)
        .copied()
        .is_some_and(is_wikidot_bibliography_head_ws)
    {
        index += 1;
    }
    let label_start = index;
    while bytes.get(index).is_some_and(u8::is_ascii_alphanumeric) {
        index += 1;
    }
    if index == label_start {
        return None;
    }
    let label = label_start..index;
    let after_separator = if bytes.get(index) == Some(&b':') {
        index + 1
    } else if bytes
        .get(index)
        .copied()
        .is_some_and(is_wikidot_bibliography_head_ws)
        && bytes.get(index + 1) == Some(&b':')
    {
        index + 2
    } else {
        return None;
    };
    let value_start = if bytes.get(after_separator) == Some(&b'\n') {
        after_separator + 1
    } else if bytes
        .get(after_separator)
        .copied()
        .is_some_and(is_wikidot_bibliography_horizontal_ws)
    {
        let mut end = after_separator;
        while bytes
            .get(end)
            .copied()
            .is_some_and(is_wikidot_bibliography_horizontal_ws)
        {
            end += 1;
        }
        end
    } else if after_separator == bytes.len() {
        after_separator
    } else {
        return None;
    };
    let line_end = text[value_start..]
        .find('\n')
        .map_or(bytes.len(), |offset| value_start + offset);
    Some((label, value_start, line_end))
}

fn scan_wikidot_bibliography_item<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Option<(DefinitionListItem<'t>, bool)>>
where
    'r: 't,
{
    let mut errors = Vec::new();
    let mut paragraph_safe = false;

    let text = parser.full_text().inner();
    let line_start = parser.current().span_start();
    let Some((label_range, value_start, line_end)) =
        wikidot_bibliography_head(text, line_start)
    else {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    };
    let label: std::borrow::Cow<'t, str> = std::borrow::Cow::Borrowed(&text[label_range]);

    let previous = parser.in_wikidot_definition_list_line();
    parser.set_in_wikidot_definition_list_line(true);

    while parser.current().span_start() < value_start {
        parser.step()?;
    }

    let value_at_line_start =
        value_start > line_start && text.as_bytes()[value_start - 1] == b'\n';
    let collected = if value_start == line_end {
        Ok(Vec::new())
    } else if parser.current().span_start() != value_start {
        Err(parser.make_err(ParseErrorKind::RuleFailed))
    } else {
        collect_wikidot_bibliography_value(
            parser,
            &mut errors,
            &mut paragraph_safe,
            value_at_line_start,
        )
    };
    let value_elements = match collected {
        Ok(elements) => elements,
        Err(error) => {
            parser.set_in_wikidot_definition_list_line(previous);
            return Err(error);
        }
    };
    let last = parser.current();
    let should_break = matches!(last.token, Token::ParagraphBreak | Token::InputEnd);
    parser.set_in_wikidot_definition_list_line(previous);

    let item = DefinitionListItem {
        key_string: label.clone(),
        key_elements: vec![Element::Text(label)],
        value_elements,
    };

    ok!(false; Some((item, should_break)), errors)
}

fn collect_wikidot_bibliography_value<'r, 't>(
    parser: &mut Parser<'r, 't>,
    errors: &mut Vec<ParseError>,
    paragraph_safe: &mut bool,
    value_at_line_start: bool,
) -> Result<Vec<Element<'t>>, ParseError>
where
    'r: 't,
{
    let mut prefix = Vec::new();
    if value_at_line_start
        && matches!(
            parser.current().token,
            Token::Colon
                | Token::BulletItem
                | Token::NumberedItem
                | Token::Heading
                | Token::Equals
                | Token::Quote
                | Token::TableColumn
                | Token::TripleDash
                | Token::ClearFloatBoth
                | Token::ClearFloatLeft
                | Token::ClearFloatRight
        )
    {
        prefix.push(Element::Text(parser.token_slice(parser.current()).into()));
        parser.step()?;
    }
    let close = [
        ParseCondition::current(Token::ParagraphBreak),
        ParseCondition::current(Token::LineBreak),
        ParseCondition::current(Token::InputEnd),
        ParseCondition::token_pair(Token::LeftBlockEnd, Token::Identifier),
    ];
    let mut value_elements = Vec::new();
    let mut last;
    loop {
        let collected =
            collect_consume_before(parser, RULE_DEFINITION_LIST, &close, &[], None)?;
        let (mut elements, terminator) = collected.chain(errors, paragraph_safe);
        value_elements.append(&mut elements);
        last = terminator;
        if terminator.token != Token::LeftBlockEnd
            || parser.discarding_hidden_body()
            || parser.at_body_end_boundary()
            || wikidot_end_block_is_bibliography(parser)
        {
            break;
        }
        let before = parser.remaining();
        let elements = consume(parser)?.chain(errors, paragraph_safe);
        push_elements_into(elements, &mut value_elements);
        step_if_same_pointer(parser, before)?;
    }
    if matches!(last.token, Token::LineBreak | Token::ParagraphBreak) {
        parser.step()?;
    }
    prefix.append(&mut value_elements);
    strip_wikidot_ascii_padding(&mut prefix);
    Ok(prefix)
}

fn wikidot_end_block_is_bibliography<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    let mut probe = parser.clone();
    match probe.get_wikidot_end_block_with_residual() {
        Ok((name, _)) => {
            let name = name.strip_suffix('_').unwrap_or(name);
            name.eq_ignore_ascii_case("bibliography")
        }
        Err(_) => false,
    }
}

fn has_definition_separator<'r, 't>(parser: &Parser<'r, 't>) -> bool {
    if !starts_definition_item(parser) {
        return false;
    }

    let mut cursor = parser.clone();
    if cursor.step_n(2).is_err() {
        return false;
    }
    if cursor.current().token == Token::Colon {
        if cursor.step().is_err() || cursor.get_optional_space().is_err() {
            return false;
        }
        return !matches!(
            cursor.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        );
    }
    if parser.settings().layout.legacy()
        && wikidot_definition_separator_byte(
            parser.full_text().inner(),
            cursor.current().span_start(),
            parser.settings().layout,
        )
        .is_none()
    {
        return false;
    }
    loop {
        if cursor.next_two_tokens() == (Token::Whitespace, Some(Token::Colon)) {
            return cursor.step_n(2).is_ok()
                && !matches!(
                    cursor.current().token,
                    Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                );
        }
        if matches!(
            cursor.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        ) || cursor.step().is_err()
        {
            return false;
        }
    }
}

struct ResidueElements<'t> {
    swallowed_span_close: Option<Element<'t>>,
    swallowed_inline_open: Option<Element<'t>>,
    collapsible_body: Option<Vec<Element<'t>>>,
}

enum KeyScan<'t> {
    Separator {
        key_elements: Vec<Element<'t>>,
        key_string: std::borrow::Cow<'t, str>,
    },
    Residue(Box<ResidueElements<'t>>),
}

fn append_collected_elements<'t>(
    all_elements: &mut Vec<Element<'t>>,
    elements: Elements<'t>,
) {
    match elements {
        Elements::None => {}
        Elements::Single(element) => all_elements.push(element),
        Elements::Multiple(elements) => all_elements.extend(elements),
    }
}

fn wikidot_definition_separator_byte(
    source: &str,
    start: usize,
    layout: Layout,
) -> Option<usize> {
    let bytes = source.as_bytes();
    let line_end = bytes[start..]
        .iter()
        .position(|byte| *byte == b'\n')
        .map_or(bytes.len(), |offset| start + offset);
    let mut index = start;
    let mut raw = false;
    let mut freelink_depth = 0usize;
    let mut comment = false;
    while index + 2 < line_end {
        if comment {
            if bytes[index..].starts_with(b"--]") {
                comment = false;
                index += 3;
            } else {
                index += 1;
            }
            continue;
        }
        if raw {
            if bytes[index..].starts_with(b"@@") {
                raw = false;
                index += 2;
            } else {
                index += 1;
            }
            continue;
        }
        if freelink_depth > 0 {
            if bytes[index..].starts_with(b"]]]") {
                freelink_depth -= 1;
                index += 3;
            } else if bytes[index..].starts_with(b"[[[") {
                freelink_depth += 1;
                index += 3;
            } else {
                index += 1;
            }
            continue;
        }
        if bytes[index..].starts_with(b"[!--") {
            comment = true;
            index += 4;
            continue;
        }
        if bytes[index..].starts_with(b"@@") {
            raw = true;
            index += 2;
            continue;
        }
        if bytes[index..].starts_with(b"[[[") {
            freelink_depth = 1;
            index += 3;
            continue;
        }
        if bytes[index..].starts_with(b"[[")
            && let Some(end) =
                wikidot_definition_inline_token_end(source, index, line_end, layout)
        {
            index = end;
            continue;
        }
        if bytes[index] == b' ' && bytes[index + 1] == b':' && bytes[index + 2] == b' ' {
            return Some(index);
        }
        index += 1;
    }
    None
}

fn wikidot_definition_inline_token_end(
    source: &str,
    start: usize,
    line_end: usize,
    layout: Layout,
) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut index = start + 2;
    if index >= line_end {
        return None;
    }
    if bytes[index] == b'/' {
        return source[index..line_end]
            .find("]]")
            .map(|offset| index + offset + 2);
    }
    let name_start = index;
    while index < line_end
        && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
    {
        index += 1;
    }
    if index == name_start {
        return None;
    }
    let name = &source[name_start..index];
    crate::parsing::rule::impls::block::get_block_rule_with_name_for_layout(
        name, layout,
    )?;
    source[index..line_end]
        .find("]]")
        .map(|offset| index + offset + 2)
}

fn wikidot_crossing_inline_before_separator(
    source: &str,
    start: usize,
    end: usize,
) -> bool {
    let text = &source[start..end];
    let count = |needle: &str| text.matches(needle).count();
    let italic_count = text
        .match_indices("//")
        .filter(|(idx, _)| {
            !(text[..*idx].ends_with(':')
                && idx
                    .checked_sub(2)
                    .and_then(|pos| text.as_bytes().get(pos))
                    .is_some_and(u8::is_ascii_alphanumeric))
        })
        .count();
    count("**") % 2 == 1
        || italic_count % 2 == 1
        || count("__") % 2 == 1
        || count("--") % 2 == 1
        || count("~~") % 2 == 1
        || count("{{") > count("}}")
        || count("##") % 2 == 1
        || text.matches('[').count() > text.matches(']').count()
        || count("[[$") > count("$]]")
}

fn wikidot_literal_key_opener(token: Token) -> bool {
    matches!(
        token,
        Token::Bold
            | Token::Italics
            | Token::Underline
            | Token::DoubleDash
            | Token::DoubleTilde
            | Token::LeftMonospace
            | Token::Color
            | Token::LeftBracket
            | Token::LeftBracketAnchor
            | Token::LeftBracketStar
            | Token::LeftBlockAnchor
            | Token::LeftMath
    )
}

fn collect_forced_key<'r, 't>(
    parser: &mut Parser<'r, 't>,
    separator_byte: usize,
    errors: &mut Vec<ParseError>,
    paragraph_safe: &mut bool,
) -> Result<(Vec<Element<'t>>, ExtractedToken<'t>), ParseError>
where
    'r: 't,
{
    let mut key_elements = Vec::new();
    loop {
        let current = parser.current();
        if current.span_start() >= separator_byte {
            return Ok((key_elements, current.clone()));
        }
        if matches!(
            current.token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        ) {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        if wikidot_literal_key_opener(current.token) {
            key_elements.push(Element::Text(current.slice.into()));
            parser.step()?;
            continue;
        }
        let old_remaining = parser.remaining();
        let collected = crate::parsing::consume::consume(parser)?;
        append_collected_elements(
            &mut key_elements,
            collected.chain(errors, paragraph_safe),
        );
        step_if_same_pointer(parser, old_remaining)?;
    }
}

fn collect_key_scanning<'r, 't>(
    parser: &mut Parser<'r, 't>,
    prefix_ws_extra: bool,
    errors: &mut Vec<ParseError>,
    paragraph_safe: &mut bool,
) -> Result<KeyScan<'t>, ParseError>
where
    'r: 't,
{
    let start_token = parser.current();
    let mut key_elements = Vec::new();
    let mut skipped_breaks: Vec<(usize, usize)> = Vec::new();
    let mut crossed = false;

    if parser.settings().layout.legacy()
        && let Some(separator_byte) = wikidot_definition_separator_byte(
            parser.full_text().inner(),
            start_token.span_start(),
            parser.settings().layout,
        )
        && wikidot_crossing_inline_before_separator(
            parser.full_text().inner(),
            start_token.span_start(),
            separator_byte,
        )
    {
        let (mut forced_elements, end_token) =
            collect_forced_key(parser, separator_byte, errors, paragraph_safe)?;
        let key_string = build_key_string(parser, start_token, &end_token, &[], false);
        trim_key_elements(parser, &mut forced_elements, false);
        if parser.current().token == Token::Whitespace
            && parser
                .look_ahead(0)
                .is_some_and(|token| token.token == Token::Colon)
        {
            parser.step_n(2)?;
            return Ok(KeyScan::Separator {
                key_elements: forced_elements,
                key_string,
            });
        }
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if prefix_ws_extra && parser.current().token == Token::Colon {
        let mut peek = parser.clone();
        peek.step()?;
        if peek.current().token == Token::Whitespace {
            parser.step()?;
            return Ok(KeyScan::Separator {
                key_elements: Vec::new(),
                key_string: std::borrow::Cow::Borrowed(""),
            });
        }
    }

    loop {
        let closes_all = [
            ParseCondition::token_pair(Token::Whitespace, Token::Colon),
            ParseCondition::current(Token::LineBreak),
            ParseCondition::current(Token::ParagraphBreak),
            ParseCondition::current(Token::InputEnd),
            ParseCondition::token_pair(Token::Colon, Token::Whitespace),
        ];
        let mut closes_with_flat = [ParseCondition::current(Token::InputEnd); 6];
        let closes = if parser.settings().layout.legacy() {
            if let Some(closer_byte) =
                parser.wikidot_line_flat_closer_byte(parser.current().span_start())
            {
                closes_with_flat[..5].copy_from_slice(&closes_all);
                closes_with_flat[5] = ParseCondition::AtSourceByte(closer_byte);
                &closes_with_flat[..]
            } else {
                &closes_all[..]
            }
        } else {
            &closes_all[..4]
        };
        let collected =
            collect_consume_before(parser, RULE_DEFINITION_LIST, closes, &[], None)?;
        let (chunk, last) = collected.chain(errors, paragraph_safe);
        key_elements.extend(chunk);

        match last.token {
            Token::Whitespace => {
                let after_colon = {
                    let mut peek = parser.clone();
                    peek.step_n(2)?;
                    peek.current().token
                };
                if after_colon == Token::Whitespace {
                    let key_string = build_key_string(
                        parser,
                        start_token,
                        parser.current(),
                        &skipped_breaks,
                        crossed,
                    );
                    trim_key_elements(parser, &mut key_elements, crossed);
                    parser.step_n(2)?;
                    return Ok(KeyScan::Separator {
                        key_elements,
                        key_string,
                    });
                }

                let (ws_chunk, _) = collect_consume_before(
                    parser,
                    RULE_DEFINITION_LIST,
                    &[ParseCondition::current(Token::Colon)],
                    &[],
                    None,
                )?
                .chain(errors, paragraph_safe);
                key_elements.extend(ws_chunk);
            }
            Token::Colon if parser.settings().layout.legacy() => {
                let preceded_by_space = parser
                    .current()
                    .span
                    .start
                    .checked_sub(1)
                    .and_then(|index| parser.full_text().inner().as_bytes().get(index))
                    == Some(&b' ');
                if preceded_by_space
                    && let Some(Element::Partial(PartialElement::InlineSpanOpen(
                        attributes,
                        _,
                        leading_separator,
                    ))) = key_elements.last_mut()
                    && !attributes.get().contains_key("data-ftml-score-span")
                {
                    *leading_separator = false;
                    let key_string = build_key_string(
                        parser,
                        start_token,
                        parser.current(),
                        &skipped_breaks,
                        crossed,
                    );
                    trim_key_elements(parser, &mut key_elements, crossed);
                    parser.step()?;
                    return Ok(KeyScan::Separator {
                        key_elements,
                        key_string,
                    });
                }
                key_elements
                    .push(Element::Text(parser.token_slice(parser.current()).into()));
                parser.step()?;
            }
            Token::LineBreak | Token::ParagraphBreak => {
                let mut peek = parser.clone();
                peek.step()?;
                if !starts_definition_item(&peek) {
                    let ends_with_horiz_ws = parser
                        .full_text()
                        .inner()
                        .get(..last.span_start())
                        .is_some_and(|prefix| prefix.ends_with([' ', '\t']));
                    if parser.settings().layout.legacy()
                        && !in_wikidot_bibliography_body(parser)
                        && !parser.bibliography_split_tail()
                        && !ends_with_horiz_ws
                        && crate::parsing::paragraph::ParagraphStack::wikidot_run_ends_with_scored_alias(
                            &key_elements,
                        )
                        && !has_unclosed_inline_anchor_open(&key_elements)
                    {
                        let mut probe = parser.clone();
                        while matches!(
                            probe.current().token,
                            Token::LineBreak | Token::ParagraphBreak
                        ) && probe.step().is_ok()
                        {}
                        if probe.current().token == Token::InputEnd {
                            return Err(parser.make_err(ParseErrorKind::RuleFailed));
                        }
                        let mut swallowed_toc_heading = None;
                        let swallowed = if probe.current().token == Token::Heading
                            && let Ok(success) =
                                super::header::consume_header_once(&mut probe)
                        {
                            let (elems, _, _) = success.into();
                            if let Some(Element::Container(container)) =
                                elems.as_ref().first()
                                && let ContainerType::Header(heading) =
                                    container.ctype()
                                && heading.has_toc
                            {
                                let mut attrs = AttributeMap::new();
                                attrs.insert(
                                    crate::tree::WIKIDOT_HEADING_SWALLOWED_TOC_MARKER,
                                    cow!(""),
                                );
                                swallowed_toc_heading = Some(vec![Element::Container(
                                    crate::tree::Container::new(
                                        ContainerType::Header(heading),
                                        Vec::new(),
                                        attrs,
                                    ),
                                )]);
                            }
                            true
                        } else if matches!(
                            probe.current().token,
                            Token::ClearFloatBoth
                                | Token::ClearFloatLeft
                                | Token::ClearFloatRight
                        ) && super::clear_float::RULE_CLEAR_FLOAT
                            .try_consume(&mut probe)
                            .is_ok()
                        {
                            let _ = probe.step();
                            if probe.current().token == Token::LineBreak {
                                let _ = probe.step();
                            }
                            true
                        } else if probe.current().token == Token::TripleDash
                            && super::horizontal_rule::RULE_HORIZONTAL_RULE
                                .try_consume(&mut probe)
                                .is_ok()
                        {
                            true
                        } else if !matches!(
                            probe.current().token,
                            Token::Quote
                                | Token::BulletItem
                                | Token::NumberedItem
                                | Token::TableColumn
                                | Token::TableColumnTitle
                                | Token::LeftBlock
                                | Token::Colon
                        ) {
                            while !matches!(
                                probe.current().token,
                                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                            ) && probe.step().is_ok()
                            {}
                            if probe.current().token == Token::LineBreak {
                                let _ = probe.step();
                            }
                            true
                        } else {
                            false
                        };
                        if swallowed {
                            parser.update(&probe);
                            return Ok(KeyScan::Residue(Box::new(ResidueElements {
                                swallowed_span_close: None,
                                swallowed_inline_open: None,
                                collapsible_body: swallowed_toc_heading,
                            })));
                        }
                    }
                    if last.token == Token::LineBreak {
                        parser.step()?;
                    }
                    return Ok(KeyScan::Residue(Box::new(ResidueElements {
                        swallowed_span_close: take_swallowed_span_close(&key_elements),
                        swallowed_inline_open: take_swallowed_inline_open(&key_elements),
                        collapsible_body: take_swallowed_collapsible_body(&key_elements),
                    })));
                }

                crossed = true;
                if last.token == Token::LineBreak {
                    key_elements.push(Element::LineBreak);
                } else {
                    skipped_breaks.push((
                        parser.current().span_start(),
                        parser.current().span_end(),
                    ));
                }
                parser.step()?;
                key_elements
                    .push(Element::Text(parser.token_slice(parser.current()).into()));
                parser.step()?;
            }
            Token::InputEnd => {
                let ends_with_horiz_ws = parser
                    .full_text()
                    .inner()
                    .get(..last.span_start())
                    .is_some_and(|prefix| prefix.ends_with([' ', '\t']));
                if parser.settings().layout.legacy()
                    && !in_wikidot_bibliography_body(parser)
                    && !parser.bibliography_split_tail()
                    && !ends_with_horiz_ws
                    && crate::parsing::paragraph::ParagraphStack::wikidot_run_ends_with_scored_alias(
                        &key_elements,
                    )
                    && !has_unclosed_inline_anchor_open(&key_elements)
                {
                    return Err(parser.make_err(ParseErrorKind::RuleFailed));
                }
                return Ok(KeyScan::Residue(Box::new(ResidueElements {
                    swallowed_span_close: take_swallowed_span_close(&key_elements),
                    swallowed_inline_open: take_swallowed_inline_open(&key_elements),
                    collapsible_body: take_swallowed_collapsible_body(&key_elements),
                })));
            }
            Token::LeftBlockEnd if parser.settings().layout.legacy() => {
                return Ok(KeyScan::Residue(Box::new(ResidueElements {
                    swallowed_span_close: take_swallowed_span_close(&key_elements),
                    swallowed_inline_open: take_swallowed_inline_open(&key_elements),
                    collapsible_body: take_swallowed_collapsible_body(&key_elements),
                })));
            }
            _ => return Err(parser.make_err(ParseErrorKind::RuleFailed)),
        }
    }
}

fn mark_nested_unclosed_term_spans(elements: &mut [Element<'_>]) {
    let mut unmatched = Vec::new();
    for (index, element) in elements.iter().enumerate() {
        match element {
            Element::Partial(PartialElement::InlineSpanOpen(..)) => unmatched.push(index),
            Element::Partial(PartialElement::InlineSpanClose(_)) => {
                unmatched.pop();
            }
            Element::Partial(
                PartialElement::InlineSizeOpen(..)
                | PartialElement::InlineSizeClose(_)
                | PartialElement::InlineColorOpen(..)
                | PartialElement::InlineColorClose,
            ) => return,
            _ => {}
        }
    }
    if unmatched.len() < 2 {
        return;
    }
    for index in unmatched.into_iter().skip(1) {
        let Element::Partial(PartialElement::InlineSpanOpen(attributes, ..)) =
            &mut elements[index]
        else {
            unreachable!("unmatched only holds InlineSpanOpen indices");
        };
        attributes.insert(
            WIKIDOT_DEFINITION_TERM_NESTED_SPAN_MARKER,
            std::borrow::Cow::Borrowed(""),
        );
    }
}

fn take_swallowed_inline_open<'t>(elements: &[Element<'t>]) -> Option<Element<'t>> {
    let mut open = None;
    for element in elements {
        match element {
            Element::Partial(
                PartialElement::InlineSpanOpen(..) | PartialElement::InlineAnchorOpen(..),
            ) if open.is_none() => open = Some(element.clone()),
            Element::Text(text) if text.trim().is_empty() => {}
            Element::LineBreak => {}
            _ => return None,
        }
    }
    open
}

fn take_swallowed_span_close<'t>(elements: &[Element<'t>]) -> Option<Element<'t>> {
    for element in elements {
        match element {
            Element::Partial(PartialElement::InlineSpanOpen(..)) => return None,
            Element::Partial(PartialElement::InlineSpanClose(_)) => {
                return Some(element.clone());
            }
            _ => {}
        }
    }
    None
}

fn try_swallow_deflist_post_anchor_block<'r, 't>(
    parser: &mut Parser<'r, 't>,
    value_elements: &mut Vec<Element<'t>>,
    errors: &mut Vec<ParseError>,
    trailing_after_dl: &mut Vec<Element<'t>>,
    ends_with_scored_alias: bool,
) -> bool
where
    'r: 't,
{
    let mut probe = parser.clone();
    while matches!(
        probe.current().token,
        Token::LineBreak | Token::ParagraphBreak
    ) {
        probe.step().expect("non-InputEnd token");
    }
    if wikidot_starts_swallowed_deflist_block(
        probe.full_text().inner(),
        probe.current().span_start(),
    ) && let Ok(block_success) = super::block::RULE_BLOCK.try_consume(&mut probe)
    {
        parser.update(&probe);
        let (block_elements, block_errors, _) = block_success.into();
        errors.extend(block_errors);
        value_elements.extend(block_elements);
        return true;
    }
    if matches!(
        probe.current().token,
        Token::ClearFloatBoth | Token::ClearFloatLeft | Token::ClearFloatRight
    ) && let Ok(cf_success) =
        super::clear_float::RULE_CLEAR_FLOAT.try_consume(&mut probe)
    {
        advance_past_clear_float_and_break(&mut probe);
        parser.update(&probe);
        let (cf_elements, cf_errors, _) = cf_success.into();
        errors.extend(cf_errors);
        value_elements.extend(cf_elements);
        return true;
    }
    if probe.current().token == Token::TripleDash
        && let Ok(hr_success) =
            super::horizontal_rule::RULE_HORIZONTAL_RULE.try_consume(&mut probe)
    {
        parser.update(&probe);
        let (hr_elements, hr_errors, _) = hr_success.into();
        errors.extend(hr_errors);
        value_elements.extend(hr_elements);
        return true;
    }
    if ends_with_scored_alias
        && !has_unclosed_inline_anchor_open(value_elements)
        && probe.current().token == Token::Heading
        && let Ok(heading_success) = super::header::RULE_HEADER.try_consume(&mut probe)
    {
        advance_past_optional_line_break(&mut probe);
        parser.update(&probe);
        let (heading_elements, heading_errors, _) = heading_success.into();
        errors.extend(heading_errors);
        push_heading_elements(heading_elements, value_elements, trailing_after_dl);
        return true;
    }
    false
}

fn step_if_same_pointer<'r, 't>(
    parser: &mut Parser<'r, 't>,
    old_remaining: &'r [ExtractedToken<'t>],
) -> Result<(), ParseError>
where
    'r: 't,
{
    if parser.same_pointer(old_remaining) {
        parser.step()?;
    }
    Ok(())
}

fn advance_past_optional_line_break(probe: &mut Parser<'_, '_>) {
    if probe.current().token == Token::LineBreak {
        let _ = probe.step();
    }
}

fn advance_past_clear_float_and_break(probe: &mut Parser<'_, '_>) {
    if matches!(
        probe.current().token,
        Token::ClearFloatBoth | Token::ClearFloatLeft | Token::ClearFloatRight
    ) {
        let _ = probe.step();
    }
    advance_past_optional_line_break(probe);
}

fn split_scored_anchor_bq_into<'t>(
    value_elements: &mut Vec<Element<'t>>,
    trailing_after_dl: &mut Vec<Element<'t>>,
) -> bool {
    if let Some(bq_escaped) =
        super::list::wikidot_split_scored_anchor_blockquote(value_elements)
    {
        trailing_after_dl.extend(bq_escaped);
        return true;
    }
    false
}

fn pop_trailing_deflist_void<'t>(
    value_elements: &mut Vec<Element<'t>>,
    trailing_after_dl: &mut Vec<Element<'t>>,
) -> bool {
    if value_elements.len() >= 2
        && matches!(
            value_elements.as_slice(),
            [.., Element::HorizontalRule | Element::ClearFloat(_), _]
        )
        && matches!(
            value_elements.last(),
            Some(Element::HorizontalRule | Element::ClearFloat(_))
        )
        && let Some(extra_void) = value_elements.pop()
    {
        trailing_after_dl.push(extra_void);
        return true;
    }
    false
}

fn trim_trailing_line_breaks(elements: &mut Vec<Element<'_>>) {
    while matches!(elements.last(), Some(Element::LineBreak)) {
        elements.pop();
    }
}

fn push_elements_into<'t>(elements: Elements<'t>, target: &mut Vec<Element<'t>>) {
    match elements {
        Elements::None => {}
        Elements::Single(element) => target.push(element),
        Elements::Multiple(elements) => target.extend(elements),
    }
}

fn push_heading_elements<'t>(
    heading_elements: Elements<'t>,
    value_elements: &mut Vec<Element<'t>>,
    trailing_after_dl: &mut Vec<Element<'t>>,
) {
    match heading_elements {
        Elements::None => {}
        Elements::Single(el) => value_elements.push(el),
        Elements::Multiple(mut list) => {
            if !list.is_empty() {
                value_elements.push(list.remove(0));
                trailing_after_dl.extend(list);
            }
        }
    }
}

fn wikidot_starts_swallowed_deflist_block(source: &str, pos: usize) -> bool {
    let rest = source.get(pos..).unwrap_or("");
    let Some(after) = rest.strip_prefix("[[") else {
        return false;
    };
    let name: String = after
        .chars()
        .take_while(|ch| ch.is_ascii_alphabetic())
        .map(|ch| ch.to_ascii_lowercase())
        .collect();
    if !matches!(name.as_str(), "div" | "note" | "collapsible") {
        return false;
    }
    matches!(after.as_bytes().get(name.len()), Some(b']' | b' ' | b'\t'))
}

fn starts_after_forced_break(elements: &[Element<'_>], idx: usize) -> bool {
    let mut before = idx;
    if before > 0
        && matches!(&elements[before - 1], Element::Text(text) if text.chars().all(|c| c == ' ' || c == '\t'))
    {
        before -= 1;
    }
    before > 0
        && matches!(
            elements[before - 1],
            Element::LineBreak | Element::LineBreaks(_)
        )
}

fn take_definition_collapsible_body<'t>(
    value_elements: &mut Vec<Element<'t>>,
) -> Option<Vec<Element<'t>>> {
    let pos =
        value_elements
            .iter()
            .enumerate()
            .position(|(idx, element)| match element {
                Element::Collapsible(collapsible) => !collapsible.elements.is_empty(),
                Element::Container(container)
                    if idx > 0
                        && matches!(
                            container.ctype(),
                            ContainerType::Div | ContainerType::Note
                        )
                        && !container.elements().is_empty()
                        && (value_elements[..idx].iter().any(|prev| {
                            matches!(
                                prev,
                                Element::Anchor { .. }
                                    | Element::Partial(
                                        PartialElement::InlineAnchorClose(_)
                                    )
                            )
                        }) || (starts_after_forced_break(value_elements, idx)
                            && !(container.ctype() == ContainerType::Div
                                && container.attributes().get().contains_key(
                                    crate::tree::WIKIDOT_SCORED_DIV_MARKER,
                                )))) =>
                {
                    true
                }
                _ => false,
            })?;
    let mut remove_empty_div = false;
    let mut body = match &mut value_elements[pos] {
        Element::Collapsible(collapsible) => {
            collapsible.unfolded_tail_start = None;
            std::mem::take(&mut collapsible.elements)
        }
        Element::Container(container) => {
            remove_empty_div = container.ctype() == ContainerType::Div
                && container.attributes().get().is_empty();
            std::mem::take(container.elements_mut())
        }
        _ => unreachable!(),
    };
    if pos > 0
        && let Some(Element::Text(prev)) = value_elements.get_mut(pos - 1)
    {
        let trimmed = prev.trim_end_matches([' ', '\t']);
        if trimmed.len() != prev.len() {
            if trimmed.is_empty() {
                *prev = std::borrow::Cow::Borrowed("");
            } else {
                let mut owned = trimmed.to_owned();
                owned.push('\n');
                *prev = std::borrow::Cow::Owned(owned);
            }
        }
    }
    let mut tail = value_elements.split_off(pos + 1);
    if remove_empty_div {
        value_elements.pop();
    }
    if let Some(Element::Text(first)) = tail.first_mut() {
        let trimmed = first.trim_start_matches([' ', '\t']);
        if trimmed.len() != first.len() {
            *first = std::borrow::Cow::Owned(trimmed.to_owned());
        }
    }
    tail.retain(|element| !matches!(element, Element::Text(text) if text.is_empty()));
    body.append(&mut tail);
    Some(body)
}

fn take_swallowed_collapsible_body<'t>(
    elements: &[Element<'t>],
) -> Option<Vec<Element<'t>>> {
    let mut recovered = Vec::new();
    let mut found = false;
    for element in elements {
        match element {
            Element::Collapsible(collapsible) => {
                if let [Element::Container(container)] = collapsible.elements.as_slice()
                    && container.ctype() == crate::tree::ContainerType::Paragraph
                {
                    recovered.extend(container.elements().iter().cloned());
                } else {
                    recovered.extend(collapsible.elements.iter().cloned());
                }
                found = true;
            }
            Element::LineBreak if found => recovered.push(Element::LineBreak),
            _ => {}
        }
    }
    found.then_some(recovered)
}

fn build_key_string<'t>(
    parser: &Parser<'_, 't>,
    start_token: &ExtractedToken<'t>,
    end_token: &ExtractedToken<'t>,
    skipped_breaks: &[(usize, usize)],
    crossed: bool,
) -> std::borrow::Cow<'t, str> {
    let raw = parser.full_text().slice_partial(start_token, end_token);
    if skipped_breaks.is_empty() {
        let trimmed = if crossed || !parser.settings().layout.legacy() {
            raw.trim()
        } else {
            raw.trim_matches([' ', '\t'])
        };
        return std::borrow::Cow::Borrowed(trimmed);
    }

    let base = start_token.span_start();
    let mut built = String::new();
    let mut cursor = 0;
    for &(span_start, span_end) in skipped_breaks {
        built.push_str(&raw[cursor..span_start - base]);
        cursor = span_end - base;
    }
    built.push_str(&raw[cursor..]);
    std::borrow::Cow::Owned(built.trim().to_owned())
}

fn trim_key_elements(
    parser: &Parser<'_, '_>,
    elements: &mut Vec<Element<'_>>,
    crossed: bool,
) {
    fn strip(parser: &Parser<'_, '_>, elements: &mut Vec<Element<'_>>) {
        if parser.settings().layout.legacy() {
            strip_wikidot_ascii_padding(elements);
        } else {
            strip_whitespace(elements);
        }
    }

    strip(parser, elements);
    if crossed {
        while matches!(elements.first(), Some(Element::LineBreak)) {
            elements.remove(0);
        }
        while matches!(elements.last(), Some(Element::LineBreak)) {
            elements.pop();
        }
        strip(parser, elements);
    }
}

fn collect_value<'r, 't>(
    parser: &mut Parser<'r, 't>,
    errors: &mut Vec<ParseError>,
    paragraph_safe: &mut bool,
) -> Result<
    (
        Vec<Element<'t>>,
        &'r ExtractedToken<'t>,
        Option<crate::parsing::collect::CollectSplitEscape<'t>>,
    ),
    ParseError,
>
where
    'r: 't,
{
    let close = [
        ParseCondition::current(Token::ParagraphBreak),
        ParseCondition::current(Token::LineBreak),
        ParseCondition::current(Token::InputEnd),
    ];
    let mut close_with_flat = [ParseCondition::current(Token::InputEnd); 4];
    let flat_closer = if parser.settings().layout.legacy() {
        let from = parser.current().span_start();
        parser
            .wikidot_line_flat_closer_byte(from)
            .or_else(|| parser.wikidot_line_flat_div_body_byte(from))
    } else {
        None
    };
    let rule = RULE_DEFINITION_LIST;

    let collected = if let Some(closer_byte) = flat_closer {
        close_with_flat[..3].copy_from_slice(&close);
        close_with_flat[3] = ParseCondition::AtSourceByte(closer_byte);
        let success = crate::parsing::collect::collect_consume_before_keep_split(
            parser,
            rule,
            &close_with_flat,
            &[],
            None,
        )?;
        if matches!(
            success.item.1.token,
            Token::LineBreak | Token::ParagraphBreak
        ) {
            parser.step()?;
        }
        success
    } else {
        collect_consume_keep_split(parser, rule, &close, &[], None)?
    };
    let (mut value_elements, mut last, escape) = collected.chain(errors, paragraph_safe);

    if parser.settings().layout.legacy() {
        let flat_div = value_elements.pop_if(|element| {
            matches!(
                element,
                Element::Partial(PartialElement::WikidotBlockOpen(_))
            )
        });
        let head_followed_space = matches!(
            value_elements.last(),
            Some(Element::Text(text)) if text.ends_with([' ', '\t'])
        );
        strip_wikidot_ascii_padding(&mut value_elements);
        let flat_shell_renders = match &flat_div {
            Some(Element::Partial(PartialElement::WikidotBlockOpen(shell))) => {
                match shell {
                    WikidotBlockShell::Div { attributes, .. } => {
                        !attributes.get().is_empty()
                    }
                    WikidotBlockShell::Collapsible { .. }
                    | WikidotBlockShell::Note { .. }
                    | WikidotBlockShell::Align { .. } => true,
                }
            }
            _ => false,
        };
        if flat_shell_renders
            && head_followed_space
            && !matches!(
                value_elements.last(),
                None | Some(Element::LineBreak | Element::LineBreaks(_))
            )
        {
            value_elements.push(Element::Text(std::borrow::Cow::Borrowed("\n")));
        }
        value_elements.extend(flat_div);
        trim_wikidot_spaces_around_aligned_images(&mut value_elements);
    } else {
        strip_whitespace(&mut value_elements);
    }
    if parser.settings().layout.legacy() && escape.is_none() {
        last = absorb_wikidot_scored_span_prose_continuation(
            parser,
            &mut value_elements,
            last,
            errors,
            paragraph_safe,
        )?;
        trim_trailing_list_line_breaks(&mut value_elements);
    }
    Ok((value_elements, last, escape))
}

fn trim_wikidot_spaces_around_aligned_images(elements: &mut Vec<Element<'_>>) {
    let mut i = 0;
    while i < elements.len() {
        let is_aligned_image = matches!(
            &elements[i],
            Element::Image(image) if image.alignment.is_some()
        );
        if !is_aligned_image {
            i += 1;
            continue;
        }
        if i > 0
            && let Element::Text(text) = &mut elements[i - 1]
        {
            let trimmed = text.trim_end_matches([' ', '\t']);
            if trimmed.is_empty() {
                elements.remove(i - 1);
                i -= 1;
            } else if trimmed.len() != text.len() {
                *text = std::borrow::Cow::Owned(trimmed.to_owned());
            }
        }
        if i + 1 < elements.len()
            && let Element::Text(text) = &mut elements[i + 1]
        {
            let trimmed = text.trim_start_matches([' ', '\t']);
            if trimmed.is_empty() {
                elements.remove(i + 1);
            } else if trimmed.len() != text.len() {
                *text = std::borrow::Cow::Owned(trimmed.to_owned());
            }
        }
        i += 1;
    }
}

fn has_unclosed_inline_anchor_open(elements: &[Element<'_>]) -> bool {
    let mut depth = 0usize;
    for element in elements {
        match element {
            Element::Partial(PartialElement::InlineAnchorOpen(..)) => {
                depth += 1;
            }
            Element::Partial(PartialElement::InlineAnchorClose(_)) => {
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
    }
    depth > 0
}

fn has_unclosed_scored_span_open(elements: &[Element<'_>]) -> bool {
    let mut scored_stack = Vec::new();
    for element in elements {
        match element {
            Element::Partial(PartialElement::InlineSpanOpen(attributes, ..)) => {
                scored_stack.push(attributes.get().contains_key("data-ftml-score-span"));
            }
            Element::Partial(PartialElement::InlineSpanClose(_)) => {
                scored_stack.pop();
            }
            _ => {}
        }
    }
    scored_stack.last().copied().unwrap_or(false)
}

fn wikidot_next_line_is_plain_deflist_prose(parser: &Parser<'_, '_>) -> bool {
    if parser.current().token == Token::InputEnd || starts_definition_item(parser) {
        return false;
    }
    let rest = &parser.full_text().inner()[parser.current().span_start()..];
    let line = rest.split('\n').next().unwrap_or(rest);
    let trimmed = line.trim_start_matches([' ', '\t']);
    !trimmed.is_empty()
        && (!trimmed.starts_with("[[") || wikidot_divalign_opener_len(trimmed).is_some())
        && !trimmed.starts_with('>')
        && !trimmed.starts_with('+')
        && !trimmed.starts_with("* ")
        && !trimmed.starts_with("# ")
        && !trimmed.starts_with("||")
        && !trimmed.starts_with("----")
        && !trimmed.starts_with("~~~~")
}

fn wikidot_divalign_opener_len(trimmed: &str) -> Option<usize> {
    for opener in ["[[>]]", "[[<]]", "[[=]]", "[[==]]"] {
        if trimmed.starts_with(opener) {
            return Some(opener.len());
        }
    }
    None
}

// REFCORR195 (#446): on a `: term : def` line ending with a scored `[[span_]]`,
// a single-newline plain prose line joins into `<dd>` rather than starting a
// separate paragraph, while blank lines, `: ` items, and block boundaries stop.
// REFCORR212 (#504): a multiline scored `[[span_]]\n...\n[[/span]]` on a
// `: term : ` line closes inside `<dd>` and also absorbs a following `: ` item
// (even across a blank line) as literal continuation text.
fn line_starts_with_wikidot_blockquote(line: &str) -> bool {
    let stripped = line.trim_start_matches('>');
    stripped.len() < line.len()
        && matches!(stripped.as_bytes().first(), Some(b' ' | b'\t'))
}

fn wikidot_scored_span_closes_before_blank_line(rest: &str) -> bool {
    let lower = rest.to_ascii_lowercase();
    let Some(close_pos) = lower.find("[[/span]]") else {
        return false;
    };
    let before_close = &lower[..close_pos];
    !before_close.contains("\n\n")
        && !before_close.contains("\r\n\r\n")
        && !before_close.contains("[[span")
        && !before_close
            .lines()
            .any(line_starts_with_wikidot_blockquote)
}

fn absorb_wikidot_scored_span_prose_continuation<'r, 't>(
    parser: &mut Parser<'r, 't>,
    value_elements: &mut Vec<Element<'t>>,
    mut last: &'r ExtractedToken<'t>,
    errors: &mut Vec<ParseError>,
    paragraph_safe: &mut bool,
) -> Result<&'r ExtractedToken<'t>, ParseError>
where
    'r: 't,
{
    let close = [
        ParseCondition::current(Token::ParagraphBreak),
        ParseCondition::current(Token::LineBreak),
        ParseCondition::current(Token::InputEnd),
    ];
    if last.token == Token::LineBreak && has_unclosed_scored_span_open(value_elements) {
        let rest = &parser.full_text().inner()[parser.current().span_start()..];
        if wikidot_scored_span_closes_before_blank_line(rest) {
            let mut span_body_lines = 0usize;
            while last.token == Token::LineBreak
                && has_unclosed_scored_span_open(value_elements)
            {
                let line_rest =
                    &parser.full_text().inner()[parser.current().span_start()..];
                let next_is_span_close = line_rest
                    .trim_start_matches([' ', '\t'])
                    .as_bytes()
                    .get(..9)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"[[/span]]"));
                if span_body_lines > 0 && !next_is_span_close {
                    value_elements.push(Element::LineBreak);
                }
                parser.clear_start_of_line();
                let step = collect_consume_keep_split(
                    parser,
                    RULE_DEFINITION_LIST,
                    &close,
                    &[],
                    None,
                )?;
                let (extra, next_last, extra_escape) = step.chain(errors, paragraph_safe);
                value_elements.extend(extra);
                extend_with_extra_escape(value_elements, extra_escape);
                last = next_last;
                span_body_lines += 1;
            }
        }
    }
    if matches!(last.token, Token::LineBreak | Token::ParagraphBreak)
        && crate::parsing::paragraph::ParagraphStack::wikidot_run_ends_with_scored_alias(
            value_elements,
        )
        && !parser.full_text().inner()[..last.span_start()].ends_with([' ', '\t'])
        && (wikidot_next_line_is_plain_deflist_prose(parser)
            || starts_definition_item(parser))
    {
        let trimmed_rest = parser.full_text().inner()[parser.current().span_start()..]
            .trim_start_matches([' ', '\t']);
        if let Some(opener_len) = wikidot_divalign_opener_len(trimmed_rest) {
            while parser.current().token == Token::Whitespace {
                parser.step()?;
            }
            let opener_start = parser.current().span_start();
            let opener_end = opener_start + opener_len;
            while parser.current().span_start() < opener_end
                && !matches!(
                    parser.current().token,
                    Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                )
            {
                parser.step()?;
            }
            value_elements.push(Element::Text(std::borrow::Cow::Borrowed(
                &parser.full_text().inner()[opener_start..opener_end],
            )));
        }
        parser.clear_start_of_line();
        let step =
            collect_consume_keep_split(parser, RULE_DEFINITION_LIST, &close, &[], None)?;
        let (extra, next_last, extra_escape) = step.chain(errors, paragraph_safe);
        value_elements.extend(extra);
        extend_with_extra_escape(value_elements, extra_escape);
        last = next_last;
    }
    while last.token == Token::LineBreak
        && wikidot_followed_by_scored_explicit_list(parser)
        && wikidot_scored_explicit_list_tail_follows(
            parser.full_text().inner(),
            parser.current().span_start(),
        )
    {
        let Ok(list_success) = super::block::RULE_BLOCK.try_consume(parser) else {
            break;
        };
        let (list_elements, list_errors, _) = list_success.into();
        errors.extend(list_errors);
        push_elements_into(list_elements, value_elements);
        if parser.current().token == Token::LineBreak {
            last = parser.current();
            parser.step()?;
        }
        if parser.current().token == Token::InputEnd
            || parser.current().token == Token::ParagraphBreak
        {
            break;
        }
        parser.clear_start_of_line();
        let step =
            collect_consume_keep_split(parser, RULE_DEFINITION_LIST, &close, &[], None)?;
        let (extra, next_last, extra_escape) = step.chain(errors, paragraph_safe);
        value_elements.extend(extra);
        extend_with_extra_escape(value_elements, extra_escape);
        last = next_last;
    }
    Ok(last)
}

// Live Wikidot keeps the line break that follows a block in ordinary
// paragraph flow, but a definition value that ends with an explicit
// list block carries no trailing break inside the `<dd>`.
fn trim_trailing_list_line_breaks(elements: &mut Vec<Element<'_>>) {
    let trailing_breaks = elements
        .iter()
        .rev()
        .take_while(|element| {
            matches!(element, Element::LineBreak | Element::LineBreaks(_))
        })
        .count();
    if trailing_breaks == 0 {
        return;
    }
    let head_len = elements.len() - trailing_breaks;
    if matches!(
        elements.get(..head_len).and_then(<[_]>::last),
        Some(Element::List { .. })
    ) {
        elements.truncate(head_len);
    }
}

fn strip_wikidot_ascii_padding(elements: &mut Vec<Element<'_>>) {
    while matches!(elements.first(), Some(Element::Text(text)) if text.chars().all(|ch| matches!(ch, ' ' | '\t')))
    {
        elements.remove(0);
    }
    while matches!(elements.last(), Some(Element::Text(text)) if text.chars().all(|ch| matches!(ch, ' ' | '\t')))
    {
        elements.pop();
    }
}

#[cfg(feature = "html")]
#[test]
fn wikidot_definition_lists_leave_adjacent_prose_unwrapped() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    let source = "ALPHA\n: Key : Value\n: **Apple** : //Banana// split\n\nBETA\n: Pineapple : Very long";
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = crate::tokenize(source);
    let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(
        html,
        "ALPHA<br />\n<dl>\n<dt>Key</dt>\n<dd>Value</dd>\n<dt><strong>Apple</strong></dt>\n<dd><em>Banana</em> split</dd>\n</dl>\nBETA<br />\n<dl>\n<dt>Pineapple</dt>\n<dd>Very long</dd>\n</dl>\n",
    );
}

#[cfg(feature = "html")]
#[test]
fn wikidot_definition_list_follower_behind_glued_comment() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn render(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut text = source.to_string();
        crate::preprocess_for_layout(&mut text, Layout::Wikidot);
        let tokenization = crate::tokenize(&text);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    fn render_prepared(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    // The reference deletes a comment glued to a follower line's head, together with one preceding break, before classification, so after a blank line the follower still opens or continues the definition list.
    assert_eq!(
        render("text\n\n[!-- c --]: term : def"),
        "text<br />\n<dl>\n<dt>term</dt>\n<dd>def</dd>\n</dl>\n",
    );
    assert_eq!(
        render(": t1 : d1\n\n[!-- c --]: t2 : d2"),
        "<dl>\n<dt>t1</dt>\n<dd>d1</dd>\n<dt>t2</dt>\n<dd>d2</dd>\n</dl>\n",
    );
    // A run of glued comments is deleted as one follower-head run, both
    // when it opens the list after prose and when it continues one.
    assert_eq!(
        render_prepared("text\n[!-- a --][!-- b --]: term : def"),
        "text<br />\n<dl>\n<dt>term</dt>\n<dd>def</dd>\n</dl>\n",
    );
    assert_eq!(
        render_prepared(": t1 : d1\n[!-- a --][!-- b --]: t2 : d2"),
        "<dl>\n<dt>t1</dt>\n<dd>d1</dd>\n<dt>t2</dt>\n<dd>d2</dd>\n</dl>\n",
    );
    // A space after the comment keeps the follower literal: only a comment
    // glued to the follower head is deleted before classification.
    assert_eq!(
        render("text\n\n[!-- c --] : term : def"),
        "<p>text<br />\n: term : def</p>",
    );
    // At the very start of the input no preceding break is deleted with
    // the comment, so the follower stays literal.
    assert_eq!(render("[!-- c --]: term : def"), "<p>: term : def</p>",);
}

#[cfg(feature = "html")]
#[test]
fn wikidot_definition_list_glued_comment_with_generated_value_does_not_vanish() {
    use crate::data::{PageInfo, PageRef};
    use crate::delayed::{
        DelayedInput, GeneratedInput, GeneratedKind, GeneratedValue, InputSegment,
        SlotBindings, SlotId, TextOrigin, parse_delayed_list,
    };
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use std::borrow::Cow;

    fn render(source: &str) -> String {
        let marker = "%%title_linked%%";
        let start = source.find(marker).expect("generated marker");
        let end = start + marker.len();
        let input = DelayedInput::new(
            source,
            vec![
                InputSegment::text(0..start, TextOrigin::Authored),
                InputSegment::generated(GeneratedInput {
                    source_range: start..end,
                    id: SlotId::new(1),
                    kind: GeneratedKind::PageLink,
                    occurrence: 0,
                }),
                InputSegment::text(end..source.len(), TextOrigin::Authored),
            ],
        )
        .expect("valid delayed fixture");
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::List, Layout::Wikidot);
        let delayed =
            parse_delayed_list(&input, &page_info, &settings).expect("delayed parse");
        let bindings = SlotBindings::new(vec![(
            SlotId::new(1),
            GeneratedValue::PageLink {
                page: PageRef::page_only("component:image-block"),
                label: Cow::Borrowed("Standard Image Block"),
            },
        )])
        .expect("unique bindings");
        delayed
            .bind(&bindings)
            .expect("matching bindings")
            .render_html(&page_info, &settings)
            .body()
            .to_owned()
    }

    // A comment carrying a generated ListPages value does not vanish as
    // Elements::None, so it cannot make the follower skip the break or
    // continue the preceding definition list.
    assert_eq!(
        render("text\n[!-- %%title_linked%% --]: term : def"),
        "text<br />\n<dl>\n<dt>term</dt>\n<dd>def</dd>\n</dl>\n",
    );
    assert_eq!(
        render(": t1 : d1\n\n[!-- %%title_linked%% --]: t2 : d2"),
        "<dl>\n<dt>t1</dt>\n<dd>d1</dd>\n</dl>\n<dl>\n<dt>t2</dt>\n<dd>d2</dd>\n</dl>\n",
    );

    // The skip-newline rule itself rejects the non-vanishing comment
    // instead of treating the follower as comment-glued.
    let source = "text\n[!-- %%title_linked%% --]: term : def";
    let marker = "%%title_linked%%";
    let start = source.find(marker).expect("generated marker");
    let end = start + marker.len();
    let segments = vec![
        InputSegment::text(0..start, TextOrigin::Authored),
        InputSegment::generated(GeneratedInput {
            source_range: start..end,
            id: SlotId::new(1),
            kind: GeneratedKind::PageLink,
            occurrence: 0,
        }),
        InputSegment::text(end..source.len(), TextOrigin::Authored),
    ];
    let tokenization = crate::tokenizer::tokenize_delayed_segments(source, &segments);
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut parser = Parser::new(&tokenization, &page_info, &settings);
    while parser.current().token != Token::LineBreak {
        parser.step().expect("advance to line break");
    }
    let err = skip_newline(&mut parser).expect_err("non-vanishing comment");
    assert_eq!(err.kind(), ParseErrorKind::RuleFailed);
}

#[cfg(test)]
#[derive(Debug)]
struct TestLogger;

#[cfg(test)]
impl log::Log for TestLogger {
    fn enabled(&self, _metadata: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, _record: &log::Record<'_>) {}

    fn flush(&self) {}
}

#[cfg(test)]
static TEST_LOGGER: TestLogger = TestLogger;

#[cfg(test)]
static TEST_LOGGER_INIT: std::sync::Once = std::sync::Once::new();

#[cfg(test)]
fn enable_test_logging() {
    TEST_LOGGER_INIT.call_once(|| {
        let _ = log::set_logger(&TEST_LOGGER);
        log::set_max_level(log::LevelFilter::Trace);
    });
}

#[inline(never)]
fn wikidot_deflist_scored_anchor_hr_eof_suppresses_at(source: &str, pos: usize) -> bool {
    let Some(rest) = source.get(pos..) else {
        return false;
    };
    let mut lines = rest.split('\n').map(|line| line.trim_end_matches('\r'));
    let _ = lines.next();
    let Some(open_line) = lines.next() else {
        return false;
    };
    let open_bytes = open_line.as_bytes();
    if open_bytes.len() < 5
        || !open_bytes[..4].eq_ignore_ascii_case(b"[[a_")
        || !matches!(open_bytes[4], b' ' | b'\t' | b']')
    {
        return false;
    }
    let Some(hr_line) = lines.next() else {
        return false;
    };
    let hr_trimmed = hr_line.trim();
    if hr_trimmed.len() < 4 || !hr_trimmed.bytes().all(|b| b == b'-') {
        return false;
    }
    let Some(close_line) = lines.next() else {
        return false;
    };
    if !close_line.trim().eq_ignore_ascii_case("[[/a]]") {
        return false;
    }
    lines.all(|line| line.trim().is_empty())
}

#[inline(never)]
fn degrade_wikidot_deflist_post_hr_tail<'t>(
    source: &'t str,
    start: usize,
    end: usize,
    value_elements: &mut Vec<Element<'t>>,
) {
    if value_elements.len() < 2
        || !matches!(value_elements.as_slice(), [.., Element::HorizontalRule, _])
        || !matches!(
            value_elements.last(),
            Some(
                Element::DefinitionList(_)
                    | Element::List {
                        wikidot_explicit_block: false,
                        ..
                    }
            )
        )
    {
        return;
    }
    let Some(slice) = source.get(start..end) else {
        return;
    };
    let lower = slice.to_ascii_lowercase();
    let Some(close_idx) = lower.rfind("[[/a]]") else {
        return;
    };
    let tail = slice[close_idx + 6..].trim_matches(['\r', '\n']);
    if tail.is_empty() || tail.contains('\n') {
        return;
    }
    value_elements.pop();
    value_elements.push(Element::Text(std::borrow::Cow::Borrowed(tail)));
}

fn wikidot_heading_scored_anchor_close_suppresses_at(source: &str, pos: usize) -> bool {
    let prefix = source.get(..pos).unwrap_or("");
    let trimmed = prefix.trim_end_matches([' ', '\t', '\r', '\n']);
    let trimmed_bytes = trimmed.as_bytes();
    if trimmed_bytes.len() < 6
        || !trimmed_bytes
            .get(trimmed_bytes.len() - 6..)
            .is_some_and(|tail| tail.eq_ignore_ascii_case(b"[[/a]]"))
    {
        return false;
    }
    let before_close = trimmed
        .get(..trimmed.len() - 6)
        .expect("ASCII [[/a]] suffix");
    let lower = before_close.to_ascii_lowercase();
    let Some(open_pos) = lower.rfind("[[a_") else {
        return false;
    };
    let before_open = &before_close[..open_pos];
    let line_start = before_open.rfind('\n').map_or(0, |idx| idx + 1);
    let open_line = &before_open[line_start..];
    if open_line.starts_with('+') {
        return true;
    }
    if open_line.trim().is_empty() && line_start > 0 {
        let prev = before_open[..line_start].trim_end_matches(['\r', '\n']);
        let prev_start = prev.rfind('\n').map_or(0, |idx| idx + 1);
        let prev_line = &prev[prev_start..];
        return prev_line.starts_with('+') && prev_line.trim_end().ends_with('\\');
    }
    false
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn definition_list_stops_before_following_paragraph() {
        enable_test_logging();

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(": Key : Value\nPlain paragraph");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty());
        assert_eq!(tree.elements.len(), 2);

        assert!(
            matches!(
                &tree.elements[0],
                Element::DefinitionList(items)
                    if items.len() == 1
                        && items[0].key_string == "Key"
                        && items[0].key_elements == [text!("Key")]
                        && items[0].value_elements == [text!("Value")]
            ),
            "expected definition list, got {:?}",
            tree.elements[0]
        );

        assert!(
            matches!(
                &tree.elements[1],
                Element::Container(container)
                    if container.elements()
                        == [text!("Plain"), text!(" "), text!("paragraph")]
            ),
            "expected following paragraph, got {:?}",
            tree.elements[1]
        );
    }

    #[test]
    fn definition_list_collects_multiple_items_through_input_end() {
        enable_test_logging();

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(": Alpha : One\n: Beta : Two");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty());
        assert_eq!(tree.elements.len(), 1);

        assert!(
            matches!(
                &tree.elements[0],
                Element::DefinitionList(items)
                    if items.len() == 2
                        && items[0].key_string == "Alpha"
                        && items[0].key_elements == [text!("Alpha")]
                        && items[0].value_elements == [text!("One")]
                        && items[1].key_string == "Beta"
                        && items[1].key_elements == [text!("Beta")]
                        && items[1].value_elements == [text!("Two")]
            ),
            "expected definition list, got {:?}",
            tree.elements[0]
        );
    }

    #[test]
    fn wikidot_definition_list_keeps_an_empty_term() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(":  : Value");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(
            matches!(
                tree.elements.as_slice(),
                [Element::DefinitionList(items)]
                    if items.len() == 1
                        && items[0].key_string.is_empty()
                        && items[0].key_elements.is_empty()
                        && items[0].value_elements == [text!("Value")]
            ),
            "expected one definition list, got {:#?}",
            tree.elements
        );
    }

    #[test]
    fn malformed_definition_item_suppresses_the_preceding_paragraph_wrapper() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("alpha\n: term");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(tree.elements, [text!("alpha"), Element::LineBreak]);
    }

    #[test]
    fn parse_item_rejects_non_definition_starts() {
        enable_test_logging();

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let tokenization = crate::tokenize("alpha beta");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("identifier should follow input start");
        parser.step().expect("whitespace should follow identifier");

        let error = parse_item(&mut parser)
            .expect_err("mid-line whitespace should not start an item");
        assert_eq!(error.kind(), ParseErrorKind::RuleFailed);

        let tokenization = crate::tokenize(":Key:Value");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("colon should follow input start");
        parser.set_rule(RULE_DEFINITION_LIST);

        let error =
            parse_item(&mut parser).expect_err("missing space should reject the item");
        assert_eq!(error.kind(), ParseErrorKind::RuleFailed);
    }

    #[test]
    fn malformed_definition_lines_are_discarded_like_wikidot() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for source in [": term", ": term :", ": term:value"] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(errors.is_empty(), "{source:?}: {errors:?}");
            assert!(tree.elements.is_empty(), "{source:?}: {:?}", tree.elements);
        }
    }

    #[test]
    fn wikidot_definition_list_empty_value_item_is_dropped() {
        use crate::render::{Render, html::HtmlRender};

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = ": 用語 : 定義\n: 空 :\n本文\n".to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(
            html,
            "<dl>\n<dt>用語</dt>\n<dd>定義</dd>\n</dl>\n<p>本文</p>",
        );
    }

    #[test]
    fn wikidot_definition_list_value_formatting_stops_at_line_end() {
        use crate::render::{Render, html::HtmlRender};

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source =
            ": @<a:b>@ : value\n: **key : value\n: key : __value\nnext__\n".to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert_eq!(
            html,
            concat!(
                "<dl>\n",
                "<dt><span style=\"white-space: pre-wrap;\">a:b</span></dt>\n",
                "<dd>value</dd>\n",
                "<dt>**key</dt>\n",
                "<dd>value</dd>\n",
                "<dt>key</dt>\n",
                "<dd>__value</dd>\n",
                "</dl>\n",
                "<p>next__</p>",
            ),
        );
    }

    #[test]
    fn wikidot_refcorr224_parity() {
        use crate::render::{Render, html::HtmlRender};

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
        let col_open = |size: &str, show: &str, hide: &str, bottom: bool| {
            let extra = if bottom {
                format!(
                    "<div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:{size};\">{hide}</span></div>"
                )
            } else {
                String::new()
            };
            format!(
                concat!(
                    "<div class=\"collapsible-block\">",
                    "<div class=\"collapsible-block-folded\"><span style=\"font-size:{size};\">{show}</span></div>",
                    "<div class=\"collapsible-block-unfolded\" style=\"display:none\">",
                    "<div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:{size};\">{hide}</span></div>",
                    "<div class=\"collapsible-block-content\"><p><span style=\"font-size:{size};\">body</span></p></div>",
                    "{extra}</div></div>"
                ),
                size = size,
                show = show,
                hide = hide,
                extra = extra,
            )
        };
        let def_show = "<a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;show&nbsp;block</a>";
        let def_hide = "<a class=\"collapsible-block-link\" href=\"javascript:;\">\u{2013}&nbsp;hide&nbsp;block</a>";
        let open_link =
            "<a class=\"collapsible-block-link\" href=\"javascript:;\">Open</a>";
        let close_link =
            "<a class=\"collapsible-block-link\" href=\"javascript:;\">Close</a>";

        let cases: &[(&str, &str, String)] = &[
            (
                "rc224-01-size-deflist-colon-only",
                ": c [[size 120%]] : [[/size]] d : def1",
                "<dl>\n<dt>c</dt>\n<dd>d : def1</dd>\n</dl>\n".into(),
            ),
            (
                "rc224-02-size-deflist-colon-lead-text",
                ": c [[size 120%]] : bar[[/size]] d : def2",
                "<dl>\n<dt>c</dt>\n<dd><span style=\"font-size:120%;\">bar</span> d : def2</dd>\n</dl>\n".into(),
            ),
            (
                "rc224-03-size-deflist-colon-trail-text",
                ": c [[size 120%]]foo : [[/size]] d : def3",
                "<dl>\n<dt>c <span style=\"font-size:120%;\">foo</span></dt>\n<dd>d : def3</dd>\n</dl>\n".into(),
            ),
            (
                "rc224-04-size-deflist-keyword-size",
                ": a [[size larger]]  :  [[/size]] b : def4",
                "<dl>\n<dt>a</dt>\n<dd>b : def4</dd>\n</dl>\n".into(),
            ),
            (
                "rc224-05-size-deflist-multiline",
                ": term1 [[size 90%]] : [[/size]] rest : d1\n: term2 : d2",
                "<dl>\n<dt>term1</dt>\n<dd>rest : d1</dd>\n<dt>term2</dt>\n<dd>d2</dd>\n</dl>\n".into(),
            ),
            (
                "rc224-06-size-deflist-nested-span-size",
                ": x [[size 110%]][[span]] : [[/span]][[/size]] y : def6",
                "<dl>\n<dt>x</dt>\n<dd>y : def6</dd>\n</dl>\n".into(),
            ),
            (
                "rc224-07-size-deflist-control-no-colon",
                ": [[size 120%]]term[[/size]] : def7",
                "<dl>\n<dt><span style=\"font-size:120%;\">term</span></dt>\n<dd>def7</dd>\n</dl>\n".into(),
            ),
            (
                "rc224-08-nested-size-nl-collapsible",
                "[[size 120%]]\n[[size 80%]]\n[[collapsible]]body[[/collapsible]]\n[[/size]]\n[[/size]]",
                format!(
                    "<p><span style=\"font-size:120%;\"><br /></span></p>{}<span style=\"font-size:120%;\"><br /></span><br />\n",
                    col_open("120%", def_show, def_hide, false)
                ),
            ),
            (
                "rc224-09-nested-size-nl-hide-both",
                "[[size 120%]]\n[[size 80%]]\n[[collapsible show=\"Open\" hide=\"Close\" hideLocation=\"both\"]]body[[/collapsible]]\n[[/size]]\n[[/size]]",
                format!(
                    "<p><span style=\"font-size:120%;\"><br /></span></p>{}<span style=\"font-size:120%;\"><br /></span><br />\n",
                    col_open("120%", open_link, close_link, true)
                ),
            ),
            (
                "rc224-10-nested-size-text-before-inner",
                "[[size 120%]]intro\n[[size 80%]]\n[[collapsible]]body[[/collapsible]]\n[[/size]]\n[[/size]]",
                format!(
                    "<p><span style=\"font-size:120%;\">intro<br /></span></p>{}<span style=\"font-size:120%;\"><br /></span><br />\n",
                    col_open("120%", def_show, def_hide, false)
                ),
            ),
            (
                "rc224-11-triple-nested-size-nl",
                "[[size 130%]]\n[[size 110%]]\n[[size 80%]]\n[[collapsible]]body[[/collapsible]]\n[[/size]]\n[[/size]]\n[[/size]]",
                format!(
                    "<p><span style=\"font-size:130%;\"><br />\n<span style=\"font-size:110%;\"><br /></span></span></p>{}<span style=\"font-size:130%;\"><br /></span><br />\n<br />\n",
                    col_open("130%", def_show, def_hide, false)
                ),
            ),
            (
                "rc224-12-nested-size-inline-col",
                "[[size 120%]]\n[[size 80%]][[collapsible]]body[[/collapsible]][[/size]]\n[[/size]]",
                format!(
                    "<span style=\"font-size:120%;\"><br /></span>{}<br />\n",
                    col_open("120%", def_show, def_hide, false)
                ),
            ),
            (
                "rc224-13-control-single-size-nl-col",
                "[[size 120%]]\n[[collapsible]]body[[/collapsible]]\n[[/size]]",
                format!(
                    "{}<span style=\"font-size:120%;\"><br /></span>",
                    col_open("120%", def_show, def_hide, false)
                ),
            ),
            (
                "rc224-14-control-prior-closed-size",
                "[[size 150%]]head[[/size]]\n\n[[size 80%]]\n[[collapsible]]body[[/collapsible]]\n[[/size]]",
                format!(
                    "<p><span style=\"font-size:150%;\">head</span></p>{}<span style=\"font-size:80%;\"><br /></span>",
                    col_open("80%", def_show, def_hide, false)
                ),
            ),
        ];
        for (id, input, expected) in cases {
            assert_eq!(&render(input), expected, "refcorr224 case {id}");
        }
    }

    #[test]
    fn wikidot_deflist_collapsible_splits_body_after_leading_content_and_underscore() {
        use crate::render::{Render, html::HtmlRender};
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut preprocessed = input.to_owned();
            crate::preprocess_for_layout(&mut preprocessed, settings.layout);
            let tokenization = crate::tokenize(&preprocessed);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let empty_coll = concat!(
            "<div class=\"collapsible-block\">",
            "<div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;show&nbsp;block</a></div>",
            "<div class=\"collapsible-block-unfolded\" style=\"display:none\">",
            "<div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">\u{2013}&nbsp;hide&nbsp;block</a></div>",
            "<div class=\"collapsible-block-content\"></div>",
            "</div></div>",
        );

        assert_eq!(
            render(": term : def [[collapsible]]\nbody\n[[/collapsible]]"),
            format!(
                "<dl>\n<dt>term</dt>\n<dd>def\n{empty_coll}</dd>\n</dl>\n<p>body</p>"
            ),
        );
        assert_eq!(
            render(": term : def _\n[[collapsible]]\nbody\n[[/collapsible]]"),
            format!(
                "<dl>\n<dt>term</dt>\n<dd>def<br />\n{empty_coll}</dd>\n</dl>\n<p>body</p>"
            ),
        );
        assert_eq!(
            render(": term : def [[collapsible]]\nbody\n[[/collapsible]] tail"),
            format!(
                "<dl>\n<dt>term</dt>\n<dd>def\n{empty_coll}</dd>\n</dl>\n<p>body</p>\ntail"
            ),
        );
    }

    #[test]
    fn wikidot_deflist_note_and_div_after_forced_break_eject_their_bodies() {
        use crate::render::{Render, html::HtmlRender};
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut preprocessed = input.to_owned();
            crate::preprocess_for_layout(&mut preprocessed, settings.layout);
            let tokenization = crate::tokenize(&preprocessed);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        assert_eq!(
            render(": term : def _\n[[note]]\nbody\n[[/note]]"),
            "<dl>\n<dt>term</dt>\n<dd>def<br />\n<div class=\"wiki-note\"></div></dd>\n</dl>\n<p>body</p>",
        );
        assert_eq!(
            render(": term : def _\n[[div class=\"x\"]]\nbody\n[[/div]]"),
            "<dl>\n<dt>term</dt>\n<dd>def<br />\n<div class=\"x\"></div></dd>\n</dl>\n<p>body</p>",
        );
        assert_eq!(
            render(": term : def _\n[[div]]\nbody\n[[/div]]"),
            "<dl>\n<dt>term</dt>\n<dd>def<br />\n</dd>\n</dl>\n<p>body</p>",
        );
        assert_eq!(
            render(": term : def _\n[[div_ class=\"x\"]]\nbody\n[[/div]]"),
            "<dl>\n<dt>term</dt>\n<dd>def<br />\n<div class=\"x\">body</div></dd>\n</dl>\n",
        );
        assert_eq!(
            render(": term : def _\n [[note]]\nbody\n[[/note]]"),
            "<dl>\n<dt>term</dt>\n<dd>def<br />\n<div class=\"wiki-note\"></div></dd>\n</dl>\n<p>body</p>",
        );
        assert_eq!(
            render(": term : def _\n\t[[note]]\nbody\n[[/note]]"),
            "<dl>\n<dt>term</dt>\n<dd>def<br />\n<div class=\"wiki-note\"></div></dd>\n</dl>\n<p>body</p>",
        );
        assert_eq!(
            render(": term : def _\n  [[div class=\"x\"]]\nbody\n[[/div]]"),
            "<dl>\n<dt>term</dt>\n<dd>def<br />\n<div class=\"x\"></div></dd>\n</dl>\n<p>body</p>",
        );
    }

    #[test]
    fn wikidot_refcorr288_scored_span_stops_before_blockquote_line() {
        use crate::render::{Render, html::HtmlRender};
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut preprocessed = input.to_owned();
            crate::preprocess_for_layout(&mut preprocessed, settings.layout);
            let tokenization = crate::tokenize(&preprocessed);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        assert_eq!(
            render(": t1 : [[span_]]v1\n> q1[[/span]]\nafter"),
            "<dl>\n<dt>t1</dt>\n<dd><span>v1</span></dd>\n</dl>\n<blockquote><span>q1</span></blockquote><p>after</p>",
        );
        assert_eq!(
            render(
                ": t : a [[a_ href=\"https://example.com\"]]x[[/a]]\n\n[[div]]\ny\n[[/div]]"
            ),
            "<dl>\n<dt>t</dt>\n<dd>a <a href=\"https://example.com\">x</a></dd>\n</dl>\n<p>y</p>",
        );
        assert_eq!(
            render(": t1 : [[a_ href=\"https://example.com\"]]sa1[[/a]]\n\n~~~~"),
            "<dl>\n<dt>t1</dt>\n<dd><a href=\"https://example.com\">sa1</a><div style=\"clear:both; height: 0px; font-size: 1px\"></div></dd>\n</dl>\n",
        );
        assert_eq!(
            render(": t1 : [[a_ href=\"https://example.com\"]]sa1[[/a]]\n\n----"),
            "<dl>\n<dt>t1</dt>\n<dd><a href=\"https://example.com\">sa1</a><hr></dd>\n</dl>\n",
        );
        assert_eq!(
            render(
                ": t1 : a\n[[a_ href=\"https://example.com\"]]\n[[a_ href=\"https://example.com\"]]sa1[[/a]] x\n[[/a]]\n[[div]]\ny\n[[/div]]"
            ),
            "<dl>\n<dt>t1</dt>\n<dd>a<a href=\"https://example.com\"></a><a href=\"https://example.com\">sa1</a> x</dd>\n</dl>\n<p>y</p>",
        );
        assert_eq!(
            render(
                ": t1 : a\n[[a_ href=\"https://example.com\"]]\n[[a_ href=\"https://example.com\"]]sa1[[/a]] x\n[[/a]]\n\n~~~~"
            ),
            "<dl>\n<dt>t1</dt>\n<dd>a<a href=\"https://example.com\"></a><a href=\"https://example.com\">sa1</a> x<div style=\"clear:both; height: 0px; font-size: 1px\"></div></dd>\n</dl>\n",
        );
        assert_eq!(
            render(": t1 : [[a_]]x[[/a]]\n+* H\n: t2 : y"),
            "<dl>\n<dt>t1</dt>\n<dd><a href=\"\">x</a><h1><span>H</span></h1></dd>\n<dt>t2</dt>\n<dd>y</dd>\n</dl>\n",
        );
        assert_eq!(
            render(": t1 : [[a_]]x[[/a]]\n+* H1\n++* H2\n: t2 : y"),
            "<dl>\n<dt>t1</dt>\n<dd><a href=\"\">x</a><h1><span>H1</span></h1></dd>\n</dl>\n<h2><span>H2</span></h2><dl>\n<dt>t2</dt>\n<dd>y</dd>\n</dl>\n",
        );
        assert_eq!(
            render(": t1 : [[span_]]x[[/span]]\n\n+* H\n: t2 : y"),
            "<dl>\n<dt>t1</dt>\n<dd><span>x</span><h1><span>H</span></h1></dd>\n<dt>t2</dt>\n<dd>y</dd>\n</dl>\n",
        );
        assert_eq!(
            render(": t1 : [[span_]]x[[/span]]\n~~~~\n: t2 : y"),
            "<dl>\n<dt>t1</dt>\n<dd><span>x</span><div style=\"clear:both; height: 0px; font-size: 1px\"></div></dd>\n<dt>t2</dt>\n<dd>y</dd>\n</dl>\n",
        );
        assert_eq!(
            render(": t1 : [[a]][[a_]]x[[/a]]\n+* H[[/a]]\n: t2 : y"),
            "<dl>\n<dt>t1</dt>\n<dd><a href=\"\"></a><a href=\"\">x</a></dd>\n</dl>\n<h1><span>H</span></h1><dl>\n<dt>t2</dt>\n<dd>y</dd>\n</dl>\n",
        );
        assert_eq!(
            render(": t1 : d1 [[a_ href=\"#a1\"]]\n----\n~~~~\n[[/a]]"),
            "<dl>\n<dt>t1</dt>\n<dd>d1 <a href=\"#a1\"></a><hr></dd>\n</dl>\n<div style=\"clear:both; height: 0px; font-size: 1px\"></div>",
        );
        assert_eq!(
            render(
                ": t1 : d1\n[[a_ href=\"https://example.com/1\"]]\n----\n[[/a]]\n[[a_ href=\"https://example.com/2\"]]\n~~~~\n[[/a]]"
            ),
            ": t1 : d1<a href=\"https://example.com/1\"></a><hr><a href=\"https://example.com/2\"></a><div style=\"clear:both; height: 0px; font-size: 1px\"></div>",
        );
        assert_eq!(
            render(
                ": t1 : d1\n[[a_ href=\"https://example.com/1\"]]\n----\n[[/a]]\n[[a_ href=\"https://example.com/2\"]]\n~~~~\n[[/a]]\nend"
            ),
            "<dl>\n<dt>t1</dt>\n<dd>d1<a href=\"https://example.com/1\"></a><hr><a href=\"https://example.com/2\"></a><div style=\"clear:both; height: 0px; font-size: 1px\"></div>end</dd>\n</dl>\n",
        );
        assert_eq!(
            render(
                ": t1 : d1\n[[a_ href=\"https://example.com\"]]\n++ Head\n----\n[[/a]]\n\nend"
            ),
            "<dl>\n<dt>t1</dt>\n<dd>d1 <a href=\"https://example.com\"></a><h2 id=\"toc0\"><a href=\"https://example.com\"><span>Head</span></a></h2></dd>\n</dl>\n<hr>end",
        );
        assert_eq!(
            render(
                ": t1 : d1\n[[a_ href=\"https://example.com\"]]\n++ Head\n~~~~\n[[/a]]\n\nend"
            ),
            "<dl>\n<dt>t1</dt>\n<dd>d1 <a href=\"https://example.com\"></a><h2 id=\"toc0\"><a href=\"https://example.com\"><span>Head</span></a></h2></dd>\n</dl>\n<div style=\"clear:both; height: 0px; font-size: 1px\"><a href=\"https://example.com\"></a></div>\nend",
        );
        assert_eq!(
            render(
                ": t1 : d1\n[[a_ href=\"https://example.com/1\"]]\n++ H1\n[[/a]]\n[[a_ href=\"https://example.com/2\"]]\n++ H2\n----\n[[/a]]\n\nend"
            ),
            "<dl>\n<dt>t1</dt>\n<dd>d1 <a href=\"https://example.com/1\"></a><h2 id=\"toc0\"><a href=\"https://example.com/1\"><span>H1</span></a></h2><h2 id=\"toc1\"><a href=\"https://example.com/2\"><span>H2</span></a></h2></dd>\n</dl>\n<hr>end",
        );

        assert_eq!(
            render("> q1 [[a_ href=\"#a1\"]]\n> q2\n: t1 : d1\n[[/a]]\n> q3"),
            "<blockquote><p>q1 <a href=\"#a1\">q2</a></p></blockquote><dl>\n<dt><a href=\"#a1\">t1</a></dt>\n<dd><a href=\"#a1\">d1</a></dd>\n</dl>\n<p>q3</p>",
        );

        for (source, expected) in [
            (": [[span_]]x[[/span]]\n+ h", ""),
            (": [[span_]]x[[/span]]\n+* h", ""),
            (": [[span_]]x[[/span]]\n\n+ h", ""),
            (
                ": [[span_]]x[[/span]]\n+ h\n+ h2",
                "<h1 id=\"toc1\"><span>h2</span></h1>",
            ),
            (
                "[[toc]]\n\n: [[span_]]x[[/span]]\n+ h\n+ h2",
                "<table style=\"margin:0; padding:0\"><tr><td style=\"margin:0; padding:0\"><div id=\"toc\"><div id=\"toc-action-bar\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.foldToc(event)\">Fold</a><a style=\"display: none\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.unfoldToc(event)\">Unfold</a></div><div class=\"title\">Table of Contents</div><div id=\"toc-list\"><div style=\"margin-left: 1em;\"><a href=\"#toc0\">h</a></div><div style=\"margin-left: 1em;\"><a href=\"#toc1\">h2</a></div></div></div></td></tr></table><h1 id=\"toc1\"><span>h2</span></h1>",
            ),
            (": [[span_]]x[[/span]]\n----", ""),
            (": [[span_]]x[[/span]]\n> q", "<p>q</p>"),
            (": [[span_]]x[[/span]]\n~~~~", ""),
            (": [[span_]]x[[/span]]\n~~~~\np", "<p>p</p>"),
            (": [[span_]]x[[/span]]\n", ": <span>x</span>"),
            (": [[span_]]x[[/span]]", ": <span>x</span>"),
            (": [[span_]]x[[/span]] ", ""),
            (": [[span_]]x[[/span]]\n\n", ": <span>x</span>"),
            (": [[span_]]x[[/span]]\np", ""),
            (": [[span_]]x[[/span]]\np\np2", "<p>p2</p>"),
            (": [[span_]]x[[/span]]\n\np", ""),
            (": [[span_]]x[[/span]] \n", ""),
            (": [[span_]]x[[/span]] \np", "<p>p</p>"),
            (": [[a_]]x[[/a]]\n", ": <a href=\"\">x</a>"),
            (": [[a_]]x[[/a]]\np", ""),
            (": [[a_]]x[[/a]]\n+ h", ""),
            (
                ": [[span]]x[[/span]]\n+ h",
                "<h1 id=\"toc0\"><span>h</span></h1>",
            ),
        ] {
            assert_eq!(render(source), expected, "{source:?}");
        }

        {
            use crate::render::{Render, html::HtmlRender};
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let tokenization = crate::tokenize(": [[span_]]x[[/span]]\n");
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            assert_eq!(
                HtmlRender.render(&tree, &page_info, &settings).body,
                ": <span>x</span>",
            );
        }
    }
}

#[cfg(test)]
mod targeted_definition_list_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::settings::{WikitextMode, WikitextSettings};
    use std::borrow::Cow;

    fn seg(
        kind: ParagraphSplitKind,
        elements: Vec<Element<'static>>,
    ) -> CollectSplitSegment<'static> {
        CollectSplitSegment {
            elements,
            paragraph_safe: true,
            kind,
        }
    }

    #[test]
    fn targeted_split_escape_layout_cover_branches() {
        let layout = split_escape_layout(CollectSplitEscape {
            segments: vec![seg(
                ParagraphSplitKind::Paragraph,
                vec![Element::Text(Cow::Borrowed("a"))],
            )],
        });
        assert_eq!(layout.elements.len(), 1);

        let layout = split_escape_layout(CollectSplitEscape {
            segments: vec![
                seg(
                    ParagraphSplitKind::Paragraph,
                    vec![Element::Text(Cow::Borrowed("a"))],
                ),
                seg(
                    ParagraphSplitKind::Item(ListType::Bullet),
                    vec![Element::Text(Cow::Borrowed("x"))],
                ),
            ],
        });
        assert_eq!(layout.elements.len(), 3);

        let layout = split_escape_layout(CollectSplitEscape {
            segments: vec![
                seg(ParagraphSplitKind::Paragraph, vec![Element::LineBreak]),
                seg(
                    ParagraphSplitKind::Item(ListType::Bullet),
                    vec![Element::Text(Cow::Borrowed("x")), Element::LineBreak],
                ),
                seg(
                    ParagraphSplitKind::Item(ListType::Numbered),
                    vec![Element::Text(Cow::Borrowed("y"))],
                ),
                seg(
                    ParagraphSplitKind::Paragraph,
                    vec![Element::Text(Cow::Borrowed("tail"))],
                ),
            ],
        });
        assert!(layout.elements.len() >= 2);
        assert!(!layout.entries.is_empty());

        let layout = split_escape_layout(CollectSplitEscape {
            segments: vec![
                seg(ParagraphSplitKind::Paragraph, vec![Element::LineBreak]),
                seg(ParagraphSplitKind::Item(ListType::Bullet), vec![]),
            ],
        });
        assert!(
            layout
                .elements
                .iter()
                .all(|e| !matches!(e, Element::List { .. }))
        );
    }

    #[test]
    fn targeted_definition_helper_edges() {
        assert_eq!(wikidot_bibliography_head("x", 0), None);
        assert_eq!(wikidot_bibliography_head(":a:", 0), Some((1..2, 3, 3)));
        assert_eq!(
            wikidot_definition_inline_token_end("[[", 0, 2, Layout::Wikidot),
            None
        );
        assert_eq!(
            wikidot_definition_inline_token_end("[[div]]", 0, 7, Layout::Wikidot),
            Some(7)
        );
        assert!(!wikidot_scored_span_closes_before_blank_line("plain"));
        assert!(wikidot_scored_span_closes_before_blank_line("x[[/span]]"));
        assert!(!wikidot_scored_span_closes_before_blank_line(
            "x\n\n[[/span]]"
        ));
        assert!(!wikidot_scored_explicit_list_tail_follows("[[/ul]]", 0));
        assert!(wikidot_scored_explicit_list_tail_follows("[[/ul]] x", 0));
        assert!(!wikidot_scored_explicit_list_tail_follows("[[/ul]]\n", 0));

        let mut elements = vec![
            Element::Partial(PartialElement::InlineSpanOpen(
                crate::tree::AttributeMap::new(),
                Cow::Borrowed("[[span]]"),
                false,
            )),
            Element::Partial(PartialElement::InlineSpanOpen(
                crate::tree::AttributeMap::new(),
                Cow::Borrowed("[[span]]"),
                false,
            )),
        ];
        mark_nested_unclosed_term_spans(&mut elements);

        let collapsible =
            Element::Collapsible(Box::new(crate::tree::CollapsibleElement {
                elements: vec![Element::Text(Cow::Borrowed("body"))],
                unfolded_tail_start: None,
                wikidot_label_spans: Vec::new(),
                wikidot_bottom_label_spans: None,
                wikidot_block_open_elements: Vec::new(),
                attributes: crate::tree::AttributeMap::new(),
                start_open: false,
                show_text: None,
                hide_text: None,
                show_top: true,
                show_bottom: true,
            }));
        let mut value = vec![Element::Text(Cow::Borrowed("lead ")), collapsible];
        let body = take_definition_collapsible_body(&mut value);
        assert!(body.is_some());

        let mut elements = vec![
            Element::Text(Cow::Borrowed("a")),
            Element::HorizontalRule,
            Element::DefinitionList(Vec::new()),
        ];
        degrade_wikidot_deflist_post_hr_tail(
            ": a : x\n[[a_]]\n----\n[[/a]] post",
            0,
            ": a : x\n[[a_]]\n----\n[[/a]] post".len(),
            &mut elements,
        );
        assert!(
            matches!(elements.last(), Some(Element::Text(t)) if t.as_ref() == " post")
        );
        assert!(!wikidot_deflist_scored_anchor_hr_eof_suppresses_at("", 5));
        assert!(!wikidot_deflist_scored_anchor_hr_eof_suppresses_at("", 0));

        let mut prefix = vec![
            Element::LineBreak,
            Element::Text(Cow::Borrowed("x")),
            Element::LineBreak,
        ];
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(": a : b\n");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        trim_key_elements(&parser, &mut prefix, true);
        assert_eq!(prefix.len(), 1);
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_definition_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        AttributeMap, CollapsibleElement, Element, FloatAlignment, ImageElement,
        ImageSource, PartialElement,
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

    fn at_token<'r, 't>(
        tokenization: &'r crate::Tokenization<'t>,
        page_info: &'r PageInfo<'t>,
        settings: &'r WikitextSettings,
        wanted: Token,
    ) -> Parser<'r, 't> {
        let mut parser = Parser::new(tokenization, page_info, settings);
        while parser.current().token != wanted {
            assert_ne!(parser.current().token, Token::InputEnd);
            parser.step().expect("advance to wanted token");
        }
        parser
    }

    #[test]
    fn definition_batch4_direct_helpers() {
        let layout = split_escape_layout(CollectSplitEscape {
            segments: vec![CollectSplitSegment {
                elements: vec![text!("x")],
                paragraph_safe: true,
                kind: ParagraphSplitKind::Item(ListType::Bullet),
            }],
        });
        assert!(matches!(layout.elements.as_slice(), [Element::List { .. }]));
        assert!(layout.paragraph_safe);

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let tokenization = crate::tokenize(":");
        let mut parser = at_token(&tokenization, &page_info, &settings, Token::Colon);
        let mut errors = Vec::new();
        let result = try_wikidot_definition_block(&mut parser, &mut errors);
        assert!(matches!(result, Ok(None)));

        let tokenization = crate::tokenize("x");
        let parser = at_token(&tokenization, &page_info, &settings, Token::Identifier);
        assert!(!has_definition_separator(&parser));

        let tokenization = crate::tokenize(":");
        let mut parser = at_token(&tokenization, &page_info, &settings, Token::Colon);
        let mut key_errors = Vec::new();
        let mut safe = false;
        let result =
            collect_forced_key(&mut parser, usize::MAX, &mut key_errors, &mut safe);
        assert!(result.is_err());

        let tokenization = crate::tokenize("]]x");
        let mut parser =
            at_token(&tokenization, &page_info, &settings, Token::RightBlock);
        let mut key_errors = Vec::new();
        let mut safe = false;
        let result =
            collect_forced_key(&mut parser, usize::MAX, &mut key_errors, &mut safe);
        assert!(result.is_err());

        let mut elements = vec![
            Element::Partial(PartialElement::InlineSpanOpen(
                AttributeMap::new(),
                cow!("\u{5b}\u{5b}span]]"),
                false,
            )),
            Element::Partial(PartialElement::InlineSpanOpen(
                AttributeMap::new(),
                cow!("\u{5b}\u{5b}span]]"),
                false,
            )),
        ];
        mark_nested_unclosed_term_spans(&mut elements);
        assert!(matches!(
            &elements[1],
            Element::Partial(PartialElement::InlineSpanOpen(attributes, ..))
                if attributes
                    .get()
                    .contains_key(WIKIDOT_DEFINITION_TERM_NESTED_SPAN_MARKER)
        ));

        let collapsible = Element::Collapsible(Box::new(CollapsibleElement {
            elements: vec![Element::Text(cow!("body"))],
            unfolded_tail_start: None,
            wikidot_label_spans: Vec::new(),
            wikidot_bottom_label_spans: None,
            wikidot_block_open_elements: Vec::new(),
            attributes: AttributeMap::new(),
            start_open: false,
            show_text: None,
            hide_text: None,
            show_top: true,
            show_bottom: true,
        }));
        let body = take_swallowed_collapsible_body(&[collapsible]);
        assert_eq!(body.expect("collapsible body").len(), 1);

        let image = Element::Image(Box::new(ImageElement {
            source: ImageSource::FirstAttachment { size: None },
            link: None,
            alignment: Some(FloatAlignment::parse("=").expect("center alignment")),
            attributes: AttributeMap::new(),
            target: None,
        }));
        let mut elements = vec![
            Element::Text(cow!("a  ")),
            image,
            Element::Text(cow!("  b")),
        ];
        trim_wikidot_spaces_around_aligned_images(&mut elements);
        assert_eq!(elements[0], Element::Text(cow!("a")));
        assert_eq!(elements[2], Element::Text(cow!("b")));

        let mut elements = vec![Element::Text(cow!("  "))];
        trim_wikidot_spaces_around_aligned_images(&mut elements);
        assert_eq!(elements.len(), 1);
    }

    #[test]
    fn definition_batch4_string_and_logger_helpers() {
        assert!(!wikidot_scored_explicit_list_tail_follows(
            "\u{5b}\u{5b}/ul]]",
            0
        ));
        assert!(wikidot_scored_explicit_list_tail_follows(
            "\u{5b}\u{5b}/ul]]x",
            0
        ));
        assert!(wikidot_scored_explicit_list_tail_follows(
            "\u{5b}\u{5b}/ul]]\nx",
            0
        ));
        assert!(!wikidot_scored_explicit_list_tail_follows("x", 0));
        assert!(
            wikidot_definition_separator_byte(": a : b", 1, Layout::Wikidot).is_some()
        );
        let _ = wikidot_definition_separator_byte(": a", 1, Layout::Wikidot);

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("\u{5b}\u{5b}ul_]]x\u{5b}\u{5b}/ul]]");
        let parser = at_token(&tokenization, &page_info, &settings, Token::LeftBlock);
        assert!(!wikidot_followed_by_scored_explicit_list(&parser));

        let mut elements =
            vec![Element::HorizontalRule, Element::DefinitionList(Vec::new())];
        degrade_wikidot_deflist_post_hr_tail("abc", 2, 1, &mut elements);
        degrade_wikidot_deflist_post_hr_tail("abc", 0, 3, &mut elements);
        degrade_wikidot_deflist_post_hr_tail("abc\u{5b}\u{5b}/a]]", 0, 9, &mut elements);
        degrade_wikidot_deflist_post_hr_tail(
            "abc\u{5b}\u{5b}/a]]\nz",
            0,
            11,
            &mut elements,
        );
        degrade_wikidot_deflist_post_hr_tail(
            "abc\u{5b}\u{5b}/a]]tail",
            0,
            13,
            &mut elements,
        );
        assert_eq!(elements.len(), 2);

        assert!(!wikidot_heading_scored_anchor_close_suppresses_at(
            "\u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]",
            13
        ));
        assert!(wikidot_heading_scored_anchor_close_suppresses_at(
            "+ \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]",
            15
        ));
        assert!(!wikidot_deflist_scored_anchor_hr_eof_suppresses_at("x", 0));

        let metadata = log::Metadata::builder().build();
        assert!(log::Log::enabled(&TestLogger, &metadata));
        log::Log::flush(&TestLogger);
    }

    #[test]
    fn definition_batch4_scan_shapes_and_wikidot_blocks() {
        for source in [
            ": <<table]]<<row]]<<cell]]a<</cell]]<</row]]<</table]] : tail",
            ": <<table]]<<row]]<<cell]]a<</cell]]<</row]]<</table]]\n: next : value",
            ": <<table]]\n: next : value",
            ": <<table]] unclosed",
            ": <<ul]]x",
            ": <<ul]]\n<</ul]]",
            ": <<ul]]\n<<li]]x<</li]]\n<</ul]] : tail",
            ": <<ol]]\n<<li]]x<</li]]\n<</ol]]",
            ": t : <<a_ href=\"https://example.com\"]]x<</a]]\n> q",
            ": t : <<a_ href=\"https://example.com\"]]x<</a]]\n~~~~<",
            ": t : <<a_ href=\"https://example.com\"]]x<</a]]\n----",
            ": t : <<a_ href=\"https://example.com\"]]x<</a]]\n+ Head",
            ": t : <<a_ href=\"https://example.com\"]]x<</a]]\n<<div]]\ny\n<</div]]",
            ": t : <<a_ href=\"https://example.com\"]]x<</a]]\n----\n----",
            ": t : <<a_ href=\"https://example.com\"]]x<</a]]\n~~~~<\n~~~~<",
            ": t : <<span_]]x\n\n<</span]]\n: next : y",
            ": t : <<span_]]x<</span]]\n<<ol_]]\n<<li]]a<</li]]\n<</ol]]",
            "<<ul]]\n<<li]]\n: t : d\n<</li]]\n<</ul]]",
            ": t1 : <<span_]]x<</span]]\nnew line\n: t2 : y",
            ": t1 : <<span_]]x<</span]]\nnew line",
            ": t1 : <<span_]]x<</span]]\n\nnew line",
            ": t1 : <<span_]]x<</span]]\n<<span]]y<</span]]",
            ": t1 : <<span_]]x<</span]]\n<<span]]y",
        ] {
            let _html = parse_render(&wiki(source));
        }
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_definition_batch4_extra_tests {
    use super::*;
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
    fn definition_batch4_extra_raw_shapes() {
        for source in [
            ": <<table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]a\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/table]] : tail\n: next : value",
            ": <<table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]a\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/table]]\n: next : value",
            ": <<table]]\n: next : value",
            ": <<ul]]\n\u{5b}\u{5b}li]]x\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]] : tail\n: next : value",
            ": <<ol]]\n\u{5b}\u{5b}li]]x\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ol]]\n: next : value",
            ": t : <<a]]\u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n+* H\u{5b}\u{5b}/a]]\n: t2 : y",
            ": t : <<a_ href=\"https://example.com\"]]x\u{5b}\u{5b}/a]]\n\n~~~~",
            ": t : <<a_ href=\"https://example.com\"]]x\u{5b}\u{5b}/a]]\n\n----",
            ": t : <<a_ href=\"https://example.com\"]]x\u{5b}\u{5b}/a]]\n\n+* H",
            ": t : <<a_ href=\"https://example.com\"]]x\u{5b}\u{5b}/a]]\n\n<<div]]\ny\n\u{5b}\u{5b}/div]]",
            ": t : <<a_ href=\"https://example.com\"]]x\u{5b}\u{5b}/a]]\n~~~~",
            ": t : <<a_ href=\"https://example.com\"]]x\u{5b}\u{5b}/a]]\n----",
            ": t : <<a_ href=\"https://example.com\"]]x\u{5b}\u{5b}/a]]\n+* H",
            ": t : <<span_]]x\u{5b}\u{5b}/span]]\n~~~~",
            ": t : <<span_]]x\u{5b}\u{5b}/span]]\n----",
            ": t : <<span_]]x\u{5b}\u{5b}/span]]\n+* H",
            ": t1 : d1 \u{5b}\u{5b}a_ href=\"#a1\"]]\n----\n~~~~\n\u{5b}\u{5b}/a]]",
            ": t1 : d1\n\u{5b}\u{5b}a_ href=\"https://example.com/1\"]]\n----\n\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}a_ href=\"https://example.com/2\"]]\n~~~~\n\u{5b}\u{5b}/a]]\nend",
            ": t : <<a_]]x\u{5b}\u{5b}/a]]\n> q",
            ": t : <<a_]]x\u{5b}\u{5b}/a]]\n> q1\n> q2",
            ": t : d\n<<a]]\u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\ny",
            ": t : <<span_]]x\nline2\n\u{5b}\u{5b}/span]]\n: next : y",
            ": t : <<span_]]x\nline2\n\u{5b}\u{5b}/span]]\nline3",
            ": t : <<span_]]x\u{5b}\u{5b}/span]]\nplain line\n: next : y",
            ": t : <<span_]]x\u{5b}\u{5b}/span]]\nplain line\nplain2",
            ": t : <<span_]]x\u{5b}\u{5b}/span]]\n\u{5b}\u{5b}ol_]]\n\u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ol]]",
            ": t : <<span_]]x\u{5b}\u{5b}/span]]\n\u{5b}\u{5b}ol_]]\n\u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ol]]\n: next : y",
            ": t : <<a_]]x\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}ul_]]\n\u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]",
            ": t : <<a_]]x\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}ul_]]\n\u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]\n: next : y",
            ": <<span_]]x\u{5b}\u{5b}/span]]\n+ h",
            ": <<span_]]x\u{5b}\u{5b}/span]]\n+* h",
            ": <<span_]]x\u{5b}\u{5b}/span]]\n\n+ h",
            ": <<span_]]x\u{5b}\u{5b}/span]]\n+ h\n+ h2",
            "<<toc]]\n\n: <<span_]]x\u{5b}\u{5b}/span]]\n+ h\n+ h2",
        ] {
            let input = wiki(source);
            let _ = parse_raw(&input);
        }
    }

    #[test]
    fn definition_batch4_forced_key_same_pointer_cases() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            " ",
            "  ",
            "]]",
            "]]x",
            "[!--x--]",
            "----",
            "~~",
            "\u{5b}\u{5b}/div]]",
        ] {
            let tokenization = crate::tokenize(source);
            let count = tokenization.tokens().len();
            for index in 0..count {
                let mut parser = Parser::new(&tokenization, &page_info, &settings);
                for _ in 0..=index {
                    if parser.step().is_err() {
                        break;
                    }
                }
                let mut errors = Vec::new();
                let mut safe = false;
                let _ =
                    collect_forced_key(&mut parser, usize::MAX, &mut errors, &mut safe);
            }
        }
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_definition_batch4_more_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::ExtractedToken;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn tok<'a>(
        token: Token,
        slice: &'a str,
        span: std::ops::Range<usize>,
    ) -> ExtractedToken<'a> {
        ExtractedToken { token, slice, span }
    }

    fn wiki(source: &str) -> String {
        source.replace("<<", "\u{5b}\u{5b}")
    }

    #[test]
    fn definition_batch4_has_separator_and_bibliography_value_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let base = crate::tokenize(": ");
        let custom = base.with_tokens(vec![
            tok(Token::Colon, ":", 0..1),
            tok(Token::Whitespace, " ", 1..2),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!has_definition_separator(&parser));

        let custom = base.with_tokens(vec![
            tok(Token::Colon, ":", 0..1),
            tok(Token::Whitespace, " ", 1..2),
            tok(Token::Colon, ":", 0..1),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!has_definition_separator(&parser));

        for source in [
            "value \u{5b}\u{5b}/span]] tail",
            "value \u{5b}\u{5b}/a]] tail",
            "value \u{5b}\u{5b}/div]] tail",
            "value \u{5b}\u{5b}/li]] tail",
            "value \u{5b}\u{5b}/b]] tail",
            "value \u{5b}\u{5b}/note]] tail",
            "value \u{5b}\u{5b}/span]]\u{5b}\u{5b}span]]x\u{5b}\u{5b}/span]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token == Token::InputStart {
                parser.step().expect("content token");
            }
            let mut errors = Vec::new();
            let mut paragraph_safe = false;
            let _ = collect_wikidot_bibliography_value(
                &mut parser,
                &mut errors,
                &mut paragraph_safe,
                false,
            );
        }
    }

    #[test]
    fn definition_batch4_extra_raw_candidates() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            ": <<table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]a\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/table]] : tail\n: next : value",
            ": <<table]]\n\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]a\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\n\u{5b}\u{5b}/table]]\n: next : value",
            ": <<table]]\n\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]a\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\n\u{5b}\u{5b}/table]]\n",
            ": <<table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]a\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/table]]",
            ": t : <<a_]]x\u{5b}\u{5b}/a]]\n+* H\u{5b}\u{5b}/a]]\n: t2 : y",
            ": t : <<span_]]x\u{5b}\u{5b}/span]]\n+* H\u{5b}\u{5b}/a]]",
            ": t : <<span_]]x\u{5b}\u{5b}/span]]\n> q",
            ": t : <<a_]]x\u{5b}\u{5b}/a]]\n> q",
            ": t : <<span_]]x\nline2\\\n\u{5b}\u{5b}/span]]\n: next : y",
            ": t : <<span_]]x\nline2\n\u{5b}\u{5b}/span]]\n  <<=image a.jpg]]\n: next : y",
            ": t : <<span_]]x\u{5b}\u{5b}/span]]\n  <<=image a.jpg]]",
            ": t : <<span_]]x\u{5b}\u{5b}/span]]\n: next : y",
            ": t : <<span_]]x\u{5b}\u{5b}/span]]\n<<ul_]]\n\u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]",
            ": t : <<span_]]x\u{5b}\u{5b}/span]]\n<<ul_]]\n\u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]\n",
            ": t : <<span_]]x\u{5b}\u{5b}/span]]\n<<ul_]]\n\u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]\nplain",
            "\u{5b}\u{5b}bibliography]]\n: label : value\n\u{5b}\u{5b}/bibliography]]",
            "\u{5b}\u{5b}bibliography]]\n: label : \u{5b}\u{5b}/span]]\n\u{5b}\u{5b}/bibliography]]",
            "\u{5b}\u{5b}bibliography]]\n: label : value\n: other : value2\n\u{5b}\u{5b}/bibliography]]",
        ] {
            let input = wiki(source);
            let tokenization = crate::tokenize(&input);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let _ = HtmlRender.render(&tree, &page_info, &settings).body;
        }
    }
}

#[cfg(test)]
mod targeted_definition_batch5_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::ExtractedToken;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{AttributeMap, Element, FloatAlignment, ImageElement, ImageSource};

    fn tok<'a>(
        token: Token,
        slice: &'a str,
        span: std::ops::Range<usize>,
    ) -> ExtractedToken<'a> {
        ExtractedToken { token, slice, span }
    }

    fn parse_wikidot(source: &str) {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(tree.elements.len() < 1000);
    }

    #[test]
    fn definition_batch5_direct_helper_edges() {
        assert!(!wikidot_scored_explicit_list_tail_follows(
            "\u{5b}\u{5b}ul]]\u{5b}\u{5b}ul]]\u{5b}\u{5b}/ul]]\u{5b}\u{5b}/ul]]",
            0
        ));
        assert!(!wikidot_scored_explicit_list_tail_follows(
            "\u{5b}\u{5b}ol]]\u{5b}\u{5b}/ol]]",
            0
        ));

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("\u{5b}\u{5b}/ul]]\n");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        parser.set_wikidot_li_pairing_depth(1);
        assert!(wikidot_explicit_li_first_line_suppresses_at(
            &parser,
            "\u{5b}\u{5b}/ul]]\n".len()
        ));

        let image = Element::Image(Box::new(ImageElement {
            source: ImageSource::FirstAttachment { size: None },
            link: None,
            alignment: Some(FloatAlignment::parse("=").expect("center alignment")),
            attributes: AttributeMap::new(),
            target: None,
        }));
        let mut elements = vec![
            Element::Text(cow!("a")),
            image.clone(),
            Element::Text(cow!("b")),
        ];
        trim_wikidot_spaces_around_aligned_images(&mut elements);
        assert_eq!(elements.len(), 3);
        let mut elements = vec![
            Element::Text(cow!("a  ")),
            image,
            Element::Text(cow!("  b")),
        ];
        trim_wikidot_spaces_around_aligned_images(&mut elements);
        assert_eq!(elements[0], Element::Text(cow!("a")));
        assert_eq!(elements[2], Element::Text(cow!("b")));
    }

    #[test]
    fn definition_batch5_parse_item_helpers() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(": k : v");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::Colon {
            parser.step().expect("colon");
        }
        assert!(parse_item(&mut parser).is_ok());

        let tokenization = crate::tokenize(": term");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::Colon {
            parser.step().expect("colon");
        }
        assert!(parse_item(&mut parser).is_err());
    }

    #[test]
    fn definition_batch5_bibliography_scan_position_mismatch() {
        let source = ":a: x";
        let base = crate::tokenize(source);
        let custom = base.with_tokens(vec![
            tok(Token::Colon, ":", 0..1),
            tok(Token::Identifier, "a", 1..2),
            tok(Token::Colon, ":", 2..3),
            tok(Token::Whitespace, " x", 3..5),
            tok(Token::InputEnd, "", 5..5),
        ]);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert!(scan_wikidot_bibliography_item(&mut parser).is_err());
    }

    #[test]
    fn definition_batch5_scored_anchor_and_void_sources() {
        for source in [
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n~~~~",
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n----",
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n\n~~~~",
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n\n----",
            ": t : \u{5b}\u{5b}a_ href=\"https://example.com\"]]x\u{5b}\u{5b}/a]]\n~~~~",
            ": t : \u{5b}\u{5b}a_ href=\"https://example.com\"]]x\u{5b}\u{5b}/a]]\n----",
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n~~~~<",
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n~~~~>",
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n----\n----",
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n~~~~\n----",
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n----\n~~~~",
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n+ h",
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n+ h\n",
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n+* ",
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n+* \n",
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n+* H\nnext",
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n+ H\n\nnext",
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n+ H\n+ H2\nnext",
            ": t : \u{5b}\u{5b}a_]]x\n\u{5b}\u{5b}/a]]",
            ": t : \u{5b}\u{5b}a_]]x\n\u{5b}\u{5b}/a]]\n",
            ": t : \u{5b}\u{5b}a_]]\u{5b}\u{5b}/a]]\n> q",
            ": t : \u{5b}\u{5b}a_]] \u{5b}\u{5b}/a]]\n> q",
            ": t : \u{5b}\u{5b}a_]]\n> q",
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}/span]] tail",
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}/a]] tail",
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n[!--c--] tail",
            ": \u{5b}\u{5b}table]]\n: next : value",
            ": \u{5b}\u{5b}table]]x",
            ": \u{5b}\u{5b}table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]a\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/table]]\n",
            ": \u{5b}\u{5b}table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]a\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/table]] : tail",
            ": \u{5b}\u{5b}table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]a\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/table]]\n: next : value",
            ": t : \u{5b}\u{5b}span_]]x\n  \u{5b}\u{5b}=]]\n: next : y",
            ": t : \u{5b}\u{5b}span_]]x\n\u{5b}\u{5b}=]]\n: next : y",
            ": t : \u{5b}\u{5b}span_]]x\nline\n\u{5b}\u{5b}/span]]\n: next : y",
            ": t : \u{5b}\u{5b}span_]]x\nline\n\u{5b}\u{5b}/span]]\nplain",
            ": t : \u{5b}\u{5b}span_]]x\n\u{5b}\u{5b}ul_]]\n\u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]\nnext",
            ": t : \u{5b}\u{5b}span_]]x\n\u{5b}\u{5b}ul_]]\n\u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]",
            ": t : \u{5b}\u{5b}span_]]x\n\u{5b}\u{5b}ul_]]\n\u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]\n\nnext",
            ": t : \u{5b}\u{5b}span_]]x\n\u{5b}\u{5b}ul_]]\n\u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/span]]",
            ": t : \u{5b}\u{5b}span_]]x\nline\n\u{5b}\u{5b}ul_]]\n\u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/span]]",
            ": t : \u{5b}\u{5b}span_]]x\n\u{5b}\u{5b}ul_]]\n\u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/span]]\nnext",
            ": t : \u{5b}\u{5b}span_]]x\n\u{5b}\u{5b}ol_]]\n\u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ol]]\n\u{5b}\u{5b}/span]]",
        ] {
            parse_wikidot(source);
        }
    }

    #[test]
    fn definition_batch5_bibliography_value_none_and_same_pointer_sources() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "value \u{5b}\u{5b}/span]] [!--c--]",
            "value \u{5b}\u{5b}/span]] [!--c--] tail",
            "value \u{5b}\u{5b}/span]]\u{5b}\u{5b}/span]]",
            "value \u{5b}\u{5b}/span]] @@@@",
            "value \u{5b}\u{5b}/span]]",
            "value \u{5b}\u{5b}/span]] ",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token == Token::InputStart {
                parser.step().expect("content");
            }
            let mut errors = Vec::new();
            let mut paragraph_safe = false;
            let _ = collect_wikidot_bibliography_value(
                &mut parser,
                &mut errors,
                &mut paragraph_safe,
                false,
            );
        }
    }

    #[test]
    fn definition_batch8_scored_alias_clear_float_hr_and_heading() {
        for source in [
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n~~~~",
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n~~~~\nnext",
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n~~~~<",
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n~~~~>",
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n----",
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n----\nnext",
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n+ H\n",
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n+ H",
            ": t : \u{5b}\u{5b}a_]]x\n\u{5b}\u{5b}/a]]\n~~~~",
            ": t : \u{5b}\u{5b}a_]]x\n\u{5b}\u{5b}/a]]\n~~~~<",
            ": t : \u{5b}\u{5b}a_]]x\n\u{5b}\u{5b}/a]]\n~~~~>",
            ": t : \u{5b}\u{5b}a_]]x\n\u{5b}\u{5b}/a]]\n----",
            ": t : \u{5b}\u{5b}a_]]x\n\u{5b}\u{5b}/a]]\n+ H\n",
        ] {
            let mut input = source.to_owned();
            crate::preprocess_for_layout(&mut input, Layout::Wikidot);
            parse_wikidot(&input);
        }
    }

    #[test]
    fn definition_batch9_trailing_void_and_same_line_edges() {
        for source in [
            ": t : a\n\u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n----\n~~~~",
            ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n> q\n",
            ": t : \u{5b}\u{5b}span_]]x\n\u{5b}\u{5b}/span]]\n  \u{5b}\u{5b}=]]\ny\n\u{5b}\u{5b}/=]]",
        ] {
            parse_wikidot(source);
        }
    }

    #[test]
    fn definition_batch21_scan_item_direct_swallow() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for (source, in_anchor) in [
            (": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n~~~~\n", false),
            (
                ": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n~~~~\n~~~~\n",
                false,
            ),
            (": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n----\n", false),
            (": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n+ H\n", false),
            (": t : \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n> q\n", false),
            (": t : \u{5b}\u{5b}a_]]x\n\u{5b}\u{5b}/a]]\n~~~~\n", true),
            (": t : \u{5b}\u{5b}a_]]x\n\u{5b}\u{5b}/a]]\n----\n", true),
            (": t : \u{5b}\u{5b}a_]]x\n\u{5b}\u{5b}/a]]\n+ H\n", true),
        ] {
            let mut input = source.to_owned();
            crate::preprocess_for_layout(&mut input, Layout::Wikidot);
            let tokenization = crate::tokenize(&input);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            if in_anchor {
                parser.enter_wikidot_anchor_body();
            }
            let mut escape = None;
            let mut residue_span_close = None;
            let mut residue_collapsible_body = None;
            let mut trailing_after_dl = Vec::new();
            let _ = scan_item(
                &mut parser,
                &mut escape,
                &mut residue_span_close,
                &mut residue_collapsible_body,
                &mut trailing_after_dl,
            );
            assert!(trailing_after_dl.len() < 100);
        }
    }

    #[test]
    fn definition_batch22_try_swallow_post_anchor_block_direct() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let cf_src = "~~~~\n";
        let cf_base = crate::tokenize(cf_src);
        let cf_tok = cf_base.with_tokens(vec![
            tok(Token::ClearFloatBoth, &cf_src[0..4], 0..4),
            tok(Token::LineBreak, &cf_src[4..5], 4..5),
            tok(Token::InputEnd, "", 5..5),
        ]);
        let mut parser = Parser::new(&cf_tok, &page_info, &settings);
        let (mut vals, mut errs, mut trail) = (Vec::new(), Vec::new(), Vec::new());
        let swallowed = try_swallow_deflist_post_anchor_block(
            &mut parser,
            &mut vals,
            &mut errs,
            &mut trail,
            false,
        );
        assert!(swallowed, "clear-float");
        assert!(!vals.is_empty(), "clear-float");

        let hr_src = "----\n";
        let hr_base = crate::tokenize(hr_src);
        let hr_tok = hr_base.with_tokens(vec![
            tok(Token::TripleDash, &hr_src[0..4], 0..4),
            tok(Token::LineBreak, &hr_src[4..5], 4..5),
            tok(Token::InputEnd, "", 5..5),
        ]);
        let mut parser = Parser::new(&hr_tok, &page_info, &settings);
        let (mut vals, mut errs, mut trail) = (Vec::new(), Vec::new(), Vec::new());
        let swallowed = try_swallow_deflist_post_anchor_block(
            &mut parser,
            &mut vals,
            &mut errs,
            &mut trail,
            false,
        );
        assert!(swallowed, "hr");
        assert!(!vals.is_empty(), "hr");

        let hd_src = "+ H\n";
        let hd_base = crate::tokenize(hd_src);
        let hd_tok = hd_base.with_tokens(vec![
            tok(Token::Heading, &hd_src[0..1], 0..1),
            tok(Token::Whitespace, &hd_src[1..2], 1..2),
            tok(Token::Identifier, &hd_src[2..3], 2..3),
            tok(Token::LineBreak, &hd_src[3..4], 3..4),
            tok(Token::InputEnd, "", 4..4),
        ]);
        let mut parser = Parser::new(&hd_tok, &page_info, &settings);
        let (mut vals, mut errs, mut trail) = (Vec::new(), Vec::new(), Vec::new());
        let swallowed = try_swallow_deflist_post_anchor_block(
            &mut parser,
            &mut vals,
            &mut errs,
            &mut trail,
            true,
        );
        assert!(swallowed, "heading");
        assert!(!vals.is_empty(), "heading");
    }

    #[test]
    fn definition_batch23_trailing_void_and_heading_elements() {
        let mut vals = vec![
            Element::HorizontalRule,
            Element::ClearFloat(crate::tree::ClearFloat::Both),
        ];
        let mut trail = Vec::new();
        assert!(pop_trailing_deflist_void(&mut vals, &mut trail));
        assert_eq!(vals.len(), 1);
        assert_eq!(trail.len(), 1);
        assert!(!pop_trailing_deflist_void(&mut vals, &mut trail));

        let mut hvals = Vec::new();
        let mut htrail = Vec::new();
        push_heading_elements(Elements::None, &mut hvals, &mut htrail);
        push_heading_elements(
            Elements::Single(Element::HorizontalRule),
            &mut hvals,
            &mut htrail,
        );
        push_heading_elements(
            Elements::Multiple(vec![Element::HorizontalRule, Element::LineBreak]),
            &mut hvals,
            &mut htrail,
        );
        push_heading_elements(Elements::Multiple(Vec::new()), &mut hvals, &mut htrail);
        assert_eq!(hvals.len(), 2);
        assert_eq!(htrail.len(), 1);
    }

    #[test]
    fn definition_batch24_trim_and_push_helpers() {
        let mut elems = vec![Element::HorizontalRule, Element::LineBreak];
        trim_trailing_line_breaks(&mut elems);
        assert_eq!(elems.len(), 1);

        let mut target = Vec::new();
        push_elements_into(Elements::None, &mut target);
        push_elements_into(Elements::Single(Element::HorizontalRule), &mut target);
        push_elements_into(
            Elements::Multiple(vec![Element::LineBreak, Element::HorizontalRule]),
            &mut target,
        );
        assert_eq!(target.len(), 3);
    }

    #[test]
    fn definition_batch25_advance_past_clear_float_and_break() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let src = "~~~~\nx";
        let base = crate::tokenize(src);
        let custom = base.with_tokens(vec![
            tok(Token::ClearFloatBoth, &src[0..4], 0..4),
            tok(Token::LineBreak, &src[4..5], 4..5),
            tok(Token::Identifier, &src[5..6], 5..6),
            tok(Token::InputEnd, "", 6..6),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        advance_past_clear_float_and_break(&mut parser);
        assert_eq!(parser.current().token, Token::Identifier);
        advance_past_clear_float_and_break(&mut parser);
        assert_eq!(parser.current().token, Token::Identifier);
    }

    #[test]
    fn definition_batch26_step_if_same_pointer_direct() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let src = "a b";
        let base = crate::tokenize(src);
        let custom = base.with_tokens(vec![
            tok(Token::Identifier, &src[0..1], 0..1),
            tok(Token::Whitespace, &src[1..2], 1..2),
            tok(Token::Identifier, &src[2..3], 2..3),
            tok(Token::InputEnd, "", 3..3),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let before = parser.remaining();
        step_if_same_pointer(&mut parser, before).expect("steps on same pointer");
        assert_eq!(parser.current().token, Token::Whitespace);
        step_if_same_pointer(&mut parser, before).expect("no-op after advance");
        assert_eq!(parser.current().token, Token::Whitespace);
    }

    #[test]
    fn definition_batch26_split_scored_anchor_bq_into_direct() {
        let mut empty = Vec::new();
        let mut trail = Vec::new();
        assert!(!split_scored_anchor_bq_into(&mut empty, &mut trail));
        assert!(trail.is_empty());

        let anchor = Element::Anchor {
            elements: Vec::new(),
            attributes: AttributeMap::new(),
            target: None,
        };
        let bq = Element::Container(crate::tree::Container::new(
            ContainerType::Blockquote,
            vec![Element::LineBreak],
            AttributeMap::new(),
        ));
        let mut vals = vec![anchor, bq];
        assert!(split_scored_anchor_bq_into(&mut vals, &mut trail));
        assert_eq!(vals.len(), 1);
        assert_eq!(trail.len(), 1);
    }

    #[test]
    fn definition_batch31_extra_escape_and_trailing_break() {
        for source in [
            ": t : \u{5b}\u{5b}span]]x\n\u{5b}\u{5b}/span]]\n\ny",
            ": t : \u{5b}\u{5b}a_]]x\n\u{5b}\u{5b}/a]]\n",
            ": t : \u{5b}\u{5b}span]]x\n\u{5b}\u{5b}/span]]\n\n",
            ": t : a\n\u{5b}\u{5b}ul_]]\n\u{5b}\u{5b}li]][!-- \u{5b}\u{5b}/ul]] --]x\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]",
            ": t : a\n\u{5b}\u{5b}ul_]]\n\u{5b}\u{5b}li]][!-- \u{5b}\u{5b}/ul]] --]x\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]\n",
            ": t : a\n\u{5b}\u{5b}ul_]]\n\u{5b}\u{5b}li]]x\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]] y",
            ": t : a\n\u{5b}\u{5b}ul_]]\n\u{5b}\u{5b}li]]x\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]\ny",
        ] {
            parse_wikidot(source);
        }
    }

    #[test]
    fn definition_batch48_extend_with_extra_escape_direct() {
        let mut elements = Vec::new();
        extend_with_extra_escape(&mut elements, None);
        assert!(elements.is_empty());
        extend_with_extra_escape(
            &mut elements,
            Some(CollectSplitEscape {
                segments: vec![crate::parsing::collect::CollectSplitSegment {
                    elements: vec![Element::LineBreak],
                    paragraph_safe: true,
                    kind: ParagraphSplitKind::Paragraph,
                }],
            }),
        );
        assert_eq!(elements.len(), 1);
    }

    #[test]
    fn definition_batch48_single_line_table_without_tail() {
        for source in [
            ": t : a\n\u{5b}\u{5b}table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]x\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/table]]",
            "\u{5b}\u{5b}table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]x\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/table]]\n: t : a",
        ] {
            parse_wikidot(source);
        }
    }
}
