/*
 * parsing/rule/impls/raw.rs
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

use super::entity::decode_semicolon_entities;
use super::prelude::*;
use crate::delayed::{DelayedElement, GeneratedInput};
use crate::tree::PartialElement;
use crate::wikidot_raw_escape::{RawSpan, RawSpanKind};
use std::borrow::Cow;

macro_rules! raw {
    ($value:expr) => {
        Element::Raw(cow!($value))
    };
}

pub const RULE_RAW: Rule = Rule {
    name: "raw",
    position: LineRequirement::Any,
    try_consume_fn,
};

fn decode_wikidot_angle_raw_entities(slice: &str) -> Cow<'_, str> {
    let decoded = decode_semicolon_entities(slice);
    if !decoded.contains("&#") {
        return decoded;
    }
    let s = decoded.as_ref();
    let mut output: Option<String> = None;
    let mut start = 0;
    let mut offset = 0;
    while let Some(rel) = s[offset..].find("&#") {
        let ent_start = offset + rel;
        let body_start = ent_start + 2;
        let Some(rel_delim) = s[body_start..].find(['&', ';']) else {
            break;
        };
        let delim_pos = body_start + rel_delim;
        if s.as_bytes()[delim_pos] == b'&' {
            offset = delim_pos;
            continue;
        }
        let ent_end = delim_pos;
        let body = &s[body_start..ent_end];
        let is_cr = if let Some(hex) = body.strip_prefix(['x', 'X']) {
            !hex.is_empty()
                && hex.bytes().all(|b| b.is_ascii_hexdigit())
                && u32::from_str_radix(hex, 16) == Ok(13)
        } else {
            !body.is_empty()
                && body.bytes().all(|b| b.is_ascii_digit())
                && body.parse::<u32>() == Ok(13)
        };
        if is_cr {
            let out = output.get_or_insert_with(|| String::with_capacity(s.len()));
            out.push_str(&s[start..ent_start]);
            out.push('\r');
            start = ent_end + 1;
        }
        offset = ent_end + 1;
    }
    match output {
        Some(mut out) => {
            out.push_str(&s[start..]);
            Cow::Owned(out)
        }
        None => decoded,
    }
}

fn is_angle_raw_control_ws(ch: char) -> bool {
    matches!(ch, '\t' | '\n' | '\r')
}

fn wikidot_control_ws_angle_raw_spaced_siblings_line_end(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> Option<usize> {
    let source = parser.full_text().inner();
    let at_paragraph_start = opener_start == 0
        || source[..opener_start].ends_with("\n\n")
        || source[..opener_start].ends_with("\r\n\r\n");
    if !at_paragraph_start {
        return None;
    }
    let after = parser.current().span_start().min(source.len());
    let rest_end = source[after..]
        .find(['\r', '\n'])
        .map_or(source.len(), |rel| after + rel);
    let after_line = &source[rest_end..];
    let at_paragraph_end = after_line.is_empty()
        || after_line.starts_with("\n\n")
        || after_line.starts_with("\r\n\r\n");
    if !at_paragraph_end {
        return None;
    }
    let mut rest = &source[after..rest_end];
    let mut siblings = 0usize;
    loop {
        let trimmed = rest.trim_start_matches([' ', '\t']);
        if trimmed.is_empty() {
            break;
        }
        if trimmed.len() == rest.len() {
            return None;
        }
        let after_open = trimmed.strip_prefix("@<")?;
        let close_rel = after_open.find(">@")?;
        let body = decode_wikidot_angle_raw_entities(&after_open[..close_rel]);
        if body.is_empty() || !body.chars().all(is_angle_raw_control_ws) {
            return None;
        }
        siblings += 1;
        rest = &after_open[close_rel + 2..];
    }
    (siblings >= 1).then_some(rest_end)
}

fn wikidot_angle_raw_element<'t>(raw: Cow<'t, str>) -> Element<'t> {
    if !raw.contains(is_angle_raw_control_ws) {
        return Element::AngleRaw(raw);
    }
    if raw.chars().all(is_angle_raw_control_ws) {
        return Element::Text(Cow::Borrowed(" "));
    }
    let trimmed = raw.trim_matches(is_angle_raw_control_ws);
    let mut normalized = String::with_capacity(trimmed.len());
    let mut in_ctrl_ws = false;
    for ch in trimmed.chars() {
        if is_angle_raw_control_ws(ch) {
            if !in_ctrl_ws {
                normalized.push('\0');
                in_ctrl_ws = true;
            }
        } else {
            normalized.push(ch);
            in_ctrl_ws = false;
        }
    }
    Element::AngleRaw(Cow::Owned(normalized))
}

fn restore_wikidot_guillemets(source: &str) -> Cow<'_, str> {
    use crate::preproc::typography::{
        WIKIDOT_LEFT_GUILLEMET_SENTINEL, WIKIDOT_RIGHT_GUILLEMET_SENTINEL,
    };
    if source.contains([
        WIKIDOT_LEFT_GUILLEMET_SENTINEL,
        WIKIDOT_RIGHT_GUILLEMET_SENTINEL,
    ]) {
        Cow::Owned(
            source
                .replace(WIKIDOT_LEFT_GUILLEMET_SENTINEL, "<<")
                .replace(WIKIDOT_RIGHT_GUILLEMET_SENTINEL, ">>"),
        )
    } else {
        Cow::Borrowed(source)
    }
}

fn push_wikidot_raw_span<'t>(
    parser: &Parser<'_, 't>,
    span: RawSpan,
    generated: &[GeneratedInput],
    elements: &mut Vec<Element<'t>>,
) {
    let source = parser.full_text().inner();
    if !generated.is_empty() {
        elements.push(Element::Delayed(DelayedElement::raw(
            source,
            span.start + 2..span.end - 2,
            generated,
        )));
        return;
    }
    let restored = restore_wikidot_guillemets(&source[span.start..span.end]);
    let body = ["@@", "@<"]
        .iter()
        .find_map(|opener| restored.strip_prefix(opener))
        .and_then(|rest| rest.strip_suffix("@@").or_else(|| rest.strip_suffix(">@")))
        .expect("raw spans keep their two-byte delimiters");
    if body.is_empty() || span.kind == (RawSpanKind::DoubledAt { nests_angle: true }) {
        elements.push(Element::Partial(PartialElement::WikidotEmptyRawSpan));
        return;
    }
    let body = body.replace('\u{001f}', "").replace('\t', "    ");
    if span.kind == RawSpanKind::Angle {
        let body = decode_wikidot_angle_raw_entities(&body).into_owned();
        elements.push(wikidot_angle_raw_element(Cow::Owned(body)));
        return;
    }
    let (body, crosses_line) = match body.strip_suffix('\n') {
        Some(body) => (body.to_owned(), true),
        None => (body, false),
    };
    if !body.is_empty() {
        elements.push(Element::Raw(Cow::Owned(body)));
    }
    if crosses_line {
        elements.push(text!(" "));
    }
}

fn wikidot_bof_scored_anchor_leading_empty_raw(
    source: &str,
    opener_start: usize,
    run_end: usize,
) -> bool {
    let before = &source[..opener_start];
    let after = &source[run_end..];
    let ws_len = after
        .bytes()
        .take_while(|&b| matches!(b, b' ' | b'\t'))
        .count();
    if ws_len == 0 || matches!(after.as_bytes().get(ws_len), None | Some(b'\n' | b'\r')) {
        return false;
    }
    let trimmed = before.trim_start_matches([' ', '\t', '\r', '\n']);
    let Some(head_rest) = trimmed.get(4..).filter(|_| {
        trimmed
            .get(..4)
            .is_some_and(|head| head.eq_ignore_ascii_case("[[a_"))
    }) else {
        return false;
    };
    if !matches!(head_rest.as_bytes().first(), Some(b' ' | b'\t' | b']')) {
        return false;
    }
    let Some(close_rel) = head_rest.find("]]") else {
        return false;
    };
    let between = &head_rest[close_rel + 2..];
    between.contains('\n')
        && between
            .bytes()
            .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
}

/// A generated slot stands for its value, so source bytes beneath it cannot
/// delimit a raw span.
fn delimiters_are_authored(parser: &Parser<'_, '_>, span: &RawSpan) -> bool {
    !parser.generated_overlaps(span.start..span.start + 2)
        && !parser.generated_overlaps(span.end - 2..span.end)
}

fn consume_wikidot_raw<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    let source = parser.full_text().inner();
    let opener_start = parser.current().span_start();
    let opens_with_control_whitespace = parser
        .wikidot_raw_span_from(opener_start)
        .filter(|span| span.start == opener_start && span.kind == RawSpanKind::Angle)
        .is_some_and(|span| {
            let body = source[span.start..span.end]
                .strip_prefix("@<")
                .and_then(|body| body.strip_suffix(">@"))
                .map(decode_wikidot_angle_raw_entities)
                .unwrap_or_default();
            !body.is_empty() && body.chars().all(is_angle_raw_control_ws)
        });
    let mut cursor = opener_start;
    let mut elements = Vec::new();
    let Some(first_span) = parser.wikidot_raw_span_from(opener_start).filter(|span| {
        source[opener_start..span.start]
            .bytes()
            .all(|byte| byte == b'@')
            && delimiters_are_authored(parser, span)
    }) else {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    };
    while parser.current().span_start() < cursor
        || cursor <= first_span.start
        || (parser.current().token == Token::Raw && source[..cursor].ends_with('@'))
    {
        if cursor > first_span.start
            && matches!(parser.current().token, Token::Url | Token::UrlStar)
        {
            let tail = &source[cursor..parser.current().span_end()];
            parser.step()?;
            elements.extend(super::rawold::wikidot_rawold_tail_elements(parser, tail));
            break;
        }
        let token_end = parser.current().span_end().max(first_span.start + 1);
        let next = parser.wikidot_raw_span_from(cursor);
        let (target, span) = match next.filter(|span| span.start < token_end) {
            Some(span) if span.start == cursor => (span.end, Some(span)),
            Some(span) => (span.start, None),
            None => (token_end, None),
        };
        let span_is_authored =
            span.is_none_or(|span| delimiters_are_authored(parser, &span));
        if !span_is_authored && parser.current().span_start() >= cursor {
            break;
        }
        let mut generated = Vec::new();
        while parser.current().span_start() < target
            && parser.current().span_end() <= target
            && parser.current().token != Token::InputEnd
        {
            generated.extend(parser.current_generated().cloned());
            parser.step()?;
        }
        match span {
            Some(span)
                if span.end - span.start == 4
                    && wikidot_bof_scored_anchor_leading_empty_raw(
                        source, span.start, span.end,
                    ) => {}
            Some(span) if span_is_authored => {
                push_wikidot_raw_span(parser, span, &generated, &mut elements);
            }
            _ if !generated.is_empty() => elements.push(Element::Delayed(
                DelayedElement::raw(source, cursor..target, &generated),
            )),
            _ => elements.push(wikidot_literal_text(&source[cursor..target])),
        }
        cursor = target;
        if parser.current().token == Token::InputEnd {
            break;
        }
    }
    if opens_with_control_whitespace
        && let Some(line_end) =
            wikidot_control_ws_angle_raw_spaced_siblings_line_end(parser, opener_start)
    {
        while parser.current().span_start() < line_end
            && parser.current().token != Token::InputEnd
        {
            parser.step()?;
        }
        let mut attributes = AttributeMap::new();
        attributes.insert(
            crate::tree::WIKIDOT_CONTROL_ONLY_PARAGRAPH_MARKER,
            Cow::Borrowed(""),
        );
        return ok!(
            false;
            Element::Container(Box::new(crate::tree::Container::new(
                ContainerType::Paragraph,
                Vec::new(),
                attributes,
            )))
        );
    }
    success_elements(if elements.len() == 1 {
        Elements::Single(elements.remove(0))
    } else {
        Elements::Multiple(elements)
    })
}

fn wikidot_literal_text<'t>(source: &'t str) -> Element<'t> {
    if source.contains('\u{001f}') {
        Element::Text(Cow::Owned(source.replace('\u{001f}', "")))
    } else {
        Element::Text(Cow::Borrowed(source))
    }
}

fn try_consume_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Consuming tokens until end of raw");
    let ending_token = match parser.current().token {
        Token::Raw => Token::Raw,
        Token::LeftRaw => Token::RightRaw,
        _ => panic!("Current token is not a starting raw"),
    };

    if parser.settings().layout.legacy() {
        return consume_wikidot_raw(parser);
    }

    if ending_token == Token::Raw {
        trace!("First token is '@@', checking for special cases");

        let next_1 = parser.look_ahead_err(0)?;
        let next_2 = parser.look_ahead_err(1)?;

        if next_2.token == Token::Raw
            && let Some(generated) = parser.generated_for(next_1).cloned()
        {
            parser.step_n(3)?;
            return success_elements(Element::Delayed(DelayedElement::raw(
                parser.full_text().inner(),
                generated.source_range.clone(),
                &[generated],
            )));
        }

        match (next_1.token, next_2.token) {
            (Token::Raw, Token::Raw) => {
                trace!("Found meta-raw (\"@@@@@@\"), returning");
                parser.step_n(3)?;
                return success_elements(text!("@@"));
            }

            (Token::Raw, Token::Other) if parser.token_slice(next_2) == "@" => {
                trace!("Found single-raw (\"@@@@@\"), returning");
                parser.step_n(3)?;
                return success_elements(text!("@"));
            }

            (Token::Raw, _) => {
                trace!("Found empty raw (\"@@@@\"), returning");
                parser.step_n(2)?;
                return ok!(Elements::None);
            }

            (Token::LineBreak, Token::Raw) => {
                parser.step_n(3)?;
                return finish_double_at_raw(parser, text!(" "));
            }

            (Token::ParagraphBreak, Token::Raw) => {
                trace!("Found interrupted raw, aborting");
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }

            (_, Token::Raw) => {
                trace!("Found single-element raw, returning");
                parser.step_n(3)?;
                return finish_double_at_raw(parser, raw!(parser.token_slice(next_1)));
            }

            _ => {}
        }
    }

    let current = parser.step()?;
    let (start, mut end) = (current, current);
    let mut generated = Vec::new();
    let mut crossed_break = false;

    loop {
        let token = parser.current().token;

        trace!("Received token '{}' inside raw", token.name());

        let trailing = parser
            .look_ahead(0)
            .filter(|trailing| parser.generated_for(trailing).is_none())
            .map(|trailing| (trailing.token, parser.token_slice(trailing)));
        if ending_token == Token::RightRaw
            && matches!(
                token,
                Token::Quote | Token::TableColumnRight | Token::ClearFloatRight
            )
            && matches!(trailing, Some((Token::Other, "@") | (Token::Raw, "@@")))
        {
            let quote = parser.current();
            let quote_head = parser
                .token_slice(quote)
                .strip_suffix('>')
                .expect("quote token ends with >");
            let content_range = start.span_start()..quote.span_end() - 1;
            let slice = parser.full_text().slice_partial(start, quote);
            let content = format!("{slice}{quote_head}");
            parser.step_n(2)?;

            let element = if generated.is_empty() {
                Element::Raw(Cow::Owned(decode_semicolon_entities(&content).into_owned()))
            } else {
                Element::Delayed(DelayedElement::raw(
                    parser.full_text().inner(),
                    content_range,
                    &generated,
                ))
            };
            return success_elements(if matches!(trailing, Some((Token::Raw, _))) {
                Elements::Multiple(vec![element, text!("@")])
            } else {
                Elements::Single(element)
            });
        }

        if token == ending_token {
            trace!("Reached end of raw, returning");

            let content_range = start.span_start()..parser.current().span_start();
            let slice = parser.full_text().slice_partial(start, end);
            parser.step()?;

            if !generated.is_empty() {
                return success_elements(Element::Delayed(DelayedElement::raw(
                    parser.full_text().inner(),
                    content_range,
                    &generated,
                )));
            }

            if ending_token == Token::RightRaw {
                return success_elements(Element::Raw(decode_semicolon_entities(slice)));
            }

            let result = finish_double_at_raw(parser, raw!(slice));
            return if crossed_break {
                result.map(|mut success| {
                    success.item = fold_crossed_break_at_residue(success.item);
                    success
                })
            } else {
                result
            };
        }

        if token == Token::ParagraphBreak {
            trace!("Reached paragraph break, aborting");
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        } else if token == Token::LineBreak {
            let crosses = ending_token == Token::Raw
                && start.span_start() < end.span_start()
                && parser.current_generated().is_none()
                && matches!(trailing, Some((Token::Raw, _)));
            if !crosses {
                trace!("Reached newline, aborting");
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }

            crossed_break = true;
            parser.step()?;
            continue;
        } else if token == Token::InputEnd {
            trace!("Reached end of input, aborting");
            return Err(parser.make_err(ParseErrorKind::EndOfInput));
        }

        if let Some(slot) = parser.current_generated() {
            generated.push(slot.clone());
        }

        trace!("Appending present token to raw");

        end = parser.step()?;
    }
}

fn fold_crossed_break_at_residue<'t>(item: Elements<'t>) -> Elements<'t> {
    match item {
        Elements::None => Elements::None,
        Elements::Single(element) => Elements::Multiple(vec![element, text!(" ")]),
        Elements::Multiple(mut elements) => {
            elements.insert(1, text!(" "));
            Elements::Multiple(elements)
        }
    }
}

fn finish_double_at_raw<'r, 't>(
    parser: &mut Parser<'r, 't>,
    element: Element<'t>,
) -> ParseResult<'r, 't, Elements<'t>> {
    fn generated_ahead<'r, 't>(parser: &Parser<'r, 't>) -> bool {
        parser.current_generated().is_some()
            || matches!(
                parser.current().token,
                Token::RuntimeText | Token::GeneratedPageLink | Token::GeneratedTagLinks
            )
    }

    let source = parser.full_text().inner();
    let start = parser.current().span_start();
    let mut candidate = parser.clone();
    let mut run_end = None;

    while !candidate.current_slice().is_empty()
        && candidate
            .token_slice(candidate.current())
            .bytes()
            .all(|byte| byte == b'@')
    {
        if generated_ahead(&candidate) {
            return success_elements(element);
        }

        run_end = Some(candidate.current().span_end());
        if candidate.step().is_err() {
            break;
        }
    }

    let Some(end) = run_end else {
        return success_elements(element);
    };

    let commit_run = |parser: &mut Parser<'r, 't>| {
        parser.update(&candidate);
        ok!(Elements::Multiple(vec![
            element.clone(),
            wikidot_literal_text(&source[start..end]),
        ]))
    };

    let mut probe = candidate.clone();
    let at_close = loop {
        if generated_ahead(&probe) {
            return success_elements(element);
        }

        match probe.current().token {
            Token::Raw => break probe.clone(),
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                return commit_run(parser);
            }
            _ => {
                if probe.step().is_err() {
                    return commit_run(parser);
                }
            }
        }
    };

    let close_start = at_close.current().span_start();
    let close_end = at_close.current().span_end();

    let mut after_close = at_close.clone();
    let _ = after_close.step();
    let mut scan = after_close.clone();
    let mut later_raw = false;
    loop {
        if generated_ahead(&scan) {
            break;
        }

        match scan.current().token {
            Token::Raw => {
                later_raw = true;
                break;
            }
            Token::LineBreak => {
                let mut next = scan.clone();
                if next.step().is_ok()
                    && !generated_ahead(&next)
                    && next.current().token == Token::Raw
                {
                    later_raw = true;
                }
                break;
            }
            Token::ParagraphBreak | Token::InputEnd => break,
            _ => {
                if scan.step().is_err() {
                    break;
                }
            }
        }
    }

    if later_raw {
        parser.update(&at_close);
        ok!(Elements::Multiple(vec![
            element,
            wikidot_literal_text(&source[start..close_start]),
        ]))
    } else {
        parser.update(&after_close);
        ok!(Elements::Multiple(vec![
            element,
            wikidot_literal_text(&source[start..close_end]),
        ]))
    }
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::Parser;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn with_raw_elements<R>(
        input: &str,
        assert_result: impl FnOnce(Result<Elements<'_>, ParseError>) -> R,
    ) -> R {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut text = input.to_owned();
        crate::preprocess_for_layout(&mut text, Layout::Wikidot);
        let tokenization = crate::tokenize(&text);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let result = parser
            .step()
            .and_then(|_| try_consume_fn(&mut parser))
            .map(|success| success.item);

        assert_result(result)
    }

    #[test]
    fn raw_rule_collects_long_raw_and_left_raw_forms() {
        with_raw_elements("@@a >@ b@@", |result| {
            assert_eq!(result.unwrap(), Elements::Single(raw!("a >@ b")));
        });
        with_raw_elements("@<a @@ b>@", |result| {
            assert_eq!(
                result.unwrap(),
                Elements::Single(Element::AngleRaw(cow!("a @@ b")))
            );
        });
    }

    #[test]
    fn wikidot_raw_spans_follow_the_angle_pass_then_the_double_at_pass() {
        let empty = Element::Partial(PartialElement::WikidotEmptyRawSpan);
        for (source, expected) in [
            ("@@foo @< >@ bar@@", vec![empty.clone()]),
            ("@@a @<x>@ b@@", vec![empty.clone()]),
            ("@@a @<b>>@ c@@", vec![empty.clone()]),
            ("@@a @<x>@>@@", vec![empty.clone()]),
            ("@@a >@ b@@", vec![raw!("a >@ b")]),
            ("@@a @< b@@", vec![raw!("a @< b")]),
            ("@@a @<x>@@@", vec![empty.clone()]),
            ("@@@<x>@b@@", vec![empty.clone()]),
            ("@@ @@<a>@@@", vec![empty.clone()]),
            ("@@@@", vec![empty.clone()]),
            ("@@@@@@", vec![empty, text!("@@")]),
            ("@@token@@", vec![raw!("token")]),
            ("@@\n@@", vec![text!(" ")]),
            ("@@>@@@", vec![raw!(">")]),
            ("@@alpha>@@@", vec![raw!("alpha>")]),
        ] {
            with_raw_elements(source, |result| {
                let elements = match result.unwrap() {
                    Elements::Single(element) => vec![element],
                    Elements::Multiple(elements) => elements,
                    Elements::None => Vec::new(),
                };
                assert_eq!(elements, expected, "{source:?}");
            });
        }
    }

    #[test]
    fn wikidot_raw_span_ending_in_gt_closes_on_the_overlapping_at() {
        with_raw_elements("@@ >@@", |result| {
            assert_eq!(result.unwrap(), Elements::Single(raw!(" >")));
        });
        with_raw_elements("@@ x >@@", |result| {
            assert_eq!(result.unwrap(), Elements::Single(raw!(" x >")));
        });
    }

    #[test]
    fn wikidot_raw_span_ending_in_gt_closes_inside_a_table_cell() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("|| @@ >@@ ||\n");
        let result = crate::parse(&tokenization, &page_info, &settings);
        let (tree, errors) = result.into();

        assert!(errors.is_empty(), "unexpected parse errors: {errors:?}");

        assert_eq!(tree.elements.len(), 1);
        let table = std::iter::once(&Element::LineBreak)
            .chain(tree.elements.iter())
            .find_map(|element| match element {
                Element::Table(table) => Some(table),
                _ => None,
            })
            .expect("one table");
        assert_eq!(table.rows.len(), 1);
        assert_eq!(table.rows[0].cells.len(), 1);
        assert_eq!(
            table.rows[0].cells[0].elements,
            vec![Element::Raw(Cow::Borrowed(" >"))],
        );
    }

    #[test]
    fn wikidot_double_at_raw_angle_overlap_uses_the_angle_raw_owner() {
        with_raw_elements("@@<<A>>@@", |result| {
            assert_eq!(
                result.unwrap(),
                Elements::Multiple(vec![
                    text!("@"),
                    Element::AngleRaw(cow!("<A>")),
                    text!("@"),
                ]),
            );
        });
    }

    #[test]
    fn wikidot_double_at_raw_keeps_a_paired_footnote_after_text() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("x @@text [[footnote]]f[[/footnote]]@@");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while !matches!(parser.current().token, Token::Raw | Token::LeftRaw) {
            parser.step().unwrap();
        }
        let result = try_consume_fn(&mut parser).map(|success| success.item);

        assert_eq!(
            result.unwrap(),
            Elements::Single(raw!("text [[footnote]]f[[/footnote]]")),
        );
    }

    #[test]
    fn wikidot_empty_angle_raw_is_an_empty_inline_owner() {
        // REFCORR351 l02: live counts a bare empty angle raw as an
        // empty-inline unit (it renders nothing, but a spaced pair of
        // units retains an enclosing span), so the rule surfaces the
        // owner partial instead of discarding it. This supersedes the
        // earlier pin that expected the raw to vanish outright.
        with_raw_elements("@<>@", |result| {
            assert_eq!(
                result.unwrap(),
                Elements::Single(Element::Partial(PartialElement::WikidotEmptyRawSpan,)),
            );
        });
    }

    #[test]
    fn left_raw_decodes_wikidot_universal_escaping_entities() {
        assert_eq!(decode_wikidot_angle_raw_entities("&#xD;"), "\r");
        with_raw_elements("@<&copy; &#252; &#8212; &#x2014;>@", |result| {
            assert_eq!(
                result.unwrap(),
                Elements::Single(Element::AngleRaw(cow!(
                    "\u{a9} \u{fc} \u{2014} \u{2014}"
                ))),
            );
        });
    }

    #[test]
    fn left_raw_preserves_unknown_and_incomplete_entities() {
        with_raw_elements("@<&copy &not-an-entity; &copy>@", |result| {
            assert_eq!(
                result.unwrap(),
                Elements::Single(Element::AngleRaw(cow!("&copy &not-an-entity; &copy"))),
            );
        });
    }

    #[test]
    fn left_raw_decodes_cr_entity_after_inner_ampersand() {
        with_raw_elements("@<a&#&#13;b>@", |result| {
            assert_eq!(
                result.unwrap(),
                Elements::Single(Element::AngleRaw(cow!("a&#\0b"))),
            );
        });
    }

    #[test]
    fn double_at_raw_does_not_decode_entities() {
        with_raw_elements("@@&copy; &#252; &#8212;@@", |result| {
            assert_eq!(
                result.unwrap(),
                Elements::Single(raw!("&copy; &#252; &#8212;")),
            );
        });
    }

    #[test]
    #[should_panic(expected = "Current token is not a starting raw")]
    fn raw_rule_panics_if_called_on_non_raw_token() {
        with_raw_elements("plain text", |_| {});
    }

    #[test]
    fn cross_line_double_at_with_extra_at_keeps_boundary_space_and_outer_at() {
        for (source, expected) in [
            (
                "@@x\n@@@",
                "<p><span style=\"white-space: pre-wrap;\">x</span> @</p>",
            ),
            (
                "@@@x\n@@@",
                "<p><span style=\"white-space: pre-wrap;\">@x</span> @</p>",
            ),
        ] {
            let page_info = crate::data::PageInfo::dummy();
            let settings = crate::settings::WikitextSettings::from_mode(
                crate::settings::WikitextMode::Page,
                crate::layout::Layout::Wikidot,
            );
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body;
            assert!(errors.is_empty(), "{source:?}: {errors:#?}");
            assert_eq!(html, expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_angle_raw_decoded_control_whitespace_matches_refcorr136() {
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut text = input.to_owned();
            crate::preprocess_for_layout(&mut text, Layout::Wikidot);
            let tokenization = crate::tokenize(&text);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        };

        for (source, expected) in [
            ("@<&#9;>@", ""),
            ("@<&#10;>@", ""),
            ("@<&#13;>@", ""),
            ("@<&#9;&#10;&#13;>@", ""),
            ("a@<&#9;>@b a@<&#10;>@b a@<&#13;>@b", "<p>a b a b a b</p>"),
            (
                "|| @<&#10;>@ || @<&#13;>@ || @<&#9;>@ ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n<td></td>\n<td></td>\n</tr>\n</table>",
            ),
            (
                "@<a&#9;b>@ @<a&#10;b>@ @<a&#13;b>@ @<&#9;&#32;>@",
                r#"<p><span style="white-space: pre-wrap;">a b</span> <span style="white-space: pre-wrap;">a b</span> <span style="white-space: pre-wrap;">a b</span> <span style="white-space: pre-wrap;">&#32;</span></p>"#,
            ),
            (
                "**@<&#9;>@** **@<&#10;>@** **@<&#13;>@** **a@<&#9;>@b**",
                "<p><strong>a b</strong></p>",
            ),
            (
                "@<&#9;>@\n\n@<&#10;>@\n\n@<&#13;>@\n\na@<&#9;>@b a@<&#10;>@b a@<&#13;>@b\n\n**@<&#9;>@** **@<&#10;>@** **@<&#13;>@** **a@<&#9;>@b**\n\n|| @<&#10;>@ || @<&#13;>@ || @<&#9;>@ ||\n\n@<a&#9;b>@ @<a&#10;b>@ @<a&#13;b>@ @<&#9;&#32;>@",
                concat!(
                    "<p>a b a b a b</p>",
                    "<p><strong>a b</strong></p>",
                    "<table class=\"wiki-content-table\">\n",
                    "<tr>\n<td></td>\n<td></td>\n<td></td>\n</tr>\n",
                    "</table>",
                    r#"<p><span style="white-space: pre-wrap;">a b</span> <span style="white-space: pre-wrap;">a b</span> <span style="white-space: pre-wrap;">a b</span> <span style="white-space: pre-wrap;">&#32;</span></p>"#,
                ),
            ),
            ("@<&#9;>@ @<&#10;>@ @<&#13;>@", "<p></p>"),
            (
                "//@<&#9;>@// //@<&#10;>@// //a@<&#9;>@b//",
                "<p><em>a b</em></p>",
            ),
            (
                "__@<&#9;>@__ __@<&#10;>@__ __a@<&#9;>@b__",
                r#"<p><span style="text-decoration: underline;">a b</span></p>"#,
            ),
            (
                "{{@<&#9;>@}} {{@<&#10;>@}} {{a@<&#9;>@b}}",
                "<p><tt>a b</tt></p>",
            ),
            ("@<&#9;>@ @<&#10;>@ **a b**", "<p><strong>a b</strong></p>"),
            (
                "@@&#9;@@ @@&#10;@@ @@&#13;@@",
                r#"<p><span style="white-space: pre-wrap;">&amp;#9;</span> <span style="white-space: pre-wrap;">&amp;#10;</span> <span style="white-space: pre-wrap;">&amp;#13;</span></p>"#,
            ),
            (
                "@<&#32;>@ @<&#160;>@ @<&nbsp;>@",
                r#"<p><span style="white-space: pre-wrap;">&#32;</span> <span style="white-space: pre-wrap;">&nbsp;</span> <span style="white-space: pre-wrap;">&nbsp;</span></p>"#,
            ),
            (
                "@<>@ @<&#1;>@ @<&#0;>@",
                r#"<p><span style="white-space: pre-wrap;">&amp;#1;</span> <span style="white-space: pre-wrap;">&amp;#0;</span></p>"#,
            ),
        ] {
            assert_eq!(render(source), expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_glued_angle_raw_and_double_at_precedence_match_refcorr140_and_refcorr145()
    {
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut text = input.to_owned();
            crate::preprocess_for_layout(&mut text, Layout::Wikidot);
            let tokenization = crate::tokenize(&text);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        };

        for (source, expected) in [
            (
                "@@<span>x</span>@@",
                r#"<p>@<span style="white-space: pre-wrap;">span&gt;x&lt;/span</span>@</p>"#,
            ),
            (
                "B: @@<a>@@",
                r#"<p>B: @<span style="white-space: pre-wrap;">a</span>@</p>"#,
            ),
            ("C: @@@<a>@@@", "<p>C:</p>"),
            (
                "E: @@<a>@ b@@",
                r#"<p>E: @<span style="white-space: pre-wrap;">a</span> b@@</p>"#,
            ),
            (
                "G: @@<a&amp;b>@@",
                r#"<p>G: @<span style="white-space: pre-wrap;">a&amp;b</span>@</p>"#,
            ),
            (
                "@@@<a>@@",
                r#"<p>@@<span style="white-space: pre-wrap;">a</span>@</p>"#,
            ),
            ("@@@<a>@ b@@", ""),
            (
                "line1
@@@<a>@@@
line2",
                "<p>line1<br />
<br />
line2</p>",
            ),
            ("@@@@<a>@@@", ""),
            (
                "a@@ @@<span>x</span>@@",
                r#"<p>a@@ @<span style="white-space: pre-wrap;">span&gt;x&lt;/span</span>@</p>"#,
            ),
            (
                "B: a@@ b @@<span>x</span>@@",
                r#"<p>B: a@@ b @<span style="white-space: pre-wrap;">span&gt;x&lt;/span</span>@</p>"#,
            ),
            (
                "C: @@line1
line2@@ @@<span>x</span>@@",
                r#"<p>C: @@line1<br />
line2@@ @<span style="white-space: pre-wrap;">span&gt;x&lt;/span</span>@</p>"#,
            ),
            (
                "D: a@@ @@<a>@@",
                r#"<p>D: a@@ @<span style="white-space: pre-wrap;">a</span>@</p>"#,
            ),
            (
                "a@@@ @@<a>@@",
                r#"<p>a@@@ @<span style="white-space: pre-wrap;">a</span>@</p>"#,
            ),
            ("a@@ @@<a>@@ @@", "<p>a</p>"),
            ("E: a@@ @<a>@ @@", "<p>E: a</p>"),
            (
                "F: a@@ @@<a>b@@",
                r#"<p>F: a<span style="white-space: pre-wrap;">&#32;</span>&lt;a&gt;b@@</p>"#,
            ),
            (
                "@@x@@@<a>@",
                r#"<p><span style="white-space: pre-wrap;">x</span><span style="white-space: pre-wrap;">a</span></p>"#,
            ),
        ] {
            assert_eq!(render(source), expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_refcorr152_glued_angle_raw_and_pipe_cell_parity() {
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut text = input.to_owned();
            crate::preprocess_for_layout(&mut text, Layout::Wikidot);
            let tokenization = crate::tokenize(&text);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        };

        for (id, source, expected) in [
            (
                "i287-live-witness-table-raw-angle-cell",
                "||h1||h2||\n||theta||@@ @<delta>@ @@||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>h1</td>\n<td>h2</td>\n</tr>\n<tr>\n<td>theta</td>\n<td></td>\n</tr>\n</table>",
            ),
            (
                "i287-table-middle-cell-raw-angle",
                "||a||@@ @<x>@ @@||c||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td></td>\n<td>c</td>\n</tr>\n</table>",
            ),
            (
                "i287-table-run3-glued-angle-cell",
                "||h1||h2||\n||theta||@@@<delta>@@@||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>h1</td>\n<td>h2</td>\n</tr>\n<tr>\n<td>theta</td>\n<td></td>\n</tr>\n</table>",
            ),
            (
                "i287-table-colspan-into-raw-angle-cell",
                "||h1||h2||h3||\n||theta||||@@ @<delta>@ @@||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>h1</td>\n<td>h2</td>\n<td>h3</td>\n</tr>\n<tr>\n<td>theta</td>\n<td colspan=\"2\"></td>\n</tr>\n</table>",
            ),
            (
                "i288-live-witness-glued-angle-crossline-raw",
                "lead@@ @@<span>lead</span>@@ p3 \n@@ @@x@@ @@\n@@@@y@@@@",
                "<p>lead <span style=\"white-space: pre-wrap;\">x</span> @@y</p>",
            ),
            (
                "i288-glued-angle-crossline-next-line-text",
                "lead@@ @@<span>a</span>@@ tail\n@@after",
                // REFCORR354 (bh15): suppressed cross-line double-at raw drops its trailing LF.
                "<p>leadafter</p>",
            ),
            (
                "ctrl-i287-empty-pipe-colspan",
                "||h1||h2||\n||theta||||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>h1</td>\n<td>h2</td>\n</tr>\n<tr>\n<td>theta</td>\n</tr>\n</table>",
            ),
            (
                "ctrl-i287-table-empty-at4-cell",
                "||h1||h2||\n||theta||@@@@||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>h1</td>\n<td>h2</td>\n</tr>\n<tr>\n<td>theta</td>\n<td></td>\n</tr>\n</table>",
            ),
            (
                "ctrl-i287-standalone-doubleat-angle",
                "@@foo @<x>@ bar@@",
                "",
            ),
            (
                "ctrl-i288-same-line-glued-angle-no-closer",
                "a@@ @@<span>x</span>@@",
                "<p>a@@ @<span style=\"white-space: pre-wrap;\">span&gt;x&lt;/span</span>@</p>",
            ),
            (
                "ctrl-i288-crossline-plain-raw",
                "lead@@ body\n@@ next",
                "<p>lead<span style=\"white-space: pre-wrap;\">&#32;body</span> next</p>",
            ),
            (
                "ctrl-i288-between-lines-discard",
                "@@>@@@\n@@foo @< >@ bar@@\n@@a >@ b@@",
                "<p><span style=\"white-space: pre-wrap;\">&gt;</span>@<br />\n<br />\n<span style=\"white-space: pre-wrap;\">a&#32;&gt;@&#32;b</span></p>",
            ),
        ] {
            assert_eq!(render(source), expected, "{id}: {source:?}");
        }
    }

    #[test]
    fn wikidot_raw_spaced_control_ws_siblings_and_guillemet_run4() {
        use crate::data::PageInfo;
        use crate::render::Render;
        use crate::render::html::HtmlRender;

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(
            crate::settings::WikitextMode::Page,
            crate::layout::Layout::Wikidot,
        );
        let render = |input: &str| {
            let mut source = input.to_string();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        assert_eq!(render("@<&#9;>@ @<&#10;>@ @<&#13;>@"), "<p></p>");
        assert_eq!(render("@<&#9;>@"), "");
        assert_eq!(
            render("@@@@<<>>@@"),
            r#"<p>@@@<span style="white-space: pre-wrap;">&lt;&gt;</span>@</p>"#,
        );
    }

    #[test]
    fn wikidot_refcorr160_raw_angle_quad_at_parity() {
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut text = input.to_owned();
            crate::preprocess_for_layout(&mut text, Layout::Wikidot);
            let tokenization = crate::tokenize(&text);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        };

        for (id, source, expected) in [
            (
                "i319-w51-s2-min-04-raw-angle-quad-at",
                "@@ @<lead>@ @@@@a & b < c@@@@unclosed",
                "<p>@@a &amp; b &lt; cunclosed</p>",
            ),
            (
                "i319-w51-s2-min-05-raw-angle-triple-at-angle",
                "@@ @<lead>@ @@@<  spaced  >@",
                "<p><span style=\"white-space: pre-wrap;\">&#32;&#32;spaced&#32;&#32;</span></p>",
            ),
            (
                "ctrl-i319-raw-angle-plain-close",
                "@@ @<lead>@ @@after",
                "<p>after</p>",
            ),
        ] {
            assert_eq!(render(source), expected, "{id}: {source:?}");
        }
    }

    #[test]
    fn wikidot_refcorr164_raw_precedence_and_glued_closer_parity() {
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut text = input.to_owned();
            crate::preprocess_for_layout(&mut text, Layout::Wikidot);
            let tokenization = crate::tokenize(&text);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        };

        for (id, source, expected) in [
            (
                "i335-live-witness-angle-precedence-over-earlier-double-at",
                "@@a @<x@@>@",
                "<p>@@a <span style=\"white-space: pre-wrap;\">x@@</span></p>",
            ),
            (
                "i335-live-witness-angle-precedence-with-footnote",
                "@@[[footnote]]nf[[/footnote]] @<x@@>@",
                concat!(
                    "<p>@@<sup class=\"footnoteref\"><a id=\"footnoteref-1\" ",
                    "href=\"javascript:;\" class=\"footnoteref\" ",
                    "onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup> ",
                    "<span style=\"white-space: pre-wrap;\">x@@</span></p>",
                    "<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div>",
                    "<div class=\"footnote-footer\" id=\"footnote-1\">",
                    "<a href=\"javascript:;\" ",
                    "onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. nf",
                    "</div></div>",
                ),
            ),
            (
                "i335-variation-angle-with-inner-double-at-and-later-closer",
                "@@a @<x@@>@ b@@",
                "",
            ),
            (
                "i335-control-double-at-with-unclosed-angle-still-closes",
                "@@a @<x@@",
                "<p><span style=\"white-space: pre-wrap;\">a&#32;@&lt;x</span></p>",
            ),
            (
                "i335-control-double-at-closed-before-glued-triple-at-angle",
                "@@a @@@<x>@",
                "<p><span style=\"white-space: pre-wrap;\">a&#32;</span><span style=\"white-space: pre-wrap;\">x</span></p>",
            ),
            (
                "i336-live-witness-glued-3-4-at-angle-discard-trailing-run",
                "@@@<angle>@@@@@z@@\n\n||||@@@@<angle>@@@@ ||",
                concat!(
                    "<p>@@z@@</p>",
                    "<table class=\"wiki-content-table\">\n",
                    "<tr>\n",
                    "<td colspan=\"2\">@</td>\n",
                    "</tr>\n",
                    "</table>",
                ),
            ),
            (
                "i336-variation-glued-3-at-angle-discard-trailing-glued-angle",
                "@@@<a>@@@@<b >@",
                "<p><span style=\"white-space: pre-wrap;\">b&#32;</span></p>",
            ),
            (
                "i336-control-glued-3-at-angle-exact-2-at-closer",
                "@@@<a>@@@",
                "",
            ),
        ] {
            assert_eq!(render(source), expected, "{id}: {source:?}");
        }
    }

    #[test]
    fn wikidot_refcorr167_raw_quad_closer_and_discarded_pre_line_parity() {
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut text = input.to_owned();
            crate::preprocess_for_layout(&mut text, Layout::Wikidot);
            let tokenization = crate::tokenize(&text);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        };

        for (id, source, expected) in [
            (
                "i347-live-witness-quad-closer-trailing-at-raw",
                "@@@<b@@@>@ @@@@<c>@@@@\n@@open x@@",
                "<p>@<span style=\"white-space: pre-wrap;\">c</span><span style=\"white-space: pre-wrap;\">@</span> open x@@</p>",
            ),
            (
                "i347-variation-standalone-triple-at-crossline-empty",
                "@@@\n@@tail",
                "<p><span style=\"white-space: pre-wrap;\">@</span> tail</p>",
            ),
            (
                "i347-control-double-at-crossline-empty",
                "@@\n@@tail",
                "<p>tail</p>",
            ),
            (
                "i352-live-witness-discarded-raw-after-blockquote-blank-line",
                concat!(
                    "> q\n",
                    "\n",
                    "@@a @<b>@ c@@\n",
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell_]]x[[/cell]]\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "<blockquote><p>q</p></blockquote>",
                    "<p><br />\n",
                    "[[table]]<br />\n",
                    "[[row]]<br />\n",
                    "[[cell_]]x[[/cell]]<br />\n",
                    "[[/row]]<br />\n",
                    "[[/table]]</p>",
                ),
            ),
            (
                "i352-variation-discarded-raw-at-start-before-line",
                "@@a @<b>@ c@@\nnext line",
                "<p><br />\nnext line</p>",
            ),
            ("i352-control-standalone-discarded-raw", "@@a @<b>@ c@@", ""),
        ] {
            assert_eq!(render(source), expected, "{id}: {source:?}");
        }
    }

    #[test]
    fn wikidot_historical_raw_superseded_live_controls() {
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut text = input.to_owned();
            crate::preprocess_for_layout(&mut text, Layout::Wikidot);
            let tokenization = crate::tokenize(&text);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        };

        // refcorr81 controls superseded by refcorr85 and refcorr140, plus refcorr96
        // control superseded by refcorr136.
        for (id, source, expected) in [
            (
                "refcorr81-control-doubleat-outside",
                "@@foo @<x>@ bar@@",
                "",
            ),
            (
                "refcorr81-control-valid-run2-overlap",
                "@@<<>>@@",
                r#"<p>@<span style="white-space: pre-wrap;">&lt;&gt;</span>@</p>"#,
            ),
            (
                "refcorr81-control-valid-run3-overlap",
                "@@@<<>>@@",
                r#"<p>@@<span style="white-space: pre-wrap;">&lt;&gt;</span>@</p>"#,
            ),
            (
                "refcorr96-i2595-raw-ht-lf-cr",
                "@<&#9;>@ @<&#10;>@ @<&#13;>@",
                "<p></p>",
            ),
        ] {
            assert_eq!(render(source), expected, "{id}: {source:?}");
        }
    }

    #[test]
    fn wikidot_refcorr253_cross_line_raw_angle_and_inline_delimiters() {
        use crate::render::Render;
        use crate::render::html::HtmlRender;
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        // #682: cross-line @@...\n@@ with nested angle raw and 3+-@ closer before @<...>@
        assert_eq!(
            render("@@a@@<b>@\n@@@<x>@"),
            "<p><span style=\"white-space: pre-wrap;\">x</span></p>",
        );
        assert_eq!(
            render("@@a@@<b&amp;c>@\n@@@<x&lt;y>@z@@@"),
            "<p><span style=\"white-space: pre-wrap;\">x&lt;y</span>z@@@</p>",
        );
        assert_eq!(
            render("@@a@@<b>@\n@@@@<x>@"),
            "<p>@<span style=\"white-space: pre-wrap;\">x</span></p>",
        );
        // #683: cross-line @@...\n@@ adjacent to inline formatting delimiters
        assert_eq!(
            render("**@@a\n@@**"),
            "<p><strong><span style=\"white-space: pre-wrap;\">a</span></strong></p>",
        );
        assert_eq!(render("//@@\n@@//"), "");
        assert_eq!(
            render("**@@a\n@@**x"),
            "<p><strong><span style=\"white-space: pre-wrap;\">a</span></strong> x</p>",
        );
        assert_eq!(
            render("__@@a\n@@__ --@@b\n@@-- ^^@@c\n@@^^ ,,@@d\n@@,,"),
            "<p><span style=\"text-decoration: underline;\"><span style=\"white-space: pre-wrap;\">a</span></span> <span style=\"text-decoration: line-through;\"><span style=\"white-space: pre-wrap;\">b</span></span> <sup><span style=\"white-space: pre-wrap;\">c</span></sup> <sub><span style=\"white-space: pre-wrap;\">d</span></sub></p>",
        );
        assert_eq!(
            render("x //@@\n@@// y\n\nx**@@\n@@**y"),
            "<p>x y</p><p>x y</p>",
        );
    }

    #[test]
    fn wikidot_refcorr354_two_pass_and_suppressed_crossline_raw() {
        use crate::data::PageInfo;
        use crate::render::Render;
        use crate::render::html::HtmlRender;

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(
            crate::settings::WikitextMode::Page,
            crate::layout::Layout::Wikidot,
        );
        let render = |input: &str| {
            let mut source = input.to_string();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        for (id, source, expected) in [
            (
                "refcorr354-bg06",
                "@<x>@@@@<x>@\n@@@> @",
                "<p><span style=\"white-space: pre-wrap;\">x</span>@&gt; @</p>",
            ),
            ("refcorr354-bg09", "a@@one @<x>@ two\n@@b", "<p>ab</p>"),
            ("refcorr354-bh12", "L@@ @<x>@ \n@@R", "<p>LR</p>"),
            (
                "refcorr354-bh15",
                "L@@ @@<span>a</span>@@ tail\n@@R",
                "<p>LR</p>",
            ),
            (
                "refcorr354-bg25",
                "x@@a @<z>@\n@@y@<e>@",
                "<p>xy<span style=\"white-space: pre-wrap;\">e</span></p>",
            ),
            (
                "refcorr354-bh18",
                "L@@a @<x>@ b\n@@**R**",
                "<p>L<strong>R</strong></p>",
            ),
            (
                "refcorr354-bg17-ctrl",
                "a@@@\n@@b",
                "<p>a<span style=\"white-space: pre-wrap;\">@</span> b</p>",
            ),
            (
                "refcorr354-bg18-ctrl",
                "a@@\n@@@\n@@c",
                "<p>a @<br />\n@@c</p>",
            ),
        ] {
            assert_eq!(render(source), expected, "{id}: {source:?}");
        }
    }
}

#[cfg(test)]
mod targeted_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::delayed::{InputSegment, TextOrigin};
    use crate::layout::Layout;
    use crate::parsing::{ExtractedToken, Parser, Token};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn token(kind: Token, slice: &str, span: std::ops::Range<usize>) -> ExtractedToken {
        ExtractedToken::new(kind, slice, span)
    }

    fn step_to_span_start(parser: &mut Parser<'_, '_>, span_start: usize) {
        while parser.current().span_start() < span_start {
            parser.step().unwrap();
        }
        assert_eq!(parser.current().span_start(), span_start);
    }

    fn runtime_text_tokenization(
        source: &str,
        range: std::ops::Range<usize>,
    ) -> crate::tokenizer::Tokenization<'_> {
        crate::tokenizer::tokenize_delayed_segments(
            source,
            &[
                InputSegment::text(0..range.start, TextOrigin::Authored),
                InputSegment::text(range, TextOrigin::RuntimeScalar),
            ],
        )
    }

    #[test]
    fn raw_try_consume_special_token_sequences() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let source = "@";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![token(Token::Raw, "@", 0..1)]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert!(try_consume_fn(&mut parser).is_err());

        let source = "@@@@<";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Raw, &source[0..2], 0..2),
            token(Token::Raw, &source[2..4], 2..4),
            token(Token::Quote, &source[4..5], 4..5),
            token(Token::InputEnd, "", 5..5),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert_eq!(
            try_consume_fn(&mut parser)
                .map(|success| success.item)
                .unwrap(),
            Elements::Single(Element::Partial(PartialElement::WikidotEmptyRawSpan)),
        );

        let source = "@@>@@@";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Raw, &source[0..2], 0..2),
            token(Token::RightRaw, &source[2..4], 2..4),
            token(Token::Raw, &source[4..6], 4..6),
            token(Token::InputEnd, "", 6..6),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert_eq!(
            try_consume_fn(&mut parser)
                .map(|success| success.item)
                .unwrap(),
            Elements::Multiple(vec![raw!(">"), text!("@")]),
        );
    }

    #[test]
    fn raw_guillemet_sentinel_is_restored_in_angle_raw() {
        use crate::preproc::typography::{
            WIKIDOT_LEFT_GUILLEMET_SENTINEL, WIKIDOT_RIGHT_GUILLEMET_SENTINEL,
        };

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = format!(
            "@@{}{}x{}{}@",
            WIKIDOT_LEFT_GUILLEMET_SENTINEL,
            WIKIDOT_LEFT_GUILLEMET_SENTINEL,
            WIKIDOT_RIGHT_GUILLEMET_SENTINEL,
            WIKIDOT_RIGHT_GUILLEMET_SENTINEL,
        );
        let mut tokens = vec![token(Token::Raw, &source[0..2], 0..2)];
        for (index, ch) in source.char_indices().skip(1) {
            if index >= 2 {
                let end = index + ch.len_utf8();
                tokens.push(token(Token::Other, &source[index..end], index..end));
            }
        }
        tokens.push(token(Token::InputEnd, "", source.len()..source.len()));
        let tokenization = crate::tokenize(&source);
        let custom = tokenization.with_tokens(tokens);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let result = try_consume_fn(&mut parser).map(|success| success.item);
        assert!(result.is_ok());
    }

    fn with_native_raw_elements<R>(
        input: &str,
        assert_result: impl FnOnce(Result<Elements<'_>, ParseError>) -> R,
    ) -> R {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tokenization = crate::tokenize(input);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let result = parser
            .step()
            .and_then(|_| try_consume_fn(&mut parser))
            .map(|success| success.item);

        assert_result(result)
    }

    #[test]
    fn wikidot_control_raw_sibling_line_end_checks_crlf_and_rejects_text() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "@<&#9;>@ @<&#10;>@\r\n\r\nnext";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 8 {
            parser.step().unwrap();
        }
        let line_end = wikidot_control_ws_angle_raw_spaced_siblings_line_end(&parser, 0);
        assert_eq!(line_end, Some(source.find("\r\n").unwrap()));

        let source = "@<&#9;>@ @<&#10;>@\nnext";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 8 {
            parser.step().unwrap();
        }
        assert_eq!(
            wikidot_control_ws_angle_raw_spaced_siblings_line_end(&parser, 0),
            None
        );

        let source = "@<&#9;>@ @<text>@\n\nnext";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 8 {
            parser.step().unwrap();
        }
        assert_eq!(
            wikidot_control_ws_angle_raw_spaced_siblings_line_end(&parser, 0),
            None
        );
    }

    #[test]
    fn wikidot_anchor_raw_probe_rejects_nonempty_anchor_head() {
        let source = "[[a_name]]\n@<>@ tail";
        let opener_start = source.find("@<>@").unwrap();
        assert!(!wikidot_bof_scored_anchor_leading_empty_raw(
            source,
            opener_start,
            opener_start + 4,
        ));
    }

    #[test]
    fn wikidot_literal_text_discards_the_internal_control_sentinel() {
        assert_eq!(
            wikidot_literal_text("a\u{001f}b"),
            Element::Text(Cow::Owned("ab".to_owned())),
        );
    }

    #[test]
    fn native_raw_closers_preserve_url_tail_and_angle_content() {
        with_native_raw_elements("@@https://example.com@@@@", |result| {
            assert_eq!(
                result.unwrap(),
                Elements::Multiple(vec![raw!("https://example.com"), text!("@@")]),
            );
        });
        with_native_raw_elements("@<x>@@", |result| {
            assert_eq!(
                result.unwrap(),
                Elements::Multiple(vec![raw!("x"), text!("@")]),
            );
        });
    }

    #[test]
    fn crossed_break_residue_preserves_an_empty_result() {
        assert_eq!(
            fold_crossed_break_at_residue(Elements::None),
            Elements::None
        );
    }

    #[test]
    fn finish_double_at_raw_checks_generated_tails_and_scan_errors() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);

        let source = "@@x@@y";
        let tokenization = runtime_text_tokenization(source, 5..6);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        step_to_span_start(&mut parser, 5);
        assert_eq!(
            finish_double_at_raw(&mut parser, raw!("x")).unwrap().item,
            Elements::Single(raw!("x")),
        );

        let source = "@@x@@@@tail";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        step_to_span_start(&mut parser, 5);
        let exhausted = crate::work::with_limits(None, Some(0), || {
            assert_eq!(
                finish_double_at_raw(&mut parser, raw!("x")).unwrap().item,
                Elements::Multiple(vec![raw!("x"), text!("@@")]),
            );
        });
        assert_eq!(exhausted, Err(crate::work::Exhaustion::WorkBudgetExceeded));

        let source = "@@x@@@@tail";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        step_to_span_start(&mut parser, 5);
        let exhausted = crate::work::with_limits(None, Some(1), || {
            assert_eq!(
                finish_double_at_raw(&mut parser, raw!("x")).unwrap().item,
                Elements::Multiple(vec![raw!("x"), text!("@@")]),
            );
        });
        assert_eq!(exhausted, Err(crate::work::Exhaustion::WorkBudgetExceeded));

        let source = "@@x@@@@y@@z";
        let tokenization = runtime_text_tokenization(source, 5..7);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        step_to_span_start(&mut parser, 5);
        assert!(finish_double_at_raw(&mut parser, raw!("x")).is_ok());

        let source = "@@x@@@@y@@z";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        step_to_span_start(&mut parser, 5);
        let exhausted = crate::work::with_limits(None, Some(3), || {
            assert!(finish_double_at_raw(&mut parser, raw!("x")).is_ok());
        });
        assert_eq!(exhausted, Err(crate::work::Exhaustion::WorkBudgetExceeded));
    }
}
