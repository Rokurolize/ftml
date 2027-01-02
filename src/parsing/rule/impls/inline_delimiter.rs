/*
 * parsing/rule/impls/inline_delimiter.rs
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
use crate::parsing::ParseSuccess;
use crate::parsing::collect::{SegmentCtx, TokenWindow, split_delimiter_end};
use crate::parsing::inline_scope::visit_children;
use crate::parsing::parser::closer_scan::count_scan_token_visit;
use crate::parsing::parser::{
    closer_whitespace_is_quote_row_prefix, wikidot_quoted_own_line_prefix,
};
use crate::tree::{AcceptsPartial, Container, Element, ListItem, PartialElement};
use std::borrow::Cow;

/// Wikidot's table rule runs before inline pairing and splits a glued marker
/// onto its own paragraph. A format whose body holds that table never pairs.
pub(super) fn note_vanished_empty_pair(parser: &mut Parser<'_, '_>) {
    if parser.current().token == Token::LineBreak {
        parser.mark_wikidot_vanished_pair_line();
    }
}

pub(super) fn legacy_format_body_contains_table(elements: &Elements<'_>) -> bool {
    let Elements::Single(Element::Container(container)) = elements else {
        return false;
    };
    container.elements().iter().any(|element| match element {
        Element::Table(_) => true,
        Element::Module(module) => !module.is_inline_host_fragment(),
        _ => false,
    })
}

/// Live rejects an inline format pair whose body holds an explicit list item
/// with a `[[code]]` block preceded by content — text, another block — in
/// that same item (measured on sandbox-for-codex for every format; the
/// markers stay literal there). An item whose code block is the FIRST
/// content keeps the pair: live forms it and segments around the block.
/// Each list item opens a fresh content scope; between items the rule is
/// irrelevant. At the top level the body's own sequence is one scope.
pub(super) fn legacy_format_body_code_preceded_by_content(
    elements: &Elements<'_>,
) -> bool {
    let Elements::Single(Element::Container(container)) = elements else {
        return false;
    };
    code_preceded_by_content_in_elements(container.elements())
}

pub(super) fn code_preceded_by_content_in_elements(elements: &[Element<'_>]) -> bool {
    list_items_have_content_before_code(elements)
        || top_level_has_content_before_code(elements)
}

fn top_level_has_content_before_code(elements: &[Element<'_>]) -> bool {
    let mut content = false;
    scope_has_content_before_code(elements, &mut content)
}

fn list_items_have_content_before_code(elements: &[Element<'_>]) -> bool {
    for element in elements {
        match element {
            Element::List { items, .. } => {
                for item in items.iter() {
                    if item_has_content_before_code(item) {
                        return true;
                    }
                }
            }
            _ => {
                let mut found = false;
                visit_children(element, &mut |children| {
                    if !found && list_items_have_content_before_code(children) {
                        found = true;
                    }
                });
                if found {
                    return true;
                }
            }
        }
    }
    false
}

fn item_has_content_before_code(item: &ListItem<'_>) -> bool {
    match item {
        ListItem::Elements { elements, .. } => {
            top_level_has_content_before_code(elements)
        }
        ListItem::SubList { element } => match element.as_ref() {
            Element::List { items, .. } => items.iter().any(item_has_content_before_code),
            _ => false,
        },
    }
}

fn scope_has_content_before_code(elements: &[Element<'_>], content: &mut bool) -> bool {
    for element in elements {
        match element {
            Element::LineBreak | Element::LineBreaks(_) => {}
            Element::Text(text) if text.trim().is_empty() => {}
            Element::Code(_) => {
                if *content {
                    return true;
                }
                *content = true;
            }
            Element::List { items, .. } => {
                for item in items.iter() {
                    if item_has_content_before_code(item) {
                        return true;
                    }
                }
                *content = true;
            }
            _ => {
                let mut recursed = false;
                visit_children(element, &mut |children| {
                    if !recursed && scope_has_content_before_code(children, content) {
                        recursed = true;
                    }
                });
                if recursed {
                    return true;
                }
                *content = true;
            }
        }
    }
    false
}

pub(crate) fn is_wikidot_underscore_break(
    source: &str,
    first: &ExtractedToken,
    rest: &[ExtractedToken],
) -> bool {
    first.token == Token::Whitespace
        && first.slice_in(source) == " "
        && rest
            .first()
            .is_some_and(|token| token.token == Token::Underscore)
        && rest.get(1).is_some_and(|token| {
            matches!(token.token, Token::LineBreak | Token::ParagraphBreak)
        })
}

pub(super) fn assert_unpadded_open<'r, 't>(
    parser: &mut Parser<'r, 't>,
    token: Token,
) -> Result<(), ParseError> {
    assert_step(parser, token)?;
    if parser.settings().layout.legacy()
        && parser.current().token == Token::DiscardedControl
        && matches!(parser.current_slice(), "\u{000b}" | "\u{000c}")
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.current().token == Token::Whitespace
        && !(parser.settings().layout.legacy()
            && is_wikidot_underscore_break(
                parser.full_text().inner(),
                parser.current(),
                parser.remaining(),
            ))
    {
        Err(parser.make_err(ParseErrorKind::RuleFailed))
    } else {
        Ok(())
    }
}

pub(super) fn container_closes_at_line_start(element: &Element) -> bool {
    matches!(
        element,
        Element::Container(container)
            if matches!(container.elements().last(), Some(Element::LineBreak))
    )
}

pub(super) fn append_wikidot_line_close_space(
    elements: Elements<'_>,
    wikidot: bool,
) -> Elements<'_> {
    match elements {
        Elements::Single(element)
            if wikidot && container_closes_at_line_start(&element) =>
        {
            Elements::Multiple(vec![element, text!(" ")])
        }
        other => other,
    }
}

pub(super) fn inline_body_padded_through_seams(elements: &[Element]) -> bool {
    let mut start = 0usize;
    let mut skipped_hidden = false;
    while start < elements.len() && is_suppression_seam(&elements[start]) {
        skipped_hidden = skipped_hidden || is_hidden_gate(&elements[start]);
        start += 1;
    }
    if skipped_hidden && start < elements.len() && is_space_text(&elements[start]) {
        return true;
    }
    let mut end = elements.len();
    skipped_hidden = false;
    while end > start && is_suppression_seam(&elements[end - 1]) {
        skipped_hidden = skipped_hidden || is_hidden_gate(&elements[end - 1]);
        end -= 1;
    }
    skipped_hidden && end > start && is_space_text(&elements[end - 1])
}

fn is_suppression_seam(element: &Element) -> bool {
    matches!(element, Element::Delayed(delayed) if delayed.is_suppression_seam())
}

fn is_hidden_gate(element: &Element) -> bool {
    matches!(element, Element::Delayed(delayed) if delayed.is_generated_suppression())
}

fn is_space_text(element: &Element) -> bool {
    matches!(element, Element::Text(text) if !text.is_empty() && text.bytes().all(|byte| byte == b' ' || byte == b'\t'))
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(super) enum ReachableCloseMode {
    Standard,
    BlockBarrier,
}

/// Block names whose body end is a hard barrier for BlockBarrier inline
/// formats: live extracts these bodies before inline pairing, so a
/// delimiter whose only reachable close sits past the enclosing block's
/// own closer never pairs. Segment and inline-container bodies whose
/// pairs live splits at the boundary instead (list items, `span`, and
/// the like) are deliberately absent.
const BLOCK_BARRIER_NAMES: &[&str] = &[
    "div",
    "collapsible",
    "footnote",
    "center",
    "bibliography",
    "note",
    "=",
    "<",
    ">",
    "table",
    "row",
    "cell",
    "hcell",
    "tabview",
    "tab",
];

fn post_list_gap_before(source: &str, tokens: &[ExtractedToken], index: usize) -> bool {
    let mut pos = index;
    loop {
        if pos == 0 {
            return false;
        }
        pos -= 1;
        match tokens[pos].token {
            Token::Whitespace | Token::LineBreak => {}
            Token::RightBlock => break,
            _ => return false,
        }
    }
    loop {
        if pos == 0 {
            return false;
        }
        pos -= 1;
        match tokens[pos].token {
            Token::Whitespace | Token::LineBreak => {}
            Token::Identifier
                if tokens[pos].slice_in(source).eq_ignore_ascii_case("ul")
                    || tokens[pos].slice_in(source).eq_ignore_ascii_case("ol") =>
            {
                break;
            }
            _ => return false,
        }
    }
    loop {
        if pos == 0 {
            return false;
        }
        pos -= 1;
        match tokens[pos].token {
            Token::Whitespace | Token::LineBreak => {}
            Token::LeftBlockEnd => break,
            _ => return false,
        }
    }
    true
}

fn close_on_vanished_definition_line(parser: &Parser<'_, '_>, byte: usize) -> bool {
    if !parser.settings().layout.legacy() {
        return false;
    }
    let source = parser.full_text().inner();
    let bytes = source.as_bytes();
    if byte > bytes.len() {
        return false;
    }
    let line_start = source[..byte].rfind('\n').map_or(0, |index| index + 1);
    if bytes.get(line_start) != Some(&b':')
        || !matches!(bytes.get(line_start + 1), Some(b' ' | b'\t'))
    {
        return false;
    }
    let line_end = source[line_start..]
        .find('\n')
        .map_or(source.len(), |offset| line_start + offset);
    let mut first = line_start + 1;
    while matches!(bytes.get(first), Some(b' ' | b'\t')) {
        first += 1;
    }
    if bytes.get(first) == Some(&b':') {
        let mut value = first + 1;
        while matches!(bytes.get(value), Some(b' ' | b'\t')) {
            value += 1;
        }
        if value < line_end {
            return false;
        }
    }
    let mut index = first;
    while index + 1 < line_end {
        if matches!(bytes[index], b' ' | b'\t') && bytes[index + 1] == b':' {
            return false;
        }
        index += 1;
    }
    true
}

fn closer_bare_before(tokens: &[ExtractedToken], index: usize) -> bool {
    let mut pos = index;
    while pos > 0 {
        pos -= 1;
        match tokens[pos].token {
            Token::Whitespace => {}
            Token::LineBreak | Token::ParagraphBreak => return true,
            _ => return false,
        }
    }
    true
}

fn paragraph_break_after_list_close(
    source: &str,
    tokens: &[ExtractedToken],
    index: usize,
) -> bool {
    if tokens
        .get(index)
        .is_none_or(|token| token.token != Token::ParagraphBreak)
    {
        return false;
    }
    let mut cursor = index;
    while cursor > 0 {
        let previous = &tokens[cursor - 1];
        if matches!(previous.token, Token::LineBreak | Token::ParagraphBreak) {
            cursor -= 1;
            continue;
        }
        break;
    }
    if cursor < 3 {
        return false;
    }
    let (Some(close), Some(name), Some(open)) = (
        tokens.get(cursor - 1),
        tokens.get(cursor - 2),
        tokens.get(cursor - 3),
    ) else {
        unreachable!("cursor bounds checked above");
    };
    close.token == Token::RightBlock
        && open.token == Token::LeftBlockEnd
        && name.token == Token::Identifier
        && (name.slice_in(source).eq_ignore_ascii_case("ul")
            || name.slice_in(source).eq_ignore_ascii_case("ol"))
}

fn block_start_at_line_start_slice(tokens: &[ExtractedToken], index: usize) -> bool {
    let mut pos = index;
    while pos > 0 {
        pos -= 1;
        match tokens[pos].token {
            Token::Whitespace => {}
            Token::LineBreak | Token::ParagraphBreak => return true,
            _ => return false,
        }
    }
    true
}

fn block_start_at_line_start(text: &str, span_start: usize) -> bool {
    let bytes = text.as_bytes();
    let mut pos = span_start.min(bytes.len());
    while pos > 0 {
        match bytes[pos - 1] {
            b' ' | b'\t' | b'\r' => pos -= 1,
            b'\n' => return true,
            _ => return false,
        }
    }
    true
}

fn opener_on_wikidot_center_line(parser: &Parser<'_, '_>, byte: usize) -> bool {
    if !parser.settings().layout.legacy() {
        return false;
    }
    let source = parser.full_text().inner();
    let end = byte.min(source.len());
    let line_start = source[..end].rfind('\n').map_or(0, |offset| offset + 1);
    let mut line = source[line_start..end].trim_start_matches([' ', '\t']);
    while let Some(rest) = line.strip_prefix('>') {
        line = rest.trim_start_matches([' ', '\t']);
    }
    line.starts_with("= ") || line.starts_with("=\t")
}

fn wikidot_extraction_block_boundary(
    parser: &Parser<'_, '_>,
    tokens: &[ExtractedToken],
    index: usize,
) -> bool {
    if !parser.settings().layout.legacy()
        || tokens[index].token != Token::LeftBlock
        || !matches!(
            &*block_name_at(parser.full_text().inner(), tokens, index),
            "bibliography" | "collapsible" | "toc"
        )
    {
        return false;
    }
    let source = parser.full_text().inner();
    let byte = tokens[index].span_start();
    block_start_at_line_start(source, byte)
        || wikidot_quoted_own_line_prefix(source, byte)
}

pub(super) fn retain_control_only_format(
    elements: &mut Elements<'_>,
    body_has_control: bool,
) {
    if !body_has_control {
        return;
    }
    if let Elements::Single(Element::Container(container)) = elements
        && container.elements().iter().all(|element| {
            matches!(element, Element::Delayed(delayed) if delayed.is_invisible_boundary())
        })
    {
        container
            .attributes_mut()
            .insert("data-ftml-control-only-format", Cow::Borrowed(""));
    }
}

pub(super) fn format_body_is_control_only(
    parser: &Parser<'_, '_>,
    opener_end: usize,
) -> bool {
    if !parser.settings().layout.legacy() {
        return false;
    }
    let source = parser.full_text().inner();
    let Some(span) = source.get(opener_end..parser.current().span_start()) else {
        return false;
    };
    let Some(delimiter) = source.as_bytes().get(opener_end.saturating_sub(1)).copied()
    else {
        return false;
    };
    let body = span.trim_end_matches(delimiter as char);
    !body.is_empty()
        && body.chars().all(|ch| {
            crate::parsing::is_discarded_control(ch)
                && !matches!(ch, '\u{000b}' | '\u{000c}')
        })
}

fn vertical_control_at_body_edge(
    source: &str,
    token: Token,
    tokens: &[ExtractedToken],
    close_index: usize,
) -> bool {
    if !matches!(
        token,
        Token::Bold
            | Token::Italics
            | Token::Underline
            | Token::Superscript
            | Token::Subscript
    ) {
        return false;
    }
    let is_vertical_control = |body: &ExtractedToken| {
        body.token == Token::DiscardedControl
            && matches!(body.slice_in(source), "\u{000b}" | "\u{000c}")
    };
    tokens.first().is_some_and(is_vertical_control)
        || close_index
            .checked_sub(1)
            .and_then(|index| tokens.get(index))
            .is_some_and(is_vertical_control)
}

fn unicode_space_body_at_anchor_close(
    source: &str,
    token: Token,
    name: &str,
    tokens: &[ExtractedToken],
    index: usize,
) -> bool {
    matches!(
        token,
        Token::Bold
            | Token::Italics
            | Token::Underline
            | Token::Superscript
            | Token::Subscript
    ) && (name.eq_ignore_ascii_case("a") || name.eq_ignore_ascii_case("anchor"))
        && index == 1
        && tokens[0].token == Token::Other
        && tokens[0].slice_in(source) == "\u{a0}"
}

#[derive(Debug, Copy, Clone)]
pub(super) struct TripleRunClose {
    pub open_end: usize,
    pub run_start: usize,
    pub run_end: usize,
    pub close_byte: usize,
}

pub(super) fn triple_run_close(
    parser: &Parser<'_, '_>,
    token: Token,
    delimiter: u8,
) -> Option<TripleRunClose> {
    if parser.current().token != token {
        return None;
    }
    let open_end = parser.current().span_end();
    let (run_start, run_end) = parser.triple_run_close_after(token, delimiter)?;
    Some(TripleRunClose {
        open_end,
        run_start,
        run_end,
        close_byte: run_start + 1,
    })
}

pub(super) fn complete_triple_run_close<'r, 't>(
    parser: &mut Parser<'r, 't>,
    collected: &mut ParseSuccess<'r, 't, Elements<'t>>,
    close: TripleRunClose,
    delimiter: char,
) -> Result<(), ParseError> {
    if parser.current().span_start() < close.run_start + 2 {
        return Ok(());
    }
    while parser.current().span_start() < close.run_end {
        parser.step()?;
    }
    if let Elements::Single(Element::Container(container)) = &mut collected.item {
        container
            .elements_mut()
            .push(Element::Text(Cow::Owned(delimiter.to_string())));
    }
    let trailing = close.run_end.saturating_sub(close.run_start + 3);
    if trailing > 0
        && let Elements::Single(element) = &collected.item
    {
        collected.item = Elements::Multiple(vec![
            element.clone(),
            Element::Text(Cow::Owned(delimiter.to_string().repeat(trailing))),
        ]);
    }
    Ok(())
}

pub(super) fn validate_reachable_close(
    parser: &Parser<'_, '_>,
    token: Token,
    split: Option<SplitDelimiter>,
    mode: ReachableCloseMode,
    triple: Option<TripleRunClose>,
) -> Result<(), ParseError> {
    let opener_start = parser.current().span_start();
    let tokens = parser.remaining();
    let scan_start = parser.ahead_token_index();
    let blocks_can_reject = block_end_can_reject(parser, mode);
    let absent = if split.is_some() || triple.is_some() {
        None
    } else {
        parser
            .delimiter_close_absent(token, scan_start)
            .or_else(|| {
                if blocks_can_reject {
                    None
                } else {
                    parser.delimiter_close_absent_context_free(token, scan_start)
                }
            })
    };
    if let Some(paragraph_break) = absent {
        return Err(if paragraph_break {
            parser.make_err(ParseErrorKind::RuleFailed)
        } else {
            parser.make_err(ParseErrorKind::EndOfInput)
        });
    }

    let mut paragraph_error = None;
    let suppress_breaks = parser.settings().layout.legacy();
    let gap_forgiveness = token == Token::Bold && suppress_breaks;
    let opener_bare = !tokens.first().is_some_and(|next| {
        !matches!(
            next.token,
            Token::Whitespace
                | Token::LineBreak
                | Token::ParagraphBreak
                | Token::InputEnd
        )
    });
    let mut forgave_post_list_gap = false;
    let mut crossed_list_item = false;
    let mut open_blocks = Vec::new();
    let mut pb_stack = Vec::new();
    let mut saw_break = false;
    let opener_on_center_line = opener_on_wikidot_center_line(parser, opener_start);
    let mut saw_block_pairing = false;
    let mut last_paragraph_break = None;
    let mut index = 0;
    let source = parser.full_text().inner();
    while index < tokens.len() {
        if tokens[index].token == Token::Other
            && tokens[index].slice_in(source) == "`"
            && let Some(end) =
                super::wikidot_code_token_end(source, tokens[index].span_start())
        {
            while index < tokens.len() && tokens[index].span_start() < end {
                index += 1;
            }
            continue;
        }
        if parser.settings().layout.legacy() {
            if matches!(tokens[index].token, Token::Raw | Token::LeftRaw)
                && let Some(span) =
                    parser.wikidot_raw_span_from(tokens[index].span_start())
                && span.start == tokens[index].span_start()
            {
                while index < tokens.len() && tokens[index].span_start() < span.end {
                    index += 1;
                }
                continue;
            }
        } else if tokens[index].token == Token::Raw
            && let Some(close) = (index + 1..tokens.len()).find(|&candidate| {
                matches!(
                    tokens[candidate].token,
                    Token::Raw
                        | Token::LineBreak
                        | Token::ParagraphBreak
                        | Token::InputEnd
                )
            })
        {
            if tokens[close].token == Token::Raw {
                index = close + 1;
                continue;
            }
            if tokens[close].token == Token::LineBreak
                && tokens
                    .get(close + 1)
                    .is_some_and(|next| next.token == Token::Raw)
            {
                index = close + 2;
                continue;
            }
        }
        count_scan_token_visit();
        if let Some(delimiter) = split
            && delimiter.is_half(&tokens[index], source)
            && tokens.get(index + 1).is_some_and(|next| {
                matches!(next.token, Token::LeftBlock | Token::LeftComment)
            })
            && TokenWindow::from_slice(&tokens[index..], parser.full_text().inner())
                .is_some_and(|window| {
                    split_delimiter_end(
                        window,
                        SegmentCtx::from_parser(parser),
                        delimiter,
                    )
                    .is_some()
                })
        {
            if let Some(error) = paragraph_error {
                return Err(error);
            }
            if mode == ReachableCloseMode::Standard
                && index > 0
                && tokens[index - 1].token == Token::Whitespace
                && !closer_whitespace_is_quote_row_prefix(
                    parser.full_text().inner(),
                    tokens[index - 1].span_start(),
                    tokens[index - 1].span_end(),
                )
            {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            if forgave_post_list_gap {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            if close_on_vanished_definition_line(parser, tokens[index].span_start()) {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            return Ok(());
        }
        match tokens[index].token {
            Token::LeftBlock | Token::LeftBlockStar => {
                let name = block_name_at(source, tokens, index);
                if is_block_name(&name) {
                    pb_stack.push(name);
                }
            }
            Token::LeftBlockEnd => {
                let name = block_name_at(source, tokens, index);
                if is_block_name(&name)
                    && let Some(pos) = pb_stack.iter().rposition(|n| *n == name)
                {
                    pb_stack.truncate(pos);
                }
            }
            _ => {}
        }
        if matches!(tokens[index].token, Token::BulletItem | Token::NumberedItem) {
            crossed_list_item = true;
        }
        match tokens[index].token {
            Token::LineBreak if opener_on_center_line => {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            Token::LineBreak
                if parser.settings().layout.legacy()
                    && (parser.quote_body_cursor().is_some()
                        || parser.native_blockquote_depth().is_some())
                    && pb_stack.is_empty()
                    && tokens
                        .get(index + 1)
                        .is_some_and(|t| t.token == Token::Quote)
                    && tokens.get(index + 2).is_some_and(|t| {
                        t.token == Token::Whitespace && t.slice_in(source) == " "
                    })
                    && tokens.get(index + 3).is_some_and(|t| {
                        matches!(
                            t.token,
                            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                        )
                    }) =>
            {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            Token::LeftBlock
                if wikidot_extraction_block_boundary(parser, tokens, index) =>
            {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            Token::InputEnd => {
                if split.is_none() && triple.is_none() && !saw_block_pairing {
                    if blocks_can_reject {
                        parser.record_delimiter_close_absent(
                            token,
                            scan_start,
                            last_paragraph_break,
                        );
                    } else {
                        parser.record_delimiter_close_absent_context_free(
                            token,
                            scan_start,
                            last_paragraph_break,
                        );
                    }
                }
                return Err(paragraph_error
                    .or_else(|| {
                        saw_break.then(|| parser.make_err(ParseErrorKind::RuleFailed))
                    })
                    .unwrap_or_else(|| parser.make_err(ParseErrorKind::EndOfInput)));
            }
            Token::ParagraphBreak => {
                last_paragraph_break = Some(scan_start + index);
                saw_break = true;
                let post_list_gap = parser.settings().layout.legacy()
                    && pb_stack.is_empty()
                    && !parser.in_wikidot_span_body()
                    && !parser.in_wikidot_size_body()
                    && !parser.in_wikidot_anchor_body()
                    && paragraph_break_after_list_close(source, tokens, index);
                if gap_forgiveness
                    && pb_stack.is_empty()
                    && !opener_bare
                    && post_list_gap_before(source, tokens, index)
                {
                    forgave_post_list_gap = true;
                } else if !post_list_gap && (!suppress_breaks || pb_stack.is_empty()) {
                    paragraph_error.get_or_insert_with(|| {
                        parser.make_err(ParseErrorKind::RuleFailed)
                    });
                }
            }
            Token::LeftBlock | Token::LeftBlockStar if blocks_can_reject => {
                saw_block_pairing = true;
                let name = block_name_at(source, tokens, index);
                if is_block_name(&name) {
                    let at_line_start = match mode {
                        ReachableCloseMode::BlockBarrier => block_start_at_line_start(
                            parser.full_text().inner(),
                            tokens[index].span_start(),
                        ),
                        ReachableCloseMode::Standard => {
                            block_start_at_line_start_slice(tokens, index)
                        }
                    };
                    open_blocks.push((name, at_line_start));
                }
            }
            Token::LeftLink if blocks_can_reject => {
                saw_block_pairing = true;
                if let Some(name) = link_name_at(source, tokens, index) {
                    open_blocks.push((name, true));
                }
            }
            Token::LeftBlockEnd if blocks_can_reject => {
                saw_block_pairing = true;
                let name = block_name_at(source, tokens, index);
                if !is_block_name(&name) {
                    // Symbol-named blocks (the alignment blocks `=`, `<`,
                    // `>`) never enter `open_blocks`, so a closer with
                    // such a name is always an enclosing barrier when a
                    // body boundary accepts it: an unclosed delimiter
                    // inside the block must not pair past it.
                    if end_block_fails(parser, &name, mode) {
                        return Err(parser.make_err(ParseErrorKind::RuleFailed));
                    }
                } else if let Some(pos) =
                    open_blocks.iter().rposition(|(n, _)| *n == name)
                {
                    let name_in_arm = match mode {
                        ReachableCloseMode::BlockBarrier => {
                            name == "note" || name == "collapsible" || name == "div"
                        }
                        ReachableCloseMode::Standard => name == "note",
                    };
                    if name_in_arm
                        && !open_blocks[pos].1
                        && end_block_fails(parser, &name, mode)
                    {
                        // Note, collapsible and div bodies are
                        // scan-delimited for this purpose: the pair
                        // scanner pairs such a head with the first
                        // closer after it. An exhibited (mid-line)
                        // opener inside the span does not shield its
                        // closer, so the closer fires and the span
                        // fails (probes
                        // muse-probe-exhibit-res-n2-balanced-span,
                        // muse-probe-exhibit-d2-p7-coll-same and the
                        // muse-probe-exhibit-d2-* family). A head at a
                        // line start is a real nested block and keeps
                        // the shield.
                        return Err(parser.make_err(ParseErrorKind::RuleFailed));
                    }
                    open_blocks.truncate(pos);
                } else if end_block_fails(parser, &name, mode)
                    && !unicode_space_body_at_anchor_close(
                        source, token, &name, tokens, index,
                    )
                    && !(mode == ReachableCloseMode::BlockBarrier
                        && crossed_list_item
                        && matches!(&*name, "table" | "row" | "cell" | "hcell"))
                {
                    // In BlockBarrier mode, a table-family closer the
                    // scan reached only by crossing native list items is
                    // fostered list content, not the enclosing cell's
                    // own end (the splice shapes pinned by the cell
                    // foster-tail fixtures), so it does not barrier the
                    // pair. Standard-mode scans keep barriering there,
                    // as their pinned splice behavior requires.
                    return Err(parser.make_err(ParseErrorKind::RuleFailed));
                }
            }
            current if current == token => {
                if let Some(error) = paragraph_error {
                    return Err(error);
                }
                let in_close_run = triple.is_some_and(|close| {
                    tokens[index].span_start() >= close.run_start
                        && tokens[index].span_start() <= close.close_byte
                });
                let entirely_before_close = triple.is_some_and(|close| {
                    tokens[index].span_start() >= close.run_start
                        && tokens[index].span_end() <= close.close_byte
                });
                if entirely_before_close {
                    index += 1;
                    continue;
                }
                if index == 1
                    && tokens[0].token == Token::LineBreak
                    && (opener_on_wikidot_center_line(parser, opener_start)
                        || parser.in_wikidot_bibliography_body())
                {
                    return Err(parser.make_err(ParseErrorKind::RuleFailed));
                }
                if parser.settings().layout.legacy()
                    && vertical_control_at_body_edge(source, token, tokens, index)
                {
                    return Err(parser.make_err(ParseErrorKind::RuleFailed));
                }
                if mode == ReachableCloseMode::Standard
                    && !in_close_run
                    && index > 0
                    && tokens[index - 1].token == Token::Whitespace
                    && !closer_whitespace_is_quote_row_prefix(
                        parser.full_text().inner(),
                        tokens[index - 1].span_start(),
                        tokens[index - 1].span_end(),
                    )
                {
                    return Err(parser.make_err(ParseErrorKind::RuleFailed));
                }
                if forgave_post_list_gap && closer_bare_before(tokens, index) {
                    return Err(parser.make_err(ParseErrorKind::RuleFailed));
                }
                if close_on_vanished_definition_line(parser, tokens[index].span_start()) {
                    return Err(parser.make_err(ParseErrorKind::RuleFailed));
                }
                return Ok(());
            }
            _ => {}
        }
        index += 1;
    }
    Err(parser.make_err(ParseErrorKind::EndOfInput))
}

fn block_end_can_reject(parser: &Parser<'_, '_>, mode: ReachableCloseMode) -> bool {
    if parser.discarding_hidden_body() {
        return true;
    }
    match mode {
        ReachableCloseMode::BlockBarrier => {
            parser
                .body_end_boundary_names()
                .iter()
                .any(|name| BLOCK_BARRIER_NAMES.contains(name))
                || [
                    "div",
                    "collapsible",
                    "footnote",
                    "center",
                    "bibliography",
                    "note",
                ]
                .into_iter()
                .any(|name| end_block_fails(parser, name, mode))
        }
        ReachableCloseMode::Standard => {
            !parser.body_end_boundaries_is_empty()
                || parser.in_wikidot_span_body()
                || parser.in_wikidot_literal_alias_body()
                || parser.in_wikidot_anchor_body()
                || parser.in_wikidot_div_body()
                || parser.in_wikidot_center_body()
                || parser.in_wikidot_bibliography_body()
        }
    }
}

fn end_block_fails(
    parser: &Parser<'_, '_>,
    name: &str,
    mode: ReachableCloseMode,
) -> bool {
    if parser.discarding_hidden_body() && parser.hidden_body_boundary_accepts(name) {
        return true;
    }
    match mode {
        ReachableCloseMode::Standard => {
            parser.body_end_boundary_accepts(name)
                || (name == "span"
                    && (parser.in_wikidot_span_body()
                        || parser.in_wikidot_literal_alias_body()))
                || (name == "a"
                    && (parser.in_wikidot_anchor_body()
                        || parser.in_wikidot_literal_alias_body()))
                || (name == "div"
                    && (parser.in_wikidot_div_body()
                        || parser.in_wikidot_literal_alias_body()))
                || (name == "center" && parser.in_wikidot_center_body())
                || (name == "bibliography" && parser.in_wikidot_bibliography_body())
        }
        ReachableCloseMode::BlockBarrier => {
            (BLOCK_BARRIER_NAMES.contains(&name)
                && parser.body_end_boundary_accepts(name))
                || (matches!(
                    name,
                    "div"
                        | "collapsible"
                        | "footnote"
                        | "center"
                        | "bibliography"
                        | "note"
                ) && ((name == "div" && parser.in_wikidot_div_body())
                    || (name == "center" && parser.in_wikidot_center_body())
                    || (name == "bibliography" && parser.in_wikidot_bibliography_body())
                    || (name == "collapsible" && parser.in_wikidot_collapsible())))
        }
    }
}

pub(super) fn body_crosses_item_boundary(parser: &Parser<'_, '_>, close: Token) -> bool {
    if parser.accepts_partial() != AcceptsPartial::ListItem {
        return false;
    }
    let remaining = parser.remaining();
    let mut tokens = Vec::with_capacity(remaining.len() + 1);
    tokens.push(parser.current().clone());
    tokens.extend_from_slice(remaining);
    let mut blocks = Vec::new();
    let mut raw = false;
    let mut monospace = 0usize;
    for (index, token) in tokens.iter().enumerate() {
        if token.token == close
            || token.token == Token::ParagraphBreak
            || token.token == Token::InputEnd
        {
            return false;
        }
        match token.token {
            Token::Raw => raw = !raw,
            Token::LeftRaw => raw = true,
            Token::RightRaw => raw = false,
            Token::LeftMonospace => monospace += 1,
            Token::RightMonospace => monospace = monospace.saturating_sub(1),
            _ => {}
        }
        if raw || monospace > 0 {
            continue;
        }
        match token.token {
            Token::LeftBlock | Token::LeftBlockStar => {
                let name = block_name_at(parser.full_text().inner(), &tokens, index);
                if !name.is_empty() && name != "li" {
                    blocks.push(name);
                }
            }
            Token::LeftBlockEnd => {
                let name = block_name_at(parser.full_text().inner(), &tokens, index);
                if blocks.is_empty() {
                    if matches!(&*name, "li" | "ul" | "ol") {
                        return true;
                    }
                } else if blocks.last().is_some_and(|open| *open == name) {
                    blocks.pop();
                }
            }
            _ => {}
        }
    }
    false
}

pub(super) fn block_name_at<'t>(
    source: &'t str,
    tokens: &[ExtractedToken],
    index: usize,
) -> Cow<'t, str> {
    enum Name<'t> {
        Empty,
        One(&'t str),
        Many(String),
    }

    impl<'t> Name<'t> {
        fn push(&mut self, text: &'t str) {
            match self {
                Self::Empty => *self = Self::One(text),
                Self::One(first) => {
                    let mut name = String::with_capacity(first.len() + text.len() + 8);
                    name.push_str(first);
                    name.push_str(text);
                    *self = Self::Many(name);
                }
                Self::Many(name) => name.push_str(text),
            }
        }
    }

    let mut name = Name::Empty;
    let mut pos = index + 1;
    while let Some(tok) = tokens.get(pos) {
        match tok.token {
            Token::Whitespace
            | Token::LineBreak
            | Token::ParagraphBreak
            | Token::RightBlock => break,
            Token::LeftBlockStar => {}
            Token::LeftBlock => match segment_close_at(source, tokens, pos) {
                Some(next) => {
                    pos = next;
                    continue;
                }
                None => name.push(tok.slice_in(source)),
            },
            _ => name.push(tok.slice_in(source)),
        }
        pos += 1;
    }
    match name {
        Name::Empty => Cow::Borrowed(""),
        Name::One(name) => {
            let name = name.strip_suffix('_').unwrap_or(name);
            if name.bytes().any(|byte| byte.is_ascii_uppercase()) {
                Cow::Owned(name.to_ascii_lowercase())
            } else {
                Cow::Borrowed(name)
            }
        }
        Name::Many(mut name) => {
            if name.ends_with('_') {
                name.pop();
            }
            name.make_ascii_lowercase();
            Cow::Owned(name)
        }
    }
}

fn segment_head_at(source: &str, tokens: &[ExtractedToken], pos: usize) -> Option<usize> {
    let mut inner = pos + 1;
    if tokens
        .get(inner)
        .is_some_and(|tok| tok.token == Token::Whitespace)
    {
        inner += 1;
    }
    let tok = tokens.get(inner)?;
    if tok.token == Token::Identifier
        && (tok.slice_in(source).eq_ignore_ascii_case("iftags")
            || tok.slice_in(source).eq_ignore_ascii_case("ifcategory"))
    {
        Some(inner + 1)
    } else {
        None
    }
}

fn segment_close_at(
    source: &str,
    tokens: &[ExtractedToken],
    start: usize,
) -> Option<usize> {
    segment_head_at(source, tokens, start)?;
    let mut depth = 1usize;
    let mut pos = start + 1;
    while let Some(tok) = tokens.get(pos) {
        match tok.token {
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                return None;
            }
            Token::LeftBlock => {
                if segment_head_at(source, tokens, pos).is_some() {
                    depth += 1;
                }
            }
            Token::LeftBlockEnd => {
                if let Some(after_name) = segment_head_at(source, tokens, pos) {
                    depth -= 1;
                    if depth == 0 {
                        return match tokens.get(after_name).map(|tok| tok.token) {
                            Some(Token::RightBlock) | Some(Token::RightLink) => {
                                Some(after_name + 1)
                            }
                            _ => None,
                        };
                    }
                }
            }
            _ => {}
        }
        pos += 1;
    }
    None
}

pub(super) fn is_block_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub(super) fn link_name_at<'t>(
    source: &'t str,
    tokens: &[ExtractedToken],
    index: usize,
) -> Option<Cow<'t, str>> {
    match tokens.get(index + 1) {
        Some(tok) if tok.token == Token::Identifier => {
            if tok.slice_in(source).chars().any(|character| {
                let mut lowercase = character.to_lowercase();
                lowercase.next() != Some(character) || lowercase.next().is_some()
            }) {
                Some(Cow::Owned(tok.slice_in(source).to_lowercase()))
            } else {
                Some(Cow::Borrowed(tok.slice_in(source)))
            }
        }
        _ => None,
    }
}

pub(super) fn append_split_close_leftover<'t>(
    elements: Elements<'t>,
    leftover: String,
) -> Elements<'t> {
    let text = Element::Text(Cow::Owned(leftover));
    match elements {
        Elements::None => Elements::Single(text),
        Elements::Single(element) => Elements::Multiple(vec![element, text]),
        Elements::Multiple(mut elements) => {
            elements.push(text);
            Elements::Multiple(elements)
        }
    }
}

pub(super) fn prepend_split_close_leftover<'r, 't>(
    collected: ParseSuccess<'r, 't, Elements<'t>>,
    leftover: &str,
) -> ParseSuccess<'r, 't, Elements<'t>> {
    let text = leftover.to_owned();
    collected.map(|elements| match elements {
        Elements::Single(Element::Container(container)) => {
            let mut children = Vec::with_capacity(container.elements().len() + 1);
            children.push(Element::Text(Cow::Owned(text)));
            children.extend(container.elements().iter().cloned());
            Elements::Single(Element::Container(Box::new(Container::new(
                container.ctype(),
                children,
                container.attributes().clone(),
            ))))
        }
        elements => elements,
    })
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(super) struct InlineFinishContext {
    pub in_anchor_body: bool,
    pub inside_note: bool,
    pub body_has_control: bool,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(super) struct InlineFormatChecks {
    pub flow_block_and_note: bool,
    pub table: bool,
    pub keep_empty_footnote_owner: bool,
}

pub(super) enum PostCollectInlineFormat<'t> {
    Vanished(Elements<'t>),
    Continue(Elements<'t>, Option<String>),
}

pub(super) fn validate_and_clean_inline_format<'r, 't>(
    parser: &mut Parser<'r, 't>,
    mut elements: Elements<'t>,
    ctx: InlineFinishContext,
    leftover: Option<String>,
    checks: InlineFormatChecks,
) -> Result<PostCollectInlineFormat<'t>, ParseError> {
    let legacy = parser.settings().layout.legacy();
    if legacy
        && matches!(
            &elements,
            Elements::Single(Element::Container(container))
                if inline_body_padded_through_seams(container.elements())
        )
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if legacy && checks.flow_block_and_note {
        if super::bold::bold_body_crosses_flow_block(&elements) {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        if ctx.inside_note && super::bold::body_contains_literal_note_region(&elements) {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
    }
    if parser.in_footnote()
        && super::bold::body_contains_literal_footnote_close(&elements)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if legacy && checks.table && legacy_format_body_contains_table(&elements) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if legacy && legacy_format_body_code_preceded_by_content(&elements) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    retain_control_only_format(&mut elements, ctx.body_has_control);
    if legacy && !ctx.body_has_control {
        let mut hoisted_trailing_space = false;
        if let Elements::Single(Element::Container(container)) = &mut elements
            && matches!(
                container.elements().last(),
                Some(Element::Text(text)) if text == " "
            )
        {
            container.elements_mut().pop();
            hoisted_trailing_space = true;
        }
        if hoisted_trailing_space {
            let is_now_empty = matches!(
                &elements,
                Elements::Single(Element::Container(container))
                    if container.elements().is_empty()
            );
            if is_now_empty {
                let base = Elements::Single(text!(" "));
                let elements = match leftover {
                    Some(leftover) => append_split_close_leftover(base, leftover),
                    None => base,
                };
                return Ok(PostCollectInlineFormat::Vanished(elements));
            }
            let Elements::Single(element) = elements else {
                unreachable!("hoisted trailing space requires single element");
            };
            elements = Elements::Multiple(vec![element, text!(" ")]);
        }
    }
    if legacy
        && !ctx.body_has_control
        && matches!(
            &elements,
            Elements::Single(Element::Container(container)) if container.elements().is_empty()
        )
    {
        let base = if checks.keep_empty_footnote_owner
            && super::footnote_first::starts_footnote(parser)
        {
            Elements::Single(Element::Partial(PartialElement::WikidotEmptyInlineOwner))
        } else {
            Elements::None
        };
        let elements = match leftover {
            Some(leftover) => append_split_close_leftover(base, leftover),
            None => base,
        };
        if matches!(elements, Elements::None) {
            note_vanished_empty_pair(parser);
        }
        return Ok(PostCollectInlineFormat::Vanished(elements));
    }
    Ok(PostCollectInlineFormat::Continue(elements, leftover))
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(super) struct OpenInlineScopes {
    pub span: bool,
    pub size: bool,
    pub anchor: bool,
}

impl OpenInlineScopes {
    pub(super) fn any(self) -> bool {
        self.span || self.size || self.anchor
    }

    pub(super) fn matches_close_name(self, name: &str) -> bool {
        (self.span && name.eq_ignore_ascii_case("span"))
            || (self.size && name.eq_ignore_ascii_case("size"))
            || (self.anchor && name.eq_ignore_ascii_case("a"))
    }
}

pub(super) fn wikidot_tail_closes_open_inline<'r, 't>(
    parser: &Parser<'r, 't>,
    open: OpenInlineScopes,
) -> bool {
    let mut scan = parser.clone();
    loop {
        match scan.current().token {
            Token::LeftBlockEnd => {
                let mut close = scan.clone();
                if let Ok((name, _)) = close.get_wikidot_end_block_with_residual() {
                    if open.matches_close_name(name) {
                        return true;
                    }
                    scan.update(&close);
                    continue;
                }
            }
            Token::ParagraphBreak | Token::InputEnd => return false,
            _ => {}
        }
        if scan.step().is_err() {
            return false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_inline_scopes_any_and_matches_close_name() {
        let none = OpenInlineScopes {
            span: false,
            size: false,
            anchor: false,
        };
        assert!(!none.any());
        assert!(!none.matches_close_name("span"));
        assert!(!none.matches_close_name("size"));
        assert!(!none.matches_close_name("a"));

        let span_only = OpenInlineScopes {
            span: true,
            size: false,
            anchor: false,
        };
        assert!(span_only.any());
        assert!(span_only.matches_close_name("SPAN"));
        assert!(!span_only.matches_close_name("size"));
        assert!(!span_only.matches_close_name("a"));

        let size_and_anchor = OpenInlineScopes {
            span: false,
            size: true,
            anchor: true,
        };
        assert!(size_and_anchor.any());
        assert!(!size_and_anchor.matches_close_name("span"));
        assert!(size_and_anchor.matches_close_name("Size"));
        assert!(size_and_anchor.matches_close_name("A"));
    }
}

#[cfg(test)]
mod targeted_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::delayed::DelayedElement;
    use crate::layout::Layout;
    use crate::parsing::{ExtractedToken, ParseSuccess, Parser};
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        AcceptsPartial, AttributeMap, CodeBlock, ContainerType, HostFragment, ListType,
        Module,
    };

    fn token(kind: Token, slice: &str, span: std::ops::Range<usize>) -> ExtractedToken {
        let end = if span.end == span.start + slice.len() {
            span.end
        } else {
            span.start + slice.len()
        };
        ExtractedToken::new(kind, slice, span.start..end)
    }

    fn list(items: Vec<ListItem<'static>>) -> Element<'static> {
        Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(items),
            wikidot_explicit_block: false,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }
    }

    fn item(elements: Vec<Element<'static>>) -> ListItem<'static> {
        ListItem::Elements {
            attributes: AttributeMap::new(),
            elements: Box::new(elements),
        }
    }

    fn code() -> Element<'static> {
        Element::Code(Box::new(CodeBlock::default()))
    }

    fn container(children: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            children,
            AttributeMap::new(),
        )))
    }

    #[test]
    fn legacy_code_preceded_content_walks_nested_lists() {
        let content_list = list(vec![item(vec![text!("x"), code()])]);
        assert!(code_preceded_by_content_in_elements(std::slice::from_ref(
            &content_list
        )));
        let nested = container(vec![content_list.clone()]);
        assert!(list_items_have_content_before_code(&[nested]));

        let sublist_non_list = ListItem::SubList {
            element: Box::new(text!("x")),
        };
        assert!(!item_has_content_before_code(&sublist_non_list));

        let mut content = false;
        assert!(scope_has_content_before_code(&[content_list], &mut content));

        let mut content = false;
        assert!(scope_has_content_before_code(
            &[container(vec![text!("x"), code()])],
            &mut content,
        ));
    }

    #[test]
    fn legacy_table_scan_treats_only_block_host_fragments_as_tables() {
        let body = |element| {
            Elements::Single(Element::Container(Box::new(Container::new(
                ContainerType::Span,
                vec![element],
                AttributeMap::new(),
            ))))
        };
        assert!(legacy_format_body_contains_table(&body(Element::Table(
            Box::new(crate::tree::Table {
                table_type: Default::default(),
                attributes: AttributeMap::new(),
                rows: Vec::new(),
            }),
        ))));
        assert!(legacy_format_body_contains_table(&body(Element::Module(
            Box::new(Module::host_fragment(HostFragment::block(
                "figure",
                "[[figure]]",
            )))
        ))));
        assert!(!legacy_format_body_contains_table(&body(Element::Module(
            Box::new(Module::host_fragment(HostFragment::inline(
                "timer",
                "[[timer]]",
            )))
        ))));
    }

    #[test]
    fn unpadded_open_rejects_plain_whitespace_body() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "** ";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Bold, "**", 0..2),
            token(Token::Whitespace, " ", 2..3),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert!(assert_unpadded_open(&mut parser, Token::Bold).is_err());
    }

    #[test]
    fn seam_helpers_detect_hidden_gates_and_space_text() {
        let hidden = Element::Delayed(DelayedElement::suppressed(&[]));
        let elements = [hidden, text!(" ")];
        assert!(inline_body_padded_through_seams(&elements));
        assert!(is_space_text(&text!(" ")));
        assert!(is_space_text(&text!("\t ")));
        assert!(!is_space_text(&text!("")));
        assert!(!is_space_text(&text!(" x")));
        assert!(!is_space_text(&text!("x")));
    }

    #[test]
    fn list_gap_definition_line_and_simple_token_helpers() {
        let empty: Vec<ExtractedToken> = Vec::new();
        assert!(!post_list_gap_before("", &empty, 0));

        let tokens = [
            token(Token::LeftBlockEnd, "[[/li]]", 0..7),
            token(Token::Whitespace, " ", 7..8),
            token(Token::Identifier, "ul", 8..10),
            token(Token::Whitespace, " ", 10..11),
            token(Token::RightBlock, "]]", 11..13),
            token(Token::Whitespace, " ", 13..14),
        ];
        assert!(post_list_gap_before("[[/li]] ul ]] ", &tokens, 6));

        let page_info = PageInfo::dummy();
        let legacy = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let page = crate::tokenize("x");
        let parser = Parser::new(&page, &page_info, &legacy);
        assert!(!close_on_vanished_definition_line(&parser, 5));
        let line = crate::tokenize(": :");
        let parser = Parser::new(&line, &page_info, &legacy);
        assert!(close_on_vanished_definition_line(&parser, 0));

        assert!(closer_bare_before(
            &[token(Token::Whitespace, " ", 0..1)],
            1
        ));
        assert!(!paragraph_break_after_list_close("", &empty, 0));
        assert!(!paragraph_break_after_list_close(
            "\n\n\n",
            &[
                token(Token::LineBreak, "\n", 0..1),
                token(Token::ParagraphBreak, "\n\n", 1..3),
            ],
            1,
        ));
        assert!(block_start_at_line_start("   ", 3));
    }

    #[test]
    fn control_only_and_format_validation_branches() {
        let hidden_boundary = Element::Delayed(DelayedElement::typography_boundary());
        let mut elements =
            Elements::Single(Element::Container(Box::new(crate::tree::Container::new(
                ContainerType::Paragraph,
                vec![hidden_boundary],
                AttributeMap::new(),
            ))));
        retain_control_only_format(&mut elements, true);
        assert!(matches!(
            &elements,
            Elements::Single(Element::Container(container))
                if container
                    .attributes()
                    .get()
                    .contains_key("data-ftml-control-only-format")
        ));

        let page_info = PageInfo::dummy();
        let legacy = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "x";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![token(Token::Other, "", 0..0)]);
        let parser = Parser::new(&custom, &page_info, &legacy);
        assert!(!format_body_is_control_only(&parser, 1));
        let empty = crate::tokenize("");
        let custom = empty.with_tokens(vec![token(Token::Other, "", 0..0)]);
        let parser = Parser::new(&custom, &page_info, &legacy);
        assert!(!format_body_is_control_only(&parser, 0));
    }

    #[test]
    fn triple_run_completion_and_segment_close_helpers() {
        let page_info = PageInfo::dummy();
        let legacy = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "xxxx";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Other, &source[2..3], 2..3),
            token(Token::Other, &source[3..4], 3..4),
            token(Token::InputEnd, "", 4..4),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &legacy);
        let close = TripleRunClose {
            open_end: 0,
            run_start: 0,
            run_end: 4,
            close_byte: 1,
        };
        let mut collected = ParseSuccess::new(
            Elements::Single(container(vec![text!("a")])),
            Vec::new(),
            true,
        );
        complete_triple_run_close(&mut parser, &mut collected, close, ',')
            .expect("triple run completion should succeed");
        assert!(matches!(
            collected.item,
            Elements::Multiple(ref list) if list.len() == 2
        ));

        let simple = crate::tokenize("x");
        let parser = Parser::new(&simple, &page_info, &legacy);
        assert!(triple_run_close(&parser, Token::Subscript, b',').is_none());

        let tokens = [
            token(Token::LeftBlock, "[[", 0..2),
            token(Token::Identifier, "iftags", 2..8),
            token(Token::LeftBlock, "[[", 8..10),
            token(Token::Identifier, "iftags", 10..16),
            token(Token::LeftBlockEnd, "[[/", 16..19),
            token(Token::Identifier, "iftags", 19..25),
            token(Token::RightBlock, "]]", 25..27),
            token(Token::LeftBlockEnd, "[[/", 27..30),
            token(Token::Identifier, "iftags", 30..36),
            token(Token::RightBlock, "]]", 36..38),
        ];
        assert_eq!(
            segment_close_at("[[iftags[[iftags[[/iftags]][[/iftags]]", &tokens, 0),
            Some(10)
        );
        assert_eq!(
            segment_close_at("[[iftags[[iftags[[/iftags]][[/iftags]]", &tokens[..2], 0),
            None
        );
    }

    #[test]
    fn split_leftover_and_inline_format_cleanup_paths() {
        assert_eq!(
            append_split_close_leftover(Elements::None, "x".to_owned()),
            Elements::Single(text!("x")),
        );
        assert_eq!(
            append_split_close_leftover(Elements::Single(text!("a")), "x".to_owned(),),
            Elements::Multiple(vec![text!("a"), text!("x")]),
        );
        assert_eq!(
            append_split_close_leftover(
                Elements::Multiple(vec![text!("a")]),
                "x".to_owned(),
            ),
            Elements::Multiple(vec![text!("a"), text!("x")]),
        );

        let collected = ParseSuccess::new(Elements::Single(text!("a")), Vec::new(), true);
        let result = prepend_split_close_leftover(collected, "x");
        assert_eq!(result.item, Elements::Single(text!("a")));

        let page_info = PageInfo::dummy();
        let legacy = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("x");
        let mut parser = Parser::new(&tokenization, &page_info, &legacy);
        let ctx = InlineFinishContext {
            in_anchor_body: false,
            inside_note: false,
            body_has_control: false,
        };
        let checks = InlineFormatChecks {
            flow_block_and_note: false,
            table: false,
            keep_empty_footnote_owner: false,
        };
        let hidden = Element::Delayed(DelayedElement::suppressed(&[]));
        let padded = Elements::Single(container(vec![hidden, text!(" ")]));
        assert!(
            validate_and_clean_inline_format(&mut parser, padded, ctx, None, checks)
                .is_err()
        );

        let trailing = Elements::Single(container(vec![text!(" ")]));
        let result = validate_and_clean_inline_format(
            &mut parser,
            trailing,
            ctx,
            Some("x".to_owned()),
            checks,
        )
        .expect("trailing space format should vanish");
        assert!(matches!(
            result,
            PostCollectInlineFormat::Vanished(Elements::Multiple(list)) if list.len() == 2
        ));

        let kept = Elements::Single(container(vec![text!("a"), text!(" ")]));
        let result =
            validate_and_clean_inline_format(&mut parser, kept, ctx, None, checks)
                .expect("container with content should continue");
        assert!(matches!(
            result,
            PostCollectInlineFormat::Continue(Elements::Multiple(list), None)
                if list.len() == 2
        ));

        let empty = Elements::Single(container(Vec::new()));
        let result = validate_and_clean_inline_format(
            &mut parser,
            empty,
            ctx,
            Some("x".to_owned()),
            checks,
        )
        .expect("empty format should vanish with leftover");
        assert!(matches!(
            result,
            PostCollectInlineFormat::Vanished(Elements::Single(_))
        ));
    }

    #[test]
    fn inline_body_boundary_and_tail_scan_guards() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "x";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![token(Token::Other, "x", 0..1)]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        parser.set_accepts_partial(AcceptsPartial::ListItem);
        assert!(!body_crosses_item_boundary(&parser, Token::Bold));

        let open = OpenInlineScopes {
            span: true,
            size: false,
            anchor: false,
        };
        assert!(!wikidot_tail_closes_open_inline(&parser, open));
    }
}

#[cfg(test)]
mod targeted_tests_more {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::{ExtractedToken, Parser, Token};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn token(kind: Token, slice: &str, span: std::ops::Range<usize>) -> ExtractedToken {
        let end = if span.end == span.start + slice.len() {
            span.end
        } else {
            span.start + slice.len()
        };
        ExtractedToken::new(kind, slice, span.start..end)
    }

    #[test]
    fn reachable_close_reports_split_paragraph_and_gap_errors() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let segment_source = "[[iftags +missing]]x[[/iftags]]*";
        let segment_tokenization = crate::tokenize(segment_source);
        let all = segment_tokenization.tokens();
        let segment = all
            .get(1..all.len().saturating_sub(1))
            .expect("inner tokens")
            .to_vec();

        let mut tokens = vec![
            token(Token::Bold, "**", 0..0),
            token(Token::ParagraphBreak, "\n\n", 0..0),
            token(Token::BulletItem, "*", 0..0),
        ];
        tokens.extend(segment.clone());
        let tokenization = segment_tokenization.with_tokens(tokens);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(
            validate_reachable_close(
                &parser,
                Token::Bold,
                Some(SplitDelimiter::Bold),
                ReachableCloseMode::Standard,
                None,
            )
            .is_err()
        );

        let mut tokens = vec![
            token(Token::Bold, "**", 0..0),
            token(Token::Whitespace, " ", 0..0),
            token(Token::LeftBlockEnd, "[[/li]]", 0..0),
            token(Token::Whitespace, " ", 0..0),
            token(Token::Identifier, "ul", 0..0),
            token(Token::Whitespace, " ", 0..0),
            token(Token::RightBlock, "]]", 0..0),
            token(Token::Whitespace, " ", 0..0),
            token(Token::ParagraphBreak, "\n\n", 0..0),
            token(Token::BulletItem, "*", 0..0),
        ];
        tokens.extend(segment);
        let tokenization = segment_tokenization.with_tokens(tokens);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(
            validate_reachable_close(
                &parser,
                Token::Bold,
                Some(SplitDelimiter::Bold),
                ReachableCloseMode::Standard,
                None,
            )
            .is_err()
        );
    }

    #[test]
    fn reachable_close_skips_triple_run_tokens_before_close_byte() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "xxxx";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Subscript, ",,", 0..0),
            token(Token::Subscript, ",,", 2..3),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        let triple = TripleRunClose {
            open_end: 1,
            run_start: 0,
            run_end: 10,
            close_byte: 5,
        };
        assert!(
            validate_reachable_close(
                &parser,
                Token::Subscript,
                None,
                ReachableCloseMode::Standard,
                Some(triple),
            )
            .is_err()
        );
    }
}

#[cfg(test)]
mod targeted_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::{ExtractedToken, ParseSuccess, Parser};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn token(kind: Token, slice: &str, span: std::ops::Range<usize>) -> ExtractedToken {
        let end = if span.end == span.start + slice.len() {
            span.end
        } else {
            span.start + slice.len()
        };
        ExtractedToken::new(kind, slice, span.start..end)
    }

    #[test]
    fn inline_delimiter_control_format_and_triple_close_edges() {
        let mut elements = Elements::Multiple(vec![text!("x")]);
        retain_control_only_format(&mut elements, true);
        assert!(matches!(elements, Elements::Multiple(_)));

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "xxxxxxxxxx";
        let tokenization =
            crate::tokenize(source).with_tokens(vec![token(Token::Other, "", 10..10)]);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let mut collected = ParseSuccess::new(Elements::None, Vec::new(), false);
        let close = TripleRunClose {
            open_end: 1,
            run_start: 0,
            run_end: 10,
            close_byte: 5,
        };
        assert!(
            complete_triple_run_close(&mut parser, &mut collected, close, ',',).is_ok()
        );
        assert!(matches!(collected.item, Elements::None));
    }

    #[test]
    fn link_name_at_lowercases_uppercase_identifier() {
        let tokens = vec![
            token(Token::LeftLink, "[[[", 0..3),
            token(Token::Identifier, "UPPER", 3..8),
        ];
        assert_eq!(
            link_name_at("[[[UPPER", &tokens, 0),
            Some(Cow::Owned("upper".to_string()))
        );
    }

    #[test]
    fn inline_delimiter_split_close_after_forgiven_post_list_gap() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let segment_source = "[[iftags +missing]]x[[/iftags]]*";
        let segment_tokenization = crate::tokenize(segment_source);
        let all = segment_tokenization.tokens();
        let segment = all
            .get(1..all.len().saturating_sub(1))
            .expect("inner tokens")
            .to_vec();
        let mut tokens = vec![
            token(Token::Bold, "**", 0..0),
            token(Token::Other, "x", 0..0),
            token(Token::LeftBlockEnd, "[[/", 0..0),
            token(Token::Identifier, "ul", 0..0),
            token(Token::RightBlock, "]]", 0..0),
            token(Token::ParagraphBreak, "\n\n", 0..0),
            token(Token::BulletItem, "*", 0..0),
        ];
        tokens.extend(segment);
        let tokenization = segment_tokenization.with_tokens(tokens);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(
            validate_reachable_close(
                &parser,
                Token::Bold,
                Some(SplitDelimiter::Bold),
                ReachableCloseMode::Standard,
                None,
            )
            .is_err()
        );
    }
}
