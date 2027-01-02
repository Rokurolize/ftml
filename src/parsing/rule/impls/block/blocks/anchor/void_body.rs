/*
 * parsing/rule/impls/block/blocks/anchor/void_body.rs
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

use super::super::prelude::*;
use super::BLOCK_ANCHOR;
use super::lookahead::{
    wikidot_anchor_closer_end, wikidot_anchor_opener_end,
    wikidot_classify_scored_anchor_nested_unscored_split,
    wikidot_preceded_by_underscore_break,
};
use super::scored_split::{
    parse_wikidot_scored_anchor_nested_block_lead_split,
    parse_wikidot_scored_anchor_nested_scored_split,
    parse_wikidot_scored_anchor_nested_unscored_split,
};
use crate::parsing::wikidot_scan::SourceCursor;
use crate::parsing::wikidot_visibility::is_wikidot_void_block_line;
use crate::tree::{AnchorTarget, AttributeMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WikidotNestedBlockLeadKind {
    Heading,
    Blockquote,
    VoidBlock,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct WikidotNestedBlockLeadSplit {
    pub(super) inner_open_start: usize,
    pub(super) inner_close_start: usize,
    pub(super) outer_close_start: usize,
    pub(super) lead_kind: WikidotNestedBlockLeadKind,
    pub(super) inner_scored: bool,
    pub(super) next_is_scored_anchor: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum WikidotScoredAnchorBlockKind {
    VoidBlockOnly,
    VoidBlockBody,
    HeadingBody,
    TrailingBlankInline,
    ListBeforeBlockquoteInline,
    NestedUnscoredSplit {
        openers: Vec<(usize, usize, bool)>,
        closers: Vec<(usize, usize)>,
        has_tail: bool,
        trailing_blank_before_scored: bool,
    },
    NestedScoredSplit {
        openers: Vec<(usize, usize, bool)>,
        closers: Vec<(usize, usize)>,
        tail_ends_with_block: bool,
    },
    NestedUnscoredBlockLeadSplit(WikidotNestedBlockLeadSplit),
}

enum WikidotScoredAnchorMainBodyKind {
    TrailingBlankInline,
    ListBeforeBlockquoteInline,
    VoidBlockOnly,
    VoidBlockBody,
    HeadingBody,
}

pub(super) fn is_wikidot_heading_line(line: &str) -> bool {
    let plus_count = line.bytes().take_while(|&b| b == b'+').count();
    if !(1..=6).contains(&plus_count) {
        return false;
    }
    let mut rest = &line[plus_count..];
    if let Some(after_star) = rest.strip_prefix('*') {
        rest = after_star;
    }
    let after_ws = rest.trim_start_matches([' ', '\t']);
    after_ws.len() < rest.len() && !after_ws.is_empty()
}

pub(super) fn wikidot_classify_scored_anchor_block_body(
    source: &str,
    opener_start: usize,
    body_start: usize,
) -> Option<WikidotScoredAnchorBlockKind> {
    let bytes = source.as_bytes();
    let mut pos = body_start;
    let mut close_start = None;
    let mut close_end = None;
    while pos + 6 <= source.len() {
        if bytes[pos] == b'[' {
            if let Some(inner_open_end) = wikidot_anchor_opener_end(source, pos) {
                return wikidot_classify_scored_anchor_nested_unscored_split(
                    source,
                    body_start,
                    pos,
                    inner_open_end,
                );
            }
            if let Some(end) = wikidot_anchor_closer_end(source, pos) {
                close_start = Some(pos);
                close_end = Some(end);
                break;
            }
        }
        pos += 1;
    }
    let raw_body = &source[body_start..close_start?];
    let after_close = &source[close_end?..];
    if wikidot_body_has_only_plain_inline_lines(raw_body) {
        if wikidot_after_close_is_nl_blockquote(after_close)
            && wikidot_preceded_by_native_list_line(&source[..opener_start])
        {
            return Some(WikidotScoredAnchorBlockKind::ListBeforeBlockquoteInline);
        }
        if wikidot_has_trailing_blank_lines_only(raw_body) {
            return Some(WikidotScoredAnchorBlockKind::TrailingBlankInline);
        }
    }
    let mut rest = raw_body;
    let mut stripped_nl = false;
    loop {
        let after_ws = rest.trim_start_matches([' ', '\t']);
        if let Some(after_nl) = after_ws.strip_prefix('\n') {
            rest = after_nl;
            stripped_nl = true;
        } else {
            break;
        }
    }
    if !stripped_nl {
        return None;
    }
    let trimmed_end = rest.trim_end_matches('\n');
    if !trimmed_end.contains('\n') && is_wikidot_void_block_line(trimmed_end) {
        return Some(WikidotScoredAnchorBlockKind::VoidBlockOnly);
    }
    if super::lookahead::wikidot_newlines_after_anchor_close(source, opener_start)
        .is_some_and(|n| n >= 2)
        && crate::wikidot_code::candidate_at(trimmed_end, 0)
            .is_some_and(|code| code.owner_end == trimmed_end.len())
    {
        return Some(WikidotScoredAnchorBlockKind::VoidBlockOnly);
    }
    if is_wikidot_single_note_block_body(trimmed_end) {
        return Some(WikidotScoredAnchorBlockKind::VoidBlockOnly);
    }
    if (opener_start == 0 || source.as_bytes().get(opener_start - 1) == Some(&b'\n'))
        && !trimmed_end.is_empty()
        && !trimmed_end.contains("\n\n")
        && !trimmed_end.contains("[[")
        && trimmed_end.split('\n').all(|line| {
            let gt = line.bytes().take_while(|&b| b == b'>').count();
            gt > 0 && line.as_bytes().get(gt) == Some(&b' ')
        })
    {
        return Some(WikidotScoredAnchorBlockKind::VoidBlockOnly);
    }
    if trimmed_end.contains('\n')
        && !trimmed_end.contains("\n\n")
        && wikidot_is_void_block_mixed_body(trimmed_end)
    {
        return Some(WikidotScoredAnchorBlockKind::VoidBlockBody);
    }
    let quote_depth = wikidot_opener_quote_depth(&source[..opener_start]);
    let mut saw_heading = false;
    for raw_line in trimmed_end.split('\n') {
        let line = wikidot_strip_quote_prefix(raw_line, quote_depth);
        if line.is_empty() {
            continue;
        }
        if is_wikidot_heading_line(line) {
            saw_heading = true;
            continue;
        }
        if is_wikidot_void_block_line(line) {
            continue;
        }
        let ltrim = line.trim_start_matches([' ', '\t']);
        if ltrim.starts_with('>')
            || ltrim.starts_with("[[")
            || ltrim.starts_with("||")
            || ltrim.starts_with(": ")
            || ltrim.starts_with("* ")
            || ltrim.starts_with("# ")
        {
            return None;
        }
    }
    saw_heading.then_some(WikidotScoredAnchorBlockKind::HeadingBody)
}

fn wikidot_is_void_block_mixed_body(trimmed_end: &str) -> bool {
    let (first, rest) = trimmed_end.split_once('\n').unwrap_or((trimmed_end, ""));
    if !is_wikidot_void_block_line(first) {
        return false;
    }
    for line in rest.split('\n') {
        if line.is_empty() || is_wikidot_void_block_line(line) {
            continue;
        }
        let ltrim = line.trim_start_matches([' ', '\t']);
        if ltrim.starts_with('>')
            || ltrim.starts_with("[[")
            || ltrim.starts_with("||")
            || ltrim.starts_with(": ")
            || ltrim.starts_with("* ")
            || ltrim.starts_with("# ")
            || is_wikidot_heading_line(line)
        {
            return false;
        }
    }
    true
}

pub(super) fn is_wikidot_single_note_block_body(body: &str) -> bool {
    let trimmed = body.trim_matches([' ', '\t', '\r']);
    let Some(after_open) = trimmed.get(8..).filter(|_| {
        trimmed
            .get(..8)
            .is_some_and(|head| head.eq_ignore_ascii_case("[[note]]"))
    }) else {
        return false;
    };
    let Some(after_nl) = after_open
        .strip_prefix("\r\n")
        .or_else(|| after_open.strip_prefix('\n'))
    else {
        return false;
    };
    if wikidot_starts_with_scored_anchor_or_span(after_nl) {
        return false;
    }
    let Some(close_start) = after_nl.len().checked_sub(9) else {
        return false;
    };
    after_nl
        .get(close_start..)
        .is_some_and(|tail| tail.eq_ignore_ascii_case("[[/note]]"))
        && after_nl
            .get(..close_start)
            .is_some_and(|head| !head.to_ascii_lowercase().contains("[[/note]]"))
}

pub(super) fn wikidot_starts_with_scored_anchor_or_span(text: &str) -> bool {
    let cursor = SourceCursor::from_start(text);
    if cursor.starts_with_ci("[[a_") {
        return matches!(cursor.rest().as_bytes().get(4), Some(b' ' | b'\t' | b']'));
    }
    if cursor.starts_with_ci("[[span_") {
        return matches!(cursor.rest().as_bytes().get(7), Some(b' ' | b'\t' | b']'));
    }
    false
}

fn wikidot_body_has_only_plain_inline_lines(raw_body: &str) -> bool {
    for line in raw_body.split('\n') {
        let ltrim = line.trim_start_matches([' ', '\t', '\r']);
        if ltrim.is_empty() {
            continue;
        }
        if is_wikidot_heading_line(ltrim)
            || is_wikidot_void_block_line(line)
            || ltrim.starts_with('>')
            || ltrim.starts_with("[[")
            || ltrim.starts_with("||")
            || ltrim.starts_with(": ")
            || ltrim.starts_with("* ")
            || ltrim.starts_with("# ")
        {
            return false;
        }
    }
    true
}

fn wikidot_has_trailing_blank_lines_only(raw_body: &str) -> bool {
    let mut rest = raw_body;
    let mut trailing_nls = 0usize;
    loop {
        let trimmed = rest.trim_end_matches([' ', '\t', '\r']);
        if let Some(before) = trimmed.strip_suffix('\n') {
            trailing_nls += 1;
            rest = before;
        } else {
            break;
        }
    }
    if trailing_nls < 2 {
        return false;
    }
    let mut inner = rest;
    loop {
        let trimmed = inner.trim_start_matches([' ', '\t', '\r']);
        if let Some(after) = trimmed.strip_prefix('\n') {
            inner = after;
        } else {
            break;
        }
    }
    if inner.trim().is_empty() {
        return false;
    }
    // Reject internal blank lines so multi-paragraph anchors keep paragraph splitting.
    for line in inner.split('\n') {
        if line.trim_matches([' ', '\t', '\r']).is_empty() {
            return false;
        }
    }
    true
}

fn wikidot_after_close_is_nl_blockquote(after_close: &str) -> bool {
    let mut rest = after_close;
    let mut saw_nl = false;
    while let Some(stripped) = rest.strip_prefix('\r').or_else(|| rest.strip_prefix('\n'))
    {
        if rest.starts_with('\n') {
            saw_nl = true;
        }
        rest = stripped;
    }
    saw_nl && rest.starts_with('>')
}

fn wikidot_preceded_by_native_list_line(before: &str) -> bool {
    let trimmed_nl = before.trim_end_matches(['\r', '\n']);
    let last_line = trimmed_nl.rsplit('\n').next().unwrap_or(trimmed_nl);
    let trimmed = last_line.trim_start_matches([' ', '\t']);
    let markers = trimmed
        .bytes()
        .take_while(|byte| matches!(byte, b'*' | b'#'))
        .count();
    markers > 0 && trimmed.as_bytes().get(markers) == Some(&b' ')
}

fn wikidot_opener_quote_depth(before: &str) -> usize {
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    let prefix = &before[line_start..];
    let gt = prefix.bytes().take_while(|&b| b == b'>').count();
    if gt > 0 && prefix[gt..].bytes().all(|b| matches!(b, b' ' | b'\t')) {
        gt
    } else {
        0
    }
}

fn wikidot_strip_quote_prefix(line: &str, depth: usize) -> &str {
    if depth == 0 {
        return line;
    }
    let mut rest = line;
    for _ in 0..depth {
        if let Some(after) = rest.strip_prefix('>') {
            rest = after;
        } else {
            break;
        }
    }
    rest.strip_prefix(' ')
        .or_else(|| rest.strip_prefix('\t'))
        .unwrap_or(rest)
}

fn wikidot_scored_anchor_joined_prev_text(before: &str) -> bool {
    if before.is_empty() {
        return false;
    }
    let quote_depth = wikidot_opener_quote_depth(before);
    let mut rest = if quote_depth > 0 {
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        &before[..line_start]
    } else {
        before
    };
    let mut newlines = 0usize;
    while let Some(stripped) = rest.strip_suffix('\n') {
        newlines += 1;
        rest = stripped.trim_end_matches([' ', '\t', '\r']);
    }
    if newlines == 0 || newlines > 2 || rest.is_empty() {
        return false;
    }
    let raw_last = rest.rsplit('\n').next().unwrap_or(rest);
    let last_line = if quote_depth > 0 {
        let gt = raw_last.bytes().take_while(|&b| b == b'>').count();
        if gt < quote_depth {
            return false;
        }
        wikidot_strip_quote_prefix(raw_last, quote_depth)
    } else {
        raw_last
    };
    let trimmed = last_line.trim_start_matches([' ', '\t']);
    !trimmed.is_empty()
        && !(is_wikidot_heading_line(trimmed)
            || is_wikidot_void_block_line(last_line)
            || trimmed.starts_with('>')
            || trimmed.starts_with("[["))
}

fn wikidot_rest_is_eof_whitespace(parser: &Parser<'_, '_>) -> bool {
    std::iter::once(parser.current())
        .chain(parser.remaining().iter())
        .all(|token| {
            matches!(
                token.token,
                Token::Whitespace
                    | Token::LineBreak
                    | Token::ParagraphBreak
                    | Token::InputEnd
            )
        })
}

fn wikidot_after_scored_anchor_is_block(parser: &Parser<'_, '_>) -> bool {
    let Some(next) = parser.look_ahead(0) else {
        return true;
    };
    if next.token == Token::InputEnd {
        return true;
    }
    let rest = &parser.full_text().inner()[next.span_start()..];
    let line = rest.split('\n').next().unwrap_or(rest);
    let trimmed = line.trim_start_matches([' ', '\t']);
    if is_wikidot_heading_line(trimmed)
        || is_wikidot_void_block_line(line)
        || trimmed.starts_with('>')
    {
        return true;
    }
    if let Some(after_open) = trimmed.strip_prefix("[[") {
        if after_open.starts_with('/') {
            return true;
        }
        let lowered = after_open.to_ascii_lowercase();
        for prefix in [
            "div",
            "ul",
            "ol",
            "collapsible",
            "==",
            "=",
            ">",
            "<",
            "tabview",
            "toc",
            "f<toc",
            "f>toc",
        ] {
            if lowered.starts_with(prefix) {
                return true;
            }
        }
        if lowered.starts_with("note]]") {
            let rest_trimmed = rest.trim_start_matches([' ', '\t']);
            if let Some(after_note) = rest_trimmed.get(8..)
                && let Some(after_nl) = after_note
                    .strip_prefix("\r\n")
                    .or_else(|| after_note.strip_prefix('\n'))
                && !wikidot_starts_with_scored_anchor_or_span(after_nl)
                && after_nl.to_ascii_lowercase().contains("[[/note]]")
            {
                return true;
            }
        }
    }
    false
}

pub(super) fn parse_wikidot_scored_anchor_block_body<'r, 't>(
    parser: &mut Parser<'r, 't>,
    opener_start: usize,
    attributes: AttributeMap<'t>,
    target: Option<AnchorTarget>,
    kind: WikidotScoredAnchorBlockKind,
) -> ParseResult<'r, 't, Elements<'t>> {
    let kind = match kind {
        WikidotScoredAnchorBlockKind::NestedUnscoredSplit {
            openers,
            closers,
            has_tail,
            trailing_blank_before_scored,
        } => {
            return parse_wikidot_scored_anchor_nested_unscored_split(
                parser,
                attributes,
                target,
                &openers,
                &closers,
                has_tail,
                trailing_blank_before_scored,
            );
        }
        WikidotScoredAnchorBlockKind::NestedScoredSplit {
            openers,
            closers,
            tail_ends_with_block,
        } => {
            return parse_wikidot_scored_anchor_nested_scored_split(
                parser,
                attributes,
                target,
                &openers,
                &closers,
                tail_ends_with_block,
            );
        }
        WikidotScoredAnchorBlockKind::NestedUnscoredBlockLeadSplit(spec) => {
            return parse_wikidot_scored_anchor_nested_block_lead_split(
                parser, attributes, target, spec,
            );
        }
        WikidotScoredAnchorBlockKind::TrailingBlankInline => {
            WikidotScoredAnchorMainBodyKind::TrailingBlankInline
        }
        WikidotScoredAnchorBlockKind::ListBeforeBlockquoteInline => {
            WikidotScoredAnchorMainBodyKind::ListBeforeBlockquoteInline
        }
        WikidotScoredAnchorBlockKind::VoidBlockOnly => {
            WikidotScoredAnchorMainBodyKind::VoidBlockOnly
        }
        WikidotScoredAnchorBlockKind::VoidBlockBody => {
            WikidotScoredAnchorMainBodyKind::VoidBlockBody
        }
        WikidotScoredAnchorBlockKind::HeadingBody => {
            WikidotScoredAnchorMainBodyKind::HeadingBody
        }
    };
    let joined_prev_text = wikidot_scored_anchor_joined_prev_text(
        &parser.full_text().inner()[..opener_start],
    );
    loop {
        if parser.current().token == Token::Whitespace
            && parser.look_ahead(0).is_some_and(|token| {
                matches!(token.token, Token::LineBreak | Token::ParagraphBreak)
            })
        {
            parser.step()?;
        }
        if matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) {
            parser.step()?;
        } else {
            break;
        }
    }
    let prev_single_line = parser.in_wikidot_single_line_content();
    if matches!(
        kind,
        WikidotScoredAnchorMainBodyKind::TrailingBlankInline
            | WikidotScoredAnchorMainBodyKind::ListBeforeBlockquoteInline
    ) {
        parser.set_in_wikidot_single_line_content(false);
    }
    let (body_elements, mut errors, _) =
        parser.get_body_elements(&BLOCK_ANCHOR, false)?.into();
    if matches!(
        kind,
        WikidotScoredAnchorMainBodyKind::TrailingBlankInline
            | WikidotScoredAnchorMainBodyKind::ListBeforeBlockquoteInline
    ) {
        parser.set_in_wikidot_single_line_content(prev_single_line);
    }

    match kind {
        WikidotScoredAnchorMainBodyKind::TrailingBlankInline
        | WikidotScoredAnchorMainBodyKind::ListBeforeBlockquoteInline => {
            let body_end = &parser.full_text().inner()[..parser.current().span_start()];
            let authored_closing_break = body_end.rfind("[[/").is_some_and(|closer| {
                wikidot_preceded_by_underscore_break(body_end, closer, usize::MAX)
            });
            let mut inline = Vec::new();
            for element in body_elements {
                match element {
                    Element::Container(mut container)
                        if container.ctype() == ContainerType::Paragraph =>
                    {
                        inline.extend(std::mem::take(container.elements_mut()));
                    }
                    other => inline.push(other),
                }
            }
            while matches!(
                inline.first(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            ) {
                inline.remove(0);
            }
            while matches!(
                inline.last(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            ) {
                inline.pop();
            }
            if authored_closing_break {
                inline.push(Element::LineBreak);
            }
            let anchor = Element::Anchor {
                elements: Box::new(inline),
                attributes,
                target,
            };
            if matches!(kind, WikidotScoredAnchorMainBodyKind::TrailingBlankInline) {
                if wikidot_rest_is_eof_whitespace(parser) {
                    while matches!(
                        parser.current().token,
                        Token::Whitespace | Token::LineBreak | Token::ParagraphBreak
                    ) {
                        parser.step()?;
                    }
                } else if matches!(
                    parser.current().token,
                    Token::LineBreak | Token::ParagraphBreak
                ) && !wikidot_after_scored_anchor_is_block(parser)
                {
                    parser.step()?;
                }
            }
            ok!(true; Elements::Single(anchor), errors)
        }
        WikidotScoredAnchorMainBodyKind::VoidBlockOnly => {
            let mut out = Vec::with_capacity(body_elements.len() + 2);
            out.push(Element::Anchor {
                elements: Box::new(Vec::new()),
                attributes,
                target,
            });
            out.push(Element::Delayed(
                crate::delayed::DelayedElement::typography_boundary(),
            ));
            for element in body_elements {
                if element != Element::LineBreak {
                    out.push(element);
                }
            }
            parser.record_wikidot_a2_crossed_follower_bare(false);
            if matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak
            ) && !wikidot_after_scored_anchor_is_block(parser)
            {
                parser.step()?;
                if prev_single_line {
                    parser.clear_start_of_line();
                }
                parser.record_wikidot_crossed_ol_anchor_bare();
            }
            ok!(false; Elements::Multiple(out), errors)
        }
        WikidotScoredAnchorMainBodyKind::VoidBlockBody => {
            finish_wikidot_scored_anchor_void_block_body(
                parser,
                body_elements,
                attributes,
                target,
                errors,
            )
        }
        WikidotScoredAnchorMainBodyKind::HeadingBody => {
            let quote_depth =
                wikidot_opener_quote_depth(&parser.full_text().inner()[..opener_start]);
            let mut body_elements = body_elements;
            if quote_depth > 0 {
                let mut unwrapped = Vec::with_capacity(body_elements.len());
                for el in body_elements {
                    match el {
                        Element::Container(mut c)
                            if c.ctype() == ContainerType::Blockquote =>
                        {
                            unwrapped.extend(std::mem::take(c.elements_mut()));
                        }
                        other => unwrapped.push(other),
                    }
                }
                body_elements = unwrapped;
            }
            let preceded_by_underscore = wikidot_preceded_by_underscore_break(
                parser.full_text().inner(),
                opener_start,
                2,
            );
            let has_void_block = body_elements
                .iter()
                .any(|el| matches!(el, Element::HorizontalRule | Element::ClearFloat(_)));
            let first_is_block = matches!(
                body_elements.first(),
                Some(Element::HorizontalRule | Element::ClearFloat(_))
            ) || matches!(
                body_elements.first(),
                Some(Element::Container(c)) if matches!(c.ctype(), ContainerType::Header(_))
            );
            let last_is_block = matches!(
                body_elements.last(),
                Some(Element::HorizontalRule | Element::ClearFloat(_))
            ) || matches!(
                body_elements.last(),
                Some(Element::Container(c)) if matches!(c.ctype(), ContainerType::Header(_))
            );
            let mut out = Vec::with_capacity(body_elements.len() + 3);
            let mut seam_bounded = false;
            if first_is_block && (joined_prev_text || preceded_by_underscore) {
                if !preceded_by_underscore {
                    out.push(text!(" "));
                }
                out.push(Element::Anchor {
                    elements: Box::new(Vec::new()),
                    attributes: attributes.clone(),
                    target,
                });
                if !has_void_block && quote_depth == 0 && !preceded_by_underscore {
                    out.push(Element::Delayed(
                        crate::delayed::DelayedElement::typography_boundary(),
                    ));
                    seam_bounded = true;
                }
                parser.record_wikidot_a2_crossed_follower_bare(false);
            }
            let mut saw_heading = false;
            let mut saw_void_block = false;
            let mut emitted_list_split_marker = false;
            let mut pending_inline: Vec<Element<'t>> = Vec::new();
            let flush_inline = |pending: &mut Vec<Element<'t>>,
                                out: &mut Vec<Element<'t>>,
                                after_heading: bool,
                                after_void_block: bool,
                                seam_bounded: bool,
                                parser: &Parser<'r, 't>| {
                while matches!(pending.first(), Some(Element::LineBreak)) {
                    pending.remove(0);
                }
                while matches!(pending.last(), Some(Element::LineBreak)) {
                    pending.pop();
                }
                if pending.is_empty() {
                    return;
                }
                let wrapped = Element::Anchor {
                    elements: Box::new(std::mem::take(pending)),
                    attributes: attributes.clone(),
                    target,
                };
                if after_heading && !after_void_block {
                    out.push(wrapped);
                    if seam_bounded {
                        parser.record_wikidot_crossed_ol_anchor_bare();
                    }
                } else {
                    out.push(Element::Container(Box::new(Container::new(
                        ContainerType::Paragraph,
                        vec![wrapped],
                        AttributeMap::new(),
                    ))));
                }
            };
            for element in body_elements {
                match element {
                    Element::HorizontalRule => {
                        flush_inline(
                            &mut pending_inline,
                            &mut out,
                            saw_heading,
                            saw_void_block,
                            seam_bounded,
                            parser,
                        );
                        if prev_single_line && saw_heading && !emitted_list_split_marker {
                            out.push(Element::Delayed(
                                crate::delayed::DelayedElement::typography_boundary(),
                            ));
                            emitted_list_split_marker = true;
                        }
                        saw_void_block = true;
                        out.push(Element::HorizontalRule);
                    }
                    Element::ClearFloat(cf) => {
                        flush_inline(
                            &mut pending_inline,
                            &mut out,
                            saw_heading,
                            saw_void_block,
                            seam_bounded,
                            parser,
                        );
                        if prev_single_line && saw_heading && !emitted_list_split_marker {
                            out.push(Element::Delayed(
                                crate::delayed::DelayedElement::typography_boundary(),
                            ));
                            emitted_list_split_marker = true;
                        }
                        saw_void_block = true;
                        let mut div_attrs = AttributeMap::new();
                        div_attrs.insert(
                            "style",
                            std::borrow::Cow::Borrowed(cf.wd_html_style()),
                        );
                        out.push(Element::Container(Box::new(Container::new(
                            ContainerType::Div,
                            vec![Element::Anchor {
                                elements: Box::new(Vec::new()),
                                attributes: attributes.clone(),
                                target,
                            }],
                            div_attrs,
                        ))));
                    }
                    Element::Container(mut container)
                        if matches!(container.ctype(), ContainerType::Header(_)) =>
                    {
                        flush_inline(
                            &mut pending_inline,
                            &mut out,
                            saw_heading,
                            saw_void_block,
                            seam_bounded,
                            parser,
                        );
                        if prev_single_line && saw_heading && !emitted_list_split_marker {
                            out.push(Element::Delayed(
                                crate::delayed::DelayedElement::typography_boundary(),
                            ));
                            emitted_list_split_marker = true;
                        }
                        saw_heading = true;
                        if !saw_void_block {
                            let inner = std::mem::take(container.elements_mut());
                            let label = Container::new(
                                ContainerType::HeadingLabel,
                                inner,
                                AttributeMap::new(),
                            );
                            container.elements_mut().push(Element::Anchor {
                                elements: Box::new(vec![Element::Container(Box::new(
                                    label,
                                ))]),
                                attributes: attributes.clone(),
                                target,
                            });
                        }
                        out.push(Element::Container(container));
                    }
                    Element::Container(mut container)
                        if container.ctype() == ContainerType::Paragraph =>
                    {
                        pending_inline.extend(std::mem::take(container.elements_mut()));
                    }
                    other => pending_inline.push(other),
                }
            }
            while matches!(pending_inline.first(), Some(Element::LineBreak)) {
                pending_inline.remove(0);
            }
            while matches!(pending_inline.last(), Some(Element::LineBreak)) {
                pending_inline.pop();
            }
            if saw_void_block && !pending_inline.is_empty() {
                let mut p_elems = vec![Element::Anchor {
                    elements: Box::new(std::mem::take(&mut pending_inline)),
                    attributes: attributes.clone(),
                    target,
                }];
                if matches!(
                    parser.current().token,
                    Token::LineBreak | Token::ParagraphBreak
                ) && !wikidot_after_scored_anchor_is_block(parser)
                {
                    parser.step()?;
                    while !matches!(
                        parser.current().token,
                        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                    ) {
                        let before = parser.current().span_start();
                        let (tail_elems, mut tail_errs, tail_safe) =
                            crate::parsing::consume::consume(parser)?.into();
                        errors.append(&mut tail_errs);
                        if !tail_safe {
                            p_elems.extend(tail_elems);
                            break;
                        }
                        p_elems.extend(tail_elems);
                        if parser.current().span_start() <= before {
                            break;
                        }
                    }
                }
                out.push(Element::Container(Box::new(Container::new(
                    ContainerType::Paragraph,
                    p_elems,
                    AttributeMap::new(),
                ))));
            } else {
                flush_inline(
                    &mut pending_inline,
                    &mut out,
                    saw_heading,
                    saw_void_block,
                    seam_bounded,
                    parser,
                );
                let step_allowed = if quote_depth > 0 {
                    parser.current().token == Token::LineBreak
                } else {
                    matches!(
                        parser.current().token,
                        Token::LineBreak | Token::ParagraphBreak
                    )
                };
                if last_is_block
                    && step_allowed
                    && !wikidot_after_scored_anchor_is_block(parser)
                {
                    parser.step()?;
                    if prev_single_line {
                        parser.clear_start_of_line();
                    }
                    parser.record_wikidot_crossed_ol_anchor_bare();
                }
            }
            ok!(false; Elements::Multiple(out), errors)
        }
    }
}

fn finish_wikidot_scored_anchor_void_block_body<'r, 't>(
    parser: &mut Parser<'r, 't>,
    body_elements: Vec<Element<'t>>,
    attributes: AttributeMap<'t>,
    target: Option<AnchorTarget>,
    mut errors: Vec<ParseError>,
) -> ParseResult<'r, 't, Elements<'t>> {
    let mut out = Vec::with_capacity(body_elements.len() + 3);
    out.push(Element::Anchor {
        elements: Box::new(Vec::new()),
        attributes,
        target,
    });
    out.push(Element::Delayed(
        crate::delayed::DelayedElement::typography_boundary(),
    ));
    let mut pending_inline: Vec<Element<'t>> = Vec::new();
    for element in body_elements {
        if matches!(element, Element::HorizontalRule | Element::ClearFloat(_)) {
            while matches!(pending_inline.first(), Some(Element::LineBreak)) {
                pending_inline.remove(0);
            }
            while matches!(pending_inline.last(), Some(Element::LineBreak)) {
                pending_inline.pop();
            }
            if !pending_inline.is_empty() {
                out.push(Element::Container(Box::new(Container::new(
                    ContainerType::Paragraph,
                    std::mem::take(&mut pending_inline),
                    AttributeMap::new(),
                ))));
            }
            out.push(element);
        } else {
            pending_inline.push(element);
        }
    }
    while matches!(pending_inline.first(), Some(Element::LineBreak)) {
        pending_inline.remove(0);
    }
    while matches!(pending_inline.last(), Some(Element::LineBreak)) {
        pending_inline.pop();
    }
    parser.record_wikidot_a2_crossed_follower_bare(false);
    if pending_inline.is_empty() {
        if matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) && !wikidot_after_scored_anchor_is_block(parser)
        {
            parser.step()?;
            parser.record_wikidot_crossed_ol_anchor_bare();
        }
    } else {
        if matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) && !wikidot_after_scored_anchor_is_block(parser)
        {
            parser.step()?;
            while !matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
            ) {
                let before = parser.current().span_start();
                let (tail_elems, mut tail_errs, tail_safe) =
                    crate::parsing::consume::consume(parser)?.into();
                errors.append(&mut tail_errs);
                if !tail_safe {
                    pending_inline.extend(tail_elems);
                    break;
                }
                pending_inline.extend(tail_elems);
                if parser.current().span_start() <= before {
                    break;
                }
            }
        }
        out.push(Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            pending_inline,
            AttributeMap::new(),
        ))));
    }
    ok!(false; Elements::Multiple(out), errors)
}

#[cfg(test)]
mod targeted_void_body_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::Parser;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn void_body_helpers_cover_single_note_and_mixed_bodies() {
        assert!(!wikidot_is_void_block_mixed_body("plain\nline"));
        assert!(wikidot_is_void_block_mixed_body("----\ntext\n----"));
        assert!(!wikidot_is_void_block_mixed_body("----\n> quote"));
        assert!(!is_wikidot_single_note_block_body("plain"));
        assert!(!is_wikidot_single_note_block_body(
            "[[note]]\n[[a_ href=\"#x\"]]x"
        ));
        assert!(!is_wikidot_single_note_block_body("[[note]]\nbody"));
        assert!(is_wikidot_single_note_block_body(
            "[[note]]\nbody\n[[/note]]"
        ));
        assert!(!is_wikidot_single_note_block_body(
            "[[note]]\nbody [[/note]] more\n[[/note]]"
        ));
        assert!(is_wikidot_single_note_block_body("[[note]]\n[[/note]]"));
        assert!(is_wikidot_single_note_block_body("[[note]]\r\n[[/note]]"));
    }

    #[test]
    fn void_body_helpers_cover_trailing_blank_and_quote_lines() {
        assert!(!wikidot_has_trailing_blank_lines_only("plain"));
        assert!(wikidot_has_trailing_blank_lines_only("text\n\n"));
        assert!(!wikidot_has_trailing_blank_lines_only("text\n"));
        assert!(wikidot_has_trailing_blank_lines_only("text\n\n\n"));
        assert!(wikidot_has_trailing_blank_lines_only("text\n\n \n\n"));
        assert!(!wikidot_has_trailing_blank_lines_only("text\n\nmore\n\n\n"));
        assert!(!wikidot_after_close_is_nl_blockquote("\r> x"));
        assert!(wikidot_after_close_is_nl_blockquote("\r\n> x"));
        assert!(!wikidot_after_close_is_nl_blockquote("\nplain"));
        assert!(!wikidot_preceded_by_native_list_line("plain"));
        assert!(wikidot_preceded_by_native_list_line("* item\n"));
        assert!(!wikidot_preceded_by_native_list_line("*item\n"));
        assert_eq!(wikidot_opener_quote_depth(">> "), 2);
        assert_eq!(wikidot_opener_quote_depth(">x"), 0);
        assert_eq!(wikidot_strip_quote_prefix(">>\ttext", 2), "text");
        assert_eq!(wikidot_strip_quote_prefix("text", 0), "text");
        assert_eq!(wikidot_strip_quote_prefix(">text", 1), "text");
        assert_eq!(wikidot_strip_quote_prefix("> text", 1), "text");
        assert!(!wikidot_scored_anchor_joined_prev_text(""));
        assert!(!wikidot_scored_anchor_joined_prev_text("x"));
        assert!(!wikidot_scored_anchor_joined_prev_text("\n\n\nx"));
        assert!(wikidot_scored_anchor_joined_prev_text("text\n"));
        assert!(wikidot_scored_anchor_joined_prev_text("text\n\n"));
        assert!(!wikidot_scored_anchor_joined_prev_text("+ heading\n\n"));
        assert!(!wikidot_scored_anchor_joined_prev_text("[[div]]\n\n"));
        assert!(!wikidot_scored_anchor_joined_prev_text("> quote\n\n"));
        assert!(!wikidot_scored_anchor_joined_prev_text(">x\n\n"));
        assert!(!wikidot_scored_anchor_joined_prev_text("> text\n\n"));
        assert!(wikidot_starts_with_scored_anchor_or_span("[[a_ href"));
        assert!(wikidot_starts_with_scored_anchor_or_span("[[span_]]"));
        assert!(!wikidot_starts_with_scored_anchor_or_span("[[a href"));
        assert!(is_wikidot_heading_line("+ title"));
        assert!(is_wikidot_heading_line("++* title"));
        assert!(!is_wikidot_heading_line("+"));
    }

    #[test]
    fn after_scored_anchor_block_lookahead_covers_input_end_and_tags() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::InputEnd {
            parser.step().expect("advance to input end");
        }
        assert!(wikidot_after_scored_anchor_is_block(&parser));

        for source in [
            "\n# heading",
            "\n----",
            "\n> quote",
            "\n[[/div]]",
            "\n[[div]]",
            "\n[[note]]\nbody\n[[/note]]",
            "\nplain",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            parser.step().expect("advance to next token");
            let _ = wikidot_after_scored_anchor_is_block(&parser);
        }
    }

    #[test]
    fn scored_anchor_block_body_parse_branches_cover_heading_and_void_cases() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[a_ href=\"#x\"]]\ntext\n\n[[/a]]",
            "* [[a_ href=\"#x\"]]\ntext\n\n[[/a]]\n> quote",
            "[[a_ href=\"#x\"]]\n+ heading\n[[/a]]",
            "[[a_ href=\"#x\"]]\n----\ninline text\n[[/a]]",
            "[[a_ href=\"#x\"]]\ntext\n----\n[[/a]]",
            "[[a_ href=\"#x\"]]\ntext\n----\ntail text\n[[/a]]",
            "> [[a_ href=\"#x\"]]\n> + heading\n> [[/a]]",
            "[[a_ href=\"#x\"]]\n----\n\n[[/a]]",
            "[[a_ href=\"#x\"]]\n+ heading\ntext\n----\nmore\n[[/a]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (_tree, _errors) = crate::parse(&tokenization, &info, &settings).into();
        }
    }

    #[test]
    fn scored_anchor_body_dispatches_nested_scored_split() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[a_ href=\"#x\"]]\n[[a_ href=\"#y\"]]in[[/a]]\n----\n[[/a]]";
        let body_start = source.find("]]").expect("outer head") + 2;
        let kind = wikidot_classify_scored_anchor_block_body(source, 0, body_start)
            .expect("nested scored split classification");
        assert!(matches!(
            kind,
            WikidotScoredAnchorBlockKind::NestedScoredSplit { .. }
        ));
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &info, &settings);
        while parser.current().token != Token::InputEnd
            && parser.current().span_start() < body_start
        {
            parser.step().expect("advance to body");
        }
        let result = parse_wikidot_scored_anchor_block_body(
            &mut parser,
            0,
            AttributeMap::new(),
            None,
            kind,
        );
        assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn scored_anchor_block_body_covers_paragraph_trims_and_tail_consumption() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "* [[a_ href=\"#x\"]]\nline1\nline2\n[[/a]]\n> quote",
            "* [[a_ href=\"#x\"]]text\n[[/a]]\n> quote",
            "[[a_ href=\"#x\"]]\n\nline\n\n[[/a]]",
            "[[a_ href=\"#x\"]]\n\nline1\nline2\n\n[[/a]]",
            "[[a_ href=\"#x\"]]\ntext\n+ heading\n[[/a]]",
            "[[a_ href=\"#x\"]]\n+ heading\ntext\n[[/a]]",
            "[[a_ href=\"#x\"]]\n----\ntext\n----\n[[/a]]",
            "[[a_ href=\"#x\"]]\ntext\n----\ntext2\n----\ntext3\n[[/a]]",
            "[[a_ href=\"#x\"]]\n----\ntext\nmore\n[[/a]]",
            "[[a_ href=\"#x\"]]\n----\ntext[[/a]]",
            "[[a_ href=\"#x\"]]\n----\ntext\n\n[[/a]]",
            "[[a_ href=\"#x\"]]\n+ heading\n----\ntext\n[[/a]]",
            "[[a_ href=\"#x\"]]\n----\ntext\nline2\n[[/a]]",
            "[[a_ href=\"#x\"]]\n----\ntext\n----\nmore\n[[/a]]",
            "[[a_ href=\"#x\"]]\n----\ntext\n[[/a]]\nmore",
            "[[a_ href=\"#x\"]]\ntext\n----\ntail\n[[/a]]\nmore\nline",
            "[[a_ href=\"#x\"]]\n----\ntext\n[[/a]]\n----",
            "[[a_ href=\"#x\"]]\n----\ntext\n[[/a]]\n> quote",
            "[[a_ href=\"#x\"]]\n----\ntext\n[[/a]]\n[[div]]x[[/div]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (_tree, _errors) = crate::parse(&tokenization, &info, &settings).into();
        }
    }
    #[test]
    fn trailing_blank_inline_helpers_cover_paragraph_and_leading_break() {
        let info = PageInfo::dummy();
        for (source, kind) in [
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\n\n\u{5b}\u{5b}p]]y\u{5b}\u{5b}/p]]\n\n\u{5b}\u{5b}/a]]",
                WikidotScoredAnchorBlockKind::TrailingBlankInline,
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\n\n\u{5b}\u{5b}p]]\n\n y\n\n\u{5b}\u{5b}/p]]\n\n\u{5b}\u{5b}/a]]",
                WikidotScoredAnchorBlockKind::TrailingBlankInline,
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\n\n\u{5b}\u{5b}p]]\ny\n\u{5b}\u{5b}/p]]\n\n\u{5b}\u{5b}/a]]",
                WikidotScoredAnchorBlockKind::TrailingBlankInline,
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\n\n\u{5b}\u{5b}p]]\n\n\n y\n\u{5b}\u{5b}/p]]\n\n\u{5b}\u{5b}/a]]",
                WikidotScoredAnchorBlockKind::TrailingBlankInline,
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\n\n\u{5b}\u{5b}p]] y \u{5b}\u{5b}/p]]\n\n\u{5b}\u{5b}/a]]",
                WikidotScoredAnchorBlockKind::TrailingBlankInline,
            ),
            (
                "* \u{5b}\u{5b}a_ href=\"#x\"]]\n\n\u{5b}\u{5b}p]]y\u{5b}\u{5b}/p]]\n\n\u{5b}\u{5b}/a]]\n> quote",
                WikidotScoredAnchorBlockKind::ListBeforeBlockquoteInline,
            ),
        ] {
            let modern =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
            let body_start = source.find("]]").expect("outer head") + 2;
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &info, &modern);
            while parser.current().token != Token::InputEnd
                && parser.current().span_start() < body_start
            {
                parser.step().expect("advance to body");
            }
            let _ = parse_wikidot_scored_anchor_block_body(
                &mut parser,
                0,
                AttributeMap::new(),
                None,
                kind,
            );
        }
    }

    #[test]
    fn scored_anchor_heading_body_covers_linebreak_flush_and_tail_consumption() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\u{5b}\u{5b}a_ href=\"#x\"]]\n+ heading\n----\ntext\n\u{5b}\u{5b}/a]]\nmore",
            "\u{5b}\u{5b}a_ href=\"#x\"]]\n+ heading\n----\ntext\n\u{5b}\u{5b}/a]]\n* next",
            "\u{5b}\u{5b}a_ href=\"#x\"]]\n+ heading\ntext\n----\n\nmore\n\u{5b}\u{5b}/a]]",
            "\u{5b}\u{5b}a_ href=\"#x\"]]\n+ heading\n\ntext\n----\nmore\n\u{5b}\u{5b}/a]]",
            "\u{5b}\u{5b}a_ href=\"#x\"]]\n+ heading\ntext\n\n----\nmore\n\u{5b}\u{5b}/a]]",
            "\u{5b}\u{5b}a_ href=\"#x\"]]\n+ heading\n----\ntext\n\u{5b}\u{5b}/a]]\n* next\n\nmore",
            "\u{5b}\u{5b}a_ href=\"#x\"]]\n+ heading\n----\ntext\n\u{5b}\u{5b}/a]]\n\n* next",
            "\u{5b}\u{5b}a_ href=\"#x\"]]\n----\ntext\n\u{5b}\u{5b}/a]]\n* next",
            "\u{5b}\u{5b}a_ href=\"#x\"]]\n----\ntext\n\u{5b}\u{5b}/a]]\n: k : v",
            "\u{5b}\u{5b}a_ href=\"#x\"]]\n----\ntext\n----\nmore\n\u{5b}\u{5b}/a]]",
            "\u{5b}\u{5b}a_ href=\"#x\"]]\n----\ntext\n+ heading\n\u{5b}\u{5b}/a]]\nmore",
            "\u{5b}\u{5b}a_ href=\"#x\"]]\n+ h\n\\\ntext\n----\nmore\n\u{5b}\u{5b}/a]]",
            "\u{5b}\u{5b}a_ href=\"#x\"]]\n+ h\ntext\n\\\n----\nmore\n\u{5b}\u{5b}/a]]",
            "\u{5b}\u{5b}a_ href=\"#x\"]]\n----\ntext\n\\\n----\nmore\n\u{5b}\u{5b}/a]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (_tree, _errors) = crate::parse(&tokenization, &info, &settings).into();
        }
    }
    #[test]
    fn scored_anchor_body_covers_leading_comment_break_and_fused_tail_residual() {
        let info = PageInfo::dummy();
        let legacy = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source =
            "\u{5b}\u{5b}a_ href=\"#x\"]]\n\n[!--x--]\nplain\n\n\u{5b}\u{5b}/a]]";
        let body_start = source.find("]]").expect("outer head") + 2;
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &info, &legacy);
        while parser.current().token != Token::InputEnd
            && parser.current().span_start() < body_start
        {
            parser.step().expect("advance to body");
        }
        let result = parse_wikidot_scored_anchor_block_body(
            &mut parser,
            0,
            AttributeMap::new(),
            None,
            WikidotScoredAnchorBlockKind::TrailingBlankInline,
        );
        assert!(result.is_ok(), "{result:?}");

        let heading_source =
            "\u{5b}\u{5b}a_ href=\"#x\"]]\n+ heading\n----\ntext\n\u{5b}\u{5b}/a]]\nmore";
        let residual = heading_source.find("more").expect("tail");
        let body_start = heading_source.find("]]").expect("outer head") + 2;
        let tokenization = crate::tokenize(heading_source);
        let mut parser = Parser::new(&tokenization, &info, &legacy);
        while parser.current().token != Token::InputEnd
            && parser.current().span_start() < body_start
        {
            parser.step().expect("advance to body");
        }
        parser.set_block(&BLOCK_ANCHOR);
        parser.note_fused_name_residual(residual);
        let result = parse_wikidot_scored_anchor_block_body(
            &mut parser,
            0,
            AttributeMap::new(),
            None,
            WikidotScoredAnchorBlockKind::HeadingBody,
        );
        assert!(result.is_ok(), "{result:?}");

        let void_source =
            "\u{5b}\u{5b}a_ href=\"#x\"]]\n----\ntext\n\u{5b}\u{5b}/a]]\nmore";
        let residual = void_source.find("more").expect("tail");
        let body_start = void_source.find("]]").expect("outer head") + 2;
        let tokenization = crate::tokenize(void_source);
        let mut parser = Parser::new(&tokenization, &info, &legacy);
        while parser.current().token != Token::InputEnd
            && parser.current().span_start() < body_start
        {
            parser.step().expect("advance to body");
        }
        parser.set_block(&BLOCK_ANCHOR);
        parser.note_fused_name_residual(residual);
        let result = parse_wikidot_scored_anchor_block_body(
            &mut parser,
            0,
            AttributeMap::new(),
            None,
            WikidotScoredAnchorBlockKind::VoidBlockBody,
        );
        assert!(result.is_ok(), "{result:?}");
    }
}
