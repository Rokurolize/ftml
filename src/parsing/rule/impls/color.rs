/*
 * parsing/rule/impls/color.rs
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

use super::inline_delimiter::{
    ReachableCloseMode, body_crosses_item_boundary, validate_reachable_close,
};
use super::prelude::*;
use crate::parsing::ParseSuccess;
use crate::parsing::collect::is_table_column_token;
use crate::tree::{ColorElement, Container, PartialElement, WikidotBlockShell};
use std::borrow::Cow;

#[derive(Debug, Clone)]
struct ColorSpec<'t> {
    color: Cow<'t, str>,
    background: bool,
}

pub const RULE_COLOR: Rule = Rule {
    name: "color",
    position: LineRequirement::Any,
    try_consume_fn,
};

fn try_consume_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Trying to create color container");
    let starts_line = parser.start_of_line();
    let head_start = parser.current().span_start();
    assert_step(parser, Token::Color)?;
    try_consume_after_open(parser, starts_line, head_start)
}

fn try_consume_after_open<'r, 't>(
    parser: &mut Parser<'r, 't>,
    starts_line: bool,
    head_start: usize,
) -> ParseResult<'r, 't, Elements<'t>> {
    let in_anchor_body = parser.in_wikidot_anchor_body();

    let legacy = parser.settings().layout.legacy();

    // Live Wikidot does not nest colors: a `##name|` opener inside color
    // content stays literal text, so a nested color attempt fails here.
    if legacy && parser.in_color() {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let color_close = if legacy {
        &[
            ParseCondition::current(Token::Pipe),
            ParseCondition::current(Token::TableColumn),
            ParseCondition::current(Token::TableColumnTitle),
            ParseCondition::current(Token::TableColumnCenter),
            ParseCondition::current(Token::TableColumnRight),
        ][..]
    } else {
        &[ParseCondition::current(Token::Pipe)][..]
    };
    let color_invalid = [
        ParseCondition::current(Token::ParagraphBreak),
        ParseCondition::current(Token::LineBreak),
    ];
    let (first_field, first_terminator) =
        collect_text_resolved(parser, RULE_COLOR, color_close, &color_invalid, None)?;
    let body_pipe_prefix = (legacy && is_table_column_token(first_terminator.token))
        .then(|| text!(&parser.token_slice(first_terminator)[1..]));
    let (color, background) = (first_field, false);
    let color: Cow<'t, str> = match &color {
        Cow::Borrowed(text) => {
            let text: &'t str = text;
            if legacy {
                match normalize_wikidot_color(text) {
                    Some(color) => color,
                    None if first_terminator.token == Token::Pipe
                        && text.contains(['\u{000b}', '\u{000c}']) =>
                    {
                        let source = parser.full_text().inner();
                        let literal =
                            crate::parsing::discard_wikidot_controls(Cow::Borrowed(
                                &source[head_start..parser.current().span_start()],
                            ));
                        return ok!(Element::Text(literal));
                    }
                    None => return Err(parser.make_err(ParseErrorKind::RuleFailed)),
                }
            } else {
                normalize_color(text)
            }
        }
        Cow::Owned(_) => {
            let normalized = if legacy {
                normalize_wikidot_color(&color)
                    .ok_or_else(|| parser.make_err(ParseErrorKind::RuleFailed))?
            } else {
                normalize_color(&color)
            };
            Cow::Owned(normalized.into_owned())
        }
    };
    let spec = ColorSpec { color, background };

    trace!(
        "Retrieved color descriptor, now building container ('{}')",
        spec.color
    );

    if legacy {
        let mut crossed = parser.clone();
        let leading_space = if crossed.current().token == Token::Whitespace {
            let whitespace = crossed.current();
            crossed.step()?;
            has_crossed_bold_close(&crossed)
                .then(|| text!(crossed.full_text().slice(whitespace, whitespace)))
        } else {
            None
        };
        if has_crossed_bold_close(parser) {
            return collect_crossed_bold_color(parser, spec, None);
        }
        if let Some(leading_space) = leading_space {
            parser.update(&crossed);
            return collect_crossed_bold_color(
                parser,
                spec,
                (!starts_line).then_some(leading_space),
            );
        }
    }

    let table_owned = legacy && parser.in_wikidot_simple_table_cell();
    if legacy && body_pipe_prefix.is_none() {
        let body_start = parser.current().span_start();
        let source = parser.full_text().inner();
        let hash_count = source[body_start..]
            .bytes()
            .take_while(|byte| *byte == b'#')
            .count();
        if hash_count >= 3 {
            let hash_end = body_start + hash_count;
            while parser.current().span_start() < hash_end
                && parser.current().token != Token::InputEnd
            {
                parser.step()?;
            }
            let mut output = vec![color_element(spec, vec![text!("#")])];
            let trailing_hashes = hash_count - 3;
            let mut errors = Vec::new();
            let mut paragraph_safe = true;
            if trailing_hashes >= 2 {
                let mut probe = parser.clone();
                if let Ok(next_color) =
                    try_consume_after_open(&mut probe, false, hash_end - 2)
                {
                    let (next_elements, next_errors, next_safe) = next_color.into();
                    parser.update(&probe);
                    if trailing_hashes > 2 {
                        output.push(text!(&source[body_start + 3..hash_end - 2]));
                    }
                    match next_elements {
                        Elements::None => {}
                        Elements::Single(element) => output.push(element),
                        Elements::Multiple(elements) => output.extend(elements),
                    }
                    errors.extend(next_errors);
                    paragraph_safe &= next_safe;
                } else {
                    output.push(text!(&source[body_start + 3..hash_end]));
                }
            } else if trailing_hashes > 0 {
                output.push(text!(&source[body_start + 3..hash_end]));
            }
            let elements = super::bold::mark_format_stop_at_list(
                parser,
                in_anchor_body,
                Elements::Multiple(output),
            );
            return ok!(paragraph_safe; elements, errors);
        }
    }
    let swallowed_url_close = (legacy && !table_owned && body_pipe_prefix.is_none())
        .then(|| swallowed_color_close_url_start(parser))
        .flatten();
    if !table_owned
        && swallowed_url_close.is_none()
        && !(body_pipe_prefix.is_some() && parser.current().token == Token::Color)
    {
        validate_reachable_close(
            parser,
            Token::Color,
            None,
            ReachableCloseMode::BlockBarrier,
            None,
        )?;
    }
    if legacy && !table_owned && body_crosses_item_boundary(parser, Token::Color) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let close = &[ParseCondition::current(Token::Color)][..];
    let invalid = [ParseCondition::current(Token::ParagraphBreak)];
    let body_start = parser.current().span_start();
    let quote_cursor =
        (legacy && !table_owned).then(|| QuoteBodyCursorInstallation::install(parser));
    let format_body = legacy && !table_owned;
    let previous_format_body = if format_body {
        parser.set_wikidot_format_collection_body(true)
    } else {
        false
    };
    parser.set_color_flag(legacy && !table_owned);
    let mut swallowed_tail = None;
    let body_result = if table_owned {
        collect_consume_before(parser, RULE_COLOR, close, &invalid, None)
    } else if legacy {
        match swallowed_url_close {
            Some(url_start) => collect_color_body_swallowed_url_close(
                parser,
                RULE_COLOR,
                url_start,
                &mut swallowed_tail,
            ),
            None => collect_color_body_skipping_empty_close(
                parser,
                RULE_COLOR,
                close,
                &invalid,
                body_pipe_prefix.is_some(),
            ),
        }
    } else {
        collect_consume_keep(parser, RULE_COLOR, close, &invalid, None)
    };
    if let Some(cursor) = quote_cursor {
        cursor.uninstall(parser);
    }
    if format_body {
        parser.set_wikidot_format_collection_body(previous_format_body);
    }
    parser.set_color_flag(false);
    let body = body_result?;
    let ((mut elements, terminator), errors, paragraph_safe) = body.into();
    let closed_by_color =
        terminator.token == Token::Color || swallowed_url_close.is_some();
    if legacy && !table_owned && elements.iter().any(wikidot_flow_block_element) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    // A native bullet/numbered list is a stop for a color pair on live: the
    // markers stay literal when the body holds one at any depth, so the pair
    // is rejected here once the collection has reached the list.
    if legacy
        && !table_owned
        && elements
            .iter()
            .any(crate::parsing::inline_scope::subtree_contains_native_list)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let unformed_dash = legacy
        && !table_owned
        && closed_by_color
        && unform_strike_ate_close(&mut elements);
    if let Some(prefix) = body_pipe_prefix {
        elements.insert(0, prefix);
    }
    if terminator.token == Token::Color && table_owned {
        parser.step()?;
    } else if is_table_column_token(terminator.token) {
        parser.mark_wikidot_simple_table_crossed_closer(Token::Color);
    }

    let split_tail = if legacy && !table_owned && closed_by_color {
        split_swallowed_mono_close(&mut elements)
    } else {
        None
    };

    let body_was_empty = elements.is_empty();
    let leading_space = if unformed_dash {
        None
    } else {
        take_edge_space(&mut elements, true)
    };
    let trailing_space = take_edge_space(&mut elements, false);
    if legacy
        && elements.iter().all(
            |element| matches!(element, Element::Text(text) if wikidot_color_body_vanishes(text)),
        )
    {
        elements.clear();
    }
    if legacy && body_was_empty {
        let body_had_tokens = terminator.span_start() != body_start;
        if body_had_tokens && !table_owned && closed_by_color {
            return ok!(paragraph_safe; Elements::None, errors);
        }
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let spaces_vanish = legacy && !body_was_empty && elements.is_empty();
    let space_survives = spaces_vanish
        && !starts_line
        && closed_by_color
        && ws_color_space_survives(
            parser.full_text().inner(),
            head_start,
            terminator.span_end(),
            table_owned,
        );
    let trailing_break_space = legacy
        && !spaces_vanish
        && closed_by_color
        && split_tail.is_none()
        && matches!(elements.last(), Some(Element::LineBreak))
        && trailing_break_space_survives(
            parser.full_text().inner(),
            terminator.span_end(),
            table_owned,
        );
    let leading_run_eaten = legacy
        && !spaces_vanish
        && !starts_line
        && leading_space.is_none()
        && !is_table_column_token(first_terminator.token)
        && !matches!(
            elements.first(),
            Some(Element::Text(text)) if text.starts_with([' ', '\t'])
        )
        && parser
            .full_text()
            .inner()
            .as_bytes()
            .get(first_terminator.span_end())
            .is_some_and(|byte| matches!(byte, b' ' | b'\t'));
    let element = color_element(spec, elements);
    let mut output = Vec::with_capacity(3);
    if !starts_line && !spaces_vanish {
        if let Some(space) = leading_space {
            output.push(space);
        } else if leading_run_eaten {
            output.push(text!(" "));
        }
    }
    if space_survives {
        output.push(text!(" "));
    }
    output.push(element);
    if !spaces_vanish {
        if let Some(space) = trailing_space {
            output.push(space);
        } else if trailing_break_space {
            output.push(text!(" "));
        }
    }
    if let Some(tail) = swallowed_tail {
        output.push(Element::Text(Cow::Owned(tail)));
    }
    if let Some(tail) = split_tail {
        output.extend(tail);
        output.push(text!("##"));
    }
    if unformed_dash {
        output.push(text!("--"));
        output.push(text!("##"));
    }

    let elements = super::bold::mark_format_stop_at_list(
        parser,
        in_anchor_body,
        Elements::Multiple(output),
    );
    ok!(paragraph_safe; elements, errors)
}

fn wikidot_flow_block_element(element: &Element<'_>) -> bool {
    match element {
        Element::Container(container) => matches!(
            container.ctype(),
            // A blockquote, alignment block, or heading line inside a color
            // body is consumed by an early rule on live, so the color pair
            // cannot form across it (the Container formats' collect rejects
            // the same shapes).
            ContainerType::Div
                | ContainerType::Note
                | ContainerType::Blockquote
                | ContainerType::Align(_)
                | ContainerType::Header(_)
        ),
        Element::Table(_) | Element::Collapsible { .. } | Element::Code { .. } => true,
        Element::Partial(partial) => matches!(
            partial,
            PartialElement::WikidotBlockOpen(
                WikidotBlockShell::Div { .. }
                    | WikidotBlockShell::Note { .. }
                    | WikidotBlockShell::Collapsible { .. }
                    | WikidotBlockShell::Align { .. }
            )
        ),
        _ => false,
    }
}

/// Collect a Wikidot color body, treating a `##` that sits at the very start
/// of the body as literal text and continuing the scan.
///
/// Live Wikidot does not close a color over an empty body: `##blue|##` stays
/// literal, and a nested `##name|` opener reads as text (as in
/// `##blue|##red|a##`). The decision is about the authored source: a body
/// whose inline elements merely vanish (`##red|{{}}##`) still closes at its
/// `##`, which is why the check compares the terminator span against the body
/// start instead of testing the collected elements.
fn collect_color_body_skipping_empty_close<'r, 't>(
    parser: &mut Parser<'r, 't>,
    rule: Rule,
    close: &[ParseCondition],
    invalid: &[ParseCondition],
    has_body_prefix: bool,
) -> ParseResult<'r, 't, (Vec<Element<'t>>, &'r ExtractedToken)> {
    let mut elements = Vec::new();
    let mut errors = Vec::new();
    let mut paragraph_safe = true;
    let body_start = parser.current().span_start();
    let terminator = loop {
        let body = collect_consume_keep(parser, rule, close, invalid, None)?;
        let ((new_elements, term), new_errors, new_safe) = body.into();
        errors.extend(new_errors);
        paragraph_safe &= new_safe;
        if term.token == Token::Color
            && elements.is_empty()
            && !has_body_prefix
            && term.span_start() == body_start
        {
            elements.push(text!("##"));
            continue;
        }
        elements.extend(new_elements);
        break term;
    };
    Ok(ParseSuccess::new(
        (elements, terminator),
        errors,
        paragraph_safe,
    ))
}

/// Byte start of a URL token whose trailing punctuation run ends with the
/// color closer `##`, when that token comes before any color token or
/// paragraph break. The tokenizer glues a trailing marker run to a bare URL
/// (`http://x.com**##` is one Url token), so no Color token exists for the
/// closer; live still closes the color pair there, the URL rendering leaving
/// the marker run as body text.
///
/// The scan is bounded like the reachable-close validation it replaces: a
/// block head other than the inline scopes (`span`/`size`/`a`) ends the
/// search, and a closer for an enclosing barrier body (one the parser's
/// body-end boundaries accept) ends it too, so a pair never forms across a
/// real enclosing block. Stray closers the parser does not accept (a literal
/// `[[/div]]` mid-line) do not bound the search, matching live.
fn swallowed_color_close_url_start(parser: &Parser<'_, '_>) -> Option<usize> {
    let remaining = parser.remaining();
    let total = remaining.len() + 1;
    let token_at = |index: usize| -> &ExtractedToken {
        if index == 0 {
            parser.current()
        } else {
            &remaining[index - 1]
        }
    };
    let name_at = |index: usize| -> String {
        let mut cursor = index + 1;
        while cursor < total && token_at(cursor).token == Token::Whitespace {
            cursor += 1;
        }
        if cursor >= total {
            return String::new();
        }
        token_at(cursor)
            .slice_in(parser.full_text().inner())
            .trim_end_matches('_')
            .to_ascii_lowercase()
    };
    let mut open_scopes: Vec<String> = Vec::new();
    let mut index = 0;
    while index < total {
        let token = token_at(index);
        match token.token {
            Token::ParagraphBreak | Token::InputEnd => return None,
            Token::Color => {
                if index > 0 {
                    return None;
                }
            }
            Token::Url | Token::UrlStar => {
                if wikidot_url_trailing_contains_color_close(parser.token_slice(token)) {
                    return Some(token.span_start());
                }
            }
            Token::LeftBlock | Token::LeftBlockStar => {
                let name = name_at(index);
                if matches!(name.as_str(), "span" | "size" | "a") {
                    open_scopes.push(name);
                } else {
                    return None;
                }
            }
            Token::LeftBlockEnd => {
                let name = name_at(index);
                if let Some(position) = open_scopes.iter().rposition(|open| *open == name)
                {
                    open_scopes.truncate(position);
                } else if parser.body_end_boundary_accepts(&name) {
                    return None;
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

/// Collect a color body whose closer was swallowed into a bare URL token:
/// dispatch tokens normally until that URL token, consume it (its trailing
/// marker run renders as body text), drop the closing `##` from the trailing
/// text, and stop. A `##` at the very start of the body stays literal text,
/// matching `collect_color_body_skipping_empty_close`.
fn collect_color_body_swallowed_url_close<'r, 't>(
    parser: &mut Parser<'r, 't>,
    _rule: Rule,
    url_start: usize,
    swallowed_tail: &mut Option<String>,
) -> ParseResult<'r, 't, (Vec<Element<'t>>, &'r ExtractedToken)> {
    let mut elements = Vec::new();
    let mut errors = Vec::new();
    let mut paragraph_safe = true;
    let body_start = parser.current().span_start();
    let terminator = loop {
        let current = parser.current();
        match current.token {
            Token::ParagraphBreak | Token::InputEnd => {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            Token::Color
                if current.span_start() != body_start || !elements.is_empty() =>
            {
                break current;
            }
            _ => {}
        }
        let at_url = current.span_start() == url_start;
        let success = consume(parser)?;
        let (step_elements, step_errors, step_safe) = success.into();
        errors.extend(step_errors);
        paragraph_safe &= step_safe;
        match step_elements {
            Elements::None => {}
            Elements::Single(element) => elements.push(element),
            Elements::Multiple(step) => elements.extend(step),
        }
        if at_url {
            *swallowed_tail = strip_swallowed_color_close(&mut elements);
            break current;
        }
    };
    Ok(ParseSuccess::new(
        (elements, terminator),
        errors,
        paragraph_safe,
    ))
}

fn wikidot_url_trailing_contains_color_close(slice: &str) -> bool {
    let mut tail_start = slice.len();
    for (idx, ch) in slice.char_indices().rev() {
        if !matches!(
            ch,
            ',' | '*'
                | '-'
                | '}'
                | '{'
                | '.'
                | ';'
                | ':'
                | '!'
                | ')'
                | ']'
                | '>'
                | '^'
                | '`'
                | '|'
                | '#'
                | '\u{1b}'
                | '\u{7f}'
        ) && (ch.is_ascii() || ch.is_whitespace())
        {
            break;
        }
        tail_start = idx;
    }
    slice[tail_start..].contains("##")
}

fn strip_swallowed_color_close(elements: &mut Vec<Element<'_>>) -> Option<String> {
    let Some(Element::Text(text)) = elements.last_mut() else {
        return None;
    };
    let close_pos = text.find("##")?;
    let before = text[..close_pos].to_owned();
    let after = text[close_pos + 2..].to_owned();
    if before.is_empty() {
        elements.pop();
    } else {
        *text = Cow::Owned(before);
    }
    (!after.is_empty()).then_some(after)
}

fn ws_color_space_survives(
    source: &str,
    head_start: usize,
    close_end: usize,
    table_owned: bool,
) -> bool {
    let bytes = source.as_bytes();
    if head_start == 0 || close_end >= bytes.len() {
        return false;
    }
    let prev = bytes[head_start - 1];
    if matches!(prev, b' ' | b'\t' | b'\n' | b'\r') {
        return false;
    }
    let next = bytes[close_end];
    if matches!(next, b' ' | b'\t' | b'\n' | b'\r') {
        return false;
    }
    if source[close_end..].starts_with("[[/") {
        return false;
    }
    if table_owned && next == b'|' {
        return false;
    }
    true
}

fn trailing_break_space_survives(
    source: &str,
    close_end: usize,
    table_owned: bool,
) -> bool {
    let bytes = source.as_bytes();
    if close_end >= bytes.len() {
        return false;
    }
    let next = bytes[close_end];
    if matches!(next, b' ' | b'\t' | b'\n' | b'\r') {
        return false;
    }
    if table_owned && next == b'|' {
        return false;
    }
    true
}

fn split_swallowed_mono_close<'t>(
    elements: &mut Vec<Element<'t>>,
) -> Option<Vec<Element<'t>>> {
    let mono_index = elements.iter().position(|element| {
        matches!(
            element,
            Element::Container(container)
                if container.ctype() == ContainerType::Monospace
                    && container.attributes().get().is_empty()
                    && container.elements().iter().any(|child| matches!(
                        child,
                        Element::Text(text) if text.contains("##")
                    ))
        )
    })?;
    let Element::Container(mono) = elements.remove(mono_index) else {
        unreachable!()
    };
    let children: Vec<Element<'t>> = (*mono).into();
    let (hash_at, hash_text) =
        children
            .iter()
            .enumerate()
            .find_map(|(index, child)| match child {
                Element::Text(text) if text.contains("##") => Some((index, text)),
                _ => None,
            })?;
    let hash_offset = hash_text.find("##")?;
    let (before, after) = hash_text.split_at(hash_offset);
    let after = after.get("##".len()..)?;
    let mut pre: Vec<Element<'t>> = children[..hash_at].to_vec();
    if !before.is_empty() {
        pre.push(Element::Text(Cow::Owned(before.to_owned())));
    }
    let mut post: Vec<Element<'t>> = Vec::new();
    if !after.is_empty() {
        post.push(Element::Text(Cow::Owned(after.to_owned())));
    }
    post.extend(children[hash_at + 1..].iter().cloned());
    elements.insert(
        mono_index,
        Element::Container(Box::new(Container::new(
            ContainerType::Monospace,
            pre,
            AttributeMap::new(),
        ))),
    );
    let mut tail: Vec<Element<'t>> = Vec::new();
    if !post.is_empty() {
        tail.push(Element::Container(Box::new(Container::new(
            ContainerType::Monospace,
            post,
            AttributeMap::new(),
        ))));
    }
    tail.extend(elements.drain(mono_index + 1..));
    Some(tail)
}

fn unform_strike_ate_close<'t>(elements: &mut Vec<Element<'t>>) -> bool {
    fn descend<'t>(here: &mut Vec<Element<'t>>) -> bool {
        match here.pop() {
            Some(Element::Container(mut container)) => {
                let attributes_empty = container.attributes().get().is_empty();
                if attributes_empty
                    && container.ctype() == ContainerType::Strikethrough
                    && matches!(
                        container.elements().last(),
                        Some(Element::Text(text)) if text.as_ref() == "##",
                    )
                {
                    let mut children: Vec<Element<'t>> = (*container).into();
                    children.pop();
                    here.push(text!("--"));
                    here.extend(children);
                    true
                } else if attributes_empty
                    && matches!(
                        container.ctype(),
                        ContainerType::Bold
                            | ContainerType::Italics
                            | ContainerType::Underline
                            | ContainerType::Subscript
                            | ContainerType::Superscript
                            | ContainerType::Monospace,
                    )
                {
                    let changed = descend(container.elements_mut());
                    here.push(Element::Container(container));
                    changed
                } else {
                    here.push(Element::Container(container));
                    false
                }
            }
            Some(element) => {
                here.push(element);
                false
            }
            None => false,
        }
    }
    descend(elements)
}

fn wikidot_color_body_vanishes(text: &str) -> bool {
    text.trim().is_empty() && !text.contains('\u{3000}')
}

fn take_edge_space<'t>(
    elements: &mut Vec<Element<'t>>,
    leading: bool,
) -> Option<Element<'t>> {
    let index = if leading {
        0
    } else {
        elements.len().checked_sub(1)?
    };
    if matches!(elements.get(index), Some(Element::Text(text)) if text.as_ref() == " ") {
        Some(elements.remove(index))
    } else {
        None
    }
}

fn color_element<'t>(spec: ColorSpec<'t>, elements: Vec<Element<'t>>) -> Element<'t> {
    Element::Color(Box::new(ColorElement {
        color: spec.color,
        background: spec.background,
        elements,
        attributes: Default::default(),
    }))
}

fn has_crossed_bold_close(parser: &Parser<'_, '_>) -> bool {
    if parser.current().token != Token::Bold {
        return false;
    }

    let tokens = parser.remaining();
    let Some(color_close) = tokens.iter().position(|token| token.token == Token::Color)
    else {
        return false;
    };
    if tokens[..color_close]
        .iter()
        .any(|token| matches!(token.token, Token::Bold | Token::ParagraphBreak))
    {
        return false;
    }

    for token in &tokens[color_close + 1..] {
        match token.token {
            Token::Bold => return true,
            Token::ParagraphBreak | Token::InputEnd => return false,
            _ => {}
        }
    }
    false
}

fn collect_crossed_bold_color<'r, 't>(
    parser: &mut Parser<'r, 't>,
    spec: ColorSpec<'t>,
    leading_space: Option<Element<'t>>,
) -> ParseResult<'r, 't, Elements<'t>> {
    assert_step(parser, Token::Bold)?;

    let invalid = [ParseCondition::current(Token::ParagraphBreak)];
    let colored = collect_consume(
        parser,
        RULE_COLOR,
        &[ParseCondition::current(Token::Color)],
        &invalid,
        None,
    )?;
    let trailing = collect_consume(
        parser,
        RULE_COLOR,
        &[ParseCondition::current(Token::Bold)],
        &invalid,
        None,
    )?;
    let (colored, mut errors, colored_safe) = colored.into();
    let (trailing, mut trailing_errors, trailing_safe) = trailing.into();
    errors.append(&mut trailing_errors);

    let colored = Element::Container(Box::new(Container::new(
        ContainerType::Bold,
        colored,
        AttributeMap::new(),
    )));
    let color = color_element(spec, vec![colored]);
    let mut elements = Vec::with_capacity(3);
    if let Some(leading_space) = leading_space {
        elements.push(leading_space);
    }
    elements.push(color);
    if !trailing.is_empty() {
        let trailing = Element::Container(Box::new(Container::new(
            ContainerType::Bold,
            trailing,
            AttributeMap::new(),
        )));
        elements.push(trailing);
    }

    Ok(ParseSuccess::new(
        elements.into(),
        errors,
        colored_safe && trailing_safe,
    ))
}

pub(crate) fn normalize_color(color: &str) -> Cow<'_, str> {
    if !is_safe_color(color) {
        return Cow::Borrowed("inherit");
    }

    let hex = color.strip_prefix('#').unwrap_or(color);
    if matches!(hex.len(), 3 | 6) && hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Cow::Owned(format!("#{}", hex.to_ascii_lowercase()))
    } else {
        Cow::Borrowed(color)
    }
}

pub(crate) fn is_safe_color(color: &str) -> bool {
    color.chars().all(|ch| {
        !ch.is_control()
            && !matches!(ch, ';' | '{' | '}' | '<' | '>' | '"' | '\'' | '\\' | '&')
    })
}

pub(crate) fn normalize_wikidot_color(color: &str) -> Option<Cow<'_, str>> {
    if color.is_empty() {
        return None;
    }

    let mut collapsed = String::with_capacity(color.len());
    for part in color.split([' ', '\t']) {
        if part.is_empty() {
            continue;
        }
        if !collapsed.is_empty() {
            collapsed.push(' ');
        }
        collapsed.push_str(part);
    }
    let collapsed = collapsed.to_ascii_lowercase();

    let hex = collapsed.strip_prefix('#').unwrap_or(&collapsed);
    if matches!(hex.len(), 3 | 6) && hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Some(Cow::Owned(format!("#{hex}")));
    }

    collapsed
        .bytes()
        .all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(byte, b'#' | b'(' | b')' | b',' | b'-' | b' ')
        })
        .then_some(Cow::Owned(collapsed))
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
    fn color_normalization_rejects_css_declaration_breakout() {
        assert_eq!(normalize_color("abc"), "#abc");
        assert_eq!(normalize_color("ABC"), "#abc");
        assert_eq!(normalize_color("#B01"), "#b01");
        assert_eq!(normalize_color("").as_ref(), "");
        assert_eq!(normalize_color("red").as_ref(), "red");
        assert_eq!(
            normalize_color("rgb(10, 12, 14)").as_ref(),
            "rgb(10, 12, 14)"
        );
        assert_eq!(
            normalize_color("red;background:url(//x)").as_ref(),
            "inherit"
        );
        assert_eq!(
            normalize_color("red\nbackground:url(//x)").as_ref(),
            "inherit"
        );
        assert_eq!(
            normalize_color("red&#59background:url(//x)").as_ref(),
            "inherit"
        );
        assert_eq!(
            normalize_color("red&#x3bbackground:url(//x)").as_ref(),
            "inherit"
        );
    }

    #[test]
    fn wikidot_crossed_bold_color_closes_and_reopens_bold() {
        let (html, errors) = render_wikidot("##orange|**ORANGE##-PRIME:**");

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            "<p><span style=\"color: orange\"><strong>ORANGE</strong></span><strong>-PRIME:</strong></p>",
        );
    }

    #[test]
    fn ordinary_bold_inside_color_is_unchanged() {
        let (html, errors) = render_wikidot("##orange|before **bold** after##");

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            "<p><span style=\"color: orange\">before <strong>bold</strong> after</span></p>",
        );
    }

    #[test]
    fn wikidot_color_value_boundary() {
        for (input, expected) in [
            ("var(--c-keyword)", "var(--c-keyword)"),
            ("var(--missing, red)", "var(--missing, red)"),
            ("var(--a, var(--b, blue))", "var(--a, var(--b, blue))"),
            ("var(--x)", "var(--x)"),
            ("var(x)", "var(x)"),
            ("var(--)", "var(--)"),
            ("var(--x", "var(--x"),
            ("var(--x))", "var(--x))"),
            ("var()", "var()"),
            ("rgb(var(--x))", "rgb(var(--x))"),
            ("not-a-color", "not-a-color"),
            ("rgb(1, 2)", "rgb(1, 2)"),
            ("expression(alert(1))", "expression(alert(1))"),
            ("DarkRed", "darkred"),
            ("FF0000", "#ff0000"),
            ("#FFFF", "#ffff"),
            ("c00", "#c00"),
            ("rgb(255,  0,  0)", "rgb(255, 0, 0)"),
            (" ", ""),
        ] {
            assert_eq!(
                normalize_wikidot_color(input).as_deref(),
                Some(expected),
                "{input:?}",
            );
        }

        for rejected in [
            "",
            "var(--x);background:red",
            "var(--x\"y)",
            "hsl(120, 50%, 25%)",
            "rgba(10,20,30,.5)",
            "a_b",
            "url(javascript:alert(1))",
        ] {
            assert_eq!(normalize_wikidot_color(rejected), None, "{rejected:?}");
        }
    }

    #[test]
    fn wikidot_var_color_renders_as_span() {
        let (html, errors) = render_wikidot("##var(--c-keyword)|text##");

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            "<p><span style=\"color: var(--c-keyword)\">text</span></p>",
        );
    }

    #[test]
    fn wikidot_rgb_var_color_renders_as_span() {
        let (html, errors) = render_wikidot("##rgb(var(--x))|text##");

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            "<p><span style=\"color: rgb(var(--x))\">text</span></p>",
        );
    }

    #[test]
    fn wikidot_space_only_color_renders_empty_style() {
        let (html, errors) = render_wikidot("## |gold|A##");

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html, "<p><span style=\"color:\">gold|A</span></p>");
    }

    #[test]
    fn wikidot_triple_hash_and_double_pipe_color_matches_live() {
        for (source, expected) in [
            (
                "**###fff|a##**",
                "<p><strong><span style=\"color: #fff\">a</span></strong></p>",
            ),
            (
                "###fff|**a**##",
                "<p><span style=\"color: #fff\"><strong>a</strong></span></p>",
            ),
            (
                "**###ffda49|**x**##**",
                "<p><span style=\"color: #ffda49\">x</span></p>",
            ),
            (
                "a(##red||##)b",
                "<p>a(<span style=\"color: red\">|</span>)b</p>",
            ),
            (
                "**a(##red||##)b**",
                "<p><strong>a(<span style=\"color: red\">|</span>)b</strong></p>",
            ),
            (
                "[[div class=\"page\"]]\n###0b5369|line one\n@@@@\n**[x]**\n@@@@\nline two\n##\n[[/div]]",
                "<div class=\"page\"><p><span style=\"color: #0b5369\">line one<br />\n<br />\n<strong>[x]</strong><br />\n<br />\nline two<br /></span></p></div>",
            ),
        ] {
            let (html, errors) = render_wikidot(source);
            assert!(errors.is_empty(), "{source:?}: {errors:?}");
            assert_eq!(html, expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_color_stop_at_list_in_span() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(
            "[[span]]##red|a\n[[ul]]\n[[li]]b[[/li]]\n[[/ul]]\nc##[[/span]]",
        );
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{errors:#?}");
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(html.contains("color: red"));
    }

    #[test]
    fn abandoned_color_does_not_leak_no_nesting_flag() {
        let (html, errors) = render_wikidot("##red|unclosed\n\n##blue|ok##");

        assert!(!errors.is_empty());
        assert!(html.contains("##red|unclosed"), "{html}");
        assert!(
            html.contains(r#"<span style="color: blue">ok</span>"#),
            "{html}"
        );
    }

    #[test]
    fn wikidot_color_aborts_before_align_and_code_blocks_issue_2760() {
        for (source, expected) in [
            (
                "##red|\n[[=]]\nc\n[[/=]]\n##",
                "<p>##red|<br /></p><div style=\"text-align: center;\"><p>c</p></div><br />\n##",
            ),
            (
                "##red|\n[[code]]\nx\n[[/code]]\n##",
                "<p>##red|</p><div class=\"code\">\n<pre><code>x</code></pre></div><br />\n##",
            ),
        ] {
            let (html, _errors) = render_wikidot(source);
            assert_eq!(html, expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_color_swallowed_url_close_nested_and_extra_hashes() {
        for (source, expected) in [
            (
                "##blue|https://example.com/a###",
                "<p><span style=\"color: blue\"><a href=\"https://example.com/a\">https://example.com/a</a></span>#</p>",
            ),
            (
                "##blue|https://example.com/a####",
                "<p><span style=\"color: blue\"><a href=\"https://example.com/a\">https://example.com/a</a></span>##</p>",
            ),
            (
                "##blue|##red|https://example.com####",
                "<p><span style=\"color: blue\">##red|<a href=\"https://example.com\">https://example.com</a></span>##</p>",
            ),
            (
                "##blue|##red|[/local lbl] https://example.com####",
                "<p><span style=\"color: blue\">##red|<a href=\"/local\">lbl</a> <a href=\"https://example.com\">https://example.com</a></span>##</p>",
            ),
        ] {
            let (html, _errors) = render_wikidot(source);
            assert_eq!(html, expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_color_swallowed_url_close_trailing_punct_and_inner_color() {
        for (source, expected) in [
            (
                "##blue|https://example.com/u##...",
                "<p><span style=\"color: blue\"><a href=\"https://example.com/u\">https://example.com/u</a></span>&#8230;</p>",
            ),
            (
                "**a ##blue|https://example.com/u##**",
                "<p><strong>a <span style=\"color: blue\"><a href=\"https://example.com/u\">https://example.com/u</a></span></strong></p>",
            ),
            (
                "##blue|https://example.com/u##!",
                "<p><span style=\"color: blue\"><a href=\"https://example.com/u\">https://example.com/u</a></span>!</p>",
            ),
        ] {
            let (html, _errors) = render_wikidot(source);
            assert_eq!(html, expected, "{source:?}");
        }
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_color_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::{ExtractedToken, Parser};
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn tok(token: Token, slice: &str, span: std::ops::Range<usize>) -> ExtractedToken {
        ExtractedToken::new(token, slice, span)
    }

    #[test]
    fn color_crossed_bold_leading_space_shapes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "##orange| **ORANGE##-PRIME:**",
            "x ##orange| **ORANGE##-PRIME:**",
            "##orange|**ORANGE##-PRIME:**",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings);
        }
    }

    #[test]
    fn color_body_leading_hash_runs() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "##blue|###x##",
            "##blue|#####x##",
            "##blue|######red|y##",
            "##blue|######x##",
            "##blue|#######x##",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings);
        }
    }

    #[test]
    fn color_swallowed_url_inner_shapes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "##blue|[[!--c--]]https://example.com/a###",
            "##blue|x ##red|y https://example.com/a###",
            "##blue|[[ ",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings);
        }
    }

    #[test]
    fn color_helper_direct_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[ ").with_tokens(vec![
            tok(Token::LeftBlock, "[[", 0..2),
            tok(Token::Whitespace, " ", 2..3),
        ]);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(swallowed_color_close_url_start(&parser).is_none());

        let tokenization =
            crate::tokenize("##").with_tokens(vec![tok(Token::Color, "##", 0..2)]);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(swallowed_color_close_url_start(&parser).is_none());

        let mut elements = vec![Element::LineBreak];
        assert!(strip_swallowed_color_close(&mut elements).is_none());

        assert!(!ws_color_space_survives("a##|b", 1, 3, true));
        assert!(ws_color_space_survives("a##|b", 1, 3, false));
        assert!(!trailing_break_space_survives("##|", 2, true));
        assert!(trailing_break_space_survives("##|", 2, false));

        for input in ["a##b", "##ab", "ab##", "a##b##c"] {
            let mut elements = vec![Element::Container(Box::new(Container::new(
                ContainerType::Monospace,
                vec![Element::Text(Cow::Borrowed(input))],
                AttributeMap::new(),
            )))];
            let tail = split_swallowed_mono_close(&mut elements);
            assert!(tail.is_some(), "{input}");
        }
        let mut elements = vec![Element::Container(Box::new(Container::new(
            ContainerType::Monospace,
            vec![text!("prefix"), text!("a##b")],
            AttributeMap::new(),
        )))];
        assert!(split_swallowed_mono_close(&mut elements).is_some());

        let tokenization = crate::tokenize("**##").with_tokens(vec![
            tok(Token::Bold, "**", 0..2),
            tok(Token::Color, "##", 2..4),
            tok(Token::InputEnd, "", 4..4),
        ]);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!has_crossed_bold_close(&parser));

        let tokenization = crate::tokenize("**##").with_tokens(vec![
            tok(Token::Bold, "**", 0..2),
            tok(Token::Color, "##", 2..4),
        ]);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!has_crossed_bold_close(&parser));
    }

    #[test]
    fn unform_strike_ate_close_handles_direct_nested_and_unchanged_shapes() {
        let strike = || {
            Element::Container(Box::new(Container::new(
                ContainerType::Strikethrough,
                vec![text!("before"), text!("##")],
                AttributeMap::new(),
            )))
        };
        let mut direct = vec![strike()];
        assert!(unform_strike_ate_close(&mut direct));
        assert_eq!(direct, vec![text!("--"), text!("before")]);

        let mut nested = vec![Element::Container(Box::new(Container::new(
            ContainerType::Bold,
            vec![text!("outer"), strike()],
            AttributeMap::new(),
        )))];
        assert!(unform_strike_ate_close(&mut nested));
        assert!(matches!(
            &nested[0],
            Element::Container(container)
                if container.elements() == [text!("outer"), text!("--"), text!("before")]
        ));

        let mut no_close = vec![Element::Container(Box::new(Container::new(
            ContainerType::Strikethrough,
            vec![text!("before")],
            AttributeMap::new(),
        )))];
        assert!(!unform_strike_ate_close(&mut no_close));
        let mut plain = vec![text!("unchanged")];
        assert!(!unform_strike_ate_close(&mut plain));
        assert_eq!(plain, vec![text!("unchanged")]);
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::Parser;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn color_leading_space_crossed_bold_and_swallowed_url_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "##orange| **x##**",
            "x ##orange| **x##**",
            "##orange| **ORANGE##-PRIME:**",
            "##orange| **x##** ",
            "##blue|[!--c--] https://example.com/x##",
            "##blue|{{}} https://example.com/x##",
            "##blue|#####[!--c--]##",
            "##blue|#####name\u{000b}|body##",
            "##blue|#####red|{{}}##",
            "##blue|x ##red|y https://example.com/a###",
            "##blue|[[!--c--]]https://example.com/a###",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let _ = HtmlRender.render(&tree, &page_info, &settings);
        }
        let _ = Parser::new(&crate::tokenize("x"), &page_info, &settings);
    }

    #[test]
    fn color_swallowed_url_close_collector_direct_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "##blue|a\n\nhttps://example.com/x##";
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let _ = HtmlRender.render(&tree, &page_info, &settings);
        let source = "##blue|x ##red|y https://example.com/a###";
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let _ = HtmlRender.render(&tree, &page_info, &settings);
        let mut elements = vec![text!("x##tail")];
        assert_eq!(
            strip_swallowed_color_close(&mut elements),
            Some("tail".to_owned())
        );
    }

    #[test]
    fn color_batch5_crossed_bold_leading_space_and_collector_terminators() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tok =
            |token, slice, span| crate::parsing::ExtractedToken::new(token, slice, span);
        let source = "x ##orange| **ORANGE##-PRIME:**";
        let custom = crate::tokenize(source).with_tokens(vec![
            tok(Token::Other, "x", 0..1),
            tok(Token::Whitespace, " ", 1..2),
            tok(Token::Color, "##", 2..4),
            tok(Token::Other, "orange", 4..10),
            tok(Token::Pipe, "|", 10..11),
            tok(Token::Whitespace, " ", 11..12),
            tok(Token::Bold, "**", 12..14),
            tok(Token::Other, "ORANGE", 14..20),
            tok(Token::Color, "##", 20..22),
            tok(Token::Other, "-PRIME:", 22..29),
            tok(Token::Bold, "**", 29..31),
            tok(Token::InputEnd, "", 31..31),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        parser.step().unwrap();
        parser.step().unwrap();
        let success = RULE_COLOR.try_consume(&mut parser).expect("color");
        assert!(matches!(success.item, Elements::Multiple(_)));

        let custom =
            crate::tokenize("").with_tokens(vec![tok(Token::InputEnd, "", 0..0)]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let mut tail = None;
        assert!(
            collect_color_body_swallowed_url_close(&mut parser, RULE_COLOR, 0, &mut tail)
                .is_err()
        );

        let source = "a##";
        let custom = crate::tokenize(source).with_tokens(vec![
            tok(Token::Other, "a", 0..1),
            tok(Token::Color, "##", 1..3),
            tok(Token::InputEnd, "", 3..3),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let mut tail = None;
        let success = collect_color_body_swallowed_url_close(
            &mut parser,
            RULE_COLOR,
            usize::MAX,
            &mut tail,
        )
        .expect("collector");
        assert_eq!(success.item.1.token, Token::Color);
    }
}
