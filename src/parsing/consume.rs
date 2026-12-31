/*
 * parsing/consume.rs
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

use super::Parser;
use super::is_discarded_control;
use super::parser::QuoteBodyLineStatus;
use super::parser::RowSuffixCut;
use super::parser::block_pairs::WikidotBlockKind;
use super::parser::inline_pairs::InlineMarkerRole;
use super::parser::{wikidot_own_line_prefix, wikidot_quoted_own_line_prefix};
use super::prelude::*;
use super::rule::{
    get_rules_for_token,
    impls::{
        RULE_FALLBACK, RULE_RAWOLD, backtick_starts_rawold, glued_scheme_url_start,
        legacy_anchor_body_closer_is_owned, starts_own_line_rule,
        starts_wikidot_only_scheme_url, try_consume_wikidot_block_star_link,
        try_consume_wikidot_end_block_link, url_elements,
    },
};
use crate::tree::{
    LinkLabel, LinkLocation, LinkType, PartialElement, WikidotBlockCloseKind,
    WikidotTrailingRawShape,
};
use std::{borrow::Cow, mem};

pub(crate) fn vertical_control_literal_span(
    parser: &Parser<'_, '_>,
    token: Token,
) -> Option<(usize, String)> {
    let tokens = parser.remaining();
    let close_index = tokens.iter().position(|next| next.token == token)?;
    if close_index == 0 {
        return None;
    }
    if tokens[..close_index].iter().any(|body| {
        matches!(
            body.token,
            Token::ParagraphBreak
                | Token::LineBreak
                | Token::InputEnd
                | Token::LeftBlock
                | Token::LeftBlockStar
                | Token::LeftBlockEnd
                | Token::LeftComment
        )
    }) {
        return None;
    }
    let is_vertical_control = |body: &ExtractedToken<'_>| {
        body.token == Token::DiscardedControl
            && matches!(body.slice, "\u{000b}" | "\u{000c}")
    };
    if !tokens.first().is_some_and(is_vertical_control)
        && !tokens.get(close_index - 1).is_some_and(is_vertical_control)
    {
        return None;
    }
    let source = parser.full_text().inner();
    let bytes = source.as_bytes();
    let open = &parser.current().span;
    let close = &tokens[close_index].span;
    let delimiter = *bytes.get(open.start)?;
    if bytes.get(open.end) == Some(&delimiter) || bytes.get(close.end) == Some(&delimiter)
    {
        return None;
    }
    let has_non_vertical_control = source[open.start..close.end]
        .chars()
        .any(|ch| is_discarded_control(ch) && !matches!(ch, '\u{000b}' | '\u{000c}'));
    let literal = source[open.start..close.end]
        .chars()
        .filter(|ch| {
            if matches!(ch, '\u{000b}' | '\u{000c}') {
                false
            } else if is_discarded_control(*ch) {
                !has_non_vertical_control
            } else {
                true
            }
        })
        .collect();
    Some((close_index, literal))
}

#[inline(never)]
fn try_consume_wikidot_block_anchor_or_star_fallback<'r, 't>(
    parser: &mut Parser<'r, 't>,
    current_token: Token,
) -> Result<Option<Elements<'t>>, ParseError>
where
    'r: 't,
{
    match current_token {
        Token::LeftBlockAnchor => {
            try_consume_wikidot_parser_function_anchor_fallback(parser)
        }
        Token::LeftBlockStar => try_consume_wikidot_block_star_link(parser),
        _ => Ok(None),
    }
}

fn try_consume_wikidot_parser_function_anchor_fallback<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<Option<Elements<'t>>, ParseError>
where
    'r: 't,
{
    if !parser.settings().layout.legacy()
        || parser.current().token != Token::LeftBlockAnchor
    {
        return Ok(None);
    }

    let source = parser.full_text().inner();
    let start = parser.current().span_start();
    let target_start = start + "[[#".len();
    let bytes = source.as_bytes();
    let mut target_end = target_start;
    while bytes.get(target_end).is_some_and(|byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'%')
    }) {
        target_end += 1;
    }
    if target_end == target_start
        || !bytes
            .get(target_end)
            .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
    {
        return Ok(None);
    }

    let label_start = target_end + 1;
    let line_end = source[label_start..]
        .find(['\r', '\n'])
        .map_or(source.len(), |offset| label_start + offset);
    let Some(relative_close) = source[label_start..line_end].find(']') else {
        return Ok(None);
    };
    let close = label_start + relative_close;
    let raw_label = &source[label_start..close];
    if raw_label.is_empty() {
        return Ok(None);
    }
    let trimmed = raw_label.trim_matches([' ', '\t']);
    let (label, trailing) = if trimmed.is_empty() {
        (raw_label, "")
    } else {
        let trailing_start = raw_label.trim_end_matches([' ', '\t']).len();
        (trimmed, &raw_label[trailing_start..])
    };

    if std::iter::once(parser.current())
        .chain(parser.remaining())
        .take_while(|token| token.span_start() <= close)
        .any(|token| {
            matches!(
                token.token,
                Token::RuntimeText | Token::GeneratedPageLink | Token::GeneratedTagLinks
            )
        })
    {
        return Ok(None);
    }

    let has_triple_link_open = std::iter::once(parser.current())
        .chain(parser.remaining())
        .take_while(|token| token.span_start() < close)
        .any(|token| matches!(token.token, Token::LeftLink | Token::LeftLinkStar));
    if has_triple_link_open && source[close..].starts_with("]]]") {
        return Ok(None);
    }

    while parser.current().span_end() <= close {
        parser.step()?;
    }
    let closer = parser.current();
    let dollar_math_closer = closer.token == Token::RightMath
        && closer.span_start() + 1 == close
        && closer.slice.starts_with("$]");
    let closer_start = if dollar_math_closer {
        close
    } else {
        closer.span_start()
    };
    if closer_start != close || (!dollar_math_closer && !closer.slice.starts_with(']')) {
        return Ok(None);
    }
    let residual_closer = if dollar_math_closer {
        "]"
    } else {
        &closer.slice[1..]
    };
    parser.step()?;

    let target = &source[target_start..target_end];
    let mut elements = vec![
        text!("["),
        Element::Link {
            ltype: LinkType::Anchor,
            link: LinkLocation::Url(Cow::Owned(format!("#{target}"))),
            label: LinkLabel::Text(Cow::Borrowed(label)),
            target: None,
        },
    ];
    if !trailing.is_empty() {
        elements.push(text!(trailing));
    }
    if !residual_closer.is_empty() {
        elements.push(text!(residual_closer));
    }
    Ok(Some(Elements::Multiple(elements)))
}

pub(crate) fn wikidot_divprefilter_bare_join(
    source: &str,
    start: usize,
) -> Option<(usize, String)> {
    let bytes = source.as_bytes();
    if !bytes
        .get(start..start + "[[/div]]".len())
        .is_some_and(|close| close.eq_ignore_ascii_case(b"[[/div]]"))
    {
        return None;
    }

    let mut open = start + "[[/div]]".len();
    while bytes
        .get(open)
        .is_some_and(|byte| byte.is_ascii_whitespace() || *byte == b'\x0b')
    {
        open += 1;
    }
    if !bytes.get(open..open + 2).is_some_and(|head| head == b"[[")
        || !bytes
            .get(open + 2..open + 5)
            .is_some_and(|name| name.eq_ignore_ascii_case(b"div"))
    {
        return None;
    }

    let mut end = open + 5;
    loop {
        match bytes.get(end) {
            Some(b']') if bytes.get(end + 1) == Some(&b']') => {
                let suffix = &source[open + 5..end];
                let mut tail = end + 2;
                while matches!(bytes.get(tail), Some(b' ' | b'\t')) {
                    tail += 1;
                }
                if matches!(suffix, "" | "_")
                    && bytes.get(tail) == Some(&b'\n')
                    && bytes[tail + 1..]
                        .windows("[[/div]]".len())
                        .any(|close| close.eq_ignore_ascii_case(b"[[/div]]"))
                {
                    return None;
                }
                let mut literal = String::from("[[/div]][[div");
                literal.push_str(&source[open + 5..end + 2]);
                return Some((end + 2, literal));
            }
            Some(byte) if byte.is_ascii_whitespace() || *byte == b'\x0b' => {
                return None;
            }
            Some(_) => end += 1,
            None => return None,
        }
    }
}

pub(crate) fn try_consume_wikidot_divprefilter_join<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<Option<Elements<'t>>, ParseError>
where
    'r: 't,
{
    if !parser.settings().layout.legacy() || parser.current().token != Token::LeftBlockEnd
    {
        return Ok(None);
    }
    let source = parser.full_text().inner();
    let start = parser.current().span_start();
    let Some((end, literal)) = wikidot_divprefilter_bare_join(source, start) else {
        return Ok(None);
    };
    while parser.current().span_start() < end {
        parser.step()?;
    }
    Ok(Some(Elements::Single(Element::Text(Cow::Owned(literal)))))
}

fn wikidot_owner_opener_at(source: &str, start: usize) -> bool {
    let bytes = source.as_bytes();
    if !bytes
        .get(start..start + 2)
        .is_some_and(|head| head == b"[[")
    {
        return false;
    }
    let name_start = start + 2;
    let name_end = bytes[name_start..]
        .iter()
        .position(|byte| !(byte.is_ascii_alphanumeric() || *byte == b'_'))
        .map_or(bytes.len(), |offset| name_start + offset);
    matches!(
        source[name_start..name_end]
            .trim_end_matches('_')
            .to_ascii_lowercase()
            .as_str(),
        "div" | "span" | "footnote"
    )
}

fn try_consume_wikidot_first_close_fake_link<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<Option<Elements<'t>>, ParseError>
where
    'r: 't,
{
    if !parser.settings().layout.legacy()
        || parser.current().token != Token::LeftBlockEnd
        || parser.at_body_end_boundary()
        || legacy_anchor_body_closer_is_owned(parser)
    {
        return Ok(None);
    }

    let source = parser.full_text().inner();
    let start = parser.current().span_start();
    let bytes = source.as_bytes();
    if !bytes
        .get(start..start + 3)
        .is_some_and(|head| head == b"[[/")
    {
        return Ok(None);
    }
    let target_start = start + 2;
    let target_end = parser
        .wikidot_close_target_whitespace_stop(target_start)
        .unwrap_or(bytes.len());
    if target_end == target_start
        || !bytes
            .get(target_end)
            .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
    {
        return Ok(None);
    }
    let mut label_start = target_end;
    while bytes
        .get(label_start)
        .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
    {
        label_start += 1;
    }
    let target = &source[target_start..target_end];
    if parser.in_wikidot_span_body()
        && (target
            .get(..7)
            .is_some_and(|head| head.eq_ignore_ascii_case("/span]]"))
            || target
                .get(..8)
                .is_some_and(|head| head.eq_ignore_ascii_case("/span_]]")))
    {
        return Ok(None);
    }
    let malformed_spaced_close = target == "/" && {
        let mut cursor = target_start + 1;
        while bytes
            .get(cursor)
            .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
        {
            cursor += 1;
        }
        bytes
            .get(cursor..cursor + 5)
            .is_some_and(|tail| tail.eq_ignore_ascii_case(b"div]]"))
    };
    let label_head = &source[label_start..];
    let scheme_follower = [
        "[[http://",
        "[[https://",
        "[[ftp://",
        "[[mailto:",
        "[[gopher://",
        "[[news://",
        "[[mms://",
        "[[ssh://",
        "[[git://",
        "[[sftp://",
        "[[svn://",
        "[[telnet://",
        "[[cvs://",
    ]
    .iter()
    .any(|prefix| {
        label_head
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
    });
    let adjacent_close_chain =
        target.contains("]][[/") && (target.ends_with("[[/") || scheme_follower);
    let span_scheme_follower = parser.in_wikidot_span_body() && scheme_follower;
    let blank_label = label_start - target_end > 1
        && bytes.get(label_start) == Some(&b']')
        && target.rfind("]][[").is_some_and(|seam| {
            target[seam + 4..].eq_ignore_ascii_case("div")
                && parser
                    .wikidot_block_pair_at_head_byte(target_start + seam + 2)
                    .is_none()
        });
    if !(malformed_spaced_close
        || adjacent_close_chain
        || span_scheme_follower
        || blank_label)
    {
        return Ok(None);
    }

    let mut close = None;
    for (offset, byte) in bytes[label_start..].iter().enumerate() {
        if matches!(*byte, b'\r' | b'\n') {
            break;
        }
        if *byte == b']' {
            close = Some(label_start + offset);
            break;
        }
    }
    let Some(close) = close else {
        return Ok(None);
    };
    let raw_label = &source[label_start..close];
    let label = raw_label.trim_matches([' ', '\t']);
    if label.is_empty() && !blank_label {
        return Ok(None);
    }
    if std::iter::once(parser.current())
        .chain(parser.remaining())
        .take_while(|token| token.span_start() <= close)
        .any(|token| {
            matches!(
                token.token,
                Token::RuntimeText | Token::GeneratedPageLink | Token::GeneratedTagLinks
            )
        })
    {
        return Ok(None);
    }

    let mut attempt = parser.clone();
    while attempt.current().span_end() <= close {
        attempt.step()?;
    }
    let closer = attempt.current();
    if closer.span_start() != close || !closer.slice.starts_with(']') {
        return Ok(None);
    }
    let residual_closer = &closer.slice[1..];
    attempt.step()?;
    parser.update(&attempt);

    let trailing_start = raw_label.trim_end_matches([' ', '\t']).len();
    let trailing = &raw_label[trailing_start..];
    let mut elements = vec![
        text!("["),
        Element::Link {
            ltype: LinkType::Direct,
            link: LinkLocation::Url(Cow::Borrowed(target)),
            label: LinkLabel::Text(Cow::Borrowed(label)),
            target: None,
        },
    ];
    if blank_label {
        elements.insert(1, text!(" "));
    }
    if !trailing.is_empty() {
        elements.push(text!(trailing));
    }
    if !residual_closer.is_empty() {
        elements.push(text!(residual_closer));
    }
    Ok(Some(Elements::Multiple(elements)))
}

fn try_consume_wikidot_unmatched_inline_close_link<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<Option<Elements<'t>>, ParseError>
where
    'r: 't,
{
    if !parser.settings().layout.legacy() || parser.current().token != Token::LeftBlockEnd
    {
        return Ok(None);
    }
    if let Some((end, _)) = wikidot_divprefilter_bare_join(
        parser.full_text().inner(),
        parser.current().span_start(),
    ) && matches!(
        parser.full_text().inner().as_bytes().get(end),
        Some(b' ' | b'\t')
    ) {
        return Ok(None);
    }
    if let Some(elements) = try_consume_wikidot_divprefilter_join(parser)? {
        return Ok(Some(elements));
    }

    if legacy_anchor_body_closer_is_owned(parser) {
        return Ok(None);
    }

    if parser.in_wikidot_span_body() || parser.in_wikidot_size_body() {
        return Ok(None);
    }

    let source = parser.full_text().inner();
    let start = parser.current().span_start();
    let Some(marker_found) = parser.cached_close_marker(source, start) else {
        return Ok(None);
    };
    let relative_marker_end = marker_found - start;
    let marker_end = marker_found + 2;
    let name = source[start + "[[/".len()..start + relative_marker_end]
        .trim_matches([' ', '\t']);
    if !matches!(
        name.to_ascii_lowercase().as_str(),
        "div" | "span" | "footnote"
    ) {
        return Ok(None);
    }
    let mut after_marker = marker_end;
    while source.as_bytes().get(after_marker) == Some(&b'\x01') {
        after_marker += 1;
    }
    if !source
        .as_bytes()
        .get(after_marker)
        .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
    {
        return Ok(None);
    }

    let mut label_start = after_marker;
    while source
        .as_bytes()
        .get(label_start)
        .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
    {
        label_start += 1;
    }
    let owner_opener_before = parser
        .cached_owner_opener_before(source, start, name)
        .expect("div, span, and footnote always have an owner slot");
    if owner_opener_before
        && !(name.eq_ignore_ascii_case("div")
            && !wikidot_owner_opener_at(source, label_start))
    {
        return Ok(None);
    }
    if (name.eq_ignore_ascii_case("span") && parser.rule().name() == "block-span")
        || (name.eq_ignore_ascii_case("div") && parser.rule().name() == "block-div")
        || (name.eq_ignore_ascii_case("footnote")
            && parser.rule().name() == "block-footnote")
    {
        return Ok(None);
    }
    let (_, line_end) = parser.unmatched_line_bounds(source, label_start);
    let Some(close) = parser
        .cached_close_bracket(source, label_start)
        .filter(|found| *found < line_end)
    else {
        return Ok(None);
    };
    let raw_label = &source[label_start..close];
    if wikidot_label_region_has_owner_opener(source, label_start, close) {
        return Ok(None);
    }
    // Live: an enclosing body's closer inside the label region (tab, cell,
    // collapsible, ...) still ends that body; the stray closer stays literal
    // and no link forms across it.
    if wikidot_label_region_has_body_closer(parser, source, label_start, close) {
        return Ok(None);
    }
    let label = raw_label.trim_matches([' ', '\t']);
    if label.is_empty() {
        return Ok(None);
    }
    let trailing_start = raw_label.trim_end_matches([' ', '\t']).len();
    let trailing = &raw_label[trailing_start..];

    if std::iter::once(parser.current())
        .chain(parser.remaining())
        .take_while(|token| token.span_start() <= close)
        .any(|token| {
            matches!(
                token.token,
                Token::RuntimeText | Token::GeneratedPageLink | Token::GeneratedTagLinks
            )
        })
    {
        return Ok(None);
    }

    let mut attempt = parser.clone();
    while attempt.current().span_end() <= close {
        attempt.step()?;
    }
    let closer = attempt.current();
    if closer.span_start() != close || !closer.slice.starts_with(']') {
        return Ok(None);
    }
    let residual_closer = &closer.slice[1..];
    attempt.step()?;
    parser.update(&attempt);

    let target = &source[start + 2..marker_end];
    let mut elements = vec![
        text!("["),
        Element::Link {
            ltype: LinkType::Direct,
            link: LinkLocation::Url(Cow::Borrowed(target)),
            label: LinkLabel::Text(Cow::Borrowed(label)),
            target: None,
        },
    ];
    if !trailing.is_empty() {
        elements.push(text!(trailing));
    }
    if !residual_closer.is_empty() {
        elements.push(text!(residual_closer));
    }
    Ok(Some(Elements::Multiple(elements)))
}

fn wikidot_label_region_has_body_closer<'r, 't>(
    parser: &Parser<'r, 't>,
    source: &str,
    region_start: usize,
    region_end: usize,
) -> bool
where
    'r: 't,
{
    let mut offset = region_start;
    while let Some(found) = source[offset..region_end].find("[[/") {
        let at = offset + found;
        let mut probe = parser.clone();
        while probe.current().span_start() < at && probe.step().is_ok() {}
        if probe.current().span_start() == at && probe.at_body_end_boundary() {
            return true;
        }
        offset = at + "[[/".len();
    }
    false
}

fn wikidot_has_tag_closer_after(source: &str, after: usize, tag: &str) -> bool {
    let bytes = source.as_bytes();
    let tag_bytes = tag.as_bytes();
    let mut offset = after;
    while let Some(found) = source[offset..].find("[[/") {
        let name_start = offset + found + "[[/".len();
        if bytes
            .get(name_start..name_start + tag_bytes.len())
            .is_some_and(|slice| slice.eq_ignore_ascii_case(tag_bytes))
        {
            let mut rest = name_start + tag_bytes.len();
            while matches!(bytes.get(rest), Some(b' ' | b'\t')) {
                rest += 1;
            }
            if bytes
                .get(rest..)
                .is_some_and(|tail| tail.starts_with(b"]]"))
            {
                return true;
            }
        }
        offset = name_start;
    }
    false
}

fn wikidot_label_region_has_owner_opener(
    source: &str,
    region_start: usize,
    region_end: usize,
) -> bool {
    let region = &source[region_start..region_end];
    let bytes = region.as_bytes();
    let mut offset = 0;
    while let Some(found) = region[offset..].find("[[") {
        let mut name_start = offset + found + 2;
        if matches!(bytes.get(name_start), Some(b'$' | b'#' | b'[')) {
            return true;
        }
        if bytes.get(name_start) == Some(&b'*') {
            name_start += 1;
        }
        let name_end = bytes[name_start..]
            .iter()
            .position(|byte| !(byte.is_ascii_alphanumeric() || *byte == b'_'))
            .map_or(bytes.len(), |pos| name_start + pos);
        let name = &region[name_start..name_end];
        let name = name.strip_suffix('_').unwrap_or(name);
        if matches!(
            name.to_ascii_lowercase().as_str(),
            "span" | "ul" | "ol" | "collapsible"
        ) {
            if wikidot_has_tag_closer_after(source, region_end, name) {
                return true;
            }
        } else if matches!(
            name.to_ascii_lowercase().as_str(),
            "footnote" | "size" | "a" | "eref" | "date" | "user" | "image"
        ) {
            return true;
        }
        offset = name_start;
    }
    false
}

pub(crate) fn line_has_unmatched_wikidot_owner_opener(
    source: &str,
    close_start: usize,
    name: &str,
) -> bool {
    let line_start = source[..close_start]
        .rfind(['\r', '\n'])
        .map_or(0, |newline| newline + 1);
    let prefix = &source[line_start..close_start];
    let open = format!("[[{name}");
    let close = format!("[[/{name}");
    let last_open = prefix
        .as_bytes()
        .windows(open.len())
        .enumerate()
        .filter(|(index, window)| {
            window.eq_ignore_ascii_case(open.as_bytes())
                && prefix
                    .as_bytes()
                    .get(index + open.len())
                    .is_some_and(|byte| matches!(byte, b']' | b' ' | b'\t' | b'_'))
                && prefix[index + open.len()..].contains("]]")
        })
        .map(|(index, _)| index)
        .next_back();
    let last_close = prefix
        .as_bytes()
        .windows(close.len())
        .enumerate()
        .filter(|(index, window)| {
            window.eq_ignore_ascii_case(close.as_bytes())
                && prefix
                    .as_bytes()
                    .get(index + close.len())
                    .is_some_and(|byte| matches!(byte, b']' | b' ' | b'\t' | b'_'))
        })
        .map(|(index, _)| index)
        .next_back();
    last_open.is_some_and(|open| last_close.is_none_or(|close| open > close))
}

/// Classify the trailing raw-line shape above a closer from the source
/// lines (PARA-RAW-PROBE, live probes muse-probe-para-raw-*). A raw line
/// is exactly `@@@@` modulo trailing spaces/tabs, the same test the
/// blockquote row scan uses. The closer must be the first non-whitespace
/// on its line; blank lines between the trailing segment and the closer
/// are skipped, but the two raw lines of a pair must be adjacent.
pub(crate) fn wikidot_trailing_raw_shape(
    source: &str,
    closer_byte: usize,
) -> WikidotTrailingRawShape {
    let before = &source[..closer_byte.min(source.len())];
    let line_start = before.rfind('\n').map(|index| index + 1).unwrap_or(0);
    if !before[line_start..].trim().is_empty() {
        return WikidotTrailingRawShape::Other;
    }
    let is_raw_line = |line: &str| line.trim_end_matches([' ', '\t']) == "@@@@";
    let is_half_raw_line = |line: &str| line.trim_end_matches([' ', '\t']) == "@@";
    let take_raw_unit = |lines: &mut std::iter::Rev<std::str::Lines<'_>>| -> bool {
        match lines.next() {
            Some(line) if is_raw_line(line) => true,
            Some(line) if is_half_raw_line(line) => {
                matches!(lines.next(), Some(prev) if is_half_raw_line(prev))
            }
            _ => false,
        }
    };
    let mut lines = before[..line_start].lines().rev();
    match lines.by_ref().find(|line| !line.trim().is_empty()) {
        Some(line) if is_raw_line(line) => {}
        Some(line) if is_half_raw_line(line) => {
            if !matches!(lines.next(), Some(prev) if is_half_raw_line(prev)) {
                return WikidotTrailingRawShape::Other;
            }
        }
        _ => return WikidotTrailingRawShape::Other,
    }
    if take_raw_unit(&mut lines) {
        if take_raw_unit(&mut lines) {
            WikidotTrailingRawShape::Other
        } else {
            WikidotTrailingRawShape::Pair
        }
    } else {
        WikidotTrailingRawShape::Single
    }
}

fn wikidot_pipe_suffix_spaced(source: &str, closer_byte: usize) -> bool {
    source[closer_byte.min(source.len())..]
        .find("]]")
        .is_some_and(|close_end| {
            let rest = &source[closer_byte + close_end + 2..];
            let trimmed = rest.trim_start_matches([' ', '\t']);
            trimmed.len() < rest.len() && trimmed.starts_with("||")
        })
}

pub(crate) fn wikidot_flat_close_kind_at_byte<'r, 't>(
    parser: &Parser<'r, 't>,
    closer_byte: usize,
) -> Option<WikidotBlockCloseKind<'t>>
where
    'r: 't,
{
    if !parser.settings().layout.legacy() || parser.discarding_hidden_body() {
        return None;
    }
    let pair = parser.wikidot_block_pair_at_closer_byte(closer_byte)?;
    if !parser.wikidot_pair_goes_flat(&pair) {
        return None;
    }
    if pair.kind == WikidotBlockKind::Div
        && pair.scored
        && !super::rule::impls::wikidot_scored_div_close_compatible(
            parser,
            pair.head_byte,
        )
    {
        return None;
    }
    // g10res: mark the crossed-tail terminator so the frame assembly
    // keeps the body's trailing break (u-second-frame probe).
    let keep_trailing_break =
        parser.wikidot_li_cross_tail_terminator() == Some(closer_byte);
    Some(match pair.kind {
        WikidotBlockKind::Div => WikidotBlockCloseKind::Div {
            head: pair.head_byte,
            scored: pair.scored,
            keep_trailing_break,
            trailing_raw: wikidot_trailing_raw_shape(
                parser.full_text().inner(),
                closer_byte,
            ),
            pipe_suffix_spaced: wikidot_pipe_suffix_spaced(
                parser.full_text().inner(),
                closer_byte,
            ),
            joins_line_rule: pair.scored
                && wikidot_scored_div_joins_line_rule(
                    parser.full_text().inner(),
                    pair.head_byte,
                    closer_byte,
                ),
        },
        WikidotBlockKind::Collapsible => WikidotBlockCloseKind::Collapsible {
            head: pair.head_byte,
        },
        WikidotBlockKind::Note => WikidotBlockCloseKind::Note {
            head: pair.head_byte,
        },
        WikidotBlockKind::AlignCenter
        | WikidotBlockKind::AlignRight
        | WikidotBlockKind::AlignLeft
        | WikidotBlockKind::AlignJustify => WikidotBlockCloseKind::Align {
            head: pair.head_byte,
            crossed_blockquote: wikidot_flat_align_crossed_blockquote(
                parser.full_text().inner(),
                pair.head_byte,
                closer_byte,
            ),
            crossed_li_tail: parser
                .wikidot_li_paired_close_between(pair.head_byte, closer_byte),
        },
        _ => unreachable!("emits_flat only allows Div, Collapsible, Note, and Align"),
    })
}

/// Text_Wiki's Div rule trims a scored body before the List and Center rules
/// read lines, so a one-line body puts the closer on the opener's line.
fn wikidot_scored_div_joins_line_rule(source: &str, head: usize, closer: usize) -> bool {
    let line_start = source[..head].rfind('\n').map_or(0, |index| index + 1);
    let prefix = &source[line_start..head];
    let owned = prefix.starts_with("= ")
        || prefix.trim_start_matches(' ').starts_with(['*', '#'])
            && prefix.trim_start_matches(' ')[1..].starts_with(' ');
    owned
        && source[head..closer]
            .split_once("]]")
            .is_some_and(|(_, body)| !body.trim().contains('\n'))
}

fn wikidot_row_suffix_cut(kind: &WikidotBlockCloseKind<'_>) -> RowSuffixCut {
    match kind {
        WikidotBlockCloseKind::Div { .. } => RowSuffixCut::Div,
        WikidotBlockCloseKind::Collapsible { .. }
        | WikidotBlockCloseKind::CollapsibleCrossedBottom { .. } => {
            RowSuffixCut::Collapsible
        }
        WikidotBlockCloseKind::Note { .. } => RowSuffixCut::Note,
        WikidotBlockCloseKind::Align { .. } => RowSuffixCut::Align,
        WikidotBlockCloseKind::BibliographyCrossed { .. } => RowSuffixCut::Div,
    }
}

fn render_interior_line_prefix(source: &str, byte: usize) -> &str {
    let line_start = source[..byte.min(source.len())]
        .rfind('\n')
        .map_or(0, |offset| offset + 1);
    &source[line_start..byte.min(source.len())]
}

fn wikidot_flat_align_head_in_quote_row(source: &str, head_byte: usize) -> bool {
    let line_start = source[..head_byte.min(source.len())]
        .rfind('\n')
        .map_or(0, |offset| offset + 1);
    let prefix = &source[line_start..head_byte.min(source.len())];
    let mut rest = prefix;
    loop {
        let trimmed = rest.trim_start_matches('>').trim_start_matches(' ');
        if trimmed.len() == rest.len() {
            break;
        }
        rest = trimmed;
    }
    rest.is_empty()
}

fn wikidot_line_quote_depth(line: &str) -> usize {
    let mut depth = 0usize;
    let mut rest = line;
    while let Some(after) = rest.strip_prefix('>') {
        depth += 1;
        rest = after;
    }
    if depth > 0 && (rest.is_empty() || rest.starts_with(' ')) {
        depth
    } else {
        0
    }
}

fn wikidot_flat_align_crossed_blockquote(
    source: &str,
    head_byte: usize,
    closer_byte: usize,
) -> bool {
    let head_byte = head_byte.min(source.len());
    let closer_byte = closer_byte.min(source.len());
    if closer_byte <= head_byte {
        return false;
    }
    let head_line_start = source[..head_byte]
        .rfind('\n')
        .map_or(0, |offset| offset + 1);
    let head_line_end = source[head_line_start..]
        .find('\n')
        .map_or(source.len(), |offset| head_line_start + offset);
    let head_depth = wikidot_line_quote_depth(&source[head_line_start..head_line_end]);
    if head_depth == 0 {
        return false;
    }
    let closer_line_end = source[closer_byte..]
        .find('\n')
        .map_or(source.len(), |offset| closer_byte + offset);
    head_line_end < closer_line_end
        && source[head_line_end + 1..closer_line_end]
            .split('\n')
            .any(|line| wikidot_line_quote_depth(line) < head_depth)
}

fn wikidot_plain_span_close_scored_span_sep<'r, 't>(
    parser: &Parser<'r, 't>,
) -> Option<bool>
where
    'r: 't,
{
    if !matches!(
        parser.current().token,
        Token::LineBreak | Token::ParagraphBreak
    ) {
        return None;
    }
    let mut probe = parser.clone();
    let mut newlines = 0usize;
    loop {
        match probe.current().token {
            Token::LineBreak => newlines += 1,
            Token::ParagraphBreak => newlines += 2,
            Token::Whitespace => {}
            _ => break,
        }
        if probe.step().is_err() {
            return None;
        }
    }
    if newlines == 0 || probe.current().token != Token::LeftBlock {
        return None;
    }
    let source = parser.full_text().inner();
    let head = &source[probe.current().span_end().min(source.len())..];
    let name_end = head
        .find(|character: char| character.is_whitespace() || character == ']')
        .unwrap_or(head.len());
    let base = head[..name_end].strip_suffix('_')?;
    if !base.eq_ignore_ascii_case("span") {
        return None;
    }
    let _ = crate::parsing::rule::impls::RULE_BLOCK
        .try_consume(&mut probe)
        .ok()?;
    Some(newlines >= 2)
}

fn wikidot_render_interior_close_kind_at<'r, 't>(
    parser: &Parser<'r, 't>,
    closer_byte: usize,
) -> Option<(WikidotBlockCloseKind<'t>, bool)>
where
    'r: 't,
{
    let pair = parser.wikidot_block_pair_at_closer_byte(closer_byte)?;
    if !pair.kind.emits_flat() {
        return None;
    }
    let kind = wikidot_flat_close_kind_at_byte(parser, closer_byte)?;
    let on_table_row = parser.wikidot_head_on_table_row_line(pair.head_byte);
    if !on_table_row && !parser.wikidot_byte_on_list_item_line(pair.head_byte) {
        return None;
    }
    if parser.wikidot_byte_on_list_item_line(closer_byte)
        && !render_interior_close_line_has_suffix(parser, closer_byte)
    {
        return None;
    }
    let source = parser.full_text().inner();
    if pair.head_byte >= pair.closer_byte
        || !source[pair.head_byte..pair.closer_byte].contains('\n')
    {
        return None;
    }
    Some((kind, on_table_row))
}

fn render_interior_close_line_is_quoted(source: &str, closer_byte: usize) -> bool {
    render_interior_line_prefix(source, closer_byte)
        .trim_start_matches([' ', '\t'])
        .starts_with('>')
}

fn render_interior_close_line_has_suffix(
    parser: &Parser<'_, '_>,
    closer_byte: usize,
) -> bool {
    let source = parser.full_text().inner();
    let line_start = source[..closer_byte.min(source.len())]
        .rfind('\n')
        .map_or(0, |offset| offset + 1);
    let line_end = source[closer_byte.min(source.len())..]
        .find(['\n', '\r'])
        .map_or(source.len(), |offset| closer_byte + offset);
    let line = &source[line_start..line_end];
    let Some(close_end) = line
        .get(closer_byte - line_start..)
        .and_then(|rest| rest.find("]]"))
        .map(|offset| closer_byte - line_start + offset + 2)
    else {
        return false;
    };
    !line[close_end..].trim_start_matches([' ', '\t']).is_empty()
}

fn render_interior_close_has_midrow_suffix(parser: &Parser<'_, '_>) -> bool {
    let source = parser.full_text().inner();
    let start = parser.current().span_start().min(source.len());
    let end = source[start..]
        .find('\n')
        .map_or(source.len(), |offset| start + offset);
    !source[start..end].trim_matches([' ', '\t']).is_empty()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RenderInteriorNext {
    Blank,
    Block,
    Breakable,
    Plain,
}

fn render_interior_next_token<'a>(
    parser: &'a Parser<'_, '_>,
    index: usize,
) -> Option<&'a crate::parsing::ExtractedToken<'a>> {
    if index == 0 {
        Some(parser.current())
    } else {
        parser.look_ahead(index - 1)
    }
}

fn render_interior_next_line_shape(parser: &Parser<'_, '_>) -> RenderInteriorNext {
    let mut index = 0usize;
    loop {
        let Some(token) = render_interior_next_token(parser, index) else {
            return RenderInteriorNext::Blank;
        };
        index += 1;
        match token.token {
            Token::Whitespace => {}
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                return RenderInteriorNext::Blank;
            }
            Token::LeftBlock | Token::LeftBlockStar
                if render_interior_next_token(parser, index)
                    .is_some_and(|name| is_inline_block_name(name.slice)) =>
            {
                return RenderInteriorNext::Plain;
            }
            Token::LeftBlock | Token::LeftBlockStar | Token::LeftBlockEnd => {
                return RenderInteriorNext::Block;
            }
            Token::ClearFloatLeft
            | Token::ClearFloatRight
            | Token::ClearFloatBoth
            | Token::Quote
            | Token::BulletItem
            | Token::NumberedItem => {
                return RenderInteriorNext::Block;
            }
            Token::Heading | Token::Equals => {
                let spaced = render_interior_next_token(parser, index)
                    .is_some_and(|next| next.token == Token::Whitespace);
                let separator =
                    parser.full_text().inner()[token.span_start()..].starts_with("====");
                return if spaced || separator {
                    RenderInteriorNext::Block
                } else {
                    RenderInteriorNext::Plain
                };
            }
            Token::TripleDash => {
                return if token.len() >= 4 {
                    RenderInteriorNext::Block
                } else {
                    RenderInteriorNext::Plain
                };
            }
            Token::TableColumn
            | Token::TableColumnRight
            | Token::TableColumnCenter
            | Token::TableColumnTitle => return RenderInteriorNext::Breakable,
            _ => return RenderInteriorNext::Plain,
        }
    }
}

fn is_inline_block_name(name: &str) -> bool {
    [
        "image", "span", "a", "size", "user", "date", "file", "button",
    ]
    .iter()
    .any(|inline| name.eq_ignore_ascii_case(inline))
}

fn render_interior_plain_line_ahead(parser: &Parser<'_, '_>) -> bool {
    let mut index = 0usize;
    let mut first_meaningful = true;
    loop {
        let Some(token) = render_interior_next_token(parser, index) else {
            return false;
        };
        index += 1;
        match token.token {
            Token::Whitespace => {}
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                return !first_meaningful;
            }
            Token::LeftBlock
            | Token::LeftBlockEnd
            | Token::LeftBlockStar
            | Token::TableColumn
            | Token::TableColumnRight
            | Token::TableColumnCenter
            | Token::TableColumnTitle
            | Token::Quote
            | Token::BulletItem
            | Token::NumberedItem
            | Token::Heading
            | Token::TripleDash => return false,
            Token::Colon if first_meaningful => return false,
            _ => {
                first_meaningful = false;
            }
        }
    }
}

fn consume_render_interior_chain<'r, 't>(
    parser: &mut Parser<'r, 't>,
    errors: &mut Vec<ParseError>,
) -> Result<Vec<Element<'t>>, ParseError>
where
    'r: 't,
{
    let mut elements = Vec::new();
    loop {
        if !render_interior_plain_line_ahead(parser) {
            break;
        }
        if !elements.is_empty() {
            elements.push(Element::LineBreak);
        }
        loop {
            match parser.current().token {
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => break,
                _ => {}
            }
            let before = parser.current().span_start();
            let checkpoint = parser.clone();
            match consume(parser) {
                Ok(success) => {
                    if parser.current().span_start() == before {
                        parser.update(&checkpoint);
                        break;
                    }
                    let (item, mut item_errors, _) = success.into();
                    errors.append(&mut item_errors);
                    match item {
                        Elements::None => {}
                        Elements::Single(element) => elements.push(element),
                        Elements::Multiple(items) => elements.extend(items),
                    }
                }
                Err(error) => {
                    parser.update(&checkpoint);
                    errors.push(error);
                    break;
                }
            }
        }
        if parser.current().token != Token::LineBreak {
            break;
        }
        let mut probe = parser.clone();
        if probe.step().is_err() {
            break;
        }
        match render_interior_next_line_shape(&probe) {
            RenderInteriorNext::Plain => {
                parser.step()?;
            }
            RenderInteriorNext::Blank => break,
            _ => {
                parser.step()?;
                break;
            }
        }
    }
    Ok(elements)
}

fn try_consume_wikidot_fused_span_close_then_table_column<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<Option<Elements<'t>>, ParseError>
where
    'r: 't,
{
    if !parser.settings().layout.legacy() || parser.current().token != Token::LeftBlockEnd
    {
        return Ok(None);
    }
    if !parser.in_wikidot_span_body() {
        return Ok(None);
    }
    let start = parser.current().span_start();
    let source = parser.full_text().inner();
    if !source
        .get(start..start + "[[/span]]".len())
        .is_some_and(|rest| rest.eq_ignore_ascii_case("[[/span]]"))
    {
        return Ok(None);
    }
    let mut probe = parser.clone();
    let Ok(name) = probe.get_end_block() else {
        return Ok(None);
    };
    let name_ref = name.as_ref();
    let base = name_ref.strip_suffix('_').unwrap_or(name_ref);
    if !base.eq_ignore_ascii_case("span") || name_ref.len() != base.len() {
        return Ok(None);
    }
    let column_start = probe.current().span_start();
    if column_start < 2 || source.get(column_start - 2..column_start) != Some("]]") {
        return Ok(None);
    }
    if !matches!(
        probe.current().token,
        Token::TableColumn
            | Token::TableColumnRight
            | Token::TableColumnCenter
            | Token::TableColumnTitle,
    ) {
        return Ok(None);
    }
    if !parser.in_wikidot_advanced_table_cell_body() {
        return Ok(None);
    }
    let closes_scored_span = parser.wikidot_span_alias_close_is_scored(start);
    parser.update(&probe);
    let literal = parser.token_slice(parser.current());
    parser.step()?;
    parser.leave_wikidot_span_body(closes_scored_span);
    Ok(Some(text!(literal).into()))
}

fn try_consume_wikidot_render_interior_close<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<Option<ParseResult<'r, 't, Elements<'t>>>, ParseError>
where
    'r: 't,
{
    if !parser.settings().layout.legacy()
        || parser.discarding_hidden_body()
        || parser.current().token != Token::LeftBlockEnd
    {
        return Ok(None);
    }
    let closer_byte = parser.current().span_start();
    let Some((kind, on_table_row)) =
        wikidot_render_interior_close_kind_at(parser, closer_byte)
    else {
        return Ok(None);
    };
    let row_suffix_cut = wikidot_row_suffix_cut(&kind);
    if on_table_row {
        parser.set_wikidot_render_interior_row_cut(row_suffix_cut);
    }
    let source = parser.full_text().inner();
    if render_interior_close_line_is_quoted(source, closer_byte) {
        return Ok(None);
    }
    let mut close = parser.clone();
    if close.get_end_block().is_err() {
        return Ok(None);
    }
    parser.update(&close);
    let close_element = Element::Partial(PartialElement::WikidotBlockClose(kind));
    if render_interior_close_has_midrow_suffix(parser) {
        let at = parser.current().span_start();
        let rest = parser.full_text().inner().get(at..).unwrap_or("");
        let line = rest.split(['\n', '\r']).next().unwrap_or("");
        let trimmed = line.trim_start_matches([' ', '\t']);
        parser.set_wikidot_row_suffix_at(at + line.len() - trimmed.len());
        parser.set_wikidot_row_suffix_cut(row_suffix_cut);
        return Ok(Some(ok!(false; close_element, Vec::new())));
    }
    while parser.current().token == Token::Whitespace {
        if parser.step().is_err() {
            break;
        }
    }
    let mut probe = parser.clone();
    let ate_break = if probe.current().token == Token::LineBreak {
        probe.step().is_ok()
    } else {
        false
    };
    let list_rule_owns_break = matches!(
        close_element,
        Element::Partial(PartialElement::WikidotBlockClose(
            WikidotBlockCloseKind::Div {
                joins_line_rule: true,
                ..
            }
        ))
    );
    if !ate_break || list_rule_owns_break {
        return Ok(Some(ok!(false; close_element, Vec::new())));
    }
    match render_interior_next_line_shape(&probe) {
        RenderInteriorNext::Blank | RenderInteriorNext::Block => {
            parser.step()?;
            Ok(Some(ok!(false; close_element, Vec::new())))
        }
        RenderInteriorNext::Breakable => {
            parser.step()?;
            Ok(Some(ok!(false;
                Elements::Multiple(vec![close_element, Element::LineBreak]),
                Vec::new()
            )))
        }
        RenderInteriorNext::Plain => {
            parser.step()?;
            let mut errors = Vec::new();
            let mut output = vec![close_element, Element::LineBreak];
            let result = consume_render_interior_chain(parser, &mut errors);
            append_render_interior_chain_result(&mut output, &mut errors, result);
            Ok(Some(ok!(false; Elements::Multiple(output), errors)))
        }
    }
}

/// Item 78: the crossed block close comes directly after the list close with
/// no intervening content, so the follower break must be emitted. Intervening
/// content (e.g. `E` before `[[/div]]` in closeout) already produced the break.
fn wikidot_a2_crossed_direct_after_list(source: &str, close_pos: usize) -> bool {
    let line_start = source[..close_pos]
        .rfind('\n')
        .map(|index| index + 1)
        .unwrap_or(0);
    if line_start == 0 {
        return false;
    }
    let prev_end = line_start - 1;
    let prev_start = source[..prev_end]
        .rfind('\n')
        .map(|index| index + 1)
        .unwrap_or(0);
    let prev = source[prev_start..prev_end].trim_end_matches('\r').trim();
    prev.eq_ignore_ascii_case("[[/ul]]") || prev.eq_ignore_ascii_case("[[/ol]]")
}

fn wikidot_dangling_span_close_feeds_labelled_token(
    source: &str,
    close_start: usize,
) -> bool {
    let marker_end = close_start + "[[/span]]".len();
    if !source
        .get(close_start..marker_end)
        .is_some_and(|close| close.eq_ignore_ascii_case("[[/span]]"))
    {
        return false;
    }
    let rest = &source[marker_end..];
    if !rest.starts_with("[[") {
        return false;
    }
    let bytes = rest.as_bytes();
    let mut i = 2;
    let mut token_close = None;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte == b'\r' || byte == b'\n' {
            break;
        }
        if byte == b']' && bytes.get(i + 1) == Some(&b']') {
            token_close = Some(i);
            break;
        }
        i += 1;
    }
    let Some(token_close) = token_close else {
        return false;
    };
    let token = &rest[2..token_close];
    let Some(separator) = token.find([' ', '\t']) else {
        return false;
    };
    if token[..separator].is_empty()
        || token[separator + 1..].trim_matches([' ', '\t']).is_empty()
    {
        return false;
    }
    !line_has_unmatched_wikidot_owner_opener(source, close_start, "span")
}

fn wikidot_dangling_span_close_bridges_invalid_anchor(
    source: &str,
    close_start: usize,
) -> bool {
    let marker_end = close_start + "[[/span]]".len();
    if !source
        .get(close_start..marker_end)
        .is_some_and(|close| close.eq_ignore_ascii_case("[[/span]]"))
    {
        return false;
    }
    let rest = &source[marker_end..];
    if !rest.starts_with([' ', '\t']) {
        return false;
    }
    let line = rest.split(['\r', '\n']).next().unwrap_or(rest);
    let Some(anchor_pos) = line.find("[[#") else {
        return false;
    };
    let after_hash = &line[anchor_pos + 3..];
    if !after_hash.starts_with([' ', '\t']) {
        return false;
    }
    let body_raw = after_hash.trim_start_matches([' ', '\t']);
    let Some(close_pos) = body_raw.find("]]") else {
        return false;
    };
    let body = &body_raw[..close_pos];
    let valid_anchor = !body.is_empty()
        && body
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.%".contains(c));
    !valid_anchor && !line_has_unmatched_wikidot_owner_opener(source, close_start, "span")
}

fn wikidot_dangling_span_close_take_end_block_link<'r, 't>(
    parser: &mut Parser<'r, 't>,
    close_start: usize,
) -> Result<Option<Elements<'t>>, ParseError>
where
    'r: 't,
{
    if line_has_unmatched_wikidot_owner_opener(
        parser.full_text().inner(),
        close_start,
        "span",
    ) {
        return Ok(None);
    }
    let footnote_count = parser.footnote_count();
    let mut probe = parser.clone();
    let result = try_consume_wikidot_end_block_link(&mut probe);
    let Ok(Some(elements)) = result else {
        parser.truncate_footnotes(footnote_count);
        return result.map(|_| None);
    };
    parser.update(&probe);
    Ok(Some(elements))
}

fn try_consume_structural_close<'r, 't>(
    parser: &mut Parser<'r, 't>,
    deferred_end_block_link: &mut Option<Elements<'t>>,
) -> Result<Option<Elements<'t>>, ParseError>
where
    'r: 't,
{
    if parser.settings().layout.legacy()
        && parser.pending_note_list_closer()
        && parser.current().token == Token::LeftBlockEnd
    {
        let mut close = parser.clone();
        if close
            .get_end_block()
            .is_ok_and(|name| name.eq_ignore_ascii_case("note"))
        {
            parser.update(&close);
            parser.set_pending_note_list_closer(false);
            parser.take_wikidot_cross_list_terminated_body();
            parser.set_suppress_footnote_list_break(true);
            if parser.current().token == Token::LineBreak {
                let _ = parser.step();
            }
            return Ok(Some(Elements::None));
        }
    }

    if parser.settings().layout.legacy()
        && parser.has_yielded_footnote_closer()
        && parser.current().token == Token::LeftBlockEnd
    {
        let mut close = parser.clone();
        if close
            .get_end_block()
            .is_ok_and(|name| name.eq_ignore_ascii_case("footnote"))
        {
            parser.update(&close);
            parser.set_yielded_footnote_closer(false);
            return Ok(Some(Elements::None));
        }
    }

    if parser.settings().layout.legacy()
        && parser.pending_wikidot_collapsible_closer()
        && parser.current().token == Token::LeftBlockEnd
    {
        let unquoted_close = parser.native_blockquote_depth().is_none();
        let close_pos = parser.current().span_start();
        let mut close = parser.clone();
        if close
            .get_end_block()
            .is_ok_and(|name| name.eq_ignore_ascii_case("collapsible"))
        {
            let cross_list_terminated = parser.wikidot_cross_list_terminated_body();
            parser.update(&close);
            parser.set_pending_wikidot_collapsible_closer(false);
            parser.take_wikidot_cross_list_terminated_body();
            if cross_list_terminated && unquoted_close && !parser.discarding_hidden_body()
            {
                let closer_own_line =
                    wikidot_own_line_prefix(parser.full_text().inner(), close_pos);
                if closer_own_line && parser.current().token == Token::LineBreak {
                    let _ = parser.step();
                }
                if !matches!(
                    parser.current().token,
                    Token::ParagraphBreak | Token::InputEnd
                ) {
                    let emit_br = !matches!(
                        parser.current().token,
                        Token::Heading
                            | Token::Equals
                            | Token::LeftBlock
                            | Token::LineBreak
                    ) && wikidot_a2_crossed_direct_after_list(
                        parser.full_text().inner(),
                        close_pos,
                    );
                    parser.record_wikidot_a2_crossed_follower_bare(emit_br);
                    return Ok(Some(Elements::None));
                }
            }
            return Ok(Some(if unquoted_close {
                Element::LineBreak.into()
            } else {
                Elements::None
            }));
        }
    }

    if parser.settings().layout.legacy()
        && parser.pending_wikidot_div_closer()
        && parser.current().token == Token::LeftBlockEnd
    {
        let unquoted_close = parser.native_blockquote_depth().is_none();
        let close_pos = parser.current().span_start();
        let mut close = parser.clone();
        if close
            .get_end_block()
            .is_ok_and(|name| name.eq_ignore_ascii_case("div"))
        {
            let cross_list_terminated = parser.wikidot_cross_list_terminated_body();
            parser.update(&close);
            parser.set_pending_wikidot_div_closer(false);
            parser.take_wikidot_cross_list_terminated_body();
            if cross_list_terminated && unquoted_close && !parser.discarding_hidden_body()
            {
                let closer_own_line =
                    wikidot_own_line_prefix(parser.full_text().inner(), close_pos);
                if closer_own_line && parser.current().token == Token::LineBreak {
                    let _ = parser.step();
                }
                if !matches!(
                    parser.current().token,
                    Token::ParagraphBreak | Token::InputEnd
                ) {
                    let emit_br = !matches!(
                        parser.current().token,
                        Token::Heading
                            | Token::Equals
                            | Token::LeftBlock
                            | Token::LineBreak
                    ) && wikidot_a2_crossed_direct_after_list(
                        parser.full_text().inner(),
                        close_pos,
                    );
                    parser.record_wikidot_a2_crossed_follower_bare(emit_br);
                    return Ok(Some(Elements::None));
                }
            }
            return Ok(Some(if unquoted_close {
                Element::LineBreak.into()
            } else {
                Elements::None
            }));
        }
    }

    if parser.settings().layout.legacy()
        && !parser.discarding_hidden_body()
        && parser.has_wikidot_crossed_close()
        && parser.current().token == Token::LeftBlockEnd
    {
        let mut close = parser.clone();
        let close_pos = parser.current().span_start();
        if let Ok(name) = close.get_end_block() {
            let name = name.strip_suffix('_').unwrap_or(&name);
            let closer_own_line =
                wikidot_own_line_prefix(parser.full_text().inner(), close_pos);
            let cross_list_terminated = parser.wikidot_cross_list_terminated_body();
            if parser.take_wikidot_crossed_close(name) {
                parser.update(&close);
                let terminated = parser.take_wikidot_cross_list_terminated_body();
                // L85: a silently taken crossed close that starts its own line
                // absorbs that line's break (closeout keeps a single break
                // around `[[/div]]`, q-close-in-quote drops it). A closer that
                // ends a content line keeps the break
                // (wikidot_div_closes_at_closer_on_quote_line).
                if closer_own_line && parser.current().token == Token::LineBreak {
                    let _ = parser.step();
                }
                // Item 78 (A2 crossed): a div/collapsible close swallowed
                // after the explicit list it crossed (body terminated by the
                // list's li/ul/ol closer) renders the immediate follower as
                // `<br />` + bare text, not wrapped in a paragraph, unless a
                // blank line separates them. A blank line/paragraph break or
                // end of input keeps the ordinary paragraph behavior.
                let a2_follower = (terminated || cross_list_terminated)
                    && matches!(name, "div" | "collapsible")
                    && !matches!(
                        parser.current().token,
                        Token::ParagraphBreak | Token::InputEnd
                    );
                if a2_follower {
                    let emit_br = !matches!(
                        parser.current().token,
                        Token::Heading
                            | Token::Equals
                            | Token::LeftBlock
                            | Token::LineBreak
                    ) && wikidot_a2_crossed_direct_after_list(
                        parser.full_text().inner(),
                        close_pos,
                    );
                    parser.record_wikidot_a2_crossed_follower_bare(emit_br);
                    return Ok(Some(Elements::None));
                }
                return Ok(Some(Elements::None));
            }
        }
    }

    if !parser.settings().layout.legacy() || parser.current().token != Token::LeftBlockEnd
    {
        return Ok(None);
    }

    let mut close = parser.clone();
    let raw_close = close.get_wikidot_end_block_with_residual();
    let (name, residual_close_bracket, resolved_close) = match raw_close {
        Ok((name, residual_close_bracket)) => {
            (Cow::Borrowed(name), residual_close_bracket, false)
        }
        Err(_) => {
            let mut scan = parser.clone();
            let mut seamed = false;
            loop {
                match scan.current().token {
                    Token::LeftBlock => {
                        seamed = true;
                        break;
                    }
                    Token::RightBlock
                    | Token::RightLink
                    | Token::Whitespace
                    | Token::LineBreak
                    | Token::ParagraphBreak
                    | Token::InputEnd => break,
                    _ => {
                        if scan.step().is_err() {
                            break;
                        }
                    }
                }
            }
            if !seamed {
                return Ok(None);
            }
            let mut resolved = parser.clone();
            let Ok(name) = resolved.get_end_block() else {
                return Ok(None);
            };
            close = resolved;
            (name, false, true)
        }
    };
    let name: &str = &name;
    let normalized = name.strip_suffix('_').unwrap_or(name);
    let scored_close = normalized.len() != name.len();
    let start = parser.current().span_start();
    let end = close.current().span_start();
    let raw_close_source = &parser.full_text().inner()[start..end];
    let close_source_cow: Cow<'t, str> = if resolved_close {
        Cow::Owned(format!("[[/{normalized}]]"))
    } else if residual_close_bracket {
        Cow::Borrowed(
            raw_close_source
                .strip_suffix(']')
                .unwrap_or(raw_close_source),
        )
    } else {
        Cow::Borrowed(raw_close_source)
    };
    if !resolved_close
        && let Some(label) = wikidot_leading_space_close_label(raw_close_source)
    {
        parser.update(&close);
        return Ok(Some(Elements::Multiple(vec![
            text!("["),
            Element::Link {
                ltype: LinkType::Direct,
                link: LinkLocation::Url(cow!("/")),
                label: LinkLabel::Text(cow!(label)),
                target: None,
            },
            text!("]"),
        ])));
    }
    if normalized.eq_ignore_ascii_case("span")
        && parser.wikidot_footnote_span_plan().lends_closer(start)
    {
        parser.update(&close);
        return Ok(Some(Elements::None));
    }
    if !resolved_close
        && !scored_close
        && normalized.eq_ignore_ascii_case("span")
        && !parser.in_wikidot_span_body()
        && !parser.in_wikidot_literal_alias_body()
    {
        if wikidot_dangling_span_close_feeds_labelled_token(
            parser.full_text().inner(),
            start,
        ) || wikidot_dangling_span_close_bridges_invalid_anchor(
            parser.full_text().inner(),
            start,
        ) {
            return Ok(None);
        }
        if let Some(elements) =
            wikidot_dangling_span_close_take_end_block_link(parser, start)?
        {
            *deferred_end_block_link = Some(elements);
            return Ok(None);
        }
    }
    let element = if normalized.eq_ignore_ascii_case("size") {
        if scored_close || !parser.in_wikidot_size_body() {
            return Ok(None);
        }
        Element::Partial(PartialElement::InlineSizeClose(close_source_cow.clone()))
    } else if normalized.eq_ignore_ascii_case("span") {
        if scored_close {
            return Ok(None);
        }
        Element::Partial(PartialElement::InlineSpanClose(close_source_cow.clone()))
    } else if normalized.eq_ignore_ascii_case("a") {
        if !scored_close
            && !parser.in_wikidot_anchor_body()
            && !parser.in_wikidot_literal_alias_body()
        {
            return Ok(None);
        }
        if scored_close {
            Element::Text(close_source_cow.clone())
        } else {
            Element::Partial(PartialElement::InlineAnchorClose(close_source_cow.clone()))
        }
    } else if !parser.discarding_hidden_body()
        && parser.rule().name() == "block-table-row"
        && (normalized.eq_ignore_ascii_case("cell")
            || normalized.eq_ignore_ascii_case("hcell"))
    {
        Element::Text(close_source_cow.clone())
    } else if let Some(kind) = wikidot_flat_close_kind_at_byte(parser, start) {
        if let WikidotBlockCloseKind::Align { head, .. } = &kind
            && parser.wikidot_in_scored_div_direct_body()
            && wikidot_flat_align_head_in_quote_row(parser.full_text().inner(), *head)
        {
            parser.update(&close);
            let literal = if residual_close_bracket {
                Cow::Borrowed(raw_close_source)
            } else {
                close_source_cow
            };
            return Ok(Some(Element::Text(literal).into()));
        }
        Element::Partial(PartialElement::WikidotBlockClose(kind))
    } else {
        return Ok(None);
    };

    let closes_scored_span = !scored_close
        && normalized.eq_ignore_ascii_case("span")
        && parser.wikidot_span_alias_close_is_scored(start);
    parser.update(&close);
    // BRIEF-RM83 shapes 2/3: a flat block close that a crossed-list
    // canonicalization paired with the inner list's closer carries the
    // crossed-tail sentinel right after it; the preprocessor keeps that
    // sentinel only where live keeps the crossed frame's post-close break
    // (probes muse-probe-rm83-u2g, muse-probe-rm83r2-u2r-div-follower).
    let crossed_tail = if matches!(
        &element,
        Element::Partial(PartialElement::WikidotBlockClose(_))
    ) {
        parser.take_wikidot_crossed_close_sentinel()?
    } else {
        None
    };
    if !scored_close
        && normalized.eq_ignore_ascii_case("collapsible")
        && !parser.in_wikidot_collapsible()
        && (wikidot_own_line_prefix(parser.full_text().inner(), start)
            || wikidot_quoted_own_line_prefix(parser.full_text().inner(), start))
        && parser
            .wikidot_block_pair_at_closer_byte(start)
            .is_some_and(|pair| {
                pair.kind == WikidotBlockKind::Collapsible
                    && parser
                        .wikidot_outer_div_still_open_at_collapsible_close(
                            pair.head_byte,
                            pair.closer_byte,
                        )
                        .1
            })
    {
        if parser.current().token == Token::LineBreak {
            let _ = parser.step();
        }
        return Ok(Some(Elements::None));
    }
    if !scored_close && normalized.eq_ignore_ascii_case("span") {
        parser.leave_wikidot_span_body(closes_scored_span);
    }
    if !scored_close && normalized.eq_ignore_ascii_case("size") {
        parser.leave_wikidot_size_body();
    }
    if !scored_close && normalized.eq_ignore_ascii_case("a") {
        parser.leave_wikidot_anchor_body();
    }
    if matches!(
        &element,
        Element::Partial(PartialElement::WikidotBlockClose(_))
    ) && crossed_tail.is_none()
        && !parser.wikidot_li_cross_tail_has_content()
        && parser.current().token == Token::LineBreak
    {
        let mut probe = parser.clone();
        if probe.step().is_ok()
            && probe.current().token == Token::LeftBlockEnd
            && parser.wikidot_li_cross_tail_list_at(probe.current().span_start())
            && probe.get_end_block().is_ok()
        {
            if probe.current().token == Token::LineBreak {
                let _ = probe.step();
            }
            if probe.current().token == Token::InputEnd {
                let _ = parser.step();
            }
        }
    }
    let fused_residual = resolved_close && parser.fused_name_residual() == Some(end) && {
        parser.clear_fused_name_residual();
        true
    };
    let align_crossed_li_tail = matches!(
        &element,
        Element::Partial(PartialElement::WikidotBlockClose(
            WikidotBlockCloseKind::Align {
                crossed_li_tail: true,
                ..
            }
        ))
    );
    let mut output = vec![element];
    if residual_close_bracket || fused_residual {
        output.push(text!("]"));
    } else if !scored_close
        && normalized.eq_ignore_ascii_case("span")
        && !closes_scored_span
        && let Some(blank) = wikidot_plain_span_close_scored_span_sep(parser)
    {
        output.push(if blank {
            Element::Text(Cow::Borrowed("\n\n"))
        } else {
            Element::LineBreak
        });
    }
    if crossed_tail.is_none()
        && align_crossed_li_tail
        && parser.current().token == Token::LineBreak
    {
        let mut probe = parser.clone();
        if probe.step().is_ok()
            && probe.current().token == Token::LeftBlockEnd
            && parser
                .wikidot_li_close_record(probe.current().span_start())
                .is_some_and(|close| close.paired.is_none())
        {
            let _ = parser.step();
            output.push(Element::LineBreak);
        }
    }
    output.extend(wikidot_crossed_tail_elements(parser, crossed_tail)?);
    if crossed_tail == Some(crate::preproc::WikidotCrossedCloseSentinel::OlOpen) {
        parser.record_wikidot_crossed_ol_anchor_bare();
    }
    Ok(Some(if output.len() == 1 {
        output.pop().expect("one element").into()
    } else {
        Elements::Multiple(output)
    }))
}

fn wikidot_crossed_tail_elements<'t>(
    parser: &mut Parser<'_, 't>,
    crossed_tail: Option<crate::preproc::WikidotCrossedCloseSentinel<'t>>,
) -> Result<Option<Element<'t>>, ParseError> {
    let element = match crossed_tail {
        Some(crate::preproc::WikidotCrossedCloseSentinel::Break) => {
            Some(Element::LineBreak)
        }
        Some(crate::preproc::WikidotCrossedCloseSentinel::OlTail) => Some(
            crate::parsing::rule::impls::block::blocks::wikidot_crossed_ol_tail_element(),
        ),
        Some(crate::preproc::WikidotCrossedCloseSentinel::OlOpen) => {
            // EOF leaves live's anchor item holding the crossed tail's own
            // break; a blank line after the swallowed ol closer becomes the
            // open item's break too (BRIEF-RMRES u2r-ol o3/o4).
            let mut with_break = parser.current().token == Token::InputEnd;
            if parser.current().token == Token::ParagraphBreak {
                parser.step()?;
                with_break = true;
            }
            Some(
                crate::parsing::rule::impls::block::blocks::wikidot_crossed_ol_open_element(
                    with_break,
                ),
            )
        }
        Some(crate::preproc::WikidotCrossedCloseSentinel::BareCell(name)) => {
            Some(Element::Text(Cow::Owned(format!("[[/{name}]]"))))
        }
        Some(crate::preproc::WikidotCrossedCloseSentinel::Bare) | None => None,
    };
    Ok(element)
}

fn wikidot_adjacent_link_div_head_after(source: &str, from: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut offset = from;
    while matches!(bytes.get(offset), Some(b' ' | b'\t')) {
        offset += 1;
    }
    if offset == from {
        return None;
    }
    let rest = bytes.get(offset..)?;
    if rest.len() < 5
        || !rest.starts_with(b"[[")
        || !rest[2..5].eq_ignore_ascii_case(b"div")
    {
        return None;
    }
    let mut scan = offset + 2;
    while scan < bytes.len() {
        if bytes[scan] == b'\n' {
            return None;
        }
        if bytes[scan..].starts_with(b"[[/") {
            return None;
        }
        if bytes[scan..].starts_with(b"]]") {
            return Some(offset);
        }
        scan += 1;
    }
    None
}

fn wikidot_absorb_adjacent_div_head(url_extra: &mut String, run: &str) {
    let bytes = run.as_bytes();
    if bytes.len() >= 5
        && bytes.starts_with(b"[[")
        && bytes[2..5].eq_ignore_ascii_case(b"div")
    {
        url_extra.push_str("[[div");
        url_extra.push_str(&run[5..]);
    } else {
        url_extra.push_str(run);
    }
}

fn try_consume_wikidot_adjacent_unmatched_closes_as_link<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<Option<Elements<'t>>, ParseError>
where
    'r: 't,
{
    if !parser.settings().layout.legacy() || parser.current().token != Token::LeftBlockEnd
    {
        return Ok(None);
    }
    if let Some((end, _)) = wikidot_divprefilter_bare_join(
        parser.full_text().inner(),
        parser.current().span_start(),
    ) && matches!(
        parser.full_text().inner().as_bytes().get(end),
        Some(b' ' | b'\t')
    ) {
        return Ok(None);
    }
    if let Some(elements) = try_consume_wikidot_divprefilter_join(parser)? {
        return Ok(Some(elements));
    }

    if legacy_anchor_body_closer_is_owned(parser) {
        return Ok(None);
    }

    if parser.in_wikidot_span_body() {
        return Ok(None);
    }

    if parser.at_body_end_boundary() {
        return Ok(None);
    }

    let source = parser.full_text().inner();
    if parser
        .look_ahead(0)
        .is_some_and(|token| token.token == Token::Whitespace)
    {
        let Some(label_start) = parser.look_ahead(1).map(|token| token.span_start())
        else {
            return Ok(None);
        };
        let mut offset = 1usize;
        let right_block_start = loop {
            let Some(token) = parser.look_ahead(offset) else {
                return Ok(None);
            };
            match token.token {
                Token::RightBlock => break token.span_start(),
                Token::LeftBlock | Token::LeftBlockEnd => return Ok(None),
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                    return Ok(None);
                }
                _ => offset += 1,
            }
        };
        let raw_label = &source[label_start..right_block_start];
        let had_trailing_ws = raw_label
            .as_bytes()
            .last()
            .is_some_and(|byte| matches!(byte, b' ' | b'\t'));
        let label = crate::parsing::trim_wikidot_ascii(raw_label);
        if label.is_empty() {
            return Ok(None);
        }
        let label: Cow<'_, str> = if label.contains("  ") || label.contains('\t') {
            let mut collapsed = String::with_capacity(label.len());
            let mut prev_space = false;
            for ch in label.chars() {
                if matches!(ch, ' ' | '\t') {
                    if !prev_space {
                        collapsed.push(' ');
                        prev_space = true;
                    }
                } else {
                    collapsed.push(ch);
                    prev_space = false;
                }
            }
            Cow::Owned(collapsed)
        } else {
            Cow::Borrowed(label)
        };
        parser.step_n(offset + 2)?;
        let mut elements = vec![
            text!("["),
            Element::Link {
                ltype: LinkType::Direct,
                link: LinkLocation::Url(cow!("/")),
                label: LinkLabel::TextPreservingNul(label),
                target: None,
            },
        ];
        if had_trailing_ws {
            elements.push(text!(" "));
        }
        elements.push(text!("]"));
        return Ok(Some(Elements::Multiple(elements)));
    }

    let first_start = parser.current().span_start();
    let mut scan = parser.clone();
    if scan.get_end_block().is_err() || scan.current().token != Token::Whitespace {
        return Ok(None);
    }
    let first_end = scan.current().span_start();
    let mut url_extra = String::new();
    let mut label_from = first_end;
    while let Some(head_start) = wikidot_adjacent_link_div_head_after(source, label_from)
    {
        if parser
            .wikidot_block_pair_at_head_byte(head_start)
            .is_some_and(|pair| pair.kind == WikidotBlockKind::Div)
        {
            return Ok(None);
        }
        let bytes = source.as_bytes();
        let mut run_end = head_start;
        while run_end < bytes.len()
            && !matches!(bytes[run_end], b' ' | b'\t' | b'\n' | b'\r')
        {
            run_end += 1;
        }
        wikidot_absorb_adjacent_div_head(&mut url_extra, &source[head_start..run_end]);
        label_from = run_end;
    }
    while scan.current().span_start() < label_from {
        scan.step()?;
    }
    if scan.current().token == Token::InputEnd {
        return Ok(None);
    }
    if !url_extra.is_empty() {
        loop {
            match scan.current().token {
                Token::RightBracket | Token::RightBlock | Token::RightLink => break,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                    return Ok(None);
                }
                _ => {
                    scan.step()?;
                }
            }
        }
        let label_end = scan.current().span_start();
        let label = crate::parsing::trim_wikidot_ascii(&source[label_from..label_end]);
        if label.is_empty() && label_end - label_from < 2 {
            return Ok(None);
        }
        scan.step()?;
        let url = format!("{}{}", &source[first_start + 2..first_end], url_extra);
        parser.update(&scan);
        return Ok(Some(wikidot_adjacent_close_link(
            Cow::Owned(url),
            cow!(label),
            label.is_empty()
                || wikidot_wide_separator_between(source, first_end, label_from),
        )));
    }
    scan.step()?;
    let mut first_label_end = None;
    let mut resume_after_label = None;
    while !matches!(
        scan.current().token,
        Token::LeftBlock
            | Token::LeftBlockEnd
            | Token::LeftBlockAnchor
            | Token::LeftLink
            | Token::LineBreak
            | Token::ParagraphBreak
            | Token::InputEnd
    ) {
        if first_label_end.is_none()
            && matches!(
                scan.current().token,
                Token::RightBracket | Token::RightBlock | Token::RightLink
            )
        {
            first_label_end = Some(scan.current().span_start());
            let mut resume = scan.clone();
            resume.step()?;
            resume_after_label = Some(resume);
        }
        scan.step()?;
    }
    // Live r10: a `[[[` link between the closes forms on its own and the
    // div stays literal — the bridge must not span across it.
    if !matches!(
        scan.current().token,
        Token::LeftBlock | Token::LeftBlockEnd | Token::LeftBlockAnchor
    ) {
        return Ok(None);
    }
    if parser.in_wikidot_size_body() && scan.current().token == Token::LeftBlockEnd {
        let mut probe = scan.clone();
        if let Ok(name) = probe.get_end_block()
            && name.eq_ignore_ascii_case("size")
        {
            return Ok(None);
        }
    }
    if scan.at_body_end_boundary() {
        return Ok(None);
    }
    let second_start = scan.current().span_start();
    let second_is_close = scan.current().token == Token::LeftBlockEnd;
    let second_is_anchor = scan.current().token == Token::LeftBlockAnchor;
    let mut second_opener_name = None;
    let second_valid = if second_is_close {
        scan.get_end_block().is_ok()
    } else if second_is_anchor {
        // REFCORR281 (#792): invalid-name `[[# a b]]` stays literal at Anchor pass 32,
        // so an earlier unmatched close `[[/span]]` bridges across it into a described URL.
        scan.step()?;
        if scan.current().token != Token::Whitespace {
            false
        } else {
            let body_start = scan.current().span_end();
            scan.step()?;
            while !matches!(
                scan.current().token,
                Token::RightBlock
                    | Token::LineBreak
                    | Token::ParagraphBreak
                    | Token::InputEnd
                    | Token::RuntimeText
            ) {
                scan.step()?;
            }
            if scan.current().token == Token::RightBlock {
                let body = &source[body_start..scan.current().span_start()];
                let valid_anchor = !body.is_empty()
                    && body
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "-_.%".contains(c));
                if valid_anchor {
                    false
                } else {
                    scan.step()?;
                    true
                }
            } else {
                false
            }
        }
    } else {
        match scan.get_block_name(false) {
            Ok(crate::parsing::rule::impls::block::BlockHeadName {
                name,
                had_segment: segment,
                ..
            }) => {
                second_opener_name = Some((name, segment));
                true
            }
            Err(_) => false,
        }
    };
    if let Some((name, segment)) = second_opener_name {
        let view = name.strip_suffix('_').unwrap_or(&name);
        let lower = view.to_ascii_lowercase();
        if (matches!(lower.as_str(), "footnote" | "span" | "size" | "a")
            && scan.head_word_view_is_actionable(
                matches!(name, Cow::Borrowed(_)),
                segment,
                view,
            ))
            || (matches!(lower.as_str(), "ul" | "ol" | "collapsible")
                && wikidot_has_tag_closer_after(
                    source,
                    scan.current().span_start(),
                    view,
                ))
        {
            return Ok(None);
        }
    }
    if !second_valid
        || second_is_close
            && !matches!(
                scan.current().token,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
            )
    {
        return Ok(None);
    }
    let second_end = scan.current().span_start();
    let first = &source[first_start..first_end];
    let second = &source[second_start..second_end];
    if !first.starts_with("[[/")
        || !first.ends_with("]]")
        || !(second.starts_with("[[/") || second.starts_with("[["))
        || !second.ends_with("]]")
    {
        return Ok(None);
    }

    let url = join_close_link_url(first, &url_extra);
    let label_end = first_label_end.unwrap_or(second_end - 2);
    let label = source[label_from..label_end].trim();
    if label_end != second_end - 2
        && let Some(resume) = resume_after_label
    {
        parser.update(&resume);
    } else {
        parser.update(&scan);
    }
    Ok(Some(wikidot_adjacent_close_link(
        url,
        cow!(label),
        wikidot_wide_separator_between(source, first_end, second_start),
    )))
}

fn wikidot_wide_separator_between(source: &str, start: usize, end: usize) -> bool {
    source
        .get(start..end)
        .is_some_and(|separator| separator.starts_with("  "))
}

fn wikidot_adjacent_close_link<'t>(
    url: Cow<'t, str>,
    label: Cow<'t, str>,
    wide_separator: bool,
) -> Elements<'t> {
    let mut elements = vec![
        text!("["),
        Element::Link {
            ltype: LinkType::Direct,
            link: LinkLocation::Url(url),
            label: LinkLabel::Text(label),
            target: None,
        },
        text!("]"),
    ];
    if wide_separator {
        elements.insert(1, text!(" "));
    }
    Elements::Multiple(elements)
}

fn wikidot_leading_space_close_label(source: &str) -> Option<&str> {
    let inner = source.strip_prefix("[[/")?.strip_suffix("]]")?;
    let label = inner.strip_prefix([' ', '\t'])?;
    let label = label.trim_start_matches([' ', '\t']);
    if label.is_empty()
        || label.chars().any(char::is_whitespace)
        || !matches!(
            label.to_ascii_lowercase().as_str(),
            "div" | "span" | "bibliography"
        )
    {
        return None;
    }
    Some(label)
}

fn can_consume_as_text_token<'r, 't>(parser: &Parser<'r, 't>) -> bool {
    match parser.current().token {
        Token::Identifier => {
            !(parser.settings().layout.legacy()
                && (starts_wikidot_only_scheme_url(
                    parser.full_text().inner(),
                    parser.current().span_start(),
                ) || glued_scheme_url_start(
                    parser.full_text().inner(),
                    parser.current().span_start(),
                    parser.current().span_end(),
                )
                .is_some()))
        }

        Token::RightBracket
        | Token::RightParentheses
        | Token::Pipe
        | Token::DoubleQuote
        | Token::EscapedDoubleQuote
        | Token::EscapedBackslash => true,

        Token::Other => {
            if parser.token_slice(parser.current()) == "/"
                && parser.look_ahead(0).is_some_and(|token| {
                    matches!(token.token, Token::LeftBlock | Token::LeftComment)
                })
            {
                return false;
            }
            parser.settings().layout.legacy() || parser.token_slice(parser.current()) != "&"
        }

        Token::Whitespace => {
            !parser.start_of_line()
                && !matches!(
                    parser.next_two_tokens(),
                    (Token::Whitespace, Some(Token::Underscore))
                )
        }

        Token::Underscore => {
            if parser.settings().layout.legacy() {
                !wikidot_underscore_after_consumed_block_space(parser)
                    && !wikidot_underscore_after_stripped_lead(parser)
            } else {
                !(parser.start_of_line()
                    && matches!(
                        parser.look_ahead(0).map(|token| token.token),
                        Some(Token::LineBreak | Token::ParagraphBreak)
                    ))
            }
        }

        Token::Underline => {
            let next = parser.look_ahead(0).map(|token| token.token);
            next == Some(Token::LeftBlockEnd)
                || (next == Some(Token::Whitespace)
                    && !(parser.settings().layout.legacy()
                        && parser.remaining().split_first().is_some_and(
                            |(first, rest)| {
                                crate::parsing::rule::impls::inline_delimiter::is_wikidot_underscore_break(
                                    first, rest,
                                )
                            },
                        )))
        }

        Token::Bold | Token::Italics | Token::Superscript | Token::Subscript => {
            parser.look_ahead(0).map(|token| token.token) == Some(Token::Whitespace)
                && !(parser.settings().layout.legacy()
                    && parser.remaining().split_first().is_some_and(|(first, rest)| {
                        crate::parsing::rule::impls::inline_delimiter::is_wikidot_underscore_break(
                            first, rest,
                        )
                    }))
        }

        Token::ClearFloatBoth | Token::ClearFloatLeft | Token::ClearFloatRight => {
            !parser.start_of_line()
        }

        Token::LeftMonospace => parser.rule().name() == "monospace",

        Token::RightRaw => true,

        Token::RightBlock => parser.start_of_line(),

        Token::BulletItem => {
            if parser.look_ahead(0).is_some_and(|token| {
                matches!(token.token, Token::LeftBlock | Token::LeftComment)
            }) {
                return false;
            }
            !parser.start_of_line()
        }

        Token::NumberedItem | Token::Equals | Token::Colon => !parser.start_of_line(),

        Token::TripleDash => false,

        _ => false,
    }
}

fn try_consume_text_token<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<Option<Elements<'t>>, ParseError>
where
    'r: 't,
{
    if parser.current().token == Token::Other
        && parser.token_slice(parser.current()) == "`"
        && backtick_starts_rawold(parser)
    {
        let output = RULE_RAWOLD.try_consume(parser)?;
        return Ok(Some(output.item));
    }
    if let Some(elements) = try_consume_wikidot_inline_marker(parser)? {
        return Ok(Some(elements));
    }
    if parser.settings().layout.legacy()
        && parser.token_slice(parser.current()) == "\u{fffd}"
        && parser
            .look_ahead(0)
            .is_some_and(|token| token.token == Token::LineBreak && token.slice == "\\")
    {
        parser.step()?;
        return Ok(Some(Elements::None));
    }
    if parser.current().token == Token::DiscardedControl {
        let is_vtff = matches!(
            parser.token_slice(parser.current()),
            "\u{000b}" | "\u{000c}"
        );
        parser.step()?;
        if is_vtff || !parser.settings().layout.legacy() {
            return Ok(Some(Elements::None));
        }
        return Ok(
            Some(
                Element::Delayed(
                    crate::delayed::DelayedElement::discarded_control_boundary(),
                )
                .into(),
            ),
        );
    }
    if parser.settings().layout.legacy() && parser.current().token == Token::Underline {
        #[cfg(test)]
        parser.increment_underline_fast_path_visits();

        if parser
            .look_ahead(0)
            .is_some_and(|token| token.token == Token::Underline)
        {
            parser.step()?;
            parser.step()?;
            if parser.current().token == Token::LineBreak {
                parser.mark_wikidot_vanished_pair_line();
            }
            return Ok(Some(Elements::None));
        }
    }
    if !can_consume_as_text_token(parser) {
        return Ok(None);
    }

    let token = parser.current().token;
    let slice = parser.token_slice(parser.current());
    let multi_space_typography_boundary =
        wikidot_multispace_needs_typography_boundary(parser);
    let trailing_whitespace = token == Token::Whitespace
        && matches!(
            parser.look_ahead(0).map(|next| next.token),
            Some(Token::LineBreak | Token::ParagraphBreak | Token::InputEnd)
        );
    // Live Wikidot counts a trailing space after a scored span/anchor close
    // as content: the run keeps its paragraph wrapper. Keep the space for the
    // root lowering to see and then drop from the output. The same holds when
    // a scored opener follows the break: only the newline run is eaten, the
    // space before that newline stays.
    let keep_trailing_space = trailing_whitespace
        && (super::paragraph::wikidot_scored_alias_open_after_break(parser)
            || (!parser.in_wikidot_single_line_content()
                && wikidot_trailing_space_after_scored_alias_close(parser)));
    let dash_opener_break = trailing_whitespace && parser.settings().layout.legacy() && {
        let source = parser.full_text().inner();
        let start = parser.current().span_start().min(source.len());
        source[..start]
            .trim_end_matches([' ', '\t', '\r', '\n'])
            .ends_with("--")
    };
    parser.step()?;
    if dash_opener_break {
        Ok(Some(
            text!(crate::parsing::inline_format::FORCED_BREAK_SPACE).into(),
        ))
    } else if trailing_whitespace && !keep_trailing_space {
        Ok(Some(Elements::None))
    } else if token == Token::Whitespace {
        if multi_space_typography_boundary {
            Ok(Some(Elements::Multiple(vec![
                Element::Delayed(crate::delayed::DelayedElement::typography_boundary()),
                text!(" "),
            ])))
        } else {
            Ok(Some(text!(" ").into()))
        }
    } else {
        Ok(Some(text!(slice).into()))
    }
}

pub(crate) fn wikidot_multispace_needs_typography_boundary(
    parser: &Parser<'_, '_>,
) -> bool {
    let current = parser.current();
    if current.token != Token::Whitespace
        || !parser.settings().layout.legacy()
        || current.len() <= 1
        || current.span_start() == 0
    {
        return false;
    }
    let bytes = parser.full_text().inner().as_bytes();
    let previous = bytes[current.span_start() - 1];
    previous.is_ascii_digit()
        || (previous == b'.'
            && bytes.get(current.span_end()) == Some(&b'.')
            && (spaced_dot_tail(bytes, current.span_end())
                || spaced_dot_head(bytes, current.span_start() - 1)))
}

fn spaced_dot_tail(bytes: &[u8], dot: usize) -> bool {
    if bytes.get(dot) != Some(&b'.') {
        return false;
    }
    let mut index = dot + 1;
    if !bytes
        .get(index)
        .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
    {
        return false;
    }
    while bytes
        .get(index)
        .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
    {
        index += 1;
    }
    bytes.get(index) == Some(&b'.')
}

fn spaced_dot_head(bytes: &[u8], dot: usize) -> bool {
    let Some(mut index) = dot.checked_sub(1) else {
        return false;
    };
    if !matches!(bytes.get(index), Some(b' ' | b'\t')) {
        return false;
    }
    while index > 0 && matches!(bytes.get(index - 1), Some(b' ' | b'\t')) {
        index -= 1;
    }
    index > 0 && bytes.get(index - 1) == Some(&b'.')
}

fn wikidot_trailing_space_after_scored_alias_close(parser: &Parser<'_, '_>) -> bool {
    if !parser.settings().layout.legacy() {
        return false;
    }
    let source = parser.full_text().inner();
    let start = parser.current().span_start().min(source.len());
    let prefix = source[..start].trim_end_matches([' ', '\t']);
    let Some(inner) = prefix.strip_suffix("]]") else {
        return false;
    };
    let Some(open) = inner.rfind("[[/") else {
        return false;
    };
    let name = inner[open + 3..].trim_matches([' ', '\t']);
    name.eq_ignore_ascii_case("span") || name.eq_ignore_ascii_case("a")
}

/// G3: if the line after the current break opens with a comment glued to
/// its head, the offset (into the remaining tokens) of the first token
/// after the comment run, skipping whitespace between and after comments.
/// The reference deletes such comments before line classification, so the
/// follower line classifies by what follows them. Returns `None` when no
/// comment is glued to the break (a space-led line keeps its padded
/// classification) or when a comment has no terminator (the comment then
/// stays opaque and classifies as itself).
fn glued_comment_follower_offset(parser: &Parser<'_, '_>) -> Option<usize> {
    if !parser.settings().layout.legacy() {
        return None;
    }
    if parser.look_ahead(0).map(|token| token.token) != Some(Token::LeftComment) {
        return None;
    }
    let remaining = parser.remaining();
    let mut index = 0;
    loop {
        match remaining.get(index).map(|token| token.token) {
            Some(Token::LeftComment) => {
                let window = crate::parsing::collect::TokenWindow::from_slice(
                    &remaining[index..],
                )?;
                index += crate::parsing::collect::comment_bridge_end(window)?;
            }
            Some(Token::Whitespace) => index += 1,
            _ => return Some(index),
        }
    }
}

fn try_consume_line_break<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<Option<ParseSuccess<'r, 't, Elements<'t>>>, ParseError>
where
    'r: 't,
{
    if parser.current().token != Token::LineBreak {
        return Ok(None);
    }
    if parser.settings().layout.legacy()
        && parser.token_slice(parser.current()) != "\\"
        && parser
            .look_ahead(0)
            .is_some_and(|token| token.token == Token::InputEnd)
    {
        parser.step()?;
        return Ok(Some(ParseSuccess::new(Elements::None, Vec::new(), true)));
    }
    if parser.settings().layout.legacy()
        && parser.token_slice(parser.current()) != "\\"
        && let Some(next_token) = parser.look_ahead(0)
        && next_token.token == Token::LeftBlockEnd
        && parser.has_pending_iftags_end_swallow(next_token.span_start())
    {
        let mut probe = parser.clone();
        if probe.step().is_ok()
            && step_over_wikidot_designated_end(&mut probe).is_some()
            && probe.current().token == Token::InputEnd
        {
            parser.step()?;
            return Ok(Some(ParseSuccess::new(Elements::None, Vec::new(), true)));
        }
    }

    // g10: the swallowed last tail `[[/ul]]`/`[[/ol]]` eats the break before
    // it when its preceding source line is literal text, so the follower
    // joins that text line (g10b `z[[/div]]`, g10x1 `w[[/div]]`).
    // g10res: the vanished tail `[[/li]]` ending a 3+ own-line run eats the
    // break before it too (q-three-li, four-li probes).
    if parser.settings().layout.legacy()
        && (parser.wikidot_li_cross_tail_join_break_at(parser.current().span_end())
            || parser
                .wikidot_li_cross_tail_li_pre_join_break_at(parser.current().span_end()))
    {
        parser.step()?;
        return Ok(Some(ParseSuccess::new(Elements::None, Vec::new(), true)));
    }

    if parser.quote_body_cursor().is_some() {
        let mut next = parser.clone();
        next.step()?;
        next.get_optional_space()?;
        if next.prepare_quote_body_line()? == QuoteBodyLineStatus::Prepared {
            return Ok(None);
        }
    }

    let next = parser.next_three_tokens();
    // G3: the reference deletes a comment before line classification, so
    // a comment glued to the follower line classifies by the first token
    // after the comment run rather than by the comment itself.
    let comment_follower = glued_comment_follower_offset(parser);
    let head_offset = comment_follower.unwrap_or(0);
    let follower = parser.look_ahead(head_offset).map(|token| token.token);
    let follower_next = parser.look_ahead(head_offset + 1).map(|token| token.token);
    let starts_definition =
        follower == Some(Token::Colon) && follower_next == Some(Token::Whitespace);
    let starts_block = matches!(follower, Some(Token::LeftBlock | Token::LeftBlockStar));
    if starts_definition
        || (starts_block && !upcoming_block_ends_with_single_bracket(parser))
    {
        if parser.settings().layout.legacy()
            && parser.token_slice(parser.current()) != "\\"
            && follower == Some(Token::LeftBlock)
        {
            if wikidot_upcoming_scored_explicit_list(parser) {
                parser.step()?;
                return Ok(Some(ParseSuccess::new(Elements::None, Vec::new(), true)));
            }
            if wikidot_divprefilter_vanished_scored_div_break(parser) {
                parser.step()?;
                return Ok(Some(ParseSuccess::new(Elements::None, Vec::new(), false)));
            }
        }
        let keep_for_explicit_list = parser.settings().layout.legacy()
            && follower == Some(Token::LeftBlock)
            && wikidot_upcoming_explicit_list(parser);
        if !keep_for_explicit_list {
            return Ok(None);
        }
    }
    // L8.5: a break before an own-line render-interior closer vanishes so
    // the interior tail keeps its paragraph shape (live shows no break).
    if parser.settings().layout.legacy() {
        let closer_ahead = match next.1 {
            Some(Token::LeftBlockEnd) => {
                parser.look_ahead(0).map(|token| token.span_start())
            }
            Some(Token::Whitespace) => parser
                .look_ahead(1)
                .filter(|token| token.token == Token::LeftBlockEnd)
                .map(|token| token.span_start()),
            _ => None,
        };
        if let Some(closer_byte) = closer_ahead
            && wikidot_render_interior_close_kind_at(parser, closer_byte).is_some()
            && !render_interior_close_line_is_quoted(
                parser.full_text().inner(),
                closer_byte,
            )
        {
            parser.step()?;
            return Ok(Some(ParseSuccess::new(Elements::None, Vec::new(), true)));
        }
    }

    let next_offset = if matches!(
        parser.look_ahead(0).map(|token| token.token),
        Some(Token::Whitespace)
    ) {
        1
    } else {
        0
    };
    let follower_offset = comment_follower.unwrap_or(next_offset);
    let leading_space_keeps_break = parser.settings().layout.legacy() && next_offset == 1;
    let looks_skippable = parser.look_ahead(follower_offset).is_some_and(|token| {
        let following = parser
            .look_ahead(follower_offset + 1)
            .map(|next| next.token);
        let valid_shape = match token.token {
            Token::Heading => {
                !leading_space_keeps_break && following == Some(Token::Whitespace)
            }
            Token::BulletItem | Token::NumberedItem => {
                following == Some(Token::Whitespace)
            }
            Token::TableColumn
            | Token::TableColumnRight
            | Token::TableColumnCenter
            | Token::TableColumnTitle => !leading_space_keeps_break,
            Token::Equals => {
                !leading_space_keeps_break
                    && ((following == Some(Token::Whitespace)
                        && !(parser.settings().layout.legacy()
                            && matches!(
                                parser
                                    .look_ahead(follower_offset + 2)
                                    .map(|token| token.token),
                                None | Some(Token::InputEnd)
                            )))
                        || {
                            let equals_after = parser
                                .remaining()
                                .iter()
                                .skip(follower_offset + 1)
                                .take_while(|next| next.token == Token::Equals)
                                .count();
                            equals_after >= 3 && {
                                let mut index = follower_offset + 1 + equals_after;
                                if !parser.settings().layout.legacy()
                                    && parser.look_ahead(index).is_some_and(|token| {
                                        token.token == Token::Whitespace
                                    })
                                {
                                    index += 1;
                                }
                                matches!(
                                    parser.look_ahead(index).map(|token| token.token),
                                    Some(
                                        Token::LineBreak
                                            | Token::ParagraphBreak
                                            | Token::InputEnd
                                    )
                                )
                            }
                        })
            }
            Token::TripleDash => {
                !leading_space_keeps_break
                    && matches!(
                        following,
                        Some(Token::LineBreak | Token::ParagraphBreak | Token::InputEnd)
                    )
            }
            Token::ClearFloatLeft | Token::ClearFloatRight | Token::ClearFloatBoth => {
                !leading_space_keeps_break
                    && (!parser.settings().layout.legacy()
                        || matches!(
                            parser
                                .look_ahead(follower_offset + 1)
                                .map(|next| next.token),
                            Some(
                                Token::LineBreak
                                    | Token::ParagraphBreak
                                    | Token::InputEnd
                            )
                        ))
            }
            _ => true,
        };
        starts_own_line_rule(token.token)
            && valid_shape
            && !(next_offset == 1
                && matches!(
                    token.token,
                    Token::Quote | Token::BulletItem | Token::NumberedItem
                ))
            // L85 scope-5: live keeps the break before a table in item
            // bodies (li-table-contained).
            && !(parser.settings().layout.legacy()
                && parser.wikidot_li_inside_item_body()
                && matches!(
                    token.token,
                    Token::TableColumn
                        | Token::TableColumnRight
                        | Token::TableColumnCenter
                        | Token::TableColumnTitle
                ))
    });
    // A marker line owns its break only when the list really forms: a list
    // live rejects stays literal, and live keeps the break in front of it.
    let skip = if parser.in_wikidot_bibliography_body() {
        false
    } else if looks_skippable
        && matches!(
            parser.look_ahead(follower_offset).map(|token| token.token),
            Some(Token::BulletItem | Token::NumberedItem)
        )
    {
        if let Some(result) =
            crate::parsing::rule::impls::try_fuse_own_line_consume(parser)
        {
            return result.map(Some);
        }
        crate::parsing::rule::impls::line_break_skipped_for_own_line_block(parser)
    } else {
        looks_skippable
    };

    // d4-46 (a): inside a list item with an open [[span]]/[[size]] body, live
    // keeps the skipped newline as two breaks before a heading, quote,
    // equals or horizontal-rule line (blank lines already keep two via the
    // li blank handling; lists/tables keep one via their exclusions above).
    // Directly in the item only (top boundary is `[[li]]`): a footnote body
    // nested in an item does not double.
    let double_break_in_li_span = skip
        && parser.settings().layout.legacy()
        && !parser.discarding_hidden_body()
        && parser.wikidot_top_boundary_is_li()
        && (parser.in_wikidot_span_body() || parser.in_wikidot_size_body())
        && matches!(
            parser.look_ahead(follower_offset).map(|token| token.token),
            Some(Token::Heading | Token::Quote | Token::Equals | Token::TripleDash)
        );

    // d4-46 (b): a break immediately before a breached outer closer follows
    // the heading rule in a direct item — dropped without an open span/size,
    // doubled with one (b1/b2/b7 saved-page probes). Only crossed pairs
    // count; self-contained closes are consumed by their inner bodies.
    let breached_closer_ahead = {
        let closer_byte = match parser.look_ahead(0).map(|t| t.token) {
            Some(Token::LeftBlockEnd) => parser.look_ahead(0).map(|t| t.span_start()),
            Some(Token::Whitespace) => parser
                .look_ahead(1)
                .filter(|t| t.token == Token::LeftBlockEnd)
                .map(|t| t.span_start()),
            _ => None,
        };
        closer_byte.and_then(|byte| {
            parser
                .wikidot_li_cross_pair_at(byte)
                .and_then(|(_, crossed)| crossed.then_some(byte))
        })
    };
    let li_cross_close_break = breached_closer_ahead.is_some()
        && parser.settings().layout.legacy()
        && !parser.discarding_hidden_body()
        && parser.wikidot_top_boundary_is_li();
    let double_cross_close_break = li_cross_close_break
        && (parser.in_wikidot_span_body() || parser.in_wikidot_size_body());

    parser.step()?;
    if li_cross_close_break {
        if double_cross_close_break {
            return Ok(Some(ParseSuccess::new(
                Elements::Multiple(vec![Element::LineBreak, Element::LineBreak]),
                Vec::new(),
                true,
            )));
        }
        return Ok(Some(ParseSuccess::new(Elements::None, Vec::new(), true)));
    }
    if skip {
        if double_break_in_li_span {
            return Ok(Some(ParseSuccess::new(
                Elements::Multiple(vec![Element::LineBreak, Element::LineBreak]),
                Vec::new(),
                true,
            )));
        }
        Ok(Some(ParseSuccess::new(Elements::None, Vec::new(), true)))
    } else {
        Ok(Some(ParseSuccess::new(
            Element::LineBreak.into(),
            Vec::new(),
            true,
        )))
    }
}

fn wikidot_upcoming_explicit_list<'r: 't, 't>(parser: &Parser<'r, 't>) -> bool {
    let mut probe = parser.clone();
    if probe.step().is_err() {
        return false;
    }
    if probe.current().token != Token::LeftBlock {
        return false;
    }
    probe.get_block_name(false).is_ok_and(
        |crate::parsing::rule::impls::block::BlockHeadName {
             name,
             had_segment: segment,
             ..
         }| {
            let view = name.strip_suffix('_').unwrap_or(&name);
            (view.eq_ignore_ascii_case("ol") || view.eq_ignore_ascii_case("ul"))
                && probe.head_word_view_is_actionable(
                    matches!(name, Cow::Borrowed(_)),
                    segment,
                    view,
                )
        },
    )
}

fn wikidot_divprefilter_vanished_scored_div_break<'r: 't, 't>(
    parser: &Parser<'r, 't>,
) -> bool {
    let source = parser.full_text().inner();
    let before = source
        .as_bytes()
        .get(..parser.current().span_start())
        .unwrap_or(&[]);
    if before.len() < b"[[/div]]".len()
        || !before[before.len() - b"[[/div]]".len()..].eq_ignore_ascii_case(b"[[/div]]")
    {
        return false;
    }
    let after_lb = source
        .as_bytes()
        .get(parser.current().span_end()..)
        .unwrap_or(&[]);
    if after_lb.len() < b"[[div_]]".len()
        || !after_lb[..b"[[div_]]".len()].eq_ignore_ascii_case(b"[[div_]]")
    {
        return false;
    }
    let mut rest = &after_lb[b"[[div_]]".len()..];
    while matches!(rest.first(), Some(b' ' | b'\t')) {
        rest = &rest[1..];
    }
    let Some(mut rest) = rest
        .strip_prefix(b"\n")
        .or_else(|| rest.strip_prefix(b"\r\n"))
    else {
        return false;
    };
    while matches!(rest.first(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
        rest = &rest[1..];
    }
    rest.len() >= b"[[/div]]".len()
        && rest[..b"[[/div]]".len()].eq_ignore_ascii_case(b"[[/div]]")
}

pub(crate) fn wikidot_scored_explicit_list_at_current<'r: 't, 't>(
    parser: &Parser<'r, 't>,
) -> bool {
    if parser.current().token != Token::LeftBlock {
        return false;
    }
    let mut probe = parser.clone();
    let head_start = probe.current().span_start();
    let closer = probe.get_block_name(false).ok().and_then(
        |crate::parsing::rule::impls::block::BlockHeadName {
             name,
             had_segment: segment,
             ..
         }| {
            let view = name.strip_suffix('_')?;
            let closer = if view.eq_ignore_ascii_case("ul") {
                "[[/ul]]"
            } else if view.eq_ignore_ascii_case("ol") {
                "[[/ol]]"
            } else {
                return None;
            };
            probe
                .head_word_view_is_actionable(
                    matches!(name, Cow::Borrowed(_)),
                    segment,
                    view,
                )
                .then_some(closer)
        },
    );
    let Some(closer) = closer else {
        return false;
    };
    let lowered = probe.full_text_lowered();
    lowered
        .get(head_start..)
        .is_some_and(|rest| rest.contains(closer))
}

fn wikidot_upcoming_scored_explicit_list<'r: 't, 't>(parser: &Parser<'r, 't>) -> bool {
    let mut probe = parser.clone();
    if probe.step().is_err() {
        return false;
    }
    wikidot_scored_explicit_list_at_current(&probe)
}

fn upcoming_block_ends_with_single_bracket(parser: &Parser<'_, '_>) -> bool {
    let mut last = None;
    for token in parser.remaining() {
        if matches!(
            token.token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        ) {
            break;
        }
        if token.token == Token::RightBlock {
            return false;
        }
        if token.token != Token::Whitespace {
            last = Some(token.token);
        }
    }
    last == Some(Token::RightBracket)
}

fn try_consume_leaf_token<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<Option<Elements<'t>>, ParseError>
where
    'r: 't,
{
    if matches!(parser.current().token, Token::Url | Token::UrlStar) {
        let elements = url_elements(parser)?;
        return Ok(Some(elements));
    }

    let element = match parser.current().token {
        Token::Email => Element::Email(cow!(parser.token_slice(parser.current()))),

        Token::Variable => {
            let slice = parser.token_slice(parser.current());
            let variable = slice
                .strip_prefix("{$")
                .and_then(|inner| inner.strip_suffix('}'))
                .expect("variable token must retain its lexical delimiters");
            Element::Variable(cow!(variable))
        }

        _ => return Ok(None),
    };

    parser.step()?;
    Ok(Some(element.into()))
}

pub(crate) fn step_over_wikidot_designated_end<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<bool> {
    if parser.current().token != Token::LeftBlockEnd {
        return None;
    }
    parser.step().ok()?;
    loop {
        match parser.current().token {
            Token::RightBlock => {
                parser.step().ok()?;
                return Some(false);
            }
            Token::RightLink => {
                parser.step().ok()?;
                return Some(true);
            }
            Token::InputEnd | Token::ParagraphBreak => return None,
            _ => {
                parser.step().ok()?;
            }
        }
    }
}

fn try_consume_past_wikidot_designated_iftags_end<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<ParseResult<'r, 't, Elements<'t>>> {
    if parser.discarding_hidden_body() {
        return None;
    }
    let designated = parser.wikidot_iftags_body_end()?;
    if parser.current().token != Token::LeftBlockEnd
        || parser.current().span_start() != designated
    {
        return None;
    }
    let mut probe = parser.clone();
    let fused = step_over_wikidot_designated_end(&mut probe)?;
    step_over_wikidot_designated_end(parser)?;
    Some(consume_past_iftags_end(parser, fused))
}

fn try_consume_literal_wikidot_nested_iftags_end<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<ParseResult<'r, 't, Elements<'t>>> {
    if !parser.in_wikidot_iftags_span() || parser.discarding_hidden_body() {
        return None;
    }
    let designated = parser.wikidot_iftags_body_end()?;
    let start = parser.current().span_start();
    if parser.current().token != Token::LeftBlockEnd || start >= designated {
        return None;
    }
    let mut probe = parser.clone();
    probe.step().ok()?;
    if probe.current().token == Token::Whitespace {
        probe.step().ok()?;
    }
    if probe.current().token != Token::Identifier
        || !probe
            .token_slice(probe.current())
            .eq_ignore_ascii_case("iftags")
    {
        return None;
    }
    probe.step().ok()?;
    if probe.current().token == Token::Whitespace {
        probe.step().ok()?;
    }
    if probe.current().token != Token::RightBlock {
        return None;
    }
    let end = probe.current().span_end();
    probe.step().ok()?;
    parser.update(&probe);
    let text = &parser.full_text().inner()[start..end];
    Some(Ok(ParseSuccess::new(
        Elements::Single(Element::Text(Cow::Borrowed(text))),
        Vec::new(),
        true,
    )))
}

fn try_consume_literal_wikidot_resolved_iftags_end<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<Elements<'t>> {
    if !parser.wikidot_iftags_resolved() || parser.discarding_hidden_body() {
        return None;
    }
    if parser.current().token != Token::LeftBlockEnd {
        return None;
    }
    let start = parser.current().span_start();
    let mut probe = parser.clone();
    probe.step().ok()?;
    if probe.current().token == Token::Whitespace {
        probe.step().ok()?;
    }
    if probe.current().token != Token::Identifier
        || !probe
            .token_slice(probe.current())
            .eq_ignore_ascii_case("iftags")
    {
        return None;
    }
    probe.step().ok()?;
    if probe.current().token == Token::Whitespace {
        probe.step().ok()?;
    }
    if probe.current().token != Token::RightBlock {
        return None;
    }
    let end = probe.current().span_end();
    probe.step().ok()?;
    parser.update(&probe);
    let text = &parser.full_text().inner()[start..end];
    Some(Elements::Single(Element::Text(Cow::Borrowed(text))))
}

fn consume_past_iftags_end<'r, 't>(
    parser: &mut Parser<'r, 't>,
    fused: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    match consume(parser) {
        Ok(mut success) => {
            if fused {
                let mut elements = vec![Element::Text(Cow::Borrowed("]"))];
                elements.extend(success.item.as_ref().iter().cloned());
                success.item = Elements::Multiple(elements);
                if let Some(split) = &mut success.paragraph_split
                    && let Some(first) = split.first_mut()
                {
                    first.0 += 1;
                }
            }
            Ok(success)
        }
        Err(error) => {
            if error.kind() == ParseErrorKind::EndOfInput {
                let item = if fused {
                    Elements::Single(Element::Text(Cow::Borrowed("]")))
                } else {
                    Elements::None
                };
                Ok(ParseSuccess::new(item, Vec::new(), true))
            } else {
                Err(error)
            }
        }
    }
}

fn try_consume_pending_iftags_end_swallow<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<ParseResult<'r, 't, Elements<'t>>> {
    if parser.discarding_hidden_body() {
        return None;
    }
    if parser.current().token != Token::LeftBlockEnd {
        return None;
    }
    let position = parser.current().span_start();
    if !parser.has_pending_iftags_end_swallow(position) {
        return None;
    }
    let mut probe = parser.clone();
    let fused = step_over_wikidot_designated_end(&mut probe)?;
    if !parser.take_pending_iftags_end_swallow(position) {
        unreachable!()
    }
    step_over_wikidot_designated_end(parser)?;
    Some(consume_past_iftags_end(parser, fused))
}

fn try_consume_discarded_row_closer<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<ParseResult<'r, 't, Elements<'t>>> {
    if !parser.settings().layout.legacy() || parser.discarding_hidden_body() {
        return None;
    }
    if parser.current().token != Token::LeftBlockEnd {
        return None;
    }
    let position = parser.current().span_start();
    if !parser.wikidot_discarded_row_closer(position)
        && !parser.wikidot_cut_scope_closer(position)
    {
        return None;
    }
    let closer = parser.full_text().inner().get(position..).unwrap_or("");
    let eats_following_break =
        closer.len() >= 6 && closer.as_bytes()[..6].eq_ignore_ascii_case(b"[[/li]");
    step_over_wikidot_designated_end(parser)?;
    if parser.current().token == Token::LineBreak
        && parser.look_ahead(0).is_some_and(|token| {
            token.token == Token::LeftBlockEnd
                && parser.wikidot_discarded_row_closer(token.span_start())
        })
    {
        parser.step().ok()?;
    }
    if eats_following_break && parser.current().token == Token::LineBreak {
        parser.step().ok()?;
    }
    if parser.wikidot_discarded_row_closer(position)
        && discarded_row_tail_follows_list_item(parser, position)
    {
        while parser.current().token == Token::Whitespace {
            parser.step().ok()?;
        }
        let mut tail = Vec::new();
        while !matches!(
            parser.current().token,
            Token::LineBreak
                | Token::ParagraphBreak
                | Token::InputEnd
                | Token::LeftBlock
                | Token::LeftBlockStar
                | Token::LeftBlockEnd
        ) {
            let slice = parser.token_slice(parser.current());
            if !slice.is_empty() {
                tail.push(text!(slice));
            }
            parser.step().ok()?;
        }
        if !tail.is_empty() {
            return Some(Ok(crate::parsing::ParseSuccess::new(
                Elements::Multiple(tail),
                Vec::new(),
                false,
            )));
        }
    }
    Some(Ok(crate::parsing::ParseSuccess::new(
        Elements::None,
        Vec::new(),
        true,
    )))
}

pub(crate) fn wikidot_discarded_closer_has_same_line_remainder(
    parser: &Parser<'_, '_>,
    position: usize,
) -> bool {
    let source = parser.full_text().inner();
    let start = position.min(source.len());
    let Some(line_end) = source[start..].find('\n').map(|offset| start + offset) else {
        return !source[start..].trim_matches([' ', '\t', '\r']).is_empty();
    };
    let Some(close_end) = source[start..line_end].find("]]") else {
        return false;
    };
    !source[start + close_end + 2..line_end]
        .trim_matches([' ', '\t', '\r'])
        .is_empty()
}

fn discarded_row_tail_follows_list_item(
    parser: &Parser<'_, '_>,
    position: usize,
) -> bool {
    let source = parser.full_text().inner();
    let line_start = source[..position.min(source.len())]
        .rfind('\n')
        .map_or(0, |offset| offset + 1);
    if line_start == 0 {
        return false;
    }
    let previous = source[..line_start - 1]
        .rfind('\n')
        .map_or(0, |offset| offset + 1);
    let line = source[previous..line_start - 1].trim_end_matches('\r');
    let trimmed = line.trim_start_matches([' ', '\t']);
    trimmed.starts_with("* ") || trimmed.starts_with("# ")
}

fn try_consume_wikidot_row_absorb_div_close<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<ParseResult<'r, 't, Elements<'t>>> {
    if !parser.settings().layout.legacy() || parser.discarding_hidden_body() {
        return None;
    }
    // Only the bare `div` closer is absorbed (live keeps `[[/div_]]` and any
    // longer name literal), and only in the non-fused `]]` form.
    if !parser.at_wikidot_row_absorb_div_close() {
        return None;
    }
    let at_line_start = parser.start_of_line();
    let _ = parser.take_wikidot_row_absorb_div_close();
    step_over_wikidot_designated_end(parser)?;
    // The absorbed closer's line break goes with it (live emits no break
    // after a silently consumed closer) — including when trailing spaces
    // come first (`[[/div]]   ` eats both), but preserved before
    // trailing content ([[/div]] y keeps its break and space).
    let mut probe = parser.clone();
    while probe.current().token == Token::Whitespace {
        probe.step().ok()?;
    }
    let probe_break = probe.current().token;
    if probe_break == Token::LineBreak {
        while parser.current().token == Token::Whitespace {
            parser.step().ok()?;
        }
        parser.step().ok()?;
    }
    if at_line_start && matches!(probe_break, Token::LineBreak | Token::ParagraphBreak) {
        parser.mark_wikidot_row_absorb_div_close_seen();
    }
    Some(Ok(crate::parsing::ParseSuccess::new(
        Elements::None,
        Vec::new(),
        true,
    )))
}

fn try_consume_wikidot_li_listbody_silent_close<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<ParseResult<'r, 't, Elements<'t>>> {
    if !parser.settings().layout.legacy() {
        return None;
    }
    if parser.discarding_hidden_body() {
        return None;
    }
    if parser.current().token != Token::LeftBlockEnd {
        return None;
    }
    if !matches!(parser.wikidot_li_collect_top(), Some(None)) {
        return None;
    }
    let position = parser.current().span_start();
    parser.exact_wikidot_li_close_end()?;
    if !parser.wikidot_li_listbody_close_silent(position) {
        return None;
    }
    // g10res: a vanished tail `[[/li]]` also swallows its following line
    // break and one following blank line (blank-before-ul probe). Other
    // silent closes keep the old behavior.
    let is_tail_li = parser.wikidot_li_cross_tail_li_at(position);
    step_over_wikidot_designated_end(parser)?;
    if is_tail_li && parser.current().token == Token::LineBreak {
        let _ = parser.step();
        if parser.current().token == Token::ParagraphBreak {
            let _ = parser.step();
        }
    }
    Some(Ok(crate::parsing::ParseSuccess::new(
        Elements::None,
        Vec::new(),
        true,
    )))
}

/// L85: parse an implicit nested list at a scan-marked `[[li]]` inside a
/// div/collapsible body (l-ul-li-cross). Falls through on any failure.
fn try_consume_wikidot_li_cross_implicit_list<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<ParseResult<'r, 't, Elements<'t>>> {
    if !parser.settings().layout.legacy() {
        return None;
    }
    if parser.discarding_hidden_body() {
        return None;
    }
    if parser.current().token != Token::LeftBlock {
        return None;
    }
    if !parser.wikidot_top_boundary_is_div_or_collapsible() {
        return None;
    }
    if !parser.wikidot_li_cross_implicit_li_at(parser.current().span_start()) {
        return None;
    }
    if parser.in_wikidot_collapsible() {
        let rest = parser
            .full_text()
            .inner()
            .get(parser.current().span_start()..)
            .unwrap_or("")
            .to_ascii_lowercase();
        let list_close = rest
            .find("[[/ul]]")
            .into_iter()
            .chain(rest.find("[[/ol]]"))
            .min();
        let li_close = rest.find("[[/li]]");
        if matches!((list_close, li_close), (Some(lc), Some(lic)) if lc < lic) {
            return None;
        }
    }
    let mut probe = parser.clone();
    let output = super::rule::impls::parse_wikidot_implicit_list_block(&mut probe);
    let output = output.ok()?;
    parser.update(&probe);
    Some(Ok(output))
}

/// L85: silently drop a scan-redundant list closer (`l-ul-li-closein` keeps
/// `EG` joined: the redundant `[[/li]]`/`[[/ul]]` vanish with one following
/// line break each).
/// g10res: the degraded trailing shell an ordered crossed tail leaves live
/// (gtr3-ol family probes): after the vanished `[[/ol]]`, the whole
/// remainder parses into a fresh bullet list holding one
/// `list-style: none` item. An empty remainder still shells with a single
/// break (ol-eof, ol-then-block probes).
pub(crate) fn wikidot_crossed_ol_tail_shell<'t>(
    item_elements: Vec<Element<'t>>,
    unclosed: bool,
) -> Element<'t> {
    let mut item_attributes = crate::tree::AttributeMap::new();
    item_attributes.insert("style", cow!("list-style: none"));
    let item_elements = if item_elements.is_empty() {
        vec![Element::LineBreak]
    } else {
        item_elements
    };
    Element::List {
        ltype: crate::tree::ListType::Bullet,
        items: vec![crate::tree::ListItem::Elements {
            elements: item_elements,
            attributes: item_attributes,
        }],
        attributes: crate::tree::AttributeMap::new(),
        wikidot_explicit_block: false,
        wikidot_marker_head_spawn: false,
        wikidot_unclosed: unclosed,
    }
}

fn wikidot_crossed_ol_tail_remainder<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<(Vec<Element<'t>>, Vec<ParseError>), ParseError>
where
    'r: 't,
{
    let mut item: Vec<Element<'t>> = Vec::new();
    let mut errors: Vec<ParseError> = Vec::new();
    loop {
        match parser.current().token {
            Token::InputEnd => break,
            Token::ParagraphBreak => {
                item.extend((!item.is_empty()).then_some(Element::LineBreak));
                parser.step()?;
            }
            Token::LeftBlock => {
                let mut probe = parser.clone();
                let is_li = matches!(
                    probe.get_block_name(false),
                    Ok(crate::parsing::rule::impls::block::BlockHeadName { name, .. })
                        if name
                            .strip_suffix('_')
                            .unwrap_or(&name)
                            .eq_ignore_ascii_case("li")
                );
                if !is_li {
                    break;
                }
                let before = parser.current().span_start();
                let consumed = consume(parser)?;
                errors.extend(consumed.errors);
                extend_consumed(&mut item, consumed.item);
                if parser.current().span_start() == before {
                    break;
                }
            }
            Token::LeftBlockEnd => {
                let byte = parser.current().span_start();
                let mut probe = parser.clone();
                let is_list_close = matches!(
                    probe.get_end_block(),
                    Ok(raw_name)
                        if {
                            let name = raw_name.strip_suffix('_').unwrap_or(&raw_name);
                            name.eq_ignore_ascii_case("li")
                                || name.eq_ignore_ascii_case("ul")
                                || name.eq_ignore_ascii_case("ol")
                        }
                );
                if !is_list_close {
                    if parser.wikidot_block_pair_at_closer_byte(byte).is_some() {
                        break;
                    }
                    let before = parser.current().span_start();
                    let consumed = consume(parser)?;
                    errors.extend(consumed.errors);
                    extend_consumed(&mut item, consumed.item);
                    if parser.current().span_start() == before {
                        break;
                    }
                    let source = parser.full_text().inner();
                    let line_end = source[byte..]
                        .find('\n')
                        .map_or(source.len(), |offset| byte + offset);
                    while parser.current().span_start() < line_end {
                        let line_before = parser.current().span_start();
                        let consumed = consume(parser)?;
                        errors.extend(consumed.errors);
                        extend_consumed(&mut item, consumed.item);
                        if parser.current().span_start() == line_before {
                            break;
                        }
                    }
                    if parser.current().token == Token::LineBreak {
                        let consumed = consume(parser)?;
                        errors.extend(consumed.errors);
                        extend_consumed(&mut item, consumed.item);
                    }
                    break;
                }
                let before = parser.current().span_start();
                let consumed = consume(parser)?;
                errors.extend(consumed.errors);
                extend_consumed(&mut item, consumed.item);
                if parser.current().span_start() == before {
                    break;
                }
            }
            Token::Heading
            | Token::TripleDash
            | Token::TableColumn
            | Token::TableColumnRight
            | Token::TableColumnCenter
            | Token::TableColumnTitle
            | Token::BulletItem
            | Token::NumberedItem
            | Token::Quote
            | Token::Equals => break,
            _ => {
                let before = parser.current().span_start();
                let consumed = consume(parser)?;
                errors.extend(consumed.errors);
                extend_consumed(&mut item, consumed.item);
                if parser.current().span_start() == before {
                    break;
                }
            }
        }
    }
    Ok((item, errors))
}

fn wikidot_li_cross_tail_follows_crossed_div_or_collapsible<'r, 't>(
    parser: &Parser<'r, 't>,
    position: usize,
) -> bool
where
    'r: 't,
{
    let source = parser.full_text().inner();
    let Some(mut before) = source.get(..position) else {
        return false;
    };
    before = before.trim_end_matches([' ', '\t', '\r', '\n']);
    if before.len() >= 7
        && before
            .as_bytes()
            .get(before.len() - 7..)
            .is_some_and(|tail| tail.eq_ignore_ascii_case(b"[[/li]]"))
        && let Some(stripped) = before.get(..before.len() - 7)
    {
        before = stripped.trim_end_matches([' ', '\t', '\r', '\n']);
    }
    let (breach_pos, opener_prefix) = if before.len() >= 8
        && before
            .as_bytes()
            .get(before.len() - 8..)
            .is_some_and(|tail| tail.eq_ignore_ascii_case(b"[[/div]]"))
    {
        (before.len() - 8, "[[div")
    } else if before.len() >= 16
        && before
            .as_bytes()
            .get(before.len() - 16..)
            .is_some_and(|tail| tail.eq_ignore_ascii_case(b"[[/collapsible]]"))
    {
        (before.len() - 16, "[[collapsible")
    } else {
        return false;
    };
    if !matches!(
        parser.wikidot_li_cross_pair_at(breach_pos),
        Some((
            crate::parsing::parser::block_pairs::WikidotLiCrossKind::Div
                | crate::parsing::parser::block_pairs::WikidotLiCrossKind::Collapsible,
            true,
        ))
    ) {
        return false;
    }
    // Only treat the closer as an outer list-breaching div/collapsible when
    // its opener preceded the list opener (excluding alignment-crossed cases
    // where an inner [[div]] opens inside [[ul]]/[[ol]]).
    let prefix_lower = source[..breach_pos].to_ascii_lowercase();
    let last_list_open = prefix_lower
        .rfind("[[ol")
        .into_iter()
        .chain(prefix_lower.rfind("[[ul"))
        .max();
    let last_block_open = prefix_lower.rfind(opener_prefix);
    matches!((last_block_open, last_list_open), (Some(b), Some(l)) if b < l)
}

fn try_consume_wikidot_li_cross_redundant_close<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<ParseResult<'r, 't, Elements<'t>>> {
    if !parser.settings().layout.legacy() {
        return None;
    }
    if parser.discarding_hidden_body() {
        return None;
    }
    if parser.current().token != Token::LeftBlockEnd {
        return None;
    }
    let position = parser.current().span_start();
    if !parser.wikidot_li_cross_redundant_at(position) {
        return None;
    }
    let is_tail_ol = parser.wikidot_li_cross_tail_ol_at(position);
    let is_tail_li = parser.wikidot_li_cross_tail_li_at(position);
    let mut close = parser.clone();
    if close.get_end_block().is_err() {
        return None;
    }
    parser.update(&close);
    if parser.current().token == Token::LineBreak {
        let _ = parser.step();
    }
    // g10res: a vanished tail `[[/li]]` also swallows one following blank
    // line (blank-before-ul probe), whether or not its own following
    // break took the branch above (the closer parse may eat it first).
    // A vanished `[[/ul]]`/`[[/ol]]` never takes this (t-blank-in-tail
    // keeps its blank as a break via the paragraph hook instead).
    if is_tail_li && parser.current().token == Token::ParagraphBreak {
        let _ = parser.step();
    } else if parser.wikidot_li_cross_tail_list_at(position)
        && parser.current().token == Token::InputEnd
    {
        if !parser.wikidot_li_cross_tail_has_content() {
            if wikidot_li_cross_tail_follows_crossed_div_or_collapsible(parser, position)
            {
                if is_tail_ol {
                    return Some(Ok(crate::parsing::ParseSuccess::new(
                        Element::List {
                            ltype: crate::tree::ListType::Bullet,
                            items: Vec::new(),
                            attributes: crate::tree::AttributeMap::new(),
                            wikidot_explicit_block: false,
                            wikidot_marker_head_spawn: false,
                            wikidot_unclosed: true,
                        }
                        .into(),
                        Vec::new(),
                        false,
                    )));
                }
                return Some(Ok(crate::parsing::ParseSuccess::new(
                    Element::LineBreak.into(),
                    Vec::new(),
                    true,
                )));
            }
            return Some(Ok(crate::parsing::ParseSuccess::new(
                Elements::None,
                Vec::new(),
                true,
            )));
        }
        // g10: the swallowed tail `[[/ul]]` at EOF leaves one break
        // (g10e: `z<br />\n<br />`).
        if is_tail_ol {
            // g10res: the ordered tail shells even at EOF, unclosed
            // (ol-eof probe: live emits no `</li></ul>` there).
            return Some(Ok(crate::parsing::ParseSuccess::new(
                wikidot_crossed_ol_tail_shell(Vec::new(), true).into(),
                Vec::new(),
                false,
            )));
        }
        return Some(Ok(crate::parsing::ParseSuccess::new(
            Element::LineBreak.into(),
            Vec::new(),
            true,
        )));
    }
    if is_tail_ol && !parser.wikidot_li_cross_tail_blank_before_list_close() {
        match wikidot_crossed_ol_tail_remainder(parser) {
            Ok((item, errors)) => {
                // g10res: a remainder running to EOF stays unclosed (live
                // emits no `</li></ul>`); a block/paired-close-terminated
                // remainder closes (ol-then-block probe).
                let unclosed = parser.current().token == Token::InputEnd;
                return Some(Ok(crate::parsing::ParseSuccess::new(
                    wikidot_crossed_ol_tail_shell(item, unclosed).into(),
                    errors,
                    false,
                )));
            }
            Err(error) => return Some(Err(error)),
        }
    }
    Some(Ok(crate::parsing::ParseSuccess::new(
        Elements::None,
        Vec::new(),
        true,
    )))
}

fn try_consume_wikidot_inline_marker<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<Option<Elements<'t>>, ParseError> {
    let Some(role) = parser.wikidot_inline_marker_role() else {
        return Ok(None);
    };
    let element = match role {
        InlineMarkerRole::Open(kind) => {
            Element::Partial(PartialElement::InlineFormatOpen(kind))
        }
        InlineMarkerRole::Close(kind) => {
            Element::Partial(PartialElement::InlineFormatClose(kind))
        }
        InlineMarkerRole::ColorOpen {
            color,
            body_start,
            body_prefix,
        } => {
            while parser.current().span_start() < body_start {
                parser.step()?;
            }
            let open = Element::Partial(PartialElement::InlineColorOpen(
                Cow::Owned(color),
                false,
            ));
            if body_prefix.is_empty() {
                return Ok(Some(open.into()));
            }
            return Ok(Some(Elements::Multiple(vec![
                open,
                Element::Text(Cow::Owned(body_prefix)),
            ])));
        }
        InlineMarkerRole::ColorClose => {
            Element::Partial(PartialElement::InlineColorClose)
        }
        InlineMarkerRole::Literal => {
            let marker = parser.current();
            let source = parser.full_text().inner();
            let beside_vertical_space = source[..marker.span_start()]
                .ends_with(['\u{000b}', '\u{000c}'])
                || source[marker.span_end()..].starts_with(['\u{000b}', '\u{000c}']);
            match (beside_vertical_space, marker.token) {
                (false, _) => text!(marker.slice),
                (true, Token::DoubleDash) => Element::LiteralText(cow!("\u{2014}")),
                (true, _) => Element::LiteralText(cow!(marker.slice)),
            }
        }
        InlineMarkerRole::Removed => {
            parser.step()?;
            if parser.current().token == Token::LineBreak {
                parser.mark_wikidot_vanished_pair_line();
            }
            return Ok(Some(Elements::None));
        }
    };
    parser.step()?;
    Ok(Some(element.into()))
}

fn try_consume_bibliography_split_closer<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<ParseResult<'r, 't, Elements<'t>>> {
    if !parser.bibliography_split_tail() || parser.current().token != Token::LeftBlockEnd
    {
        return None;
    }
    const CLOSER: &str = "[[/bibliography]]";
    let start = parser.current().span_start();
    let source = parser.full_text().inner();
    if !source
        .get(start..start + CLOSER.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(CLOSER))
    {
        return None;
    }
    let mut probe = parser.clone();
    if probe.get_end_block().is_err() {
        return None;
    }
    parser.update(&probe);
    if parser.current().token == Token::LineBreak {
        let _ = parser.step();
    }
    parser.set_bibliography_split_tail(false);
    Some(Ok(crate::parsing::ParseSuccess::new(
        Elements::None,
        Vec::new(),
        true,
    )))
}

fn comma_run_len(token: &ExtractedToken<'_>) -> Option<usize> {
    let slice = token.slice;
    if token.token == Token::Other
        && slice.len() >= 3
        && slice.bytes().all(|byte| byte == b',')
    {
        Some(slice.len())
    } else {
        None
    }
}

fn has_later_comma_run(parser: &Parser<'_, '_>) -> bool {
    for token in parser.remaining() {
        if matches!(
            token.token,
            Token::ParagraphBreak
                | Token::InputEnd
                | Token::LeftBlock
                | Token::LeftBlockStar
        ) {
            return false;
        }
        if comma_run_len(token).is_some() {
            return true;
        }
    }
    false
}

fn extend_consumed<'t>(body: &mut Vec<Element<'t>>, elements: Elements<'t>) {
    match elements {
        Elements::None => {}
        Elements::Single(element) => body.push(element),
        Elements::Multiple(elements) => body.extend(elements),
    }
}

fn subscript_close_ahead(parser: &Parser<'_, '_>) -> bool {
    if parser.current().token != Token::Subscript
        || matches!(
            parser.wikidot_inline_marker_role(),
            Some(
                InlineMarkerRole::Open(_)
                    | InlineMarkerRole::Close(_)
                    | InlineMarkerRole::ColorOpen { .. }
                    | InlineMarkerRole::ColorClose
                    | InlineMarkerRole::Removed
            )
        )
    {
        return false;
    }
    let start = parser.current().span_start();
    start == 0 || !parser.full_text().inner().as_bytes()[start - 1].is_ascii_whitespace()
}

fn is_comma_run_barrier(token: Token) -> bool {
    matches!(
        token,
        Token::ParagraphBreak | Token::InputEnd | Token::LeftBlock | Token::LeftBlockStar
    )
}

fn has_later_comma_close(parser: &Parser<'_, '_>) -> bool {
    let mut probe = parser.clone();
    loop {
        if probe.step().is_err() {
            return false;
        }
        if is_comma_run_barrier(probe.current().token) {
            return false;
        }
        if comma_run_len(probe.current()).is_some() || subscript_close_ahead(&probe) {
            return true;
        }
    }
}

fn try_consume_comma_run_subscript<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Option<(Elements<'t>, bool)>> {
    let miss = || Ok(ParseSuccess::new(None, Vec::new(), true));
    if !parser.settings().layout.legacy() || parser.wikidot_in_comma_run_body() {
        return miss();
    }
    let run_len = comma_run_len(parser.current());
    let bare_marker = run_len.is_none()
        && parser.current().token == Token::Subscript
        && matches!(
            parser.wikidot_inline_marker_role(),
            None | Some(InlineMarkerRole::Literal)
        );
    if run_len.is_none() && !bare_marker {
        return miss();
    }

    let checkpoint = parser.clone();
    let lead: &'t str = if let Some(run_len) = run_len {
        let mut remaining = run_len;
        while remaining >= 4 {
            remaining -= 4;
        }
        if remaining == 0 {
            if parser.step().is_err() {
                return miss();
            }
            if parser.current().token == Token::LineBreak {
                parser.mark_wikidot_vanished_pair_line();
            }
            return Ok(ParseSuccess::new(
                Some((
                    Elements::Single(Element::Partial(
                        PartialElement::WikidotEmptyInlineOwner,
                    )),
                    true,
                )),
                Vec::new(),
                true,
            ));
        }
        if remaining == 1 {
            if parser.step().is_err() {
                return miss();
            }
            return Ok(ParseSuccess::new(
                Some((Elements::Single(text!(",")), true)),
                Vec::new(),
                true,
            ));
        }
        if !has_later_comma_close(parser) {
            if parser.step().is_err() {
                return miss();
            }
            let literal = ",".repeat(remaining);
            return Ok(ParseSuccess::new(
                Some((Elements::Single(Element::Text(Cow::Owned(literal))), true)),
                Vec::new(),
                true,
            ));
        }
        if remaining == 2 { "" } else { "," }
    } else {
        if parser
            .look_ahead(0)
            .is_some_and(|token| token.token == Token::Whitespace)
            || !has_later_comma_run(parser)
        {
            return miss();
        }
        ""
    };
    parser.step().expect("step past comma-run");

    let mut items = Vec::new();
    let mut errors = Vec::new();
    let mut paragraph_safe = true;
    let mut current_lead = lead;
    let mut current_bare_marker = bare_marker;
    let mut pending_tail: Option<&'t str> = None;
    let mut span_checkpoint = checkpoint;

    loop {
        let mut body = Vec::new();
        let mut span_errors = Vec::new();
        let mut span_paragraph_safe = true;
        if !current_lead.is_empty() {
            body.push(text!(current_lead));
        }
        parser.set_wikidot_comma_run_body(true);
        let parsed = loop {
            if parser.in_wikidot_simple_table_cell()
                && crate::parsing::collect::is_table_column_token(parser.current().token)
            {
                break false;
            }
            if comma_run_len(parser.current()).is_some()
                || subscript_close_ahead(parser)
                || matches!(
                    parser.current().token,
                    Token::ParagraphBreak | Token::InputEnd
                )
            {
                break true;
            }
            let mark = parser.current().span.clone();
            match consume(parser) {
                Ok(consumed) => {
                    span_paragraph_safe &= consumed.paragraph_safe;
                    span_errors.extend(consumed.errors);
                    extend_consumed(&mut body, consumed.item);
                    if parser.current().span == mark {
                        break false;
                    }
                }
                Err(_) => break false,
            }
        };
        parser.set_wikidot_comma_run_body(false);

        let mut consumed_commas = 2;
        let mut valid_close = parsed;
        if valid_close {
            let start = parser.current().span_start();
            if start > 0 {
                let preceding = parser.full_text().inner().as_bytes()[start - 1];
                if matches!(preceding, b' ' | b'\t') {
                    if comma_run_len(parser.current()).is_some_and(|len| len >= 3) {
                        body.push(text!(","));
                        consumed_commas = 3;
                    } else {
                        valid_close = false;
                    }
                } else if current_bare_marker
                    && preceding.is_ascii_whitespace()
                    && !matches!(preceding, b'\r' | b'\n')
                {
                    valid_close = false;
                }
            }
        }

        let tail: Option<&'t str> = if !valid_close {
            None
        } else if let Some(run_len) = comma_run_len(parser.current()) {
            // Live re-pairs each leftover quad as an empty subscript.
            let tail_len = (run_len - consumed_commas) % 4;
            Some(
                &parser.token_slice(parser.current())
                    [consumed_commas..consumed_commas + tail_len],
            )
        } else if subscript_close_ahead(parser) {
            Some("")
        } else {
            None
        };

        let Some(tail) = tail else {
            parser.update(&span_checkpoint);
            if let Some(literal_tail) = pending_tail {
                items.push(text!(literal_tail));
                break;
            }
            return miss();
        };

        if parser.step().is_err() {
            parser.update(&span_checkpoint);
            if let Some(literal_tail) = pending_tail {
                items.push(text!(literal_tail));
                break;
            }
            return miss();
        }

        errors.extend(span_errors);
        paragraph_safe &= span_paragraph_safe;
        let closes_at_line_start = matches!(body.last(), Some(Element::LineBreak));
        let element = Element::Container(crate::tree::Container::new(
            crate::tree::ContainerType::Subscript,
            body,
            crate::tree::AttributeMap::new(),
        ));
        items.push(element);
        if closes_at_line_start {
            items.push(text!(" "));
        }

        if tail.is_empty() {
            break;
        }
        if tail.len() == 1 {
            items.push(text!(tail));
            break;
        }
        let can_reopen = !is_comma_run_barrier(parser.current().token)
            && !(tail.len() == 2 && parser.current().token == Token::Whitespace)
            && has_later_comma_close(parser);
        if !can_reopen {
            items.push(text!(tail));
            break;
        }
        span_checkpoint = parser.clone();
        pending_tail = Some(tail);
        current_lead = if tail.len() == 2 { "" } else { "," };
        current_bare_marker = tail.len() == 2;
    }
    let elements = if items.len() == 1 {
        Elements::Single(items.remove(0))
    } else {
        Elements::Multiple(items)
    };
    paragraph_safe &= elements.paragraph_safe();
    Ok(ParseSuccess::new(
        Some((elements, paragraph_safe)),
        errors,
        true,
    ))
}

pub(crate) fn wikidot_underscore_after_consumed_block_space(
    parser: &Parser<'_, '_>,
) -> bool {
    let start = parser.current().span_start();
    if start == 0 {
        return false;
    }
    let prefix = &parser.full_text().inner()[..start];
    let trimmed = prefix.trim_end_matches([' ', '\t']);
    if trimmed.len() == prefix.len() {
        return false;
    }
    let Some(before_close) = trimmed.strip_suffix("]]") else {
        return false;
    };
    let Some(open_pos) = before_close.rfind("[[") else {
        return false;
    };
    let head = &before_close[open_pos + 2..];
    head.eq_ignore_ascii_case("toc")
        || head.eq_ignore_ascii_case("f<toc")
        || head.eq_ignore_ascii_case("f>toc")
        || head.eq_ignore_ascii_case("footnoteblock")
}

pub(crate) fn wikidot_underscore_after_stripped_lead(parser: &Parser<'_, '_>) -> bool {
    let start = parser.current().span_start();
    let prefix = &parser.full_text().inner()[..start];
    let marker = prefix.trim_end_matches(' ');
    let spaces = start - marker.len();
    let inline_opener = spaces > 0
        && (marker.ends_with("{{")
            || marker.strip_suffix("]]").is_some_and(|before| {
                let open = before.rfind(['[', ']']).map_or(0, |bracket| bracket + 1);
                let head = &before[open..];
                before[..open].ends_with("[[")
                    && head
                        .get(..4)
                        .is_some_and(|name| name.eq_ignore_ascii_case("span"))
                    && (head.len() == 4 || head[4..].starts_with(' '))
            }));
    inline_opener
        || (parser.in_wikidot_center_line() && spaces >= 2 && marker.ends_with('='))
}

fn try_consume_isolated_malformed_list_run<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<ParseResult<'r, 't, Elements<'t>>> {
    if !parser.settings().layout.legacy() || parser.current().token != Token::LeftBlock {
        return None;
    }
    let mut end =
        parser.wikidot_isolated_malformed_list_head_end(parser.current().span_start())?;
    let mut elements = Vec::new();
    loop {
        let start = parser.current().span_start();
        while parser.current().span_end() < end {
            if let Err(error) = parser.step() {
                return Some(Err(error));
            }
        }
        elements.push(text!(&parser.full_text().inner()[start..end]));
        if let Err(error) = parser.step() {
            return Some(Err(error));
        }
        if parser.current().token != Token::LineBreak {
            break;
        }
        if let Err(error) = parser.step() {
            return Some(Err(error));
        }
        elements.push(Element::LineBreak);
        if parser.current().token != Token::LeftBlock {
            break;
        }
        let Some(next_end) = parser
            .wikidot_isolated_malformed_list_head_end(parser.current().span_start())
        else {
            break;
        };
        end = next_end;
    }
    Some(Ok(ParseSuccess::new(
        Elements::Multiple(elements),
        Vec::new(),
        true,
    )))
}

pub fn consume<'r, 't>(parser: &mut Parser<'r, 't>) -> ParseResult<'r, 't, Elements<'t>> {
    if let Some(result) = try_consume_isolated_malformed_list_run(parser) {
        return result;
    }
    if parser.prepare_quote_body_line()? == QuoteBodyLineStatus::Boundary {
        return Err(parser.make_err(ParseErrorKind::EndOfInput));
    }

    if let Some(tail) = parser.take_wikidot_crossed_close_sentinel()? {
        let paragraph_safe = matches!(
            tail,
            crate::preproc::WikidotCrossedCloseSentinel::BareCell(_)
        );
        let element = wikidot_crossed_tail_elements(parser, Some(tail))?;
        return ok!(paragraph_safe; element.map_or(Elements::None, Elements::Single));
    }

    if let Some(result) = try_consume_past_wikidot_designated_iftags_end(parser) {
        return result;
    }

    if let Some(result) = try_consume_literal_wikidot_nested_iftags_end(parser) {
        return result;
    }

    if let Some(result) = try_consume_pending_iftags_end_swallow(parser) {
        return result;
    }

    if let Some(result) = try_consume_discarded_row_closer(parser) {
        return result;
    }

    if let Some(result) = try_consume_wikidot_row_absorb_div_close(parser) {
        return result;
    }

    if let Some(result) = try_consume_wikidot_li_listbody_silent_close(parser) {
        return result;
    }

    if let Some(result) = try_consume_wikidot_li_cross_redundant_close(parser) {
        return result;
    }

    if let Some(result) = try_consume_bibliography_split_closer(parser) {
        return result;
    }

    if let Some(position) = parser.fused_name_residual()
        && parser.current().span_start() >= position
    {
        parser.clear_fused_name_residual();
        return ok!(text!("]"));
    }

    if parser.settings().layout.legacy()
        && parser.current().token == Token::ParagraphBreak
    {
        parser.clear_wikidot_literal_triple_links();
    }

    let current_token = parser.current().token;
    parser.depth_increment()?;

    if matches!(current_token, Token::Subscript | Token::Other) {
        let comma_run = try_consume_comma_run_subscript(parser)?;
        if let Some((elements, paragraph_safe)) = comma_run.item {
            parser.depth_decrement();
            return Ok(ParseSuccess::new(
                elements,
                comma_run.errors,
                paragraph_safe,
            ));
        }
    }

    if current_token == Token::LeftBlockEnd {
        if let Some(result) = try_consume_wikidot_render_interior_close(parser)? {
            parser.depth_decrement();
            return result;
        }

        if let Some(elements) =
            try_consume_wikidot_fused_span_close_then_table_column(parser)?
        {
            parser.depth_decrement();
            return ok!(elements);
        }

        let pending_unquoted_collapsible_close = parser.settings().layout.legacy()
            && parser.pending_wikidot_collapsible_closer()
            && parser.native_blockquote_depth().is_none();
        if let Some(elements) = try_consume_wikidot_first_close_fake_link(parser)? {
            parser.depth_decrement();
            return ok!(elements);
        }
        if let Some(elements) = try_consume_wikidot_unmatched_inline_close_link(parser)? {
            parser.depth_decrement();
            return ok!(elements);
        }
        let mut deferred_end_block_link = None;
        if let Some(elements) =
            try_consume_structural_close(parser, &mut deferred_end_block_link)?
        {
            parser.depth_decrement();
            if pending_unquoted_collapsible_close {
                return ok!(false; elements);
            }
            return ok!(elements);
        }
        if let Some(elements) = deferred_end_block_link {
            parser.depth_decrement();
            return ok!(elements);
        }

        if let Some(elements) =
            try_consume_wikidot_adjacent_unmatched_closes_as_link(parser)?
        {
            parser.depth_decrement();
            return ok!(elements);
        }

        if let Some(elements) = try_consume_wikidot_end_block_link(parser)? {
            parser.depth_decrement();
            return ok!(elements);
        }

        if let Some(elements) = try_consume_literal_wikidot_resolved_iftags_end(parser) {
            parser.depth_decrement();
            return ok!(elements);
        }
    } else if matches!(current_token, Token::LeftBlockAnchor | Token::LeftBlockStar)
        && let Some(elements) =
            try_consume_wikidot_block_anchor_or_star_fallback(parser, current_token)?
    {
        parser.depth_decrement();
        return ok!(elements);
    } else if current_token == Token::LineBreak
        && let Some(result) = try_consume_line_break(parser)?
    {
        parser.depth_decrement();
        return Ok(result);
    }

    if parser.settings().layout.legacy()
        && matches!(
            parser.current().token,
            Token::TableColumn
                | Token::TableColumnRight
                | Token::TableColumnCenter
                | Token::TableColumnTitle
        )
        && crate::parsing::rule::impls::wikidot_simple_table_markers_are_literal(
            parser,
            parser.current().span_start(),
        )
    {
        let literal = parser.token_slice(parser.current());
        parser.step()?;
        parser.depth_decrement();
        return ok!(text!(literal));
    }

    if let Some(elements) = try_consume_text_token(parser)? {
        parser.depth_decrement();
        return ok!(elements);
    }

    if let Some(elements) = try_consume_leaf_token(parser)? {
        parser.depth_decrement();
        return ok!(elements);
    }

    if let Some(result) = try_consume_wikidot_li_cross_implicit_list(parser) {
        parser.depth_decrement();
        return result;
    }

    let mut all_errors = Vec::new();
    let current = parser.current();

    for &rule in get_rules_for_token(current) {
        if rule.name() == "delayed-conditional"
            && parser.generated_until_right_block().is_empty()
        {
            continue;
        }
        if parser.in_wikidot_bibliography_body()
            && crate::parsing::rule::bibliography_order::line_rule_cannot_form_in_bibliography_body(
                rule.name(),
            )
        {
            continue;
        }
        let old_remaining = parser.remaining();
        let footnote_count = parser.footnote_count();
        match rule.try_consume(parser) {
            Ok(output) => {
                if parser.same_pointer(old_remaining) {
                    parser.step()?;
                }

                mem::drop(all_errors);

                parser.depth_decrement();

                return Ok(output);
            }
            Err(error) => {
                parser.truncate_footnotes(footnote_count);

                if error.kind() == ParseErrorKind::AnchorBlockWithInsufficientClosers {
                    continue;
                }

                if error.kind() == ParseErrorKind::RecursionDepthExceeded {
                    parser.depth_decrement();
                    return Err(error);
                }

                if parser.discarding_hidden_body() {
                    if parser.at_hidden_body_boundary() {
                        parser.depth_decrement();
                        return Err(error);
                    }

                    if error.kind().must_close_hidden_body_through_end_of_input() {
                        parser.skip_to_hidden_body_boundary()?;
                        parser.depth_decrement();
                        return Err(error);
                    }
                }

                all_errors.push(error);
            }
        }
    }

    if parser.settings().layout.legacy() {
        match current.token {
            Token::LeftLink | Token::LeftLinkStar => {
                parser.enter_wikidot_literal_triple_link();
            }
            Token::RightLink => parser.leave_wikidot_literal_triple_link(),
            _ => {}
        }
    }

    let vertical_literal = if parser.settings().layout.legacy()
        && matches!(
            current.token,
            Token::Bold
                | Token::Italics
                | Token::Underline
                | Token::Superscript
                | Token::Subscript
        ) {
        vertical_control_literal_span(parser, current.token)
            .filter(|(index, _)| *index >= 2)
    } else {
        None
    };
    if parser.settings().layout.legacy() && current.token == Token::LeftComment {
        let literal_at_line_start = parser.start_of_line();
        parser.step()?;
        let preserve_space = literal_at_line_start
            && parser.current().token == Token::Whitespace
            && !matches!(
                parser.look_ahead(0).map(|next| next.token),
                Some(Token::LineBreak | Token::ParagraphBreak | Token::InputEnd)
            );
        if preserve_space {
            parser.step()?;
        }
        propagate_recursion_depth_error(&all_errors)?;
        let error = ParseError::new(ParseErrorKind::NoRulesMatch, RULE_FALLBACK, current);
        all_errors.push(error);
        parser.depth_decrement();
        let elements = if preserve_space {
            Elements::Multiple(vec![text!("[!"), text!("--"), text!(" ")])
        } else {
            Elements::Multiple(vec![text!("[!"), text!("--")])
        };
        return ok!(elements, all_errors);
    }

    let element = if parser.settings().layout.legacy()
        && current.token == Token::LeftBlock
        && current.span_start() == 0
        && parser
            .full_text()
            .inner()
            .get(.."[[ bibliography]]".len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[ bibliography]]"))
    {
        Element::Text(Cow::Owned(format!("\n\n{}", current.slice)))
    } else if let Some((close_index, literal)) = vertical_literal {
        parser.step_n(close_index + 1)?;
        Element::Text(Cow::Owned(literal))
    } else {
        text!(current.slice)
    };
    parser.step()?;

    propagate_recursion_depth_error(&all_errors)?;

    let error = ParseError::new(ParseErrorKind::NoRulesMatch, RULE_FALLBACK, current);
    all_errors.push(error);

    parser.depth_decrement();

    ok!(element, all_errors)
}

fn append_render_interior_chain_result<'t>(
    output: &mut Vec<Element<'t>>,
    errors: &mut Vec<ParseError>,
    result: Result<Vec<Element<'t>>, ParseError>,
) {
    match result {
        Ok(chain) => output.extend(chain),
        Err(error) => errors.push(error),
    }
}

fn join_close_link_url<'t>(first: &'t str, url_extra: &str) -> Cow<'t, str> {
    if url_extra.is_empty() {
        cow!(&first[2..])
    } else {
        Cow::Owned(format!("{}{}", &first[2..], url_extra))
    }
}

fn propagate_recursion_depth_error(all_errors: &[ParseError]) -> Result<(), ParseError> {
    if let Some(error) = all_errors.last()
        && error.kind() == ParseErrorKind::RecursionDepthExceeded
    {
        error!("Found recursion depth error, failing");
        return Err(error.clone());
    }
    Ok(())
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{LinkLabel, LinkLocation, LinkType};

    fn parser_for<'t>(
        input: &'t str,
    ) -> (
        crate::tokenizer::Tokenization<'t>,
        PageInfo<'static>,
        WikitextSettings,
    ) {
        (
            crate::tokenize(input),
            PageInfo::dummy(),
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump),
        )
    }

    fn parser_at<'r, 't>(
        tokenization: &'r crate::tokenizer::Tokenization<'t>,
        page_info: &'r PageInfo<'static>,
        settings: &'r WikitextSettings,
        steps: usize,
    ) -> Parser<'r, 't> {
        let mut parser = Parser::new(tokenization, page_info, settings);
        for _ in 0..steps {
            parser.step().expect("test token step should succeed");
        }
        parser
    }

    #[test]
    fn isolated_malformed_list_run_covers_truncated_steps_and_continuation() {
        let source = "[[ul]]]";
        let base = crate::tokenize(source);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let tokenization = base.with_tokens(base.tokens()[..2].to_vec());
        let mut parser = parser_at(&tokenization, &page_info, &settings, 1);
        let error = try_consume_isolated_malformed_list_run(&mut parser)
            .expect("isolated malformed list should use the fast path")
            .expect_err("truncated list token should report end of input");
        assert_eq!(error.kind(), ParseErrorKind::EndOfInput);

        let mut tokens = base.tokens()[..2].to_vec();
        tokens[1].span = 0..source.len();
        let tokenization = base.with_tokens(tokens);
        let mut parser = parser_at(&tokenization, &page_info, &settings, 1);
        let error = try_consume_isolated_malformed_list_run(&mut parser)
            .expect("isolated malformed list should use the fast path")
            .expect_err("truncated list token should report end of input");
        assert_eq!(error.kind(), ParseErrorKind::EndOfInput);

        let base = crate::tokenize("[[ul]]]\n");
        let tokenization = base.with_tokens(base.tokens()[..5].to_vec());
        let mut parser = parser_at(&tokenization, &page_info, &settings, 1);
        let error = try_consume_isolated_malformed_list_run(&mut parser)
            .expect("isolated malformed list should use the fast path")
            .expect_err("truncated line break should report end of input");
        assert_eq!(error.kind(), ParseErrorKind::EndOfInput);

        let base = crate::tokenize("[[ul]]]\n[[ol]]]");
        let mut parser = parser_at(&base, &page_info, &settings, 1);
        let result = try_consume_isolated_malformed_list_run(&mut parser)
            .expect("adjacent malformed lists should use the fast path")
            .expect("complete malformed list run should parse");
        assert!(matches!(result.item, Elements::Multiple(_)));
    }

    #[test]
    fn direct_text_fast_path_preserves_structural_starts() {
        let (tokens, page_info, settings) = parser_for("word text");
        let parser = parser_at(&tokens, &page_info, &settings, 1);
        assert!(can_consume_as_text_token(&parser));

        let (tokens, page_info, settings) = parser_for("word text");
        let parser = parser_at(&tokens, &page_info, &settings, 2);
        assert!(can_consume_as_text_token(&parser));

        let (tokens, page_info, settings) = parser_for(" * item");
        let parser = parser_at(&tokens, &page_info, &settings, 1);
        assert!(!can_consume_as_text_token(&parser));

        let (tokens, page_info, settings) = parser_for("word _\nnext");
        let parser = parser_at(&tokens, &page_info, &settings, 2);
        assert!(!can_consume_as_text_token(&parser));

        let (tokens, page_info, settings) = parser_for(": term\n: value");
        let parser = parser_at(&tokens, &page_info, &settings, 1);
        assert!(!can_consume_as_text_token(&parser));

        let (tokens, page_info, settings) =
            parser_for("# // This is literal punctuation");
        let mut parser = parser_at(&tokens, &page_info, &settings, 3);
        let elements = try_consume_text_token(&mut parser)
            .expect("padded italics marker should not fail")
            .expect("padded italics marker should use the text fast path");
        assert_eq!(elements, text!("//").into());

        let (tokens, page_info, settings) = parser_for("text~~~~!!!");
        let mut parser = parser_at(&tokens, &page_info, &settings, 2);
        let elements = try_consume_text_token(&mut parser)
            .expect("mid-line clear-float marker should not fail")
            .expect("mid-line clear-float marker should use the text fast path");
        assert_eq!(elements, text!("~~~~").into());

        let (tokens, page_info, mut settings) = parser_for("______ ______");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        let elements = try_consume_text_token(&mut parser)
            .expect("repeated underline spacer should not fail")
            .expect("repeated underline spacer should use the text fast path");
        assert_eq!(elements, Elements::None);

        let (tokens, page_info, mut settings) = parser_for("______[[/span]]");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        let elements = try_consume_text_token(&mut parser)
            .expect("repeated underline before a block closer should not fail")
            .expect("repeated underline before a block closer should stay literal");
        assert_eq!(elements, Elements::None);

        let (tokens, page_info, settings) = parser_for("x>@");
        let mut parser = parser_at(&tokens, &page_info, &settings, 2);
        let elements = try_consume_text_token(&mut parser)
            .expect("unmatched raw closer should not fail")
            .expect("unmatched raw closer should use the text fast path");
        assert_eq!(elements, text!(">@").into());

        let (tokens, page_info, settings) = parser_for("alpha\n]]");
        let mut parser = parser_at(&tokens, &page_info, &settings, 3);
        let elements = try_consume_text_token(&mut parser)
            .expect("standalone closing brackets should not fail")
            .expect("standalone closing brackets should use the text fast path");
        assert_eq!(elements, text!("]]").into());
    }

    #[test]
    fn direct_line_break_fast_path_preserves_skips_and_block_fallbacks() {
        let (tokens, page_info, settings) = parser_for("alpha\nbeta");
        let mut parser = parser_at(&tokens, &page_info, &settings, 2);
        let elements = try_consume_line_break(&mut parser)
            .expect("line break fast path should not fail")
            .expect("plain line break should use fast path")
            .item;
        assert_eq!(elements, Element::LineBreak.into());
        assert_eq!(parser.current().token, Token::Identifier);

        let (tokens, page_info, settings) = parser_for("alpha\n+ heading");
        let mut parser = parser_at(&tokens, &page_info, &settings, 2);
        let elements = try_consume_line_break(&mut parser)
            .expect("line break before heading should not fail")
            .expect("line break before heading should use fast path")
            .item;
        assert_eq!(elements, Elements::None);
        assert_eq!(parser.current().token, Token::Heading);

        let (tokens, page_info, settings) = parser_for("alpha\n> > quoted");
        let mut parser = parser_at(&tokens, &page_info, &settings, 2);
        parser.install_quote_body_cursor_with_literal_residuals(1);
        assert!(
            try_consume_line_break(&mut parser)
                .expect("quote-aware line break deferral should not fail")
                .is_none(),
        );
        assert_eq!(parser.current().token, Token::LineBreak);

        let (tokens, page_info, settings) = parser_for("alpha\n[[code]]");
        let mut parser = parser_at(&tokens, &page_info, &settings, 2);
        assert!(
            try_consume_line_break(&mut parser)
                .expect("line break block fallback check should not fail")
                .is_none(),
        );
        assert_eq!(parser.current().token, Token::LineBreak);

        let (tokens, page_info, settings) = parser_for("alpha\n[[iftags +alphaX]\nomega");
        let mut parser = parser_at(&tokens, &page_info, &settings, 2);
        let elements = try_consume_line_break(&mut parser)
            .expect("line break before malformed block should not fail")
            .expect("single-bracket block fallback must keep its line break")
            .item;
        assert_eq!(elements, Element::LineBreak.into());
        assert_eq!(parser.current().token, Token::LeftBlock);

        let (tokens, page_info, settings) = parser_for("alpha\n[[code]]]");
        let mut parser = parser_at(&tokens, &page_info, &settings, 2);
        assert!(
            try_consume_line_break(&mut parser)
                .expect("valid block followed by literal bracket should not fail")
                .is_none(),
        );
        assert_eq!(parser.current().token, Token::LineBreak);

        let (tokens, page_info, settings) = parser_for("alpha\n: term");
        let mut parser = parser_at(&tokens, &page_info, &settings, 2);
        assert!(
            try_consume_line_break(&mut parser)
                .expect("definition-list fallback check should not fail")
                .is_none(),
        );
        assert_eq!(parser.current().token, Token::LineBreak);
    }

    #[test]
    fn wikidot_underline_pair_consumption_has_linear_deterministic_work() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for marker_count in [1, 2, 3, 4, 255, 256, 511, 512] {
            let input = format!("{}x", "__".repeat(marker_count));
            let tokenization = crate::tokenize(&input);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            parser
                .step()
                .expect("the first underline token should exist");

            while parser.current().token != Token::InputEnd {
                let _ = consume(&mut parser).expect("the underline run should parse");
            }

            assert_eq!(
                parser.underline_fast_path_visits(),
                marker_count.div_ceil(2),
                "{marker_count} underline tokens",
            );
        }
    }

    #[test]
    fn direct_leaf_fast_path_preserves_leaf_elements() {
        let (tokens, page_info, settings) = parser_for("https://example.com");
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        let elements = try_consume_leaf_token(&mut parser)
            .expect("url fast path should not fail")
            .expect("url should use leaf fast path");
        assert_eq!(
            elements,
            Element::Link {
                ltype: LinkType::Direct,
                link: LinkLocation::Url(cow!("https://example.com")),
                label: LinkLabel::Url,
                target: None,
            }
            .into(),
        );
        assert_eq!(parser.current().token, Token::InputEnd);

        let (tokens, page_info, settings) = parser_for("abc@example.com");
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        let elements = try_consume_leaf_token(&mut parser)
            .expect("email fast path should not fail")
            .expect("email should use leaf fast path");
        assert_eq!(elements, Element::Email(cow!("abc@example.com")).into());
        assert_eq!(parser.current().token, Token::InputEnd);

        let (tokens, page_info, settings) = parser_for("{$title}");
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        let elements = try_consume_leaf_token(&mut parser)
            .expect("variable fast path should not fail")
            .expect("variable should use leaf fast path");
        assert_eq!(elements, Element::Variable(cow!("title")).into());
        assert_eq!(parser.current().token, Token::InputEnd);
    }

    #[test]
    fn wikidot_url_leaf_fast_path_splits_terminal_period() {
        let (tokens, page_info, mut settings) =
            parser_for("https://example.com/test. next");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        let elements = try_consume_leaf_token(&mut parser)
            .expect("URL fast path should not fail")
            .expect("URL should use leaf fast path");
        assert_eq!(
            elements,
            Elements::Multiple(vec![
                Element::Link {
                    ltype: LinkType::Direct,
                    link: LinkLocation::Url(cow!("https://example.com/test")),
                    label: LinkLabel::Url,
                    target: None,
                },
                text!("."),
            ]),
        );
        assert_eq!(parser.current().token, Token::Whitespace);
    }

    #[test]
    fn wikidot_adjacent_unmatched_block_closes_reenter_single_link_lexing() {
        let (tokens, page_info, mut settings) = parser_for("[[/cell]] [[/table]]");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        let elements = try_consume_wikidot_adjacent_unmatched_closes_as_link(&mut parser)
            .expect("adjacent close fallback should not fail")
            .expect("adjacent unmatched closes should reenter link lexing");

        assert_eq!(
            elements,
            Elements::Multiple(vec![
                text!("["),
                Element::Link {
                    ltype: LinkType::Direct,
                    link: LinkLocation::Url(cow!("/cell]]")),
                    label: LinkLabel::Text(cow!("[[/table")),
                    target: None,
                },
                text!("]"),
            ]),
        );
        assert_eq!(parser.current().token, Token::InputEnd);

        let (tokens, page_info, mut settings) = parser_for("[[/cell]]");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        assert!(
            try_consume_wikidot_adjacent_unmatched_closes_as_link(&mut parser)
                .expect("single unmatched close should not fail")
                .is_none(),
        );

        let (tokens, page_info, mut settings) = parser_for("[[/cell]][[/table]]");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        assert!(
            try_consume_wikidot_adjacent_unmatched_closes_as_link(&mut parser)
                .expect("unspaced unmatched closes should not fail")
                .is_none(),
        );

        let (tokens, page_info, settings) = parser_for("[[/cell]] [[/table]]");
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        assert!(
            try_consume_wikidot_adjacent_unmatched_closes_as_link(&mut parser)
                .expect("Wikijump layout fallback should not fail")
                .is_none(),
        );
    }

    #[test]
    fn wikidot_spaced_unmatched_block_close_reenters_single_link_lexing() {
        let (tokens, page_info, mut settings) = parser_for("[[/ head]]");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        let elements = try_consume_wikidot_adjacent_unmatched_closes_as_link(&mut parser)
            .expect("spaced close fallback should not fail")
            .expect("spaced unmatched close should reenter link lexing");

        assert_eq!(
            elements,
            Elements::Multiple(vec![
                text!("["),
                Element::Link {
                    ltype: LinkType::Direct,
                    link: LinkLocation::Url(cow!("/")),
                    label: LinkLabel::TextPreservingNul(cow!("head")),
                    target: None,
                },
                text!("]"),
            ]),
        );
        assert_eq!(parser.current().token, Token::InputEnd);

        for source in ["[[/head]]", "[[/ ]]", "[[/ head\n]]"] {
            let (tokens, page_info, mut settings) = parser_for(source);
            settings.layout = Layout::Wikidot;
            let mut parser = parser_at(&tokens, &page_info, &settings, 1);
            assert!(
                try_consume_wikidot_adjacent_unmatched_closes_as_link(&mut parser)
                    .expect("negative spaced-close control should not fail")
                    .is_none(),
                "{source}",
            );
        }

        let (tokens, page_info, settings) = parser_for("[[/ head]]");
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        assert!(
            try_consume_wikidot_adjacent_unmatched_closes_as_link(&mut parser)
                .expect("Wikijump layout fallback should not fail")
                .is_none(),
        );
    }

    #[test]
    fn wikidot_fused_span_close_probe_respects_multibyte_char_boundaries() {
        let mut source = String::from("[[span]]\n[[/>]]\n\n“\n[[/span]]");
        crate::preprocess_for_layout(&mut source, Layout::Wikidot);
        let tokens = crate::tokenize(&source);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let _ = crate::parse(&tokens, &page_info, &settings);
    }

    #[test]
    fn wikidot_list_b5_ignores_degraded_list_without_partial_items() {
        let mut source = String::from("[[ul]][[ul]]_[[/ul]][[div]]\n+ h\n[[/div]]");
        crate::preprocess_for_layout(&mut source, Layout::Wikidot);
        let tokens = crate::tokenize(&source);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let _ = crate::parse(&tokens, &page_info, &settings);
    }

    #[test]
    fn wikidot_unmatched_span_close_skips_preproc_sentinel_in_same_line_div() {
        use crate::render::{Render, html::HtmlRender};

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for (source, expected) in [
            (
                "[[div]] literal [[/span]] [[/div]]",
                "<p>[[div]] literal [<a href=\"/span]]\">[[/div</a>]</p>",
            ),
            (
                "[[div]]\nliteral [[/span]] [[/div]]",
                "<div><p>literal [[/span]]</p></div>",
            ),
        ] {
            let mut preprocessed = source.to_owned();
            crate::preprocess_for_layout(&mut preprocessed, settings.layout);
            let tokens = crate::tokenize(&preprocessed);
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert_eq!(html, expected, "{source:?}");
        }

        let mut collapsible = String::from(
            "[[collapsible]]\n[[div]] literal [[/span]] [[/div]]\n[[/collapsible]]",
        );
        crate::preprocess_for_layout(&mut collapsible, settings.layout);
        let tokens = crate::tokenize(&collapsible);
        let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(
            html.contains("[[div]] literal [<a href=\"/span]]\">[[/div</a>]"),
            "{html}",
        );
    }

    #[test]
    fn wikidot_scored_anchor_preserves_trailing_space_and_tab() {
        use crate::render::{Render, html::HtmlRender};

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for (source, expected) in [
            (
                "[[a_ href=\"https://example.com\"]]x[[/a]] y",
                "<p><a href=\"https://example.com\">x</a> y</p>",
            ),
            (
                "[[a_ href=\"https://example.com\"]]x[[/a]]\ty",
                "<p><a href=\"https://example.com\">x</a> y</p>",
            ),
            (
                "[[a href=\"https://example.com\"]]x[[/a]] y",
                "<p><a href=\"https://example.com\">x</a> y</p>",
            ),
        ] {
            let mut preprocessed = source.to_owned();
            crate::preprocess_for_layout(&mut preprocessed, settings.layout);
            let tokens = crate::tokenize(&preprocessed);
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert_eq!(html, expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_scored_explicit_list_skips_preceding_line_break() {
        use crate::render::{Render, html::HtmlRender};

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = String::from("lead\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]");
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokens = crate::tokenize(&source);
        let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(!html.contains("<br />"), "{html}");
        assert!(html.contains("<ul>\n<li>a</li>\n</ul>"), "{html}");
    }

    #[test]
    fn structural_close_crossed_list_followers_cover_collapsible_and_div() {
        for (source, expected_elements) in [
            ("[[/collapsible]]\nnext", Elements::None),
            ("[[/collapsible]]\n\nnext", Element::LineBreak.into()),
        ] {
            let (tokens, page_info, mut settings) = parser_for(source);
            settings.layout = Layout::Wikidot;
            let mut parser = parser_at(&tokens, &page_info, &settings, 1);
            parser.set_pending_wikidot_collapsible_closer(true);
            parser.record_wikidot_cross_list_terminated_body();
            let mut deferred = None;
            let elements = try_consume_structural_close(&mut parser, &mut deferred)
                .expect("structural close should not fail")
                .expect("crossed collapsible close should consume");
            assert_eq!(elements, expected_elements, "{source}");
            assert!(!parser.pending_wikidot_collapsible_closer());
            assert!(!parser.wikidot_cross_list_terminated_body());
        }
        for (source, expected_elements) in [
            ("[[/div]]\nnext", Elements::None),
            ("[[/div]]\n\nnext", Element::LineBreak.into()),
        ] {
            let (tokens, page_info, mut settings) = parser_for(source);
            settings.layout = Layout::Wikidot;
            let mut parser = parser_at(&tokens, &page_info, &settings, 1);
            parser.set_pending_wikidot_div_closer(true);
            parser.record_wikidot_cross_list_terminated_body();
            let mut deferred = None;
            let elements = try_consume_structural_close(&mut parser, &mut deferred)
                .expect("structural close should not fail")
                .expect("crossed div close should consume");
            assert_eq!(elements, expected_elements, "{source}");
            assert!(!parser.pending_wikidot_div_closer());
            assert!(!parser.wikidot_cross_list_terminated_body());
        }
    }

    #[test]
    fn direct_consume_helpers_cover_guard_and_edge_branches() {
        let (tokens, page_info, settings) = parser_for("word");
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        assert!(matches!(
            try_consume_wikidot_block_anchor_or_star_fallback(&mut parser, Token::Other),
            Ok(None)
        ));
        assert_eq!(wikidot_divprefilter_bare_join("[[/div]][[div", 0), None);
        let mut url_extra = String::new();
        wikidot_absorb_adjacent_div_head(&mut url_extra, "[[span");
        assert_eq!(url_extra, "[[span");
        assert!(!spaced_dot_tail(b"x", 0));
        assert!(!spaced_dot_head(b".", 0));
        assert!(!spaced_dot_head(b".", 1));
        assert!(!wikidot_a2_crossed_direct_after_list("abc", 1));
        assert!(!wikidot_dangling_span_close_feeds_labelled_token("x", 0));
        assert!(!wikidot_dangling_span_close_bridges_invalid_anchor("x", 0));
        assert!(!wikidot_dangling_span_close_bridges_invalid_anchor(
            "[[/span]] [[#abc]]",
            0
        ));
        assert_eq!(wikidot_adjacent_link_div_head_after(" [[div", 0), None);
        let (line_tokens, line_info, line_settings) = parser_for("line\n");
        let line_parser = parser_at(&line_tokens, &line_info, &line_settings, 1);
        assert!(!wikidot_discarded_closer_has_same_line_remainder(
            &line_parser,
            0
        ));
        assert!(!discarded_row_tail_follows_list_item(&parser, 0));
        assert!(!wikidot_li_cross_tail_follows_crossed_div_or_collapsible(
            &parser,
            usize::MAX
        ));
        let (tokens, page_info, settings) = parser_for("[[/div]]");
        let parser = parser_at(&tokens, &page_info, &settings, 1);
        assert!(!wikidot_li_cross_tail_follows_crossed_div_or_collapsible(
            &parser, 8
        ));

        let (tokens, page_info, settings) = parser_for("word");
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        assert_eq!(step_over_wikidot_designated_end(&mut parser), None);
        let (tokens, page_info, settings) = parser_for("[[/");
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        assert_eq!(step_over_wikidot_designated_end(&mut parser), None);

        let (tokens, page_info, settings) = parser_for("x");
        let parser = parser_at(&tokens, &page_info, &settings, 1);
        assert!(!has_later_comma_run(&parser));
        let (tokens, page_info, settings) = parser_for("x");
        let parser = parser_at(&tokens, &page_info, &settings, 2);
        assert!(!has_later_comma_close(&parser));

        let (tokens, page_info, settings) = parser_for("");
        let parser = parser_at(&tokens, &page_info, &settings, 1);
        assert!(!wikidot_upcoming_explicit_list(&parser));
        assert!(!wikidot_upcoming_scored_explicit_list(&parser));
        let (tokens, page_info, settings) = parser_for("word");
        let parser = parser_at(&tokens, &page_info, &settings, 1);
        assert!(!wikidot_upcoming_explicit_list(&parser));
    }

    #[test]
    fn direct_shape_and_suffix_helpers_cover_missing_branches() {
        let (tokens, page_info, settings) = parser_for(" x");
        let parser = parser_at(&tokens, &page_info, &settings, 1);
        assert_eq!(
            render_interior_next_line_shape(&parser),
            RenderInteriorNext::Plain
        );
        let (tokens, page_info, settings) = parser_for("\n");
        let parser = parser_at(&tokens, &page_info, &settings, 1);
        assert_eq!(
            render_interior_next_line_shape(&parser),
            RenderInteriorNext::Blank
        );
        let base = crate::tokenize(" ");
        let tokens = base.tokens()[..2].to_vec();
        let tokenization = base.with_tokens(tokens);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let mut parser = parser;
        parser
            .step()
            .expect("whitespace token should follow input start");
        assert_eq!(
            render_interior_next_line_shape(&parser),
            RenderInteriorNext::Blank
        );
        assert!(!render_interior_plain_line_ahead(&parser));

        let (tokens, page_info, settings) = parser_for("----");
        let parser = parser_at(&tokens, &page_info, &settings, 1);
        assert!(!render_interior_plain_line_ahead(&parser));

        let (tokens, page_info, settings) = parser_for("abc");
        let parser = parser_at(&tokens, &page_info, &settings, 1);
        assert!(!render_interior_close_line_has_suffix(&parser, 0));
    }

    #[test]
    fn comma_run_subscript_direct_step_errors_cover_misses() {
        for source in [",,,", ",,,,", ",,,,,"] {
            let base = crate::tokenize(source);
            let tokens = base.tokens()[..2].to_vec();
            let tokenization = base.with_tokens(tokens);
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            parser
                .step()
                .expect("comma run token should follow input start");
            let result = try_consume_comma_run_subscript(&mut parser)
                .expect("comma run fallback should not error");
            assert!(result.item.is_none(), "{source}");
        }
    }

    #[test]
    fn spanned_iftags_and_crossed_tail_direct_helpers_cover_misses() {
        let (tokens, page_info, mut settings) = parser_for("a\n[[/iftags]]");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 2);
        let next_start = parser
            .look_ahead(0)
            .expect("closer token should follow line break")
            .span
            .start;
        parser.push_pending_iftags_end_swallow(next_start);
        let result = try_consume_line_break(&mut parser)
            .expect("pending swallow should not error")
            .expect("pending swallow should consume the break");
        assert_eq!(result.item, Elements::None);

        let (tokens, page_info, mut settings) = parser_for("word");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        assert!(
            try_consume_line_break(&mut parser)
                .expect("non-break token should not error")
                .is_none()
        );

        let (tokens, page_info, settings) = parser_for("\n\n");
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        let tail = wikidot_crossed_tail_elements(
            &mut parser,
            Some(crate::preproc::WikidotCrossedCloseSentinel::OlOpen),
        )
        .expect("paragraph tail should not error");
        assert!(tail.is_some());
    }

    #[test]
    fn line_break_equals_branch_covers_nonlegacy_whitespace_skip() {
        let (tokens, page_info, settings) = parser_for("a\n==== x");
        let mut parser = parser_at(&tokens, &page_info, &settings, 2);
        let result = try_consume_line_break(&mut parser)
            .expect("equals-line break should not error");
        assert!(result.is_some());
    }

    #[test]
    fn vanished_scored_div_and_adjacent_closes_cover_prefilter_paths() {
        let (tokens, page_info, mut settings) =
            parser_for("[[/div]]\n[[div_]]  \n  [[/div]]");
        settings.layout = Layout::Wikidot;
        let parser = parser_at(&tokens, &page_info, &settings, 4);
        assert!(wikidot_divprefilter_vanished_scored_div_break(&parser));

        let (tokens, page_info, mut settings) = parser_for("[[/div]][[div]]");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        let elements = try_consume_wikidot_adjacent_unmatched_closes_as_link(&mut parser)
            .expect("divprefilter join should not error")
            .expect("divprefilter join should return elements");
        assert!(matches!(elements, Elements::Single(Element::Text(_))));
    }

    #[test]
    fn spaced_unmatched_close_collapses_internal_whitespace() {
        let (tokens, page_info, mut settings) = parser_for("[[/ a  b]]");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        let elements = try_consume_wikidot_adjacent_unmatched_closes_as_link(&mut parser)
            .expect("spaced close should not error")
            .expect("spaced close should form a link");
        assert!(matches!(
            elements,
            Elements::Multiple(ref items)
                if items.iter().any(|item| matches!(
                    item,
                    Element::Link {
                        label: LinkLabel::TextPreservingNul(label),
                        ..
                    } if label.as_ref() == "a b"
                ))
        ));
    }

    #[test]
    fn direct_anchor_and_fake_link_branches_cover_remaining_guards() {
        let source = "[[#a b]";
        let base = crate::tokenize(source);
        let tokens = vec![
            ExtractedToken {
                token: Token::InputStart,
                slice: "",
                span: 0..0,
            },
            ExtractedToken {
                token: Token::LeftBlockAnchor,
                slice: "[[#",
                span: 0..3,
            },
            ExtractedToken {
                token: Token::Identifier,
                slice: "a",
                span: 3..4,
            },
            ExtractedToken {
                token: Token::Whitespace,
                slice: " ",
                span: 4..5,
            },
            ExtractedToken {
                token: Token::Identifier,
                slice: "b",
                span: 5..6,
            },
            ExtractedToken {
                token: Token::Other,
                slice: "x",
                span: 6..7,
            },
        ];
        let tokenization = base.with_tokens(tokens);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut parser = parser_at(&tokenization, &page_info, &settings, 1);
        assert!(matches!(
            try_consume_wikidot_parser_function_anchor_fallback(&mut parser),
            Ok(None)
        ));

        let base = crate::tokenize("abc");
        let tokens = vec![
            ExtractedToken {
                token: Token::InputStart,
                slice: "",
                span: 0..0,
            },
            ExtractedToken {
                token: Token::LeftBlockEnd,
                slice: "abc",
                span: 0..3,
            },
            ExtractedToken {
                token: Token::InputEnd,
                slice: "",
                span: 3..3,
            },
        ];
        let tokenization = base.with_tokens(tokens);
        let mut parser = parser_at(&tokenization, &page_info, &settings, 1);
        assert!(matches!(
            try_consume_wikidot_first_close_fake_link(&mut parser),
            Ok(None)
        ));

        let source = "[[/ div]] ab]";
        let base = crate::tokenize(source);
        let tokens = vec![
            ExtractedToken {
                token: Token::InputStart,
                slice: "",
                span: 0..0,
            },
            ExtractedToken {
                token: Token::LeftBlockEnd,
                slice: "[[/",
                span: 0..3,
            },
            ExtractedToken {
                token: Token::RuntimeText,
                slice: "div",
                span: 4..7,
            },
            ExtractedToken {
                token: Token::RightBracket,
                slice: "]",
                span: 7..8,
            },
            ExtractedToken {
                token: Token::InputEnd,
                slice: "",
                span: source.len()..source.len(),
            },
        ];
        let tokenization = base.with_tokens(tokens);
        let mut parser = parser_at(&tokenization, &page_info, &settings, 1);
        assert!(matches!(
            try_consume_wikidot_first_close_fake_link(&mut parser),
            Ok(None)
        ));

        let source = "[[/div]][[/ label ]";
        let (tokens, page_info, mut settings) = parser_for(source);
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        let elements = try_consume_wikidot_first_close_fake_link(&mut parser)
            .expect("adjacent fake link should not error")
            .expect("adjacent fake link should form");
        assert!(matches!(elements, Elements::Multiple(_)));
    }

    #[test]
    fn tag_closer_raw_shape_and_row_suffix_helpers_cover_variants() {
        assert!(wikidot_has_tag_closer_after("[[/div  ]]", 0, "div"));
        assert!(!wikidot_has_tag_closer_after("[[/div x", 0, "div"));
        assert!(!wikidot_has_tag_closer_after("[[/span]]", 0, "div"));
        let raw_lines = "@@@@\n@@@@\n@@@@\n";
        assert_eq!(
            wikidot_trailing_raw_shape(raw_lines, raw_lines.len()),
            WikidotTrailingRawShape::Other
        );
        let align = WikidotBlockCloseKind::Align {
            head: 0,
            crossed_blockquote: false,
            crossed_li_tail: false,
        };
        assert!(matches!(
            wikidot_row_suffix_cut(&align),
            RowSuffixCut::Align
        ));
        let bibliography =
            WikidotBlockCloseKind::BibliographyCrossed { head: 0, frames: 0 };
        assert!(matches!(
            wikidot_row_suffix_cut(&bibliography),
            RowSuffixCut::Div
        ));
        assert!(!wikidot_flat_align_crossed_blockquote("abc", 5, 2));
    }

    #[test]
    fn isolated_malformed_list_run_covers_consecutive_heads_and_step_errors() {
        let (tokens, page_info, mut settings) = parser_for("[[ul]]]\n[[ol]]]\ntext");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        let result = try_consume_isolated_malformed_list_run(&mut parser)
            .expect("consecutive malformed heads should engage the run")
            .expect("consecutive malformed heads should consume cleanly");
        assert!(matches!(result.item, Elements::Multiple(_)));

        // Truncating the token stream at every length drives each
        // defensive step-error return in the run consumer: inside the
        // head, after the head, and after the line break.
        for source in ["[[ul]]]", "[[ul]]]\n[[ol]]]"] {
            let base = crate::tokenize(source);
            for keep in 2..base.tokens().len() {
                let tokenization = base.with_tokens(base.tokens()[..keep].to_vec());
                let mut parser = parser_at(&tokenization, &page_info, &settings, 1);
                let _ = try_consume_isolated_malformed_list_run(&mut parser);
            }
        }
    }

    #[test]
    fn step_error_and_pending_swallow_fallthrough_cover_edge_lines() {
        let base = crate::tokenize("\n");
        let tokens = base.tokens()[..2].to_vec();
        let tokenization = base.with_tokens(tokens);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let parser = parser_at(&tokenization, &page_info, &settings, 1);
        assert_eq!(wikidot_plain_span_close_scored_span_sep(&parser), None);

        let (tokens, page_info, mut settings) = parser_for("a\n[[/iftags]]x");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 2);
        let next_start = parser
            .look_ahead(0)
            .expect("closer token should follow line break")
            .span
            .start;
        parser.push_pending_iftags_end_swallow(next_start);
        let _ = try_consume_line_break(&mut parser)
            .expect("fallthrough pending swallow should not error");

        let (tokens, page_info, settings) = parser_for("word");
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        parser.set_wikidot_iftags_resolved(true);
        assert!(try_consume_literal_wikidot_resolved_iftags_end(&mut parser).is_none());

        let base = crate::tokenize("x");
        let tokens = base.tokens()[..2].to_vec();
        let tokenization = base.with_tokens(tokens);
        let parser = parser_at(&tokenization, &page_info, &settings, 1);
        assert!(!has_later_comma_run(&parser));

        let (tokens, page_info, mut settings) =
            parser_for("[[ul]]\n[[li]]x[[/li]]\n[[/ul]]");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        let result = consume_past_iftags_end(&mut parser, true);
        assert!(result.is_ok());

        let (tokens, page_info, mut settings) = parser_for(": term\n: value");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        let result = consume_past_iftags_end(&mut parser, true);
        assert!(result.is_ok());
    }

    #[test]
    fn unmatched_inline_close_runtime_token_and_comma_edge_probe() {
        let source = "[[/span]] label]";
        let base = crate::tokenize(source);
        let tokens = vec![
            ExtractedToken {
                token: Token::InputStart,
                slice: "",
                span: 0..0,
            },
            ExtractedToken {
                token: Token::LeftBlockEnd,
                slice: "[[/",
                span: 0..3,
            },
            ExtractedToken {
                token: Token::Identifier,
                slice: "span",
                span: 3..7,
            },
            ExtractedToken {
                token: Token::RightBlock,
                slice: "]]",
                span: 7..9,
            },
            ExtractedToken {
                token: Token::Whitespace,
                slice: " ",
                span: 9..10,
            },
            ExtractedToken {
                token: Token::RuntimeText,
                slice: "label",
                span: 10..15,
            },
            ExtractedToken {
                token: Token::RightBracket,
                slice: "]",
                span: 15..16,
            },
            ExtractedToken {
                token: Token::InputEnd,
                slice: "",
                span: 16..16,
            },
        ];
        let tokenization = base.with_tokens(tokens);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut parser = parser_at(&tokenization, &page_info, &settings, 1);
        assert!(matches!(
            try_consume_wikidot_unmatched_inline_close_link(&mut parser),
            Ok(None)
        ));

        let (tokens, page_info, mut settings) = parser_for(",,,a ");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        let result = try_consume_comma_run_subscript(&mut parser)
            .expect("comma run probe should not error");
        let _ = result.item;
    }

    #[test]
    fn discarded_row_closer_tail_and_interior_chain_direct_paths() {
        let source = "* item\n[[/li]] tail";
        let (tokens, page_info, mut settings) = parser_for(source);
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 5);
        let position = parser.current().span_start();
        parser.push_wikidot_discarded_row_closer(position);
        let result = try_consume_discarded_row_closer(&mut parser);
        assert!(matches!(result, Some(Ok(_))));

        let (tokens, page_info, settings) = parser_for("alpha\nbeta");
        let mut parser = parser_at(&tokens, &page_info, &settings, 0);
        let mut errors = Vec::new();
        let chain = consume_render_interior_chain(&mut parser, &mut errors)
            .expect("interior chain should not error");
        assert!(chain.is_empty());
        assert!(errors.is_empty());

        let (tokens, page_info, settings) = parser_for("a \nb");
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        let mut errors = Vec::new();
        let chain = consume_render_interior_chain(&mut parser, &mut errors)
            .expect("interior chain with trailing space should not error");
        assert!(!chain.is_empty());

        let (tokens, page_info, settings) = parser_for("a\n \nb");
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        let mut errors = Vec::new();
        let chain = consume_render_interior_chain(&mut parser, &mut errors)
            .expect("interior chain with blank next line should not error");
        assert!(!chain.is_empty());

        let base = crate::tokenize("a\n");
        let tokens = vec![
            ExtractedToken {
                token: Token::InputStart,
                slice: "",
                span: 0..0,
            },
            ExtractedToken {
                token: Token::Identifier,
                slice: "a",
                span: 0..1,
            },
            ExtractedToken {
                token: Token::LineBreak,
                slice: "\n",
                span: 1..2,
            },
        ];
        let tokenization = base.with_tokens(tokens);
        let mut parser = parser_at(&tokenization, &page_info, &settings, 1);
        let mut errors = Vec::new();
        let chain = consume_render_interior_chain(&mut parser, &mut errors)
            .expect("interior chain ending at truncated break should not error");
        assert!(!chain.is_empty());
    }

    fn parser_at_with_limit<'r, 't>(
        tokenization: &'r crate::tokenizer::Tokenization<'t>,
        page_info: &'r PageInfo<'static>,
        settings: &'r WikitextSettings,
        steps: usize,
        limit: usize,
    ) -> Parser<'r, 't> {
        let mut parser = Parser::new_with_recursion_limit_and_user_info(
            tokenization,
            page_info,
            settings,
            limit,
            &crate::render::SHARED_HANDLE,
        );
        for _ in 0..steps {
            parser.step().expect("test token step should succeed");
        }
        parser
    }

    #[test]
    fn render_interior_chain_covers_multiple_and_error_paths() {
        let (tokens, page_info, mut settings) =
            parser_for("https://example.com/test. next\n");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        let mut errors = Vec::new();
        let chain = consume_render_interior_chain(&mut parser, &mut errors)
            .expect("multiple chain should not error");
        assert!(chain.len() > 1);
        assert!(errors.is_empty());

        let (tokens, page_info, settings) = parser_for("word");
        let mut parser = parser_at_with_limit(&tokens, &page_info, &settings, 1, 0);
        let mut errors = Vec::new();
        let chain = consume_render_interior_chain(&mut parser, &mut errors)
            .expect("recursion error should be recorded");
        assert!(chain.is_empty());
        assert_eq!(errors.len(), 1);
    }

    #[test]
    fn render_interior_close_step_error_and_structural_outer_div_close() {
        let source = "* \u{5b}\u{5b}div]]\nx\n\u{5b}\u{5b}/div]]   \n";
        let base = crate::tokenize(source);
        let closer = base
            .tokens()
            .iter()
            .rposition(|token| token.token == Token::LeftBlockEnd)
            .expect("closer token");
        let whitespace = closer + 3;
        let tokens = base.tokens()[..=whitespace].to_vec();
        let tokenization = base.with_tokens(tokens);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() != source.rfind("\u{5b}\u{5b}/div]]").unwrap()
        {
            parser.step().expect("step to render interior closer");
        }
        assert!(
            try_consume_wikidot_render_interior_close(&mut parser)
                .expect("render interior close should not error")
                .is_some()
        );

        for source in [
            "\u{5b}\u{5b}div]]\n* \u{5b}\u{5b}collapsible]]\n\u{5b}\u{5b}/=]]\n\u{5b}\u{5b}div]]x\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/collapsible]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div]]\n* \u{5b}\u{5b}collapsible]]\n\u{5b}\u{5b}/=]]\n\u{5b}\u{5b}div]]x\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/collapsible]]y\n\u{5b}\u{5b}/div]]",
        ] {
            let tokenization = crate::tokenize(source);
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            let closer = source
                .rfind("\u{5b}\u{5b}/collapsible]]")
                .expect("collapsible closer");
            while parser.current().span_start() != closer {
                parser.step().expect("step to collapsible closer");
            }
            let mut deferred = None;
            let result = try_consume_structural_close(&mut parser, &mut deferred)
                .expect("structural close should not error")
                .expect("outer div collapsible close should consume");
            assert_eq!(result, Elements::None);
        }
    }

    #[test]
    fn structural_close_fused_residual_and_adjacent_anchor_guards() {
        let source =
            "\u{5b}\u{5b}/span\u{5b}\u{5b}iftags +missing]]\u{5b}\u{5b}/iftags]]\n]]";
        let tokenization = crate::tokenize(source);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut parser = parser_at(&tokenization, &page_info, &settings, 1);
        assert!(
            parser
                .clone()
                .get_wikidot_end_block_with_residual()
                .is_err()
        );
        let mut probe = parser.clone();
        probe.get_end_block().expect("seamed block end");
        let end = probe.current().span_start();
        parser.note_fused_name_residual(end);
        let mut deferred = None;
        let result = try_consume_structural_close(&mut parser, &mut deferred)
            .expect("seamed close should not error");
        assert!(result.is_some());
        assert!(parser.fused_name_residual().is_none());

        let base = crate::tokenize("\u{5b}\u{5b}/ ");
        let tokens = vec![
            ExtractedToken {
                token: Token::InputStart,
                slice: "",
                span: 0..0,
            },
            ExtractedToken {
                token: Token::LeftBlockEnd,
                slice: "\u{5b}\u{5b}/",
                span: 0..3,
            },
            ExtractedToken {
                token: Token::Whitespace,
                slice: " ",
                span: 3..4,
            },
        ];
        let tokenization = base.with_tokens(tokens);
        let mut parser = parser_at(&tokenization, &page_info, &settings, 1);
        assert!(
            try_consume_wikidot_adjacent_unmatched_closes_as_link(&mut parser)
                .expect("truncated spaced close should not error")
                .is_none()
        );

        let (tokens, page_info, mut settings) =
            parser_for("\u{5b}\u{5b}/span]] \u{5b}\u{5b}# a b");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        assert!(
            try_consume_wikidot_adjacent_unmatched_closes_as_link(&mut parser)
                .expect("invalid anchor bridge should not error")
                .is_none()
        );

        let (tokens, page_info, mut settings) =
            parser_for("\u{5b}\u{5b}/div]] \u{5b}\u{5b}div class=\"x\"]]b");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        let elements = try_consume_wikidot_adjacent_unmatched_closes_as_link(&mut parser)
            .expect("adjacent div head should not error")
            .expect("adjacent div head should form link");
        assert!(matches!(elements, Elements::Multiple(_)));
    }

    #[test]
    fn structural_close_scored_div_align_residual_returns_literal() {
        let source = "> \u{5b}\u{5b}=]]\n> x\n\n> \u{5b}\u{5b}/=]]]";
        let tokenization = crate::tokenize(source);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let closer = source.rfind("\u{5b}\u{5b}/=]]]").expect("align closer");
        while parser.current().span_start() != closer {
            parser.step().expect("step to align closer");
        }
        parser.push_body_end_boundary(&["div"], false);
        parser.enter_wikidot_scored_div_direct_body(0, 0);
        let mut deferred = None;
        let elements = try_consume_structural_close(&mut parser, &mut deferred)
            .expect("align residual close should not error")
            .expect("align residual close should return literal");
        assert!(matches!(
            elements,
            Elements::Single(Element::Text(text)) if text.as_ref() == "\u{5b}\u{5b}/=]]]"
        ));
    }

    #[test]
    fn iftags_end_consumption_and_silent_li_close_branches() {
        let (tokens, page_info, mut settings) = parser_for("x");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at_with_limit(&tokens, &page_info, &settings, 1, 0);
        let error = consume_past_iftags_end(&mut parser, false)
            .expect_err("recursion failure should propagate");
        assert_eq!(error.kind(), ParseErrorKind::RecursionDepthExceeded);

        let (tokens, page_info, mut settings) =
            parser_for("x\n\u{5b}\u{5b}iftags +missing]]body\u{5b}\u{5b}/iftags]]\ntail");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 3);
        let success = consume_past_iftags_end(&mut parser, true)
            .expect("hidden iftags consumption should succeed");
        assert!(success.paragraph_split.is_some());

        let source = "\u{5b}\u{5b}/li]]\n\n\n";
        let base = crate::tokenize(source);
        let tokens = vec![
            ExtractedToken {
                token: Token::InputStart,
                slice: "",
                span: 0..0,
            },
            ExtractedToken {
                token: Token::LeftBlockEnd,
                slice: "\u{5b}\u{5b}/",
                span: 0..3,
            },
            ExtractedToken {
                token: Token::Identifier,
                slice: "li",
                span: 3..5,
            },
            ExtractedToken {
                token: Token::RightBlock,
                slice: "]]",
                span: 5..7,
            },
            ExtractedToken {
                token: Token::LineBreak,
                slice: "\n",
                span: 7..8,
            },
            ExtractedToken {
                token: Token::ParagraphBreak,
                slice: "\n\n",
                span: 8..10,
            },
            ExtractedToken {
                token: Token::InputEnd,
                slice: "",
                span: 10..10,
            },
        ];
        let tokenization = base.with_tokens(tokens);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("left block end");
        parser.push_wikidot_li_collect(None);
        parser.set_wikidot_li_stream(
            vec![crate::parsing::parser::WikidotLiHead { pos: 0, depth: 1 }],
            vec![crate::parsing::parser::WikidotLiClose {
                pos: 0,
                depth: 2,
                paired: Some(0),
                prev_paired: None,
            }],
        );
        parser.shared.store.memos.borrow_mut().wikidot_li_cross_scan =
            Some(crate::parsing::parser::block_pairs::WikidotLiCrossScan {
                tail_li_close: Some(0),
                ..Default::default()
            });
        let result = try_consume_wikidot_li_listbody_silent_close(&mut parser)
            .expect("silent close should return")
            .expect("silent close should consume");
        assert_eq!(result.item, Elements::None);
        assert_eq!(parser.current().token, Token::InputEnd);
    }

    #[test]
    fn discarded_row_closer_tail_and_row_absorb_whitespace_branch() {
        let (tokens, page_info, mut settings) =
            parser_for("* item\n\u{5b}\u{5b}/li]] tail");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 5);
        let position = parser.current().span_start();
        parser.push_wikidot_discarded_row_closer(position);
        let result = try_consume_discarded_row_closer(&mut parser)
            .expect("discarded row closer should not error")
            .expect("discarded row closer should consume");
        assert!(matches!(result.item, Elements::Multiple(_)));

        let (tokens, page_info, mut settings) = parser_for("* item\n\u{5b}\u{5b}/li]]\n");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("step to li closer");
        }
        let position = parser.current().span_start();
        parser.push_wikidot_discarded_row_closer(position);
        let result = try_consume_discarded_row_closer(&mut parser)
            .expect("empty discarded row tail should not error")
            .expect("empty discarded row tail should consume");
        assert_eq!(result.item, Elements::None);

        let source = "* item\n\u{5b}\u{5b}/li]] x";
        let base = crate::tokenize(source);
        let tokens = vec![
            ExtractedToken {
                token: Token::InputStart,
                slice: "",
                span: 0..0,
            },
            ExtractedToken {
                token: Token::BulletItem,
                slice: "*",
                span: 0..1,
            },
            ExtractedToken {
                token: Token::Whitespace,
                slice: " ",
                span: 1..2,
            },
            ExtractedToken {
                token: Token::Identifier,
                slice: "item",
                span: 2..6,
            },
            ExtractedToken {
                token: Token::LineBreak,
                slice: "\n",
                span: 6..7,
            },
            ExtractedToken {
                token: Token::LeftBlockEnd,
                slice: "\u{5b}\u{5b}/",
                span: 7..10,
            },
            ExtractedToken {
                token: Token::Identifier,
                slice: "li",
                span: 10..12,
            },
            ExtractedToken {
                token: Token::RightBlock,
                slice: "]]",
                span: 12..14,
            },
            ExtractedToken {
                token: Token::Whitespace,
                slice: " ",
                span: 14..15,
            },
            ExtractedToken {
                token: Token::GeneratedPageLink,
                slice: "",
                span: 15..15,
            },
            ExtractedToken {
                token: Token::Identifier,
                slice: "x",
                span: 15..16,
            },
            ExtractedToken {
                token: Token::InputEnd,
                slice: "",
                span: 16..16,
            },
        ];
        let tokenization = base.with_tokens(tokens);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("step to discarded li closer");
        }
        parser.push_wikidot_discarded_row_closer(7);
        let result = try_consume_discarded_row_closer(&mut parser)
            .expect("empty-slice discarded tail should not error")
            .expect("empty-slice discarded tail should consume");
        assert!(matches!(result.item, Elements::Multiple(_)));

        let (tokens, page_info, mut settings) = parser_for("\u{5b}\u{5b}/div]]   \nnext");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        parser.set_wikidot_row_absorb_div_close(true);
        assert!(
            try_consume_wikidot_row_absorb_div_close(&mut parser)
                .expect("row absorb should not error")
                .is_ok()
        );
    }

    #[test]
    fn comma_run_subscript_valid_close_and_errors_cover_remaining_branches() {
        let (tokens, page_info, mut settings) = parser_for(",,,x ,,,");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        let result = try_consume_comma_run_subscript(&mut parser)
            .expect("comma run should not error");
        assert!(result.item.is_some());

        let (tokens, page_info, mut settings) = parser_for(",,x\x0c,,,");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        let result = try_consume_comma_run_subscript(&mut parser)
            .expect("bare comma close should not error");
        assert!(result.item.is_none(), "{:?}", result.item);

        let (tokens, page_info, mut settings) = parser_for(",,,x ,,,");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at_with_limit(&tokens, &page_info, &settings, 1, 0);
        let result = try_consume_comma_run_subscript(&mut parser)
            .expect("comma body recursion error should fall back");
        assert!(result.item.is_none());

        let source = ",,,x,,,";
        let base = crate::tokenize(source);
        let tokens = vec![
            ExtractedToken {
                token: Token::InputStart,
                slice: "",
                span: 0..0,
            },
            ExtractedToken {
                token: Token::Other,
                slice: &source[0..3],
                span: 0..3,
            },
            ExtractedToken {
                token: Token::Identifier,
                slice: &source[4..5],
                span: 4..5,
            },
            ExtractedToken {
                token: Token::Other,
                slice: &source[4..7],
                span: 0..3,
            },
            ExtractedToken {
                token: Token::InputEnd,
                slice: "",
                span: 7..7,
            },
        ];
        let tokenization = base.with_tokens(tokens);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("comma run");
        let result = try_consume_comma_run_subscript(&mut parser)
            .expect("zero-start comma close should complete");
        assert!(result.item.is_some());
    }

    #[test]
    fn comma_run_consumes_multiple_item_and_space_guard_false() {
        let (tokens, page_info, mut settings) = parser_for(",,,x @@a,,,b@@ ");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        let result = try_consume_comma_run_subscript(&mut parser)
            .expect("comma run with raw multiple should not error");
        assert!(result.item.is_none());
    }

    #[test]
    fn fused_span_close_and_bibliography_split_closer_guards() {
        let source = "\u{5b}\u{5b}/span]]x";
        let base = crate::tokenize(source);
        let tokens = vec![
            ExtractedToken {
                token: Token::InputStart,
                slice: "",
                span: 0..0,
            },
            ExtractedToken {
                token: Token::LeftBlockEnd,
                slice: "\u{5b}\u{5b}/",
                span: 0..3,
            },
            ExtractedToken {
                token: Token::Identifier,
                slice: "span",
                span: 3..7,
            },
            ExtractedToken {
                token: Token::RightBlock,
                slice: "]]",
                span: 7..9,
            },
            ExtractedToken {
                token: Token::Identifier,
                slice: "x",
                span: 0..1,
            },
            ExtractedToken {
                token: Token::InputEnd,
                slice: "",
                span: 10..10,
            },
        ];
        let tokenization = base.with_tokens(tokens);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("left block end");
        parser.enter_wikidot_span_body(false);
        assert!(
            try_consume_wikidot_fused_span_close_then_table_column(&mut parser)
                .expect("fused span guard should not error")
                .is_none()
        );

        let source = "\u{5b}\u{5b}/bibliography]]";
        let base = crate::tokenize(source);
        let tokens = vec![
            ExtractedToken {
                token: Token::InputStart,
                slice: "",
                span: 0..0,
            },
            ExtractedToken {
                token: Token::LeftBlockEnd,
                slice: "\u{5b}\u{5b}/",
                span: 0..3,
            },
            ExtractedToken {
                token: Token::Identifier,
                slice: "bibliography",
                span: 3..15,
            },
        ];
        let tokenization = base.with_tokens(tokens);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("left block end");
        parser.set_bibliography_split_tail(true);
        assert!(try_consume_bibliography_split_closer(&mut parser).is_none());
    }

    #[test]
    fn crossed_ol_tail_remainder_zero_progress_and_error_paths() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for (source, steps, fused) in [
            ("\u{5b}\u{5b}li]]", 1, true),
            ("\u{5b}\u{5b}/div]]", 1, true),
            ("\u{5b}\u{5b}/div]]x", 1, false),
            ("\u{5b}\u{5b}/li]]", 1, true),
            ("x", 1, true),
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            for _ in 0..steps {
                parser.step().expect("step to target token");
            }
            let position = if fused {
                parser.current().span_start()
            } else {
                source.rfind('x').expect("x token")
            };
            parser.note_fused_name_residual(position);
            let result = wikidot_crossed_ol_tail_remainder(&mut parser)
                .expect("remainder should complete");
            assert!(!result.0.is_empty() || source == "\u{5b}\u{5b}/div]]x");
        }

        let tokenization = crate::tokenize("\u{5b}\u{5b}/ol]]x");
        let mut parser = parser_at_with_limit(&tokenization, &page_info, &settings, 1, 0);
        parser.shared.store.memos.borrow_mut().wikidot_li_cross_scan =
            Some(crate::parsing::parser::block_pairs::WikidotLiCrossScan {
                redundant: std::iter::once(0).collect(),
                tail_ol_close: Some(0),
                ..Default::default()
            });
        let result = try_consume_wikidot_li_cross_redundant_close(&mut parser)
            .expect("redundant close should return")
            .expect_err("remainder error should propagate");
        assert_eq!(result.kind(), ParseErrorKind::RecursionDepthExceeded);
    }

    #[test]
    fn comma_run_zero_progress_and_step_error_tail_paths() {
        let (tokens, page_info, mut settings) = parser_for(",,,x ,,,");
        settings.layout = Layout::Wikidot;
        let mut parser = parser_at(&tokens, &page_info, &settings, 1);
        parser.note_fused_name_residual(0);
        let result = try_consume_comma_run_subscript(&mut parser)
            .expect("zero progress comma body should fall back");
        assert!(result.item.is_none());

        let source = ",,,x,,,";
        let base = crate::tokenize(source);
        let mut tokens = base.tokens().to_vec();
        tokens.pop();
        let tokenization = base.with_tokens(tokens);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("comma run");
        let result = try_consume_comma_run_subscript(&mut parser)
            .expect("truncated comma close should fall back");
        assert!(result.item.is_none());

        let source = ",,,x,,,,,y,,,";
        let base = crate::tokenize(source);
        let mut tokens = base.tokens().to_vec();
        tokens.pop();
        let tokenization = base.with_tokens(tokens);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("comma run");
        let result = try_consume_comma_run_subscript(&mut parser)
            .expect("reopened comma run should complete");
        assert!(result.item.is_some());
    }
}

#[cfg(all(test, feature = "html"))]
mod refcorr157_i300_tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn render_wikidot(raw_source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = raw_source.to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn i300_crossed_div_ol_scored_li_newline_emits_br_and_unclosed_ul() {
        let html = render_wikidot("[[div]]\n[[ol_]]\n[[li]]x[[/div]]\n[[/li]]\n[[/ol]]");
        assert_eq!(html, "<div><ol>\n<li>x</li>\n</ol></div><br />\n<ul>\n");
    }

    #[test]
    fn i300_crossed_div_ol_scored_li_no_newline_emits_unclosed_ul() {
        let html = render_wikidot("[[div]]\n[[ol_]]\n[[li]]x[[/div]][[/li]]\n[[/ol]]");
        assert_eq!(html, "<div><ol>\n<li>x</li>\n</ol></div>\n<ul>\n");
    }

    #[test]
    fn i300_crossed_div_unscored_ul_emits_two_breaks() {
        let html = render_wikidot("[[div]]\n[[ul]]\n[[li]]x[[/div]]\n[[/li]]\n[[/ul]]");
        assert_eq!(html, "<div><ul>\n<li>x</li>\n</ul></div><br />\n<br />\n");
    }

    #[test]
    fn refcorr52_vb04_stray_div_before_paired_attributed_div_stays_literal() {
        let html = render_wikidot("[[/div]] [[div class=\"x\"]]\nx\n[[/div]]");
        assert!(
            html.contains("[[/div]]"),
            "expected literal stray div closer: {html}"
        );
        assert!(
            html.contains("<div class=\"x\">") && html.contains("<p>x</p></div>"),
            "expected paired attributed div to open cleanly: {html}"
        );
        assert!(
            !html.contains("<a "),
            "paired attributed div must not be swallowed into a fake link: {html}"
        );
    }

    #[test]
    fn refcorr51_s18_stray_div_before_unpaired_attributed_div_forms_link() {
        let html = render_wikidot("[[/div]] [[div class=\"x\"]]b");
        assert_eq!(
            html,
            "<p>[<a href=\"/div]][[div\">class=&quot;x&quot;</a>]b</p>"
        );
    }

    #[test]
    fn refcorr51_s07_stray_span_before_unclosed_span_forms_link() {
        let html = render_wikidot("[[/span]] [[span]]b");
        assert_eq!(html, "<p>[<a href=\"/span]]\">[[span</a>]b</p>");
    }

    #[test]
    fn refcorr51_s07_stray_span_before_closed_span_stays_literal() {
        let html = render_wikidot("[[/span]] [[span]]a[[/span]]");
        assert_eq!(html, "<p>[[/span]] <span>a</span></p>");
    }

    #[test]
    fn refcorr51_s07_stray_span_before_unclosed_attributed_span_forms_link() {
        let html = render_wikidot("[[/span]] [[span class=\"x\"]]b");
        assert_eq!(
            html,
            "<p>[<a href=\"/span]]\">[[span class=&quot;x&quot;</a>]b</p>"
        );
    }

    #[test]
    fn refcorr108_112_consume_anchor_span_and_empty_ul_parity() {
        for (source, expected) in [
            (
                "[[#ifepr 1 == 1 | [[[page|# ]]]",
                "<p>[[#ifepr 1 == 1 | <a href=\"/page\">#</a></p>",
            ),
            (
                "[[#ifepr 1 == 1 | [[[page|# ]]] ]",
                "<p>[[#ifepr 1 == 1 | <a href=\"/page\">#</a> ]</p>",
            ),
            (
                "[[#ifepr 1 == 1 | [[[page|# ]",
                "<p>[<a href=\"#ifepr\">1 == 1 | [[[page|#</a></p>",
            ),
            ("[[/span_]] --]", "<p>[<a href=\"/span_]]\">--</a></p>"),
            (
                "[[span_]]x[[/span_]] --]",
                "<p>[[span_]]x[<a href=\"/span_]]\">--</a></p>",
            ),
            ("[[/span_]]", "<p>[[/span_]]</p>"),
            (
                "[[span[[/span]] | [[ul]][[/ul]] ]]",
                "<p>[[span[[/span]] |</p>\n]]",
            ),
            (
                "[[span[[/span]] | [[ol]][[/ol]] ]]",
                "<p>[[span[[/span]] |</p>\n]]",
            ),
            (
                "[[span[[/span]] | [[ul]]",
                "<p>[[span[<a href=\"/span]]\">| [[ul</a>]</p>",
            ),
        ] {
            assert_eq!(render_wikidot(source), expected, "{source}");
        }
    }

    #[test]
    fn wikidot_multibyte_utf8_suffix_and_prefix_checks_do_not_panic() {
        for source in [
            // note.rs: `[[note]]\n[[あ...` where byte 5 is a char boundary and byte 4 is mid-char
            "[[note]]\n[[あ[[/a]]\n[[/note]]",
            "[[note]]\n[[あいうえお\n[[/note]]",
            // bibliography.rs: CJK prose before `[[bibliography]]` where len - 7 is mid-char
            "日本語のテキスト。\n[[bibliography]]\n: ref : 参考文献\n[[/bibliography]]",
            // table.rs: CJK prose in trailing row / block closer checks (len - 9 / len - 10)
            "[[table]][[row]][[cell]]日本語のテキスト[[/cell]][[/row]][[row]]日本語のテキスト[[/row]][[/table]]",
            "[[table]][[row]]日本語のテキスト[[/row]][[/table]]",
            // footnote.rs: `[[` followed by CJK crossing byte 8
            "[[footnote]]前文[[あいうえおかきく[[/footnote]]",
            // blockquote.rs: CJK text inside hoisted explicit-li checks
            "> [[li]]日本語のテキスト\n> 次行",
            // consume.rs: CJK prose before list/div/collapsible breach checks (len - 7 / 8 / 16)
            "[[ul]][[li]]日本語のテキスト[[/div]]\n[[/li]][[/ul]]",
            "[[collapsible show=\"開く\" hide=\"閉じる\"]]日本語のテキスト[[/collapsible]]\n[[/li]]",
            // link_triple.rs: multibyte triple-link slug normalization
            "[[[あいうえお:日本語ページ]]]",
        ] {
            let rendered = render_wikidot(source);
            assert!(!rendered.is_empty(), "empty render for {source}");
        }
    }

    #[test]
    fn wikidot_comma_run_subscript_space_guard_and_table_boundary() {
        assert_eq!(
            render_wikidot(",,a ,, ,,b ,,,"),
            "<p><sub>a ,, ,,b ,</sub></p>"
        );
        assert_eq!(
            render_wikidot(",, a ,, ,,b ,,,"),
            "<p>,, a ,, <sub>b ,</sub></p>"
        );
        assert_eq!(
            render_wikidot("|| ,,|| ,,, ||"),
            "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n<td>,</td>\n</tr>\n</table>"
        );
    }

    #[test]
    fn join_close_link_url_and_recursion_depth_propagation() {
        assert_eq!(super::join_close_link_url("[[/div]]", ""), "/div]]");
        assert_eq!(super::join_close_link_url("[[/div]]", "/x"), "/div]]/x");
        assert!(super::propagate_recursion_depth_error(&[]).is_ok());
        let tokenization = crate::tokenize("x");
        let error = super::ParseError::new(
            super::ParseErrorKind::RecursionDepthExceeded,
            super::RULE_FALLBACK,
            &tokenization.tokens()[0],
        );
        assert_eq!(
            super::propagate_recursion_depth_error(std::slice::from_ref(&error))
                .map_err(|e| e.kind()),
            Err(super::ParseErrorKind::RecursionDepthExceeded),
        );
        let mut output = Vec::new();
        let mut errors = Vec::new();
        super::append_render_interior_chain_result(
            &mut output,
            &mut errors,
            Ok(vec![super::Element::LineBreak]),
        );
        super::append_render_interior_chain_result(&mut output, &mut errors, Err(error));
        assert_eq!(output.len(), 1);
        assert_eq!(errors.len(), 1);
    }
}
