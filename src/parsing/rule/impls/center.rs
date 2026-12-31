/*
 * parsing/rule/impls/center.rs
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
use crate::parsing::collect::QuoteBodyCursorInstallation;
use crate::parsing::parser::block_pairs::WikidotBlockKind;
use crate::parsing::wikidot_scored::line_joins_scored_closer;
use crate::tree::{Alignment, AttributeMap, Container, PartialElement};

pub const RULE_CENTER: Rule = Rule {
    name: "center",
    position: LineRequirement::StartOfLine,
    try_consume_fn,
};

fn step_expected<'r, 't>(
    parser: &mut Parser<'r, 't>,
    token: Token,
) -> Result<(), ParseError> {
    let current = parser.current().token;
    if current != token {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    parser.step()?;
    Ok(())
}

fn wikidot_self_removing_run_body(parser: &Parser<'_, '_>, from: usize) -> bool {
    let Some(body_source) = parser.full_text().inner().get(from..) else {
        return false;
    };
    let end = body_source.find(['\n', '\r']).unwrap_or(body_source.len());
    matches!(&body_source[..end], "****" | "@@@@" | "____")
}

fn wikidot_leading_padding_only_monospace(parser: &Parser<'_, '_>, start: usize) -> bool {
    let Some(rest) = parser.full_text().inner().get(start..) else {
        return false;
    };
    let Some(rest) = rest.strip_prefix("{{") else {
        return false;
    };
    let padding_len = rest
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    padding_len != 0 && rest[padding_len..].starts_with("}}")
}

fn wikidot_footnote_close_on_center_text_line(parser: &Parser<'_, '_>) -> bool {
    const CLOSE: &str = "[[/footnote]]";

    let source = parser.full_text().inner();
    let Some(rest) = source.get(parser.current().span_start()..) else {
        return false;
    };
    let end = rest.find(['\n', '\r']).unwrap_or(rest.len());
    let line = &rest[..end];
    let Some(after_marker) = line.strip_prefix('=') else {
        return false;
    };
    let Some(text) = after_marker
        .strip_prefix(' ')
        .or_else(|| after_marker.strip_prefix('\t'))
    else {
        return false;
    };
    let Some(close) = text.find(CLOSE) else {
        return false;
    };
    text[..close].chars().any(|ch| !ch.is_ascii_whitespace())
        && text[close + CLOSE.len()..]
            .bytes()
            .all(|byte| matches!(byte, b' ' | b'\t'))
}

fn wikidot_vertical_whitespace_before_unlabeled_footnote(
    parser: &Parser<'_, '_>,
) -> bool {
    let source = parser.full_text().inner();
    let mut end = parser.current().span_start();
    let mut saw_control = false;
    while matches!(source.as_bytes().get(end), Some(0x0b | 0x0c)) {
        end += 1;
        saw_control = true;
    }
    saw_control
        && source[end..]
            .get(.."[[footnote]]".len())
            .is_some_and(|head| head.eq_ignore_ascii_case("[[footnote]]"))
}

fn wikidot_opener_ends_line(line: &str, name: &str, scored: bool) -> bool {
    let line = line.trim_end_matches([' ', '\t']);
    let Some(head) = line.strip_suffix("]]") else {
        return false;
    };
    let Some(open) = head.rfind("[[") else {
        return false;
    };
    let inner = &head[open + 2..];
    let name_len = name.len() + usize::from(scored);
    if inner.len() < name_len
        || !inner
            .get(..name.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(name))
    {
        return false;
    }
    if scored && inner.as_bytes().get(name.len()) != Some(&b'_') {
        return false;
    }
    let suffix = &inner[name_len..];
    suffix.is_empty()
        || suffix
            .bytes()
            .next()
            .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
            && suffix.bytes().any(|byte| !matches!(byte, b' ' | b'\t'))
}

fn wikidot_previous_line_bounds(
    source: &str,
    line_start: usize,
) -> Option<(usize, usize)> {
    if line_start == 0 || source.as_bytes().get(line_start - 1) != Some(&b'\n') {
        return None;
    }
    let mut end = line_start - 1;
    if end > 0 && source.as_bytes().get(end - 1) == Some(&b'\r') {
        end -= 1;
    }
    let start = source[..end].rfind('\n').map_or(0, |newline| newline + 1);
    Some((start, end))
}

fn wikidot_previous_line(source: &str, line_start: usize) -> Option<&str> {
    let (start, end) = wikidot_previous_line_bounds(source, line_start)?;
    Some(&source[start..end])
}

fn wikidot_list_item_scaffold_suppresses_center_line(
    source: &str,
    line_start: usize,
) -> bool {
    let mut cursor = line_start;
    while let Some((start, end)) = wikidot_previous_line_bounds(source, cursor) {
        let line = &source[start..end];
        if line.is_empty() {
            cursor = start;
            continue;
        }
        let trailing_space = matches!(line.as_bytes().last(), Some(b' ' | b'\t'));
        return wikidot_opener_ends_line(line, "li", false) && !trailing_space;
    }
    false
}

fn wikidot_advanced_table_cell_has_blank_line_ahead(source: &str, from: usize) -> bool {
    let bytes = source.as_bytes();
    let mut index = from;
    let mut depth = 0usize;
    while index < bytes.len() {
        if depth == 0 && bytes[index] == b'\n' && bytes.get(index + 1) == Some(&b'\n') {
            return true;
        }
        if bytes[index] == b'[' && bytes.get(index + 1) == Some(&b'[') {
            let rest = &source[index + 2..];
            if let Some(end_offset) = rest.find("]]") {
                let inner = &rest[..end_offset];
                if let Some(close_name) = inner.strip_prefix('/') {
                    let close_name = close_name.trim_end_matches([' ', '\t']);
                    if close_name.eq_ignore_ascii_case("cell")
                        || close_name.eq_ignore_ascii_case("hcell")
                    {
                        if depth == 0 {
                            return false;
                        }
                        depth -= 1;
                        index += 2 + end_offset + 2;
                        continue;
                    }
                } else {
                    let open_name = inner
                        .split(|ch: char| ch.is_ascii_whitespace())
                        .next()
                        .unwrap_or("");
                    if open_name.eq_ignore_ascii_case("cell")
                        || open_name.eq_ignore_ascii_case("hcell")
                    {
                        depth += 1;
                        index += 2 + end_offset + 2;
                        continue;
                    }
                }
            }
        }
        index += 1;
    }
    false
}

fn wikidot_advanced_table_cell_suppresses_center_line(
    source: &str,
    line_start: usize,
) -> bool {
    let immediately_after_opener = source.get(..line_start).is_some_and(|prefix| {
        wikidot_opener_ends_line(prefix, "cell", false)
            || wikidot_opener_ends_line(prefix, "hcell", false)
    }) || wikidot_previous_line(source, line_start)
        .is_some_and(|previous| {
            wikidot_opener_ends_line(previous, "cell", false)
                || wikidot_opener_ends_line(previous, "hcell", false)
        });
    immediately_after_opener
        && !wikidot_advanced_table_cell_has_blank_line_ahead(source, line_start)
}

fn wikidot_center_line_suppressed_after_scaffold(parser: &Parser<'_, '_>) -> bool {
    if !parser.settings().layout.legacy() {
        return false;
    }
    let source = parser.full_text().inner();
    let Some(previous) = wikidot_previous_line(source, parser.current().span_start())
    else {
        return false;
    };
    (parser.wikidot_in_scored_div_direct_body()
        && wikidot_opener_ends_line(previous, "div", true))
        || (parser.wikidot_li_inside_item_body()
            && wikidot_list_item_scaffold_suppresses_center_line(
                source,
                parser.current().span_start(),
            ))
}

fn wikidot_center_line_followed_by_list_item_close(
    source: &str,
    line_start: usize,
) -> bool {
    let bytes = source.as_bytes();
    let mut line_end = line_start;
    while line_end < bytes.len() && !matches!(bytes[line_end], b'\r' | b'\n') {
        line_end += 1;
    }
    let mut next = line_end;
    if bytes.get(next) == Some(&b'\r') {
        next += 1;
    }
    if bytes.get(next) == Some(&b'\n') {
        next += 1;
    }
    while matches!(bytes.get(next), Some(b' ' | b'\t')) {
        next += 1;
    }
    source.get(next..).is_some_and(|tail| {
        tail.as_bytes()
            .get(..7)
            .is_some_and(|head| head.eq_ignore_ascii_case(b"[[/li]]"))
    })
}

fn wikidot_center_line_enclosing_div_close<'r, 't>(
    parser: &Parser<'r, 't>,
) -> Option<usize> {
    let line_start = parser.current().span_start();
    let source = parser.full_text().inner();
    let line_end = source[line_start..]
        .find(['\n', '\r'])
        .map_or(source.len(), |offset| line_start + offset);
    if !source[line_start..line_end].contains("[[/") {
        return None;
    }
    let mut scan = parser.clone();
    if scan.current().token == Token::Equals
        && scan.step().is_ok()
        && scan.current().token == Token::Whitespace
    {
        let _ = scan.step();
    }
    while scan.current().span_start() < line_end {
        match scan.current().token {
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => return None,
            Token::LeftBlockEnd => {
                let closer_byte = scan.current().span_start();
                let mut end_probe = scan.clone();
                if let Ok(raw_name) = end_probe.get_end_block() {
                    let bare = raw_name.strip_suffix('_').unwrap_or(raw_name.as_ref());
                    if (bare.eq_ignore_ascii_case("li")
                        && parser.wikidot_li_inside_item_body())
                        || (bare.eq_ignore_ascii_case("div")
                            && parser.wikidot_in_scored_div_direct_body())
                    {
                        return Some(closer_byte);
                    }
                }
                if let Some(pair) = parser.wikidot_block_pair_at_closer_byte(closer_byte)
                    && pair.kind == WikidotBlockKind::Div
                    && pair.head_byte < line_start
                {
                    return Some(closer_byte);
                }
            }
            _ => {}
        }
        if scan.step().is_err() {
            return None;
        }
    }
    None
}

fn wikidot_center_line_paired_close(parser: &Parser<'_, '_>) -> Option<usize> {
    if !parser.settings().layout.legacy() {
        return None;
    }
    let line_start = parser.current().span_start();
    let line = parser.full_text().inner()[line_start..]
        .split(['\n', '\r'])
        .next()?;
    let closer_byte = line_start + line.rfind("[[/")?;
    parser
        .wikidot_block_pair_at_closer_byte(closer_byte)
        .filter(|pair| {
            pair.head_byte < line_start
                && matches!(
                    pair.kind,
                    WikidotBlockKind::Div
                        | WikidotBlockKind::AlignCenter
                        | WikidotBlockKind::AlignRight
                        | WikidotBlockKind::AlignLeft
                        | WikidotBlockKind::AlignJustify
                )
        })
        .map(|_| closer_byte)
}

fn find_ascii_case_insensitive(source: &str, needle: &str, from: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let needle = needle.as_bytes();
    if needle.is_empty() || from > bytes.len() || bytes.len() - from < needle.len() {
        return None;
    }
    (from..=bytes.len() - needle.len())
        .find(|&index| bytes[index..index + needle.len()].eq_ignore_ascii_case(needle))
}

fn wikidot_div_opener_event_end(source: &str, start: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut index = start + 5;
    if bytes.get(index) == Some(&b'_') {
        index += 1;
    }
    if !source
        .get(index..)
        .is_some_and(|tail| tail.starts_with("]]"))
        && !matches!(bytes.get(index), Some(b' ' | b'\t' | b'\n' | b'\r'))
    {
        return None;
    }
    let mut search = index;
    while let Some(offset) = source.get(search..)?.find("]]") {
        let candidate = search + offset;
        let mut after = candidate + 2;
        while bytes.get(after) == Some(&b' ') {
            after += 1;
        }
        if bytes.get(after) == Some(&b'\n') {
            return Some(after + 1);
        }
        if bytes.get(after) == Some(&b'\r') && bytes.get(after + 1) == Some(&b'\n') {
            return Some(after + 2);
        }
        search = candidate + 2;
    }
    None
}

fn find_matching_wikidot_div_closer(source: &str, from: usize) -> Option<usize> {
    let mut depth = 1usize;
    let mut position = from;
    while position < source.len() {
        let opener = find_ascii_case_insensitive(source, "[[div", position);
        let closer = find_ascii_case_insensitive(source, "[[/div]]", position);
        match (opener, closer) {
            (Some(open), Some(close)) if open < close => {
                match wikidot_div_opener_event_end(source, open) {
                    Some(end) => {
                        depth += 1;
                        position = end;
                    }
                    None => position = open + 5,
                }
            }
            (_, Some(close)) => {
                depth -= 1;
                if depth == 0 {
                    return Some(close);
                }
                position = close + "[[/div]]".len();
            }
            (Some(open), None) => match wikidot_div_opener_event_end(source, open) {
                Some(end) => {
                    depth += 1;
                    position = end;
                }
                None => position = open + 5,
            },
            (None, None) => return None,
        }
    }
    None
}

fn php_stripslashes(value: &str) -> String {
    let mut result = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some(escaped) => result.push(escaped),
                None => result.push('\\'),
            }
        } else {
            result.push(ch);
        }
    }
    result
}

fn php_div_get_attrs(text: &str) -> Vec<(String, String)> {
    fn trim_mask(ch: char) -> bool {
        matches!(ch, ' ' | '\t' | '\n' | '\r' | '\0' | '\u{b}')
    }
    let mut attrs: Vec<(String, String)> = Vec::new();
    let mut key = String::new();
    for (index, segment) in text.trim_matches(trim_mask).split("=\"").enumerate() {
        if index == 0 {
            key = segment.trim_matches(trim_mask).to_string();
            continue;
        }
        let (value, next_key) = match segment.rfind('"') {
            Some(position) => (
                segment[..position].to_string(),
                segment[position + 1..].trim_matches(trim_mask).to_string(),
            ),
            None => (
                String::new(),
                segment
                    .get(1..)
                    .unwrap_or_default()
                    .trim_matches(trim_mask)
                    .to_string(),
            ),
        };
        let value = php_stripslashes(&value);
        if let Some(existing) = attrs.iter_mut().find(|(name, _)| *name == key) {
            existing.1 = value;
        } else {
            attrs.push((key.clone(), value));
        }
        key = next_key;
    }
    attrs
}

fn wikidot_center_backtracked_div_head<'r, 't>(
    parser: &Parser<'r, 't>,
) -> Option<(usize, AttributeMap<'t>)> {
    let source = parser.full_text().inner();
    let start = parser.current().span_start();
    if !source
        .get(start..start + 5)
        .is_some_and(|head| head.eq_ignore_ascii_case("[[div"))
    {
        return None;
    }
    let after_name = start + 5;
    if source.as_bytes().get(after_name) == Some(&b'_') {
        return None;
    }
    let first_newline = start + source[start..].find('\n')?;
    let first_close = source.get(after_name..)?.find("]]")? + after_name;
    let mut search = after_name;
    let (effective_close, body_byte) = loop {
        let offset = source.get(search..)?.find("]]")?;
        let candidate = search + offset;
        if candidate > first_newline {
            return None;
        }
        let mut after = candidate + 2;
        while source.as_bytes().get(after) == Some(&b' ') {
            after += 1;
        }
        if source.as_bytes().get(after) == Some(&b'\n') {
            break (candidate, after + 1);
        }
        if source.as_bytes().get(after) == Some(&b'\r')
            && source.as_bytes().get(after + 1) == Some(&b'\n')
        {
            break (candidate, after + 2);
        }
        search = candidate + 2;
    };
    if effective_close == first_close {
        return None;
    }
    let attrs = php_div_get_attrs(&source[after_name..effective_close]);
    if attrs.is_empty() {
        return None;
    }
    let mut attributes = AttributeMap::new();
    for (key, value) in &attrs {
        if key.is_empty() {
            continue;
        }
        let valid = match (key.as_str(), value.as_str()) {
            ("class", value) => {
                !value.trim_matches([' ', '\t']).is_empty()
                    && value.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b' ' | b'-' | b'_')
                    })
            }
            ("id", value) => {
                !value.is_empty()
                    && value.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')
                    })
            }
            _ => false,
        };
        if !valid {
            return None;
        }
        let normalized = if key == "class" {
            value.split_whitespace().collect::<Vec<_>>().join(" ")
        } else {
            value.clone()
        };
        if !attributes.insert(key, std::borrow::Cow::Owned(normalized)) {
            unreachable!("php_div_get_attrs deduplicates attribute keys");
        }
    }
    if attributes.get().is_empty() {
        return None;
    }
    attributes.isolate_id(parser.settings());
    Some((body_byte, attributes))
}

fn try_consume_center_backtracked_div<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<(Element<'t>, Vec<ParseError>)> {
    let (body_byte, attributes, closer_start) = {
        let (body_byte, attributes) = wikidot_center_backtracked_div_head(parser)?;
        let closer_start =
            find_matching_wikidot_div_closer(parser.full_text().inner(), body_byte)?;
        (body_byte, attributes, closer_start)
    };
    let mut probe = parser.clone();
    while probe.current().token != Token::InputEnd
        && probe.current().span_start() < body_byte
    {
        if probe.step().is_err() {
            return None;
        }
    }
    if probe.current().span_start() < body_byte {
        return None;
    }
    probe.enter_wikidot_div_body();
    let body = probe.get_body_elements_with_context(
        &crate::parsing::rule::impls::block::blocks::BLOCK_DIV,
        true,
        crate::parsing::rule::impls::block::BlockBodyStart::NextPhysicalLine,
        None,
    );
    probe.leave_wikidot_div_body();
    let collected = body.ok()?;
    let (mut elements, errors, _) = collected.into();
    let closer_end = closer_start + "[[/div]]".len();
    if probe.current().span_start() < closer_start
        || probe.current().span_start() > closer_end
    {
        return None;
    }
    if matches!(elements.last(), Some(Element::LineBreak)) {
        elements.pop();
    }
    parser.update(&probe);
    Some((
        Element::Container(Box::new(Container::new(
            ContainerType::Div,
            elements,
            attributes,
        ))),
        errors,
    ))
}

fn trim_trailing_ascii_space_elements(elements: &mut Vec<Element<'_>>) {
    while let Some(Element::Text(text)) = elements.last_mut() {
        let trimmed_len = text.trim_end_matches([' ', '\t']).len();
        if trimmed_len == text.len() {
            break;
        }
        if trimmed_len == 0 {
            elements.pop();
        } else {
            *text = std::borrow::Cow::Owned(text[..trimmed_len].to_string());
            break;
        }
    }
}

fn trim_trailing_ascii_space_before_inline_opens(elements: &mut Vec<Element<'_>>) {
    let mut index = elements.len();
    while index > 0
        && matches!(
            elements[index - 1],
            Element::Partial(
                PartialElement::InlineSpanOpen(..) | PartialElement::InlineSizeOpen(..)
            )
        )
    {
        index -= 1;
    }
    while index > 0 {
        if let Element::Text(text) = &mut elements[index - 1] {
            let trimmed_len = text.trim_end_matches([' ', '\t']).len();
            if trimmed_len == text.len() {
                break;
            }
            if trimmed_len == 0 {
                elements.remove(index - 1);
                index -= 1;
            } else {
                *text = std::borrow::Cow::Owned(text[..trimmed_len].to_string());
                break;
            }
        } else {
            break;
        }
    }
}

fn trim_leading_ascii_space_after_inline_closes(elements: &mut Vec<Element<'_>>) {
    let mut index = 0;
    while index < elements.len()
        && matches!(
            elements[index],
            Element::Partial(
                PartialElement::InlineSpanClose(_) | PartialElement::InlineSizeClose(_)
            )
        )
    {
        index += 1;
    }
    while index < elements.len() {
        if let Element::Text(text) = &mut elements[index] {
            let trimmed = text.trim_start_matches([' ', '\t']);
            if trimmed.len() == text.len() {
                break;
            }
            if trimmed.is_empty() {
                elements.remove(index);
            } else {
                *text = std::borrow::Cow::Owned(trimmed.to_string());
                break;
            }
        } else {
            break;
        }
    }
}

fn flush_center_aligned_image_tail<'t>(
    run: &mut Vec<Element<'t>>,
    output: &mut Vec<Element<'t>>,
) {
    trim_leading_ascii_space_after_inline_closes(run);
    trim_trailing_ascii_space_elements(run);
    if !run.is_empty() {
        output.push(Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            std::mem::take(run),
            AttributeMap::new(),
        ))));
    }
}

fn collect_legacy_center_paragraph_before<'r, 't>(
    parser: &mut Parser<'r, 't>,
    close_byte: usize,
) -> ParseResult<'r, 't, Elements<'t>> {
    let conditions = [
        ParseCondition::current(Token::LineBreak),
        ParseCondition::current(Token::ParagraphBreak),
        ParseCondition::current(Token::InputEnd),
        ParseCondition::AtSourceByte(close_byte),
    ];
    let cursor = QuoteBodyCursorInstallation::install_for_container(
        parser,
        ContainerType::Paragraph,
    );
    let collected = collect_consume_before(parser, RULE_CENTER, &conditions, &[], None);
    cursor.uninstall(parser);
    let ((mut elements, _), errors, paragraph_safe) = collected?.into();
    crate::delayed::trim_trailing_ascii_space(&mut elements);
    let container =
        Container::new(ContainerType::Paragraph, elements, AttributeMap::new());
    let safe = paragraph_safe && ContainerType::Paragraph.paragraph_safe();
    ok!(safe; Elements::Single(Element::Container(Box::new(container))), errors)
}

fn ends_with_line_owning_block(elements: &[Element<'_>]) -> bool {
    match elements.last() {
        Some(Element::Collapsible(_)) => true,
        Some(Element::Container(container)) => {
            container.ctype() == ContainerType::Note
                || (container.ctype() == ContainerType::Div
                    && container
                        .attributes()
                        .get()
                        .get("class")
                        .is_none_or(|class| class != "error-block"))
        }
        _ => false,
    }
}

/// Leaves the break that ended a centered line to the block that closes the line.
fn return_to_line_break<'r, 't>(
    parser: &mut Parser<'r, 't>,
    mut before_body: Parser<'r, 't>,
) {
    let line_end = parser.current().span_start();
    while before_body.current().span_end() < line_end && before_body.step().is_ok() {}
    if before_body.current().token == Token::LineBreak {
        parser.update(&before_body);
    }
}

fn try_consume_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Trying to create centered container");

    if parser.settings().layout.legacy()
        && ((parser.in_wikidot_advanced_table_cell_body()
            && wikidot_advanced_table_cell_suppresses_center_line(
                parser.full_text().inner(),
                parser.current().span_start(),
            ))
            || parser.wikidot_line_follows_explicit_list(parser.current().span_start())
            || line_joins_scored_closer(
                parser.full_text().inner(),
                parser.current().span_start(),
            ))
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.settings().layout.legacy()
        && parser.in_footnote()
        && wikidot_footnote_close_on_center_text_line(parser)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if wikidot_center_line_suppressed_after_scaffold(parser)
        || parser
            .wikidot_scored_div_trailing_trims_marker_space(parser.current().span_end())
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let center_line_start = parser.current().span_start();
    let legacy_inline_div_close = (parser.settings().layout.legacy()
        && (parser.in_wikidot_div_body()
            || parser.wikidot_in_scored_div_direct_body()
            || parser.wikidot_li_inside_item_body()))
    .then(|| wikidot_center_line_enclosing_div_close(parser))
    .flatten()
    .or_else(|| wikidot_center_line_paired_close(parser));

    step_expected(parser, Token::Equals)?;
    step_expected(parser, Token::Whitespace)?;

    if parser.settings().layout.legacy()
        && (parser.current().token == Token::InputEnd
            || wikidot_vertical_whitespace_before_unlabeled_footnote(parser))
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let close = [
        ParseCondition::current(Token::LineBreak),
        ParseCondition::current(Token::ParagraphBreak),
        ParseCondition::current(Token::InputEnd),
    ];
    if parser.settings().layout.legacy() {
        let body_start = parser.current().span_start();
        let empty_center_line = matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) || legacy_inline_div_close == Some(body_start);
        if legacy_inline_div_close.is_none()
            && let Some((div_element, div_errors)) =
                try_consume_center_backtracked_div(parser)
        {
            let mut shell_attributes = AttributeMap::new();
            assert!(
                shell_attributes.insert("style", cow!(Alignment::Center.wd_html_style()))
            );
            shell_attributes
                .insert(crate::tree::WIKIDOT_CENTERED_RUN_PARAGRAPH_MARKER, cow!(""));
            let shell = Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                Vec::new(),
                shell_attributes,
            )));
            return ok!(false; Elements::Multiple(vec![shell, div_element]), div_errors);
        }
        let before_body = parser.clone();
        let nested_in_center_line = parser.in_wikidot_center_line();
        parser.set_in_wikidot_center_line(true);
        let collected = match legacy_inline_div_close {
            Some(close_byte) => {
                collect_legacy_center_paragraph_before(parser, close_byte)
            }
            None => collect_container(
                parser,
                RULE_CENTER,
                ContainerType::Paragraph,
                &close,
                &[],
                None,
            ),
        };
        parser.set_in_wikidot_center_line(nested_in_center_line);
        let (mut elements, errors, _) = collected?.into();
        let Elements::Single(Element::Container(paragraph)) = &mut elements else {
            unreachable!("center rule always creates one container");
        };
        if let Some(div_index) = paragraph.elements().iter().position(|element| {
            matches!(
                element,
                Element::Container(container)
                    if matches!(container.ctype(), ContainerType::Div | ContainerType::Note)
            )
                || matches!(element, Element::Collapsible(_) | Element::Table(_))
                || matches!(
                    element,
                    Element::Image(image) if image.alignment.is_some()
                )
        }) {
            let split_on_aligned_image = matches!(
                paragraph.elements()[div_index],
                Element::Image(ref image) if image.alignment.is_some()
            );
            let mut prefix = paragraph.elements()[..div_index].to_vec();
            let mut rest = paragraph.elements()[div_index..].to_vec();
            if split_on_aligned_image {
                trim_trailing_ascii_space_before_inline_opens(&mut prefix);
            } else {
                trim_trailing_ascii_space_elements(&mut prefix);
            }
            let mut centered_attributes = AttributeMap::new();
            assert!(
                centered_attributes
                    .insert("style", cow!(Alignment::Center.wd_html_style()))
            );
            let prefix_visually_empty = prefix.iter().all(|element| {
                matches!(
                    element,
                    Element::Partial(
                        PartialElement::InlineSpanOpen(..)
                            | PartialElement::InlineSizeOpen(..)
                    )
                )
            });
            if prefix_visually_empty {
                centered_attributes
                    .insert(crate::tree::WIKIDOT_CENTERED_RUN_PARAGRAPH_MARKER, cow!(""));
            }
            let centered = Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                prefix,
                centered_attributes,
            )));
            let mut output = vec![centered];
            if split_on_aligned_image {
                let mut run = Vec::new();
                for element in rest {
                    if matches!(
                        &element,
                        Element::Image(image) if image.alignment.is_some()
                    ) {
                        flush_center_aligned_image_tail(&mut run, &mut output);
                        output.push(element);
                    } else {
                        run.push(element);
                    }
                }
                flush_center_aligned_image_tail(&mut run, &mut output);
            } else {
                output.append(&mut rest);
                if ends_with_line_owning_block(&output) {
                    return_to_line_break(parser, before_body);
                }
            }
            return ok!(false; Elements::Multiple(output), errors);
        }
        if parser.wikidot_li_inside_item_body()
            && wikidot_center_line_followed_by_list_item_close(
                parser.full_text().inner(),
                center_line_start,
            )
        {
            let children = paragraph.elements_mut();
            while matches!(children.last(), Some(Element::LineBreak)) {
                children.pop();
            }
        }
        if wikidot_leading_padding_only_monospace(parser, body_start) {
            paragraph.attributes_mut().insert(
                crate::tree::WIKIDOT_CENTER_MONO_LEADING_SPACE_MARKER,
                cow!(""),
            );
        }
        assert!(
            paragraph
                .attributes_mut()
                .insert("style", cow!(Alignment::Center.wd_html_style()))
        );
        if empty_center_line || wikidot_self_removing_run_body(parser, body_start) {
            paragraph
                .attributes_mut()
                .insert(crate::tree::WIKIDOT_CENTERED_RUN_PARAGRAPH_MARKER, cow!(""));
        }
        if legacy_inline_div_close.is_some() && parser.wikidot_in_scored_div_direct_body()
        {
            let Elements::Single(element) = elements else {
                unreachable!("center rule always creates one container");
            };
            return ok!(false; Elements::Multiple(vec![element, text!("")]), errors);
        }
        ok!(false; elements, errors)
    } else {
        let ctype = ContainerType::Align(Alignment::Center);
        collect_container(parser, RULE_CENTER, ctype, &close, &[], None)
    }
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn wikidot_center_line_is_a_styled_paragraph() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("= centered");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html, r#"<p style="text-align: center;">centered</p>"#);
    }

    fn render_wikidot(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut text = source.to_owned();
        crate::preprocess_for_layout(&mut text, Layout::Wikidot);
        let tokenization = crate::tokenize(&text);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{source:?}: {errors:#?}");
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn wikidot_center_line_stays_literal_in_advanced_table_cell() {
        let html = render_wikidot(
            "[[table]]\n[[row]]\n[[cell]]\n= c\n[[/cell]]\n[[/row]]\n[[/table]]",
        );
        assert_eq!(html, "<table>\n<tr>\n<td>= c</td>\n</tr>\n</table>");
    }

    #[test]
    fn wikidot_center_line_ownership_after_explicit_list_respects_blank_line() {
        let html = render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n= c");
        assert_eq!(html, "<ul>\n<li>a</li>\n</ul>\n= c");

        let html = render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n= c");
        assert_eq!(
            html,
            "<ul>\n<li>a</li>\n</ul><p style=\"text-align: center;\">c</p>"
        );

        let html = render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n= h =");
        assert_eq!(
            html,
            "<ul>\n<li>a</li>\n</ul><p style=\"text-align: center;\">h =</p>"
        );

        let html = render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n=c");
        assert_eq!(html, "<ul>\n<li>a</li>\n</ul><br />\n=c");

        let html = render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\nplain");
        assert_eq!(html, "<ul>\n<li>a</li>\n</ul><br />\nplain");
    }

    #[test]
    fn wikidot_scored_div_suppresses_immediate_center_line() {
        assert_eq!(
            render_wikidot("[[div_]] \n= hello\n[[/div]]"),
            "<div>= hello</div>"
        );
        assert_eq!(
            render_wikidot("[[div_]]\t\n= hello\n[[/div]]"),
            "<div>= hello</div>"
        );
    }

    #[test]
    fn wikidot_list_item_center_line_matches_live_blank_line_split() {
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]] \n= hello\n[[/li]]\n[[/ul]]"),
            "<ul>\n<li>\n<p style=\"text-align: center;\">hello</p>\n</li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]\n\n= hello\n[[/li]]\n[[/ul]]"),
            "<ul>\n<li>= hello<br /></li>\n</ul><br />\n",
        );
    }

    #[test]
    fn wikidot_list_item_without_trailing_space_suppresses_immediate_center_line() {
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]\n= hello\n[[/li]]\n[[/ul]]"),
            "<ul>\n<li>= hello<br /></li>\n</ul><br />\n",
        );
    }

    #[test]
    fn wikidot_scored_div_center_line_owns_inline_close() {
        assert_eq!(
            render_wikidot("[[div_]]\nfirst\n= alpha [[/div]]\ntrailing"),
            "<div>first\n<p style=\"text-align: center;\">alpha</p>\n</div>\n<p>trailing</p>",
        );
    }

    #[test]
    fn wikidot_center_line_inline_div_close_across_glued_and_nested_tokens() {
        let glued = render_wikidot(
            "[[div class=\"nav\"]]\n= alpha [[/div]]\n\n\n[[div class=\"next\"]]\nbody\n[[/div]]\n",
        );
        assert_eq!(
            glued,
            "<div class=\"nav\"><p style=\"text-align: center;\">alpha</p></div>\n\n<div class=\"next\"><p>body</p></div>"
        );

        let with_footnote = render_wikidot(
            "[[div class=\"a\"]]\n= alpha[[footnote]]fn[[/footnote]] [[/div]]\n\n[[div class=\"b\"]]\nbody\n[[/div]]\n",
        );
        assert!(!with_footnote.contains("[[/div]]"), "{with_footnote}");
        assert!(
            with_footnote.contains("<div class=\"b\"><p>body</p></div>"),
            "{with_footnote}"
        );

        let nested = render_wikidot(
            "[[div class=\"a\"]]\n[[div class=\"b\"]]\n= alpha [[/div]][[/div]]\nafter\n",
        );
        assert_eq!(
            nested,
            "<div class=\"a\"><div class=\"b\"><p style=\"text-align: center;\">alpha</p></div></div><br />\nafter"
        );

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut unowned_text =
            "= alpha [[/div]]\n\n[[div class=\"b\"]]\nbody\n[[/div]]\n".to_owned();
        crate::preprocess_for_layout(&mut unowned_text, Layout::Wikidot);
        let tokenization = crate::tokenize(&unowned_text);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let unowned = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(!errors.is_empty());
        assert!(unowned.contains("[[/div]]"), "{unowned}");
    }

    #[test]
    fn wikidot_center_line_splits_aligned_images_out_of_paragraph() {
        let sole = render_wikidot("= [[=image a.jpg]]");
        assert_eq!(
            sole,
            "<p style=\"text-align: center;\"></p><div class=\"image-container aligncenter\"><img src=\"/local--files/some-page/a.jpg\" alt=\"a.jpg\" class=\"image\"></div>",
        );

        let with_text = render_wikidot("= hello [[=image a.jpg]] world");
        assert_eq!(
            with_text,
            "<p style=\"text-align: center;\">hello</p><div class=\"image-container aligncenter\"><img src=\"/local--files/some-page/a.jpg\" alt=\"a.jpg\" class=\"image\"></div><p>world</p>",
        );

        let unaligned = render_wikidot("= [[image a.jpg]]");
        assert_eq!(
            unaligned,
            "<p style=\"text-align: center;\"><img src=\"/local--files/some-page/a.jpg\" alt=\"a.jpg\" class=\"image\"></p>",
        );
    }

    #[test]
    fn wikidot_center_line_splits_note_div_and_table_openers_out_of_paragraph() {
        assert_eq!(
            render_wikidot("= [[div]]\nx\n[[/div]]"),
            "<p style=\"text-align: center;\"></p><div><p>x</p></div>",
        );
        assert_eq!(
            render_wikidot("= [[note]]\nx\n[[/note]]"),
            "<p style=\"text-align: center;\"></p><div class=\"wiki-note\"><p>x</p></div>",
        );
        assert_eq!(
            render_wikidot("= a [[note]]\nx\n[[/note]]"),
            "<p style=\"text-align: center;\">a</p><div class=\"wiki-note\"><p>x</p></div>",
        );
        assert_eq!(
            render_wikidot("= [[note]]\nx\n\ny\n[[/note]]"),
            "<p style=\"text-align: center;\"></p><div class=\"wiki-note\"><p>x</p><p>y</p></div>",
        );
        assert_eq!(
            render_wikidot(
                "= [[table]]\n[[row]]\n[[cell]]\nx\n[[/cell]]\n[[/row]]\n[[/table]]"
            ),
            "<p style=\"text-align: center;\"></p><table>\n<tr>\n<td>x</td>\n</tr>\n</table>",
        );
        assert_eq!(
            render_wikidot(
                "= a [[table]]\n[[row]]\n[[cell]]\nx\n[[/cell]]\n[[/row]]\n[[/table]]"
            ),
            "<p style=\"text-align: center;\">a</p><table>\n<tr>\n<td>x</td>\n</tr>\n</table>",
        );
    }
}

#[cfg(test)]
mod targeted_center_tests {
    use super::*;
    use crate::tree::{AttributeMap, Element, PartialElement};

    #[test]
    fn div_helper_and_attribute_parsing_edges() {
        assert_eq!(find_ascii_case_insensitive("abc", "", 0), None);
        assert_eq!(find_ascii_case_insensitive("abc", "a", 4), None);
        assert_eq!(find_ascii_case_insensitive("abc", "abcd", 0), None);
        assert_eq!(find_ascii_case_insensitive("xxAbC", "abc", 0), Some(2));

        assert_eq!(wikidot_div_opener_event_end("[[div]]\n", 0), Some(8));
        assert!(wikidot_div_opener_event_end("[[div_]] \r\n", 0).is_some());
        assert_eq!(
            wikidot_div_opener_event_end("[[div class=x]]   \n", 0),
            Some(19)
        );
        assert_eq!(wikidot_div_opener_event_end("[[divx", 0), None);
        assert_eq!(wikidot_div_opener_event_end("[[div]]x", 0), None);
        assert!(wikidot_div_opener_event_end("[[div]]x]]\n", 0).is_some());

        assert!(find_matching_wikidot_div_closer("[[/div]]", 0).is_some());
        assert!(
            find_matching_wikidot_div_closer("[[div]]x[[/div]][[/div]]", 0).is_some()
        );
        assert_eq!(find_matching_wikidot_div_closer("[[div]]x", 0), None);
        assert_eq!(find_matching_wikidot_div_closer("none", 0), None);
        assert_eq!(find_matching_wikidot_div_closer("[[divx]]x", 0), None);

        assert_eq!(php_stripslashes("a\\b"), "ab");
        assert_eq!(php_stripslashes("a\\"), "a\\");
        let attrs =
            php_div_get_attrs(" class=\"a b\" id=\"x\" class=\"c\" bad=\"unterminated ");
        assert!(attrs.iter().any(|(k, v)| k == "class" && v == "c"));
        assert_eq!(
            php_div_get_attrs("  id=\"x\"  "),
            vec![("id".to_owned(), "x".to_owned())]
        );
        let _ = php_div_get_attrs("=oops");
    }

    #[test]
    fn inline_space_trimming_helpers_cover_removal_and_truncation() {
        let mut elements = vec![Element::Text(cow!("a  ")), Element::Text(cow!("   "))];
        trim_trailing_ascii_space_elements(&mut elements);
        assert_eq!(elements, vec![Element::Text(cow!("a"))]);
        let mut elements = vec![Element::Text(cow!("a   "))];
        trim_trailing_ascii_space_elements(&mut elements);
        assert_eq!(elements, vec![Element::Text(cow!("a"))]);
        let mut elements = vec![
            Element::Text(cow!("a")),
            Element::Partial(PartialElement::InlineSizeClose(Box::new(cow!(
                "[[/size]]"
            )))),
        ];
        trim_trailing_ascii_space_elements(&mut elements);
        assert_eq!(elements.len(), 2);

        let mut elements = vec![
            Element::Text(cow!("x   ")),
            Element::Partial(PartialElement::InlineSpanOpen(
                AttributeMap::new(),
                Box::new(cow!("[[span]]")),
                false,
            )),
        ];
        trim_trailing_ascii_space_before_inline_opens(&mut elements);
        assert_eq!(elements.len(), 2);
        let mut elements = vec![
            Element::Text(cow!("x   ")),
            Element::Partial(PartialElement::InlineSpanOpen(
                AttributeMap::new(),
                Box::new(cow!("[[span]]")),
                false,
            )),
        ];
        trim_trailing_ascii_space_before_inline_opens(&mut elements);
        let mut elements = vec![
            Element::Text(cow!("   ")),
            Element::Partial(PartialElement::InlineSpanOpen(
                AttributeMap::new(),
                Box::new(cow!("[[span]]")),
                false,
            )),
        ];
        trim_trailing_ascii_space_before_inline_opens(&mut elements);
        assert_eq!(elements.len(), 1);
        let mut elements = vec![Element::Text(cow!("stop")), Element::Text(cow!("x"))];
        trim_trailing_ascii_space_before_inline_opens(&mut elements);
        assert_eq!(elements.len(), 2);

        let mut elements = vec![
            Element::Partial(PartialElement::InlineSpanClose(Box::new(cow!(
                "[[/span]]"
            )))),
            Element::Text(cow!("   x")),
        ];
        trim_leading_ascii_space_after_inline_closes(&mut elements);
        assert_eq!(elements.len(), 2);
        let mut elements = vec![
            Element::Partial(PartialElement::InlineSpanClose(Box::new(cow!(
                "[[/span]]"
            )))),
            Element::Text(cow!("   ")),
            Element::Text(cow!("keep")),
        ];
        trim_leading_ascii_space_after_inline_closes(&mut elements);
        assert_eq!(elements.len(), 2);
        let mut elements = vec![
            Element::Partial(PartialElement::InlineSpanClose(Box::new(cow!(
                "[[/span]]"
            )))),
            Element::Partial(PartialElement::InlineSpanClose(Box::new(cow!(
                "[[/span]]"
            )))),
            Element::Text(cow!("plain")),
        ];
        trim_leading_ascii_space_after_inline_closes(&mut elements);
        assert_eq!(elements.len(), 3);
    }
}

#[cfg(test)]
mod targeted_center_extra_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn targeted_center_helper_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("= ****");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!wikidot_self_removing_run_body(&parser, 99));
        assert!(wikidot_self_removing_run_body(&parser, 2));
        assert!(!wikidot_self_removing_run_body(&parser, 1));
        assert!(!wikidot_leading_padding_only_monospace(&parser, 99));
        assert!(!wikidot_leading_padding_only_monospace(&parser, 0));
        assert!(wikidot_center_line_followed_by_list_item_close(
            "= x\r\n  [[/li]]",
            0
        ));
        assert!(wikidot_center_line_followed_by_list_item_close(
            "= x\n[[/li]]",
            0
        ));
        assert!(!wikidot_center_line_followed_by_list_item_close("= x", 0));
        assert!(!wikidot_list_item_scaffold_suppresses_center_line("", 0));
        assert!(wikidot_list_item_scaffold_suppresses_center_line(
            "[[li]]\n\n= x",
            8
        ));
        assert!(!wikidot_list_item_scaffold_suppresses_center_line(
            "[[li]] \n= x",
            8
        ));
        assert!(find_matching_wikidot_div_closer("[[div]]\nx\n[[/div]]", 0).is_none());
        assert!(find_matching_wikidot_div_closer("[[div]]\n[[div]]\n", 0).is_none());
        assert_eq!(
            find_matching_wikidot_div_closer("[[div]]x[[/div]]", 0),
            Some(8)
        );

        let mut elements = vec![
            Element::LineBreak,
            Element::Partial(PartialElement::InlineSpanOpen(
                AttributeMap::new(),
                Box::new(cow!("[[span]]")),
                false,
            )),
        ];
        trim_trailing_ascii_space_before_inline_opens(&mut elements);
        assert_eq!(elements.len(), 2);
        let mut elements = vec![
            Element::Partial(PartialElement::InlineSpanOpen(
                AttributeMap::new(),
                Box::new(cow!("[[span]]")),
                false,
            )),
            Element::Text(cow!("x ")),
        ];
        trim_trailing_ascii_space_before_inline_opens(&mut elements);
        assert_eq!(elements.len(), 2);
        let mut elements = vec![
            Element::Partial(PartialElement::InlineSpanClose(Box::new(cow!(
                "[[/span]]"
            )))),
            Element::LineBreak,
        ];
        trim_leading_ascii_space_after_inline_closes(&mut elements);
        assert_eq!(elements.len(), 2);
        let mut elements = vec![
            Element::Partial(PartialElement::InlineSpanClose(Box::new(cow!(
                "[[/span]]"
            )))),
            Element::Text(cow!(" x")),
        ];
        trim_leading_ascii_space_after_inline_closes(&mut elements);
        assert_eq!(elements[1], Element::Text(cow!("x")));

        for source in [
            "=== [[div class=\"x\"]]\nbody\n[[/div]]",
            "= [[div class=\"x\"]] ]] \nbody[[/div]]",
            "= [[div class=\"x\"]]\n[[/div]]",
            "= [[div_ class=\"x\"]]\n[[/div]]",
            "= [[div\nclass=\"x\"]]\n[[/div]]",
            "= [[div class=\"a b\" id=\"x\"]]\r\nbody[[/div]]",
            "= [[div class=\"bad!\"]] ]] \nbody[[/div]]",
            "= [[div class=\"x\" class=\"y\"]] ]] \nbody[[/div]]",
            "= x [[/div]]\n[[/div]]",
            "= x [[/li]]\n[[/li]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            for _ in 0..source.len() {
                let _ = wikidot_center_line_enclosing_div_close(&parser);
                let _ = wikidot_center_backtracked_div_head(&parser);
                let mut probe = parser.clone();
                let _ = try_consume_center_backtracked_div(&mut probe);
                if parser.current().token == Token::InputEnd {
                    break;
                }
                parser.step().expect("advance");
            }
        }
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_center_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn parser_at_left_block<'r, 't>(
        tokenization: &'r crate::Tokenization<'t>,
        page_info: &'r PageInfo<'t>,
        settings: &'r WikitextSettings,
    ) -> Parser<'r, 't> {
        let mut parser = Parser::new(tokenization, page_info, settings);
        while parser.current().token != Token::LeftBlock {
            assert_ne!(parser.current().token, Token::InputEnd);
            parser.step().expect("left block token");
        }
        parser
    }

    fn wiki(source: &str) -> String {
        source.replace("<<", "\u{5b}\u{5b}")
    }

    fn render_wikidot(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        crate::preprocess_for_layout(&mut source, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn center_backtracked_div_attribute_validation() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let tokenization = crate::tokenize("\u{5b}\u{5b}div =\"x\"]] ]]\nbody");
        let parser = parser_at_left_block(&tokenization, &page_info, &settings);
        assert!(wikidot_center_backtracked_div_head(&parser).is_none());

        let tokenization =
            crate::tokenize("\u{5b}\u{5b}div class=\"a\" id=\"x\"]] x]]\nbody");
        let parser = parser_at_left_block(&tokenization, &page_info, &settings);
        let (body_byte, attributes) =
            wikidot_center_backtracked_div_head(&parser).expect("backtracked head");
        assert!(body_byte > 0);
        assert!(attributes.get().contains_key("class"));
        assert!(attributes.get().contains_key("id"));

        let tokenization = crate::tokenize("\u{5b}\u{5b}div data=\"x\"]] y]]\nbody");
        let parser = parser_at_left_block(&tokenization, &page_info, &settings);
        assert!(wikidot_center_backtracked_div_head(&parser).is_none());

        let tokenization = crate::tokenize("\u{5b}\u{5b}div id=\"a!\"]] y]]\nbody");
        let parser = parser_at_left_block(&tokenization, &page_info, &settings);
        assert!(wikidot_center_backtracked_div_head(&parser).is_none());

        let tokenization = crate::tokenize("\u{5b}\u{5b}div id=\"\"]] y]]\nbody");
        let parser = parser_at_left_block(&tokenization, &page_info, &settings);
        assert!(wikidot_center_backtracked_div_head(&parser).is_none());
    }

    #[test]
    fn center_backtracked_div_parse_and_list_close_trim() {
        for source in [
            "= <<div class=\"a\"]] x]]\nbody\n<</div]]",
            "= <<div class=\"a\"]] x]]\nbody\n\n<</div]]",
            "= <<div class=\"a\"]] x]]\n<</div]]",
            "= <<div class=\"a\"]] x]] ]]\nbody\n<</div]]",
            "<<ul]]\n<<li]]\n= hello \n<</li]]\n<</ul]]",
            "<<ul]]\n<<li]]\n= hello\n <</li]]\n<</ul]]",
            "<<ul]]\n<<li]]\n= hello\n\n<</li]]\n<</ul]]",
            "<<ul]]\n<<li]]\n= hello \\\n<</li]]\n<</ul]]",
            "<<ul]]\n<<li]]\n= hello _\n<</li]]\n<</ul]]",
            "<<ul]]\n<<li]]\n= hello \t\n<</li]]\n<</ul]]",
            "<<ul]]\n<<li]]\n= hello\n<</li]]",
            "= <<div class=\"a\"]] x]]\nbody _\n<</div]]",
            "= <<div class=\"a\"]] x]]\nbody\n \n<</div]]",
            "= <<div class=\"a\"]] x]]\nbody\n\n\n<</div]]",
            "= <<div class=\"a\"]] x]]\n<</div]]",
            "= <<div class=\"a\"]] x]]\n    \n<</div]]",
        ] {
            let html = render_wikidot(&wiki(source));
            assert!(!html.is_empty(), "{source:?}");
        }
    }
}

#[cfg(test)]
mod targeted_center_batch4_more_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::ExtractedToken;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn tok(token: Token, slice: &str, span: std::ops::Range<usize>) -> ExtractedToken {
        let end = if span.end == span.start + slice.len() {
            span.end
        } else {
            span.start + slice.len()
        };
        ExtractedToken::new(token, slice, span.start..end)
    }

    #[test]
    fn center_batch4_backtracked_div_and_synthetic_line_close() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\u{5b}\u{5b}div class=\"a\"]] x]]\nbody\n\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div class=\"a\"]] x]]\n----\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div class=\"a\"]] x]]\n* item\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div class=\"a\"]] x]]\n> q\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div class=\"a\"]] x]]\n\u{5b}\u{5b}div]]y\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div class=\"a\"]] x]]\nbody\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div class=\"a\"]] x]]\nbody\n \n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div class=\"a\"]] x]]\n\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div class=\"a\"]] x]]\nbody\n\n\n\u{5b}\u{5b}/div]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token != Token::LeftBlock {
                assert_ne!(parser.current().token, Token::InputEnd);
                parser.step().expect("left block");
            }
            let _ = try_consume_center_backtracked_div(&mut parser);
        }

        let base = crate::tokenize(
            "\u{5b}\u{5b}div class=\"a\"]] x]]\nbody\n\u{5b}\u{5b}/div]]",
        );
        let custom = base.with_tokens(vec![tok(
            Token::LeftBlock,
            "\u{5b}\u{5b}div class=\"a\"]]",
            0..18,
        )]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert!(try_consume_center_backtracked_div(&mut parser).is_none());

        let custom = base.with_tokens(vec![
            tok(Token::LeftBlock, "\u{5b}\u{5b}div class=\"a\"]]", 0..18),
            tok(Token::InputEnd, "", 1..1),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert!(try_consume_center_backtracked_div(&mut parser).is_none());

        let base = crate::tokenize("= \u{5b}\u{5b}/div]]\n");
        let custom = base.with_tokens(vec![
            tok(Token::Equals, "=", 0..1),
            tok(Token::Whitespace, " ", 1..2),
            tok(Token::InputEnd, "", 2..2),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(wikidot_center_line_enclosing_div_close(&parser).is_none());

        let custom = base.with_tokens(vec![tok(Token::Whitespace, " ", 0..1)]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(wikidot_center_line_enclosing_div_close(&parser).is_none());

        let base = crate::tokenize("x");
        let custom = base.with_tokens(vec![tok(Token::InputEnd, "", 9..9)]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!wikidot_footnote_close_on_center_text_line(&parser));
    }

    #[test]
    fn center_batch4_list_item_close_trim_variants() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "= hello\n\u{5b}\u{5b}/li]]",
            "= hello \\\n\u{5b}\u{5b}/li]]",
            "= hello _\n\u{5b}\u{5b}/li]]",
            "= hello\t\n\u{5b}\u{5b}/li]]",
            "= hello \n\u{5b}\u{5b}/li]]",
            "= hello  \n \u{5b}\u{5b}/li]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            parser.push_body_end_boundary(&["li"], false);
            while parser.current().token != Token::Equals {
                assert_ne!(parser.current().token, Token::InputEnd);
                parser.step().expect("equals");
            }
            let _ = RULE_CENTER.try_consume(&mut parser);
        }

        for source in [
            "\u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]\n= hello \\\n\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]",
            "\u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]\n= hello _\n\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]",
            "\u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]\n= hello\n\n\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]",
            "\u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]\n= hello\t\n\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]",
            "\u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]\n= hello \n\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]",
            "\u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]\n= hello\n\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]",
        ] {
            let tokenization = crate::tokenize(source);
            let _ = crate::parse(&tokenization, &page_info, &settings);
        }
    }

    #[test]
    fn center_batch5_trailing_breaks_and_unmatched_span_close() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let good = "\u{5b}\u{5b}div class=\"a\"]] x]]\nbody\n\u{5b}\u{5b}/div]]";
        let tokenization = crate::tokenize(good);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlock {
            parser.step().expect("left block");
        }
        assert!(try_consume_center_backtracked_div(&mut parser).is_some());

        let extra = "\u{5b}\u{5b}div class=\"a\"]] x]]\nbody\n\u{5b}\u{5b}/div]]]";
        let tokenization = crate::tokenize(extra);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlock {
            parser.step().expect("left block");
        }
        assert!(try_consume_center_backtracked_div(&mut parser).is_none());

        let list_body = "\u{5b}\u{5b}div class=\"a\"]] x]]\nbody\n\u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]x\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/div]]";
        let tokenization = crate::tokenize(list_body);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlock {
            parser.step().expect("left block");
        }
        let (element, _) =
            try_consume_center_backtracked_div(&mut parser).expect("backtracked div");
        assert!(
            matches!(
                &element,
                Element::Container(div)
                    if !matches!(div.elements().last(), Some(Element::LineBreak))
            ),
            "expected div container without trailing line break, got {element:?}"
        );

        let center_line = "= hello \u{5b}\u{5b}ul]]x\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/li]]";
        let tokenization = crate::tokenize(center_line);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.push_body_end_boundary(&["li"], false);
        while parser.current().token != Token::Equals {
            parser.step().expect("equals");
        }
        let result = RULE_CENTER.try_consume(&mut parser).expect("center");
        assert!(
            matches!(
                &result.item,
                Elements::Single(Element::Container(paragraph))
                    if !matches!(paragraph.elements().last(), Some(Element::LineBreak))
            ),
            "expected center paragraph without trailing line break, got {:?}",
            result.item
        );
    }

    #[test]
    fn center_batch28_duplicate_div_attr_returns_none() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}div class=\"a\"]] class=\"b\"]]\nx\n\u{5b}\u{5b}/div]]";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(wikidot_center_backtracked_div_head(&parser).is_none());
    }
}
