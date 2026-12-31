/*
 * parsing/rule/impls/block/blocks/iftags.rs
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
use crate::data::PageInfo;
use crate::delayed::DelayedElement;
use crate::parsing::rule::impls::block::parser::{BlockBodyStart, GateHeadClose};
use crate::parsing::{ElementCondition, ParagraphSplitEntry, ParagraphSplitKind};
use std::borrow::Cow;

pub const BLOCK_IFTAGS: BlockRule = BlockRule {
    kind: BlockKind::IfTags,
    name: "block-iftags",
    accepts_names: &["iftags"],
    accepts_star: false,
    accepts_score: false,
    accepts_newlines_outside_body: true,
    parse_fn,
};

fn parse_conditions<'r, 't>(
    parser: &Parser<'r, 't>,
    spec: Option<&'t str>,
) -> Result<Vec<ElementCondition<'t>>, ParseError> {
    match spec {
        Some(spec) if !parser.settings().layout.legacy() && spec.trim().is_empty() => {
            Err(parser.make_err(ParseErrorKind::BlockMissingArguments))
        }
        Some(spec) => Ok(ElementCondition::parse_with_commas(spec)),
        None if parser.settings().layout.legacy() => Ok(Vec::new()),
        None => Err(parser.make_err(ParseErrorKind::BlockMissingArguments)),
    }
}

fn literal_span_gate<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
) -> ParseResult<'r, 't, Elements<'t>> {
    let text = parser.full_text().inner();
    if !opener_head_matches(text, opener_start, name) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let start = opener_start;
    let mut line_breaks: Vec<LiteralLineBreak> = Vec::new();

    loop {
        match parser.current().token {
            Token::RightBlock => {
                parser.step()?;
                break;
            }
            Token::InputEnd
            | Token::ParagraphBreak
            | Token::LeftBlock
            | Token::LeftBlockEnd => {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            _ => {
                record_line_break(parser, &mut line_breaks);
                parser.step()?;
            }
        };
    }

    let end = parser.current().span_start();
    let (elements, paragraph_split) =
        literal_unit_elements(text, start, end, &line_breaks);
    let mut success = crate::parsing::ParseSuccess::new(elements, Vec::new(), true);
    success.paragraph_split = paragraph_split;
    Ok(success)
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct LiteralLineBreak {
    start: usize,
    end: usize,
    is_paragraph_break: bool,
}

fn record_line_break(parser: &Parser<'_, '_>, line_breaks: &mut Vec<LiteralLineBreak>) {
    let token = parser.current();
    if matches!(token.token, Token::LineBreak | Token::ParagraphBreak) {
        line_breaks.push(LiteralLineBreak {
            start: token.span_start(),
            end: token.span_end(),
            is_paragraph_break: token.token == Token::ParagraphBreak,
        });
    }
}

fn literal_unit_elements<'t>(
    source: &'t str,
    start: usize,
    end: usize,
    line_breaks: &[LiteralLineBreak],
) -> (Elements<'t>, Option<Vec<ParagraphSplitEntry>>) {
    if line_breaks.is_empty() {
        return (
            Elements::Single(Element::Text(Cow::Borrowed(&source[start..end]))),
            None,
        );
    }

    let mut elements = Vec::with_capacity(line_breaks.len() * 2 + 1);
    let mut counts: Vec<ParagraphSplitEntry> = Vec::new();
    let mut segment_count = 0_usize;
    let mut segment_split = false;
    let mut at_break_run_end = false;
    let mut chunk_start = start;
    for &line_break in line_breaks {
        if line_break.start > chunk_start {
            elements.push(Element::Text(Cow::Borrowed(
                &source[chunk_start..line_break.start],
            )));
            segment_count += 1;
            at_break_run_end = false;
        }
        if line_break.is_paragraph_break {
            if at_break_run_end {
                counts.push((0, true, ParagraphSplitKind::Paragraph));
            } else {
                if !matches!(elements.last(), Some(Element::LineBreak)) {
                    elements.push(Element::LineBreak);
                    segment_count += 1;
                }
                counts.push((segment_count, true, ParagraphSplitKind::Paragraph));
                segment_count = 0;
                at_break_run_end = true;
            }
            segment_split = true;
        } else if !matches!(elements.last(), Some(Element::LineBreak)) {
            elements.push(Element::LineBreak);
            segment_count += 1;
            at_break_run_end = false;
        }
        chunk_start = line_break.end;
    }
    if chunk_start < end {
        elements.push(Element::Text(Cow::Borrowed(&source[chunk_start..end])));
        segment_count += 1;
    }
    counts.push((segment_count, true, ParagraphSplitKind::Paragraph));

    let paragraph_split = if segment_split && counts.len() >= 2 {
        Some(counts)
    } else {
        None
    };
    (Elements::Multiple(elements), paragraph_split)
}

fn gate_pre_break(source: &[u8], opener_start: usize) -> bool {
    let mut i = opener_start;
    let mut saw_quote = false;
    let mut saw_bare_whitespace = false;
    while i > 0 {
        match source[i - 1] {
            b' ' | b'\t' => {
                saw_bare_whitespace = true;
                i -= 1;
            }
            b'>' => {
                saw_quote = true;
                i -= 1;
            }
            _ => break,
        }
    }
    if saw_bare_whitespace && !saw_quote {
        return false;
    }
    if i == 0 || source[i - 1] != b'\n' {
        return false;
    }
    let mut line_end = i - 1;
    if line_end > 0 && source[line_end - 1] == b'\r' {
        line_end -= 1;
    }
    let mut line_start = line_end;
    while line_start > 0 && source[line_start - 1] != b'\n' {
        line_start -= 1;
    }
    source[line_start..line_end]
        .iter()
        .any(|byte| !matches!(byte, b' ' | b'\t' | b'>'))
}

fn opener_head_matches(text: &str, opener_start: usize, name: &str) -> bool {
    let Some(rest) = text.get(opener_start..) else {
        return false;
    };
    let Some(head) = rest.strip_prefix("[[") else {
        return false;
    };
    head.trim_start()
        .as_bytes()
        .get(..name.len())
        .is_some_and(|word| word.eq_ignore_ascii_case(name.as_bytes()))
}

fn opener_starts_line(parser: &Parser<'_, '_>, name: &str, opener_start: usize) -> bool {
    let text = parser.full_text().inner();
    if !opener_head_matches(text, opener_start, name) {
        return false;
    }
    let bytes = text.as_bytes();
    let mut start = opener_start;
    while start > 0 && matches!(bytes[start - 1], b' ' | b'\t' | b'\0') {
        start -= 1;
    }
    start == 0 || bytes[start - 1] == b'\n'
}

fn result_is_invisible(result: &ParseResult<'_, '_, Elements<'_>>) -> bool {
    let Ok(success) = result else {
        return false;
    };
    match &success.item {
        Elements::None => true,
        Elements::Single(element) => matches!(element, Element::Delayed(_)),
        Elements::Multiple(elements) => elements
            .iter()
            .all(|element| matches!(element, Element::Delayed(_))),
    }
}

fn spec_contains_complete_comment(spec: &str) -> bool {
    let mut pos = 0;
    while let Some(relative) = spec[pos..].find("[!--") {
        let open = pos + relative;
        if spec[open + "[!--".len()..].contains("--]") {
            return true;
        }
        pos = open + "[!--".len();
    }
    false
}

fn fused_comment_head_close_at(source: &str, opener_start: usize) -> Option<usize> {
    let rest = source.get(opener_start..)?;
    let relative = rest.find("]]")?;
    if relative < "[!--".len() {
        return None;
    }
    let close_start = opener_start + relative;
    let bytes = source.as_bytes();
    if &bytes[close_start - 2..close_start] != b"--" {
        return None;
    }
    if bytes.get(close_start + 2) == Some(&b']') {
        return None;
    }
    let head = &source[opener_start..close_start];
    let open = head.rfind("[!--")?;
    if head[open + "[!--".len()..].contains("--]") {
        return None;
    }
    Some(close_start + 2)
}

fn advance_to_source_byte<'r, 't>(
    parser: &mut Parser<'r, 't>,
    byte: usize,
) -> Result<(), ParseError> {
    while parser.current().token != Token::InputEnd
        && parser.current().span_start() < byte
    {
        parser.step()?;
    }
    Ok(())
}

pub(crate) fn iftags_head_keeps_inline_body<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    if !parser.settings().layout.legacy()
        || parser.wikidot_iftags_resolved()
        || parser.in_wikidot_iftags_span()
    {
        return false;
    }

    let source = parser.full_text().inner();
    let spec_start = parser.current().span_start();
    let mut probe = parser.clone();
    let (spec_end, head_end) = loop {
        let token = probe.current();
        match token.token {
            Token::RightBlock => break (token.span_start(), token.span_end()),
            Token::RightLink
            | Token::LineBreak
            | Token::ParagraphBreak
            | Token::InputEnd
            | Token::LeftBlock
            | Token::LeftBlockEnd => return false,
            _ => {
                if probe.step().is_err() {
                    return false;
                }
            }
        }
    };

    let Some(spec) = source.get(spec_start..spec_end) else {
        return false;
    };
    if spec_contains_complete_comment(spec) {
        return false;
    }
    let conditions = ElementCondition::parse_cow_with_commas(Cow::Owned(spec.to_owned()));
    if !check_iftags(parser.page_info(), &conditions) {
        return false;
    }

    let bytes = source.as_bytes();
    let mut index = head_end;
    while matches!(bytes.get(index), Some(b' ' | b'\t')) {
        index += 1;
    }
    if matches!(bytes.get(index), None | Some(b'\n' | b'\r')) {
        return false;
    }

    let mut body_probe = probe.clone();
    if body_probe.step().is_err() {
        return true;
    }
    match body_probe.wikidot_iftags_pairing_end().0 {
        Some(body_end) => source
            .get(head_end..body_end)
            .is_some_and(|body| !body.trim().is_empty()),
        None => true,
    }
}

fn prepend_head_leftover<'r, 't>(
    result: ParseResult<'r, 't, Elements<'t>>,
) -> ParseResult<'r, 't, Elements<'t>> {
    match result {
        Ok(mut success) => {
            if let Some(counts) = &mut success.paragraph_split
                && let Some(first) = counts.first_mut()
            {
                first.0 += 1;
            }
            success.item = match success.item {
                Elements::Multiple(mut elements) => {
                    elements.insert(0, Element::Text(Cow::Borrowed("]")));
                    Elements::Multiple(elements)
                }
                Elements::Single(element) => {
                    Elements::Multiple(vec![Element::Text(Cow::Borrowed("]")), element])
                }
                Elements::None => Elements::Single(Element::Text(Cow::Borrowed("]"))),
            };
            Ok(success)
        }
        Err(error) => Err(error),
    }
}

impl<'r, 't> Parser<'r, 't>
where
    'r: 't,
{
    pub(crate) fn skip_discarded_iftags_segment(&mut self, same_line: bool) -> bool {
        if self.settings().layout.legacy()
            && (self.wikidot_iftags_resolved() || self.in_wikidot_iftags_span())
        {
            return false;
        }
        if self.current().token != Token::LeftBlock {
            return false;
        }
        let next_name = match self.look_ahead(0) {
            Some(token) if token.token == Token::Whitespace => self.look_ahead(1),
            other => other,
        };
        if !next_name.is_some_and(|token| {
            token.token == Token::Identifier && token.slice.eq_ignore_ascii_case("iftags")
        }) {
            return false;
        }

        let mut probe = self.clone();
        if probe.step().is_err() {
            unreachable!("look_ahead(0) confirmed next token exists");
        }
        if probe.current().token == Token::Whitespace && probe.step().is_err() {
            unreachable!("look_ahead(1) confirmed iftags token exists");
        }

        let name_token = probe.current();
        if name_token.token != Token::Identifier
            || !name_token.slice.eq_ignore_ascii_case("iftags")
        {
            unreachable!("next_name already matched iftags identifier");
        }
        let spec_start = name_token.span_end();
        if probe.step().is_err() {
            return false;
        }

        let spec_end = loop {
            match probe.current().token {
                Token::RightBlock | Token::RightLink => {
                    break probe.current().span_start();
                }
                Token::LineBreak
                | Token::ParagraphBreak
                | Token::InputEnd
                | Token::LeftBlock
                | Token::LeftBlockEnd => return false,
                _ => {
                    if probe.step().is_err() {
                        return false;
                    }
                }
            }
        };

        let spec = &self.full_text().inner()[spec_start..spec_end];
        if spec.trim_start().starts_with('*')
            || spec.contains("[!--")
            || spec.contains("[[")
        {
            return false;
        }

        let conditions = match parse_conditions(&probe, Some(spec)) {
            Ok(conditions) => conditions,
            Err(_) => return false,
        };
        let include_body = check_iftags(self.page_info(), &conditions);
        if include_body {
            return false;
        }

        if probe.step().is_err() {
            return false;
        }
        let Some(pairing_end) = probe.wikidot_iftags_pairing_end().0 else {
            return false;
        };

        loop {
            if probe.current().span_start() >= pairing_end {
                break;
            }
            if probe.current().token == Token::InputEnd
                || probe.at_hard_body_end_boundary()
                || (probe.discarding_hidden_body() && probe.at_hidden_body_boundary())
                || (same_line
                    && matches!(
                        probe.current().token,
                        Token::LineBreak | Token::ParagraphBreak
                    ))
            {
                return false;
            }
            if probe.step().is_err() {
                unreachable!();
            }
        }
        if probe.current().span_start() != pairing_end
            || probe.current().token != Token::LeftBlockEnd
            || probe.at_hard_body_end_boundary()
            || (probe.discarding_hidden_body() && probe.at_hidden_body_boundary())
        {
            return false;
        }

        if probe.step().is_err() {
            unreachable!();
        }
        loop {
            match probe.current().token {
                Token::RightBlock | Token::RightLink => break,
                Token::InputEnd => unreachable!("pairing_end verified closer"),
                _ => {
                    if probe.step().is_err() {
                        unreachable!();
                    }
                }
            }
        }
        if probe.step().is_err() {
            return false;
        }

        self.update(&probe);
        true
    }
}

fn parse_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Parsing iftags block (name '{name}', in-head {in_head})");
    assert!(!flag_star, "IfTags doesn't allow star flag");
    assert!(!flag_score, "IfTags doesn't allow score flag");
    assert_block_name(&BLOCK_IFTAGS, name);

    if parser.wikidot_iftags_resolved() {
        return literal_span_gate(parser, name, opener_start);
    }

    let opener_at_line_start = opener_starts_line(parser, name, opener_start)
        || (parser.settings().layout.legacy()
            && parser.virtual_gate_chain_reaches(opener_start));

    if parser.in_wikidot_iftags_span_at(opener_start) {
        return literal_span_gate(parser, name, opener_start);
    }

    let fused_comment_head_end =
        fused_comment_head_close_at(parser.full_text().inner(), opener_start);
    let (conditions, body_start, head_close) = match fused_comment_head_end {
        Some(head_end) => {
            advance_to_source_byte(parser, head_end)?;
            (Vec::new(), BlockBodyStart::Inline, GateHeadClose::Block)
        }
        None => parser.get_gate_head_with_body_start(
            &BLOCK_IFTAGS,
            in_head,
            false,
            |parser, spec| {
                if let Some(spec) = spec
                    && (spec_contains_complete_comment(spec)
                        || parser.settings().layout.legacy() && spec.contains(']'))
                {
                    return Err(parser.make_err(ParseErrorKind::RuleFailed));
                }
                parse_conditions(parser, spec)
            },
        )?,
    };
    let head_fused = matches!(head_close, GateHeadClose::Fused);

    let spaced_head = !head_fused
        && body_start == BlockBodyStart::Inline
        && parser.current().token == Token::Whitespace
        && matches!(
            parser
                .full_text()
                .inner()
                .as_bytes()
                .get(parser.current().span_end()),
            Some(b'\n') | Some(b'\r'),
        );
    let whitespace_only_body = !head_fused
        && body_start == BlockBodyStart::Inline
        && parser.current().token == Token::Whitespace
        && matches!(
            parser.look_ahead(0),
            Some(next) if next.token == Token::LeftBlockEnd,
        );
    if !head_fused
        && body_start == BlockBodyStart::Inline
        && parser.current().token == Token::Whitespace
        && !spaced_head
        && !whitespace_only_body
        && !(parser.settings().layout.legacy()
            && parser
                .look_ahead(0)
                .is_some_and(|token| token.token == Token::Underscore)
            && parser.look_ahead(1).is_some_and(|token| {
                matches!(
                    token.token,
                    Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                )
            }))
    {
        parser.step()?;
    }

    let include_body =
        fused_comment_head_end.is_none() && check_iftags(parser.page_info(), &conditions);

    let legacy = parser.settings().layout.legacy();
    let mut designated_end = None;
    if !parser.discarding_hidden_body() && !parser.in_quote_body() {
        let (pairing, _) = parser.wikidot_iftags_pairing_end();
        match pairing {
            Some(end) => {
                designated_end = Some(end);
            }
            None => {
                if legacy || !parser.has_body_end_block(&BLOCK_IFTAGS) {
                    return Err(parser.make_err(ParseErrorKind::RuleFailed));
                }
            }
        }
    } else if legacy {
        if parser.discarding_hidden_body() {
            if !parser.has_two_body_end_blocks(&BLOCK_IFTAGS) {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
        } else if !parser.has_body_end_block(&BLOCK_IFTAGS) {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
    } else if !parser.discarding_hidden_body()
        && !parser.has_body_end_block(&BLOCK_IFTAGS)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let previous_body_end = parser.wikidot_iftags_body_end();
    let previous_span = parser.in_wikidot_iftags_span_flag();
    if designated_end.is_some() {
        parser.set_wikidot_iftags_body_end(designated_end);
        parser.set_in_wikidot_iftags_span(true);
    }

    let result = if !include_body {
        trace!("Conditions failed, skipping hidden body");
        let hidden_start = parser.current().span_start();
        match parser
            .discard_body_elements_with_literal_quote_context(&BLOCK_IFTAGS, body_start)
        {
            Ok(_) => {
                let hidden_end = parser.current().span_start();
                let generated = parser.generated_in_range(hidden_start..hidden_end);
                let suppressed = Element::Delayed(DelayedElement::suppressed(&generated));
                let pre_break = !parser
                    .wikidot_body_closed_with_fused_close(&BLOCK_IFTAGS)
                    && gate_pre_break(
                        parser.full_text().inner().as_bytes(),
                        opener_start,
                    );
                let plain_break = parser.current().token == Token::LineBreak
                    && !parser.token_slice(parser.current()).starts_with('\\');
                let spaced_next = (parser.current().token == Token::Whitespace)
                    .then(|| parser.look_ahead(0))
                    .flatten()
                    .map(|next| (next.token, next.slice.starts_with('\\')));
                let spaced_line_break =
                    matches!(spaced_next, Some((Token::LineBreak, false)));
                let spaced_para_end = matches!(
                    spaced_next,
                    Some((Token::ParagraphBreak | Token::InputEnd, _))
                ) || (spaced_line_break
                    && matches!(
                        parser.look_ahead(1).map(|next| next.token),
                        Some(Token::ParagraphBreak | Token::InputEnd)
                    ));
                if pre_break && spaced_para_end && parser.settings().layout.legacy() {
                    parser.mark_virtual_start_of_line();
                    parser.record_virtual_gate_end(parser.current().span_start());
                    let mut success = crate::parsing::ParseSuccess::new(
                        Elements::Multiple(vec![
                            Element::LineBreak,
                            Element::LineBreak,
                            suppressed,
                        ]),
                        Vec::new(),
                        true,
                    );
                    success.paragraph_split = Some(vec![
                        (3, true, ParagraphSplitKind::Paragraph),
                        (0, true, ParagraphSplitKind::Paragraph),
                    ]);
                    Ok(success)
                } else if (spaced_line_break || spaced_para_end)
                    && parser.settings().layout.legacy()
                {
                    parser.mark_virtual_start_of_line();
                    parser.record_virtual_gate_end(parser.current().span_start());
                    let mut elements = Vec::new();
                    if pre_break && spaced_line_break {
                        elements.push(Element::LineBreak);
                    }
                    elements.push(Element::LineBreak);
                    elements.push(suppressed);
                    ok!(true; Elements::Multiple(elements), Vec::new())
                } else if pre_break
                    && (plain_break || parser.current().token == Token::Quote)
                {
                    let mut success = crate::parsing::ParseSuccess::new(
                        Elements::Single(suppressed),
                        Vec::new(),
                        true,
                    );
                    success.paragraph_split = Some(vec![
                        (1, true, ParagraphSplitKind::Paragraph),
                        (0, true, ParagraphSplitKind::Paragraph),
                    ]);
                    Ok(success)
                } else if pre_break
                    && !matches!(
                        parser.current().token,
                        Token::ParagraphBreak
                            | Token::InputEnd
                            | Token::LeftBlockEnd
                            | Token::LineBreak
                    )
                {
                    parser.mark_virtual_start_of_line();
                    if parser.settings().layout.legacy() {
                        parser.record_virtual_gate_end(parser.current().span_start());
                    }
                    ok!(true; Elements::Multiple(vec![Element::LineBreak, suppressed]), Vec::new())
                } else {
                    ok!(true; suppressed, Vec::new())
                }
            }
            Err(error) => Err(error),
        }
    } else if designated_end.is_some() && parser.native_blockquote_depth().is_none() {
        let head_line_break = body_start == BlockBodyStart::NextPhysicalLine
            && parser.current().token != Token::ParagraphBreak;
        let source_bytes = parser.full_text().inner().as_bytes();
        let at_line_start = {
            let mut i = opener_start;
            while i > 0 && matches!(source_bytes[i - 1], b' ' | b'\t') {
                i -= 1;
            }
            i == 0 || source_bytes[i - 1] == b'\n' || (i == 1 && source_bytes[0] == 0)
        };
        let prev_line_contentful = {
            let mut line_start = opener_start;
            while line_start > 0 && source_bytes[line_start - 1] != b'\n' {
                line_start -= 1;
            }
            let mut line_end = line_start;
            if line_end > 0 {
                line_end -= 1;
                if line_end > 0 && source_bytes[line_end - 1] == b'\r' {
                    line_end -= 1;
                }
            }
            let mut prev_start = line_end;
            while prev_start > 0 && source_bytes[prev_start - 1] != b'\n' {
                prev_start -= 1;
            }
            let line = &source_bytes[prev_start..line_end];
            let content_start = line
                .iter()
                .position(|byte| !matches!(byte, b' ' | b'\t'))
                .unwrap_or(line.len());
            let content_end = line
                .iter()
                .rposition(|byte| !matches!(byte, b' ' | b'\t'))
                .map_or(content_start, |index| index + 1);
            let trimmed = &line[content_start..content_end];
            line.iter().any(|byte| !matches!(byte, b' ' | b'\t'))
                && !(trimmed.starts_with(b"[!--") && trimmed.ends_with(b"--]"))
        };
        let lead_paragraph_break = head_line_break && at_line_start && {
            let mut line_end = opener_start.saturating_sub(1);
            if line_end > 0 && source_bytes[line_end - 1] == b'\r' {
                line_end -= 1;
            }
            let mut line_start = line_end;
            while line_start > 0 && source_bytes[line_start - 1] != b'\n' {
                line_start -= 1;
            }
            source_bytes[line_start..line_end]
                .iter()
                .any(|byte| !matches!(byte, b' ' | b'\t'))
        };
        let lead_line_break = head_line_break && !at_line_start;
        let outer_gate_items_allowed = parser.gate_items_allowed();
        let body_result = if legacy {
            let accepts = parser.accepts_partial();
            if accepts != crate::tree::AcceptsPartial::None
                && parser.accepts_partial_here(accepts)
            {
                let wrapped = &mut crate::parsing::ParserWrap::new(parser, accepts);
                wrapped.get_body_element_segments_iftags(&BLOCK_IFTAGS)
            } else {
                parser.get_body_element_segments_iftags(&BLOCK_IFTAGS)
            }
        } else {
            parser.get_body_element_segments_iftags(&BLOCK_IFTAGS)
        };
        match body_result {
            Ok(body) => {
                let (
                    ((mut segments, mut segment_safe, mut segment_kinds), trailing),
                    errors,
                    paragraph_safe,
                ) = body.into();

                if head_fused && let Some(first) = segments.first_mut() {
                    first.insert(0, Element::Text(Cow::Borrowed("]")));
                }

                trace!(
                    "IfTags parsed {} conditions and {} body segments",
                    conditions.len(),
                    segments.len(),
                );

                trace!("Conditions passed, including elements");
                let fused_close =
                    parser.wikidot_body_closed_with_fused_close(&BLOCK_IFTAGS);
                let (closer_indented, tail_para_scan) = match designated_end {
                    Some(end) if !fused_close => {
                        let source = parser.full_text().inner().as_bytes();
                        let mut i = end;
                        while i > 0 && matches!(source[i - 1], b' ' | b'\t') {
                            i -= 1;
                        }
                        if i == end || i == 0 || source[i - 1] != b'\n' {
                            (false, false)
                        } else {
                            let mut j = i - 1;
                            if j > 0 && source[j - 1] == b'\r' {
                                j -= 1;
                            }
                            (true, j > 0 && source[j - 1] == b'\n')
                        }
                    }
                    _ => (false, false),
                };
                let insulated_tail_break = closer_indented
                    && !tail_para_scan
                    && segments.last().is_some_and(|segment| {
                        matches!(segment.last(), Some(Element::LineBreak))
                    });
                let insulated_tail_para = closer_indented
                    && segments.last().is_some_and(|segment| segment.is_empty())
                    && (tail_para_scan
                        || segments.iter().all(|segment| segment.is_empty()));
                let mut trail_elements: Vec<Element<'t>> = Vec::new();
                let mut trail_paragraph_break = false;
                if trailing {
                    if fused_close {
                        trail_elements.push(Element::LineBreak);
                    } else {
                        match parser.current().token {
                            Token::LineBreak
                                if !parser
                                    .token_slice(parser.current())
                                    .starts_with('\\') =>
                            {
                                parser.step()?;
                                trail_paragraph_break = true;
                            }
                            Token::InputEnd
                                if parser.settings().layout.legacy()
                                    && parser
                                        .full_text()
                                        .inner()
                                        .get(..parser.current().span_start())
                                        .is_some_and(|before| {
                                            before.ends_with([' ', '\t'])
                                        }) =>
                            {
                                trail_elements.push(Element::LineBreak);
                            }
                            Token::ParagraphBreak
                            | Token::InputEnd
                            | Token::LeftBlockEnd => {}
                            Token::Whitespace if parser.settings().layout.legacy() => {
                                parser.step()?;
                                trail_elements.push(Element::LineBreak);
                            }
                            _ => {
                                trail_elements.push(Element::LineBreak);
                            }
                        }
                    }
                }

                if insulated_tail_para
                    && parser.current().token == Token::LineBreak
                    && !parser.token_slice(parser.current()).starts_with('\\')
                {
                    segments.push(vec![
                        Element::Delayed(DelayedElement::typography_boundary()),
                        Element::LineBreak,
                    ]);
                    segment_safe.push(true);
                    segment_kinds.push(ParagraphSplitKind::Paragraph);
                    parser.step()?;
                } else if !trail_paragraph_break
                    && segments.last().is_some_and(|segment| segment.is_empty())
                    && parser.current().token == Token::LineBreak
                    && !parser.token_slice(parser.current()).starts_with('\\')
                {
                    parser.step()?;
                }

                if insulated_tail_break {
                    match parser.current().token {
                        Token::LineBreak
                            if !parser
                                .token_slice(parser.current())
                                .starts_with('\\') =>
                        {
                            parser.step()?;
                            trail_elements.push(Element::LineBreak);
                        }
                        Token::ParagraphBreak | Token::InputEnd | Token::LeftBlockEnd
                            if parser.settings().layout.legacy() =>
                        {
                            trail_elements.push(Element::LineBreak);
                        }
                        _ => {}
                    }
                }

                if closer_indented {
                    parser.mark_virtual_start_of_line();
                }

                if lead_paragraph_break {
                    segments.insert(0, Vec::new());
                    segment_safe.insert(0, true);
                    segment_kinds.insert(0, ParagraphSplitKind::Paragraph);
                }
                if trail_paragraph_break {
                    segments.push(Vec::new());
                    segment_safe.push(true);
                    segment_kinds.push(ParagraphSplitKind::Paragraph);
                }
                if spaced_head && at_line_start {
                    if prev_line_contentful {
                        segments
                            .first_mut()
                            .expect("segments always has a current segment")
                            .insert(0, Element::LineBreak);
                    } else if opener_start == 0
                        && let Some(first) = segments.first_mut()
                        && matches!(first.first(), Some(Element::LineBreak))
                        && let Some(Element::Text(text)) = first.get_mut(1)
                    {
                        *text = Cow::Owned(format!(" {text}"));
                    }
                }

                if segments.len() == 1 && !lead_line_break && trail_elements.is_empty() {
                    let elements =
                        segments.into_iter().next().expect("single segment present");
                    let mut bounded = Vec::with_capacity(elements.len() + 2);
                    bounded.push(Element::Delayed(DelayedElement::typography_boundary()));
                    bounded.extend(elements);
                    bounded.push(Element::Delayed(DelayedElement::typography_boundary()));
                    ok!(paragraph_safe; Elements::Multiple(bounded), errors)
                } else {
                    let last_index = segments.len() - 1;
                    let mut batch = Vec::new();
                    let mut counts = Vec::with_capacity(segments.len());
                    batch.push(Element::Delayed(DelayedElement::typography_boundary()));
                    if lead_line_break {
                        batch.push(Element::LineBreak);
                    }
                    for (index, segment) in segments.into_iter().enumerate() {
                        let mut runs: Vec<(usize, bool)> = Vec::new();
                        if !outer_gate_items_allowed
                            && !segment_safe[index]
                            && segment_kinds[index] == ParagraphSplitKind::Paragraph
                        {
                            for element in &segment {
                                let safe = element.paragraph_safe();
                                match runs.last_mut() {
                                    Some((len, run_safe)) if *run_safe == safe => {
                                        *len += 1;
                                    }
                                    _ => runs.push((1, safe)),
                                }
                            }
                        }
                        if runs.len() <= 1 {
                            runs = vec![(segment.len(), segment_safe[index])];
                        }
                        let run_count = runs.len();
                        batch.extend(segment);
                        if index < last_index {
                            batch.push(Element::LineBreak);
                        }
                        for (run_index, (len, safe)) in runs.into_iter().enumerate() {
                            let mut count = len;
                            if index == 0 && run_index == 0 {
                                count += 1;
                                if lead_line_break {
                                    count += 1;
                                }
                            }
                            if index < last_index && run_index == run_count - 1 {
                                count += 1;
                            }
                            if index == last_index && run_index == run_count - 1 {
                                count += 1;
                                count += trail_elements.len();
                            }
                            counts.push((count, safe, segment_kinds[index]));
                        }
                    }
                    if insulated_tail_break {
                        batch.extend(trail_elements);
                        batch.push(Element::Delayed(
                            DelayedElement::typography_boundary(),
                        ));
                    } else {
                        batch.push(Element::Delayed(
                            DelayedElement::typography_boundary(),
                        ));
                        batch.extend(trail_elements);
                    }
                    let mut success = crate::parsing::ParseSuccess::new(
                        Elements::Multiple(batch),
                        errors,
                        paragraph_safe,
                    );
                    success.paragraph_split = Some(counts);
                    Ok(success)
                }
            }
            Err(error) => Err(error),
        }
    } else if designated_end.is_some()
        && let Some(required_depth) = parser.native_blockquote_depth()
    {
        let result = gather_iftags_body_in_quote(parser, required_depth, body_start);
        if head_fused {
            prepend_head_leftover(result)
        } else {
            result
        }
    } else {
        match parser.get_body_elements_with_literal_quote_context(
            &BLOCK_IFTAGS,
            false,
            body_start,
            None,
        ) {
            Ok(body) => {
                let (mut elements, errors, paragraph_safe) = body.into();

                trace!(
                    "IfTags parsed {} conditions and {} elements",
                    conditions.len(),
                    elements.len(),
                );

                trace!("Conditions passed, including elements");
                if head_fused {
                    elements.insert(0, Element::Text(Cow::Borrowed("]")));
                }
                let mut bounded = Vec::with_capacity(elements.len() + 2);
                bounded.push(Element::Delayed(DelayedElement::typography_boundary()));
                bounded.extend(elements);
                bounded.push(Element::Delayed(DelayedElement::typography_boundary()));
                ok!(paragraph_safe; Elements::Multiple(bounded), errors)
            }
            Err(error) => Err(error),
        }
    };

    let result = if parser.wikidot_body_closed_with_fused_close(&BLOCK_IFTAGS) {
        result.map(|mut success| {
            if let Some(counts) = &mut success.paragraph_split
                && let Some(last) = counts.last_mut()
            {
                last.0 += 1;
            }
            success.item = match success.item {
                Elements::Multiple(mut elements) => {
                    elements.push(Element::Text(Cow::Borrowed("]")));
                    Elements::Multiple(elements)
                }
                Elements::Single(element) => {
                    Elements::Multiple(vec![element, Element::Text(Cow::Borrowed("]"))])
                }
                Elements::None => Elements::Single(Element::Text(Cow::Borrowed("]"))),
            };
            success
        })
    } else {
        result
    };

    if let Some(designated) = designated_end
        && result.is_ok()
        && parser.native_blockquote_depth().is_none()
        && !parser.discarding_hidden_body()
        && parser.current().token == Token::LeftBlockEnd
        && parser.current().span_start() < designated
        && parser.at_body_end_boundary()
    {
        parser.push_pending_iftags_end_swallow(designated);
    }

    if designated_end.is_some() {
        parser.set_wikidot_iftags_body_end(previous_body_end);
        parser.set_in_wikidot_iftags_span(previous_span);
    }
    if opener_at_line_start && result_is_invisible(&result) {
        parser.mark_virtual_start_of_line();
        if parser.settings().layout.legacy() {
            parser.record_virtual_gate_end(parser.current().span_start());
        }
    }
    if let Ok(success) = result.as_ref()
        && !success.paragraph_safe
        && parser.current().token == Token::LineBreak
        && !parser.token_slice(parser.current()).starts_with('\\')
    {
        parser.step()?;
    }
    result
}

fn flush_quote_gate_block<'t>(
    units: &mut Vec<crate::parsing::parser::QuoteEscapedUnit<'t>>,
    open: &mut Option<(
        usize,
        bool,
        Box<crate::parsing::paragraph::ParagraphStack<'t>>,
    )>,
    required_depth: usize,
) {
    use crate::parsing::parser::QuoteEscapedUnit;
    use crate::tree::{AttributeMap, Container, ContainerType};

    if let Some((_, stripped, mut stack)) = open.take() {
        stack.pop_line_break();
        let mut elements = stack.into_elements();
        if !elements.is_empty() {
            let wraps = if stripped { required_depth } else { 0 };
            for _ in 0..wraps {
                elements = vec![Element::Container(Container::new(
                    ContainerType::Blockquote,
                    elements,
                    AttributeMap::new(),
                ))];
            }
            units.push(QuoteEscapedUnit::Elements(elements, false));
        }
    }
}

fn fold_escaped_quote_gate_segments<'t>(
    escaped: Vec<crate::parsing::rule::impls::block::parser::QuoteGateSegment<'t>>,
    required_depth: usize,
) -> Vec<crate::parsing::parser::QuoteEscapedUnit<'t>> {
    use crate::parsing::paragraph::ParagraphStack;
    use crate::parsing::parser::QuoteEscapedUnit;
    use crate::parsing::rule::impls::block::parser::{
        QuoteGateBoundary, QuoteGateSegmentKind,
    };

    let mut units: Vec<QuoteEscapedUnit<'t>> = Vec::new();
    let mut open: Option<(usize, bool, Box<ParagraphStack<'t>>)> = None;
    for segment in escaped {
        match segment.kind {
            QuoteGateSegmentKind::EscapedPlain => {
                flush_quote_gate_block(&mut units, &mut open, required_depth);
                let mut elements = segment.elements;
                while matches!(elements.last(), Some(Element::LineBreak)) {
                    elements.pop();
                }
                if !elements.is_empty() {
                    units.push(QuoteEscapedUnit::Elements(
                        elements,
                        segment.paragraph_safe,
                    ));
                }
            }
            QuoteGateSegmentKind::EscapedQuote { depth, stripped } => {
                let continues = segment.boundary == QuoteGateBoundary::SameRun
                    && matches!(
                        &open,
                        Some((open_depth, open_stripped, _))
                            if *open_depth == depth && *open_stripped == stripped
                    );
                if !continues {
                    flush_quote_gate_block(&mut units, &mut open, required_depth);
                    open =
                        Some((depth, stripped, Box::new(ParagraphStack::new_wikidot())));
                }
                let stack = &mut open.as_mut().expect("open quote block present").2;
                let safe = segment.paragraph_safe;
                for element in segment.elements {
                    stack.push_element(element, safe);
                }
            }
            QuoteGateSegmentKind::QuoteRow(depth) => {
                flush_quote_gate_block(&mut units, &mut open, required_depth);
                if !segment.elements.is_empty() {
                    units.push(QuoteEscapedUnit::Row(
                        depth,
                        segment.elements,
                        segment.paragraph_safe,
                    ));
                }
            }
            QuoteGateSegmentKind::InRun => {
                flush_quote_gate_block(&mut units, &mut open, required_depth);
            }
        }
    }
    flush_quote_gate_block(&mut units, &mut open, required_depth);
    units
}

fn gather_iftags_body_in_quote<'r, 't>(
    parser: &mut Parser<'r, 't>,
    required_depth: usize,
    body_start: BlockBodyStart,
) -> ParseResult<'r, 't, Elements<'t>> {
    use crate::parsing::rule::impls::block::parser::QuoteGateSegmentKind;

    let previous_cursor = parser.quote_body_cursor();
    match body_start {
        BlockBodyStart::NextPhysicalLine => {
            parser.install_quote_body_cursor_with_literal_residuals(required_depth);
        }
        BlockBodyStart::Inline => {
            parser.install_quote_body_cursor_at_current_line_with_literal_residuals(
                required_depth,
            );
        }
    }
    let gathered =
        parser.get_body_element_segments_iftags_in_quote(&BLOCK_IFTAGS, required_depth);
    parser.set_quote_body_cursor(previous_cursor);
    let body = gathered?;
    let ((gate_segments, _trailing), errors, _body_safe) = body.into();

    let mut in_run = Vec::new();
    let mut escaped = Vec::new();
    let mut seen_escape = false;
    for segment in gate_segments {
        if segment.kind != QuoteGateSegmentKind::InRun {
            seen_escape = true;
        }
        if seen_escape {
            escaped.push(segment);
        } else {
            in_run.push(segment);
        }
    }

    let escaped_present = !escaped.is_empty();
    if escaped_present {
        for unit in fold_escaped_quote_gate_segments(escaped, required_depth) {
            parser.push_quote_escaped_unit(unit);
        }
    }

    let paragraph_safe = in_run.iter().all(|segment| segment.paragraph_safe);
    let in_run_all_empty = in_run.iter().all(|segment| segment.elements.is_empty());
    if in_run.is_empty() || (in_run_all_empty && escaped_present) {
        return ok!(paragraph_safe; Elements::None, errors);
    }
    if in_run.len() == 1 {
        let segment = in_run.into_iter().next().expect("single segment present");
        let mut bounded = Vec::with_capacity(segment.elements.len() + 2);
        bounded.push(Element::Delayed(DelayedElement::typography_boundary()));
        bounded.extend(segment.elements);
        bounded.push(Element::Delayed(DelayedElement::typography_boundary()));
        return ok!(paragraph_safe; Elements::Multiple(bounded), errors);
    }
    let last_index = in_run.len() - 1;
    let mut batch = Vec::new();
    let mut counts = Vec::with_capacity(in_run.len());
    batch.push(Element::Delayed(DelayedElement::typography_boundary()));
    for (index, segment) in in_run.into_iter().enumerate() {
        let mut count = segment.elements.len();
        if index == 0 {
            count += 1;
        }
        batch.extend(segment.elements);
        if index < last_index {
            batch.push(Element::LineBreak);
            count += 1;
        }
        if index == last_index {
            count += 1;
        }
        counts.push((count, segment.paragraph_safe, segment.split_kind));
    }
    batch.push(Element::Delayed(DelayedElement::typography_boundary()));
    let mut success = crate::parsing::ParseSuccess::new(
        Elements::Multiple(batch),
        errors,
        paragraph_safe,
    );
    success.paragraph_split = Some(counts);
    Ok(success)
}

pub(crate) fn iftags_conditions_match(
    conditions: &[ElementCondition],
    tags: &[Cow<str>],
) -> bool {
    !conditions.is_empty() && ElementCondition::check_ignore_ascii_case(conditions, tags)
}

pub fn check_iftags(info: &PageInfo, conditions: &[ElementCondition]) -> bool {
    trace!("Checking iftags");
    iftags_conditions_match(conditions, &info.tags)
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::*;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::settings::{WikitextMode, WikitextSettings};
    use std::borrow::Cow;

    #[test]
    fn iftags_gate_body_beyond_the_pairing_window_still_pairs() {
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let info = PageInfo {
            tags: vec![Cow::Borrowed("テーマ")],
            ..PageInfo::dummy()
        };
        let body = "body line\n".repeat(9000);
        let source = format!("[[iftags +テーマ]]\n{body}\n[[/iftags]]\nAFTER\n");
        let tokenization = crate::tokenize(&source);
        let (tree, _errors) = crate::parse(&tokenization, &info, &settings).into();
        let html = crate::render::html::HtmlRender
            .render(&tree, &info, &settings)
            .body;

        assert!(html.contains("body line"), "{}", html.len());
        assert!(html.contains("AFTER"));
        assert!(!html.contains("[[iftags"), "gate fell back to literal text");
    }

    #[test]
    fn iftags_head_splits_on_delimiter_runs_and_spans_lines() {
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let info = PageInfo {
            tags: vec![cow!("fruit"), cow!("component")],
            ..PageInfo::dummy()
        };

        fn body_rendered(
            source: &str,
            info: &PageInfo,
            settings: &WikitextSettings,
        ) -> bool {
            let tokenization = crate::tokenize(source);
            let (tree, errors) = crate::parse(&tokenization, info, settings).into();
            assert!(errors.is_empty(), "{source}: {errors:?}");
            format!("{tree:?}").contains("body")
        }

        for source in [
            "[[iftags +fruit component]]body[[/iftags]]",
            "[[iftags +fruit,,component]]body[[/iftags]]",
            "[[iftags +fruit, ,component]]body[[/iftags]]",
            "[[iftags +FRUIT]]body[[/iftags]]",
            "[[iftags\n+fruit]]body[[/iftags]]",
            "[[iftags\n+fruit component]]body[[/iftags]]",
        ] {
            assert!(body_rendered(source, &info, &settings), "{source}");
        }

        for source in [
            "[[iftags]]body[[/iftags]]",
            "[[iftags +fruit,,+missing]]body[[/iftags]]",
            "[[iftags -fruit]]body[[/iftags]]",
        ] {
            assert!(!body_rendered(source, &info, &settings), "{source}");
        }
    }

    #[test]
    fn iftags_empty_conditions_drop_and_conditions_compare_tags() {
        let legacy = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tagless = PageInfo {
            tags: Vec::new(),
            ..PageInfo::dummy()
        };
        let tagged = PageInfo::dummy();
        assert!(!tagged.tags.is_empty());

        fn body_rendered(
            source: &str,
            info: &PageInfo,
            settings: &WikitextSettings,
        ) -> bool {
            let tokenization = crate::tokenize(source);
            let (tree, errors) = crate::parse(&tokenization, info, settings).into();
            assert!(errors.is_empty(), "{errors:?}");
            format!("{tree:?}").contains("body")
        }

        for source in ["[[iftags]]body[[/iftags]]", "[[iftags   ]]body[[/iftags]]"] {
            assert!(!body_rendered(source, &tagless, &legacy), "{source}");
            assert!(!body_rendered(source, &tagged, &legacy), "{source}");
        }

        assert!(!body_rendered(
            "[[iftags +]]body[[/iftags]]",
            &tagless,
            &legacy
        ));
        assert!(!body_rendered(
            "[[iftags +]]body[[/iftags]]",
            &tagged,
            &legacy
        ));
        let modern = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        for source in ["[[iftags]]body[[/iftags]]", "[[iftags   ]]body[[/iftags]]"] {
            let tokenization = crate::tokenize(source);
            let (_tree, errors) = crate::parse(&tokenization, &tagged, &modern).into();
            assert!(
                errors
                    .iter()
                    .any(|error| error.kind() == ParseErrorKind::BlockMissingArguments),
                "{source}: {errors:?}",
            );
        }

        let info = PageInfo {
            tags: vec![Cow::Borrowed("alpha"), Cow::Borrowed("gamma")],
            ..PageInfo::dummy()
        };
        let included = ElementCondition::parse("+alpha -beta");
        let excluded = ElementCondition::parse("+alpha -gamma");

        assert!(check_iftags(&info, &included));
        assert!(!check_iftags(&info, &excluded));
        assert!(check_iftags(&info, &ElementCondition::parse("+ALPHA")));
        assert!(!check_iftags(&info, &ElementCondition::parse("-ALPHA")));
        assert!(check_iftags(&info, &ElementCondition::parse("GAMMA")));
        assert!(!check_iftags(
            &info,
            &ElementCondition::parse("+alpha +gamma +beta")
        ));
    }

    #[test]
    fn wikidot_false_iftags_cross_nested_with_module_leaves_after_text() {
        let info = PageInfo::dummy();
        let legacy = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[iftags +component]]\n[[module Rate]]\n[[/iftags]]\n[[/module]]\nAfter text";
        let tokenization = crate::tokenize(source);
        let (tree, _) = crate::parse(&tokenization, &info, &legacy).into();
        let html = crate::render::Render::render(
            &crate::render::html::HtmlRender,
            &tree,
            &info,
            &legacy,
        )
        .body;
        assert!(html.contains("[[iftags +component]]"), "{html}");
        assert!(html.contains("After text"), "{html}");
    }

    #[test]
    fn wikidot_iftags_repeated_and_post_expansion_regressions() {
        let info = PageInfo::dummy();
        let legacy = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let repeated_modules = concat!(
            "[[iftags +missing1]]\n[[module rate]]\n[[/iftags]]\n",
            "[[module CSS]]\nbody {}\n[[/module]]\n",
            "[[iftags +missing2]]\n[[module rate]]\n[[/iftags]]\n",
            "[[module ListPages limit=\"1\"]]\nitem\n[[/module]]\n",
        );
        let mut text = repeated_modules.to_owned();
        crate::preprocess_for_layout(&mut text, Layout::Wikidot);
        let tokenization = crate::tokenize(&text);
        let (tree, _) = crate::parse(&tokenization, &info, &legacy).into();
        let output = crate::render::Render::render(
            &crate::render::html::HtmlRender,
            &tree,
            &info,
            &legacy,
        );
        assert_eq!(output.body, "<p>TODO: module ListPages</p>");
        assert!(
            output.styles.iter().any(|style| style.contains("body{}")),
            "{:?}",
            output.styles,
        );

        let repeated_nested = concat!(
            "[[iftags -foo]][[iftags -bar]]**one**[[/iftags]]\n\n",
            "[[iftags -foo]][[iftags -baz]]//two//[[/iftags]]",
        );
        let mut text = repeated_nested.to_owned();
        crate::preprocess_for_layout(&mut text, Layout::Wikidot);
        let tokenization = crate::tokenize(&text);
        let (tree, _) = crate::parse(&tokenization, &info, &legacy).into();
        let html = crate::render::Render::render(
            &crate::render::html::HtmlRender,
            &tree,
            &info,
            &legacy,
        )
        .body;
        assert_eq!(
            html,
            "<p>[[iftags -bar]]<strong>one</strong>[[/iftags]]</p><p>[[iftags -foo]][[iftags -baz]]<em>two</em></p>",
        );
    }

    /// Live Wikidot pin: https://sandbox-for-codex.wikidot.com/p3-parser-fn-audit-20261208-135303-82097556
    /// (rev 0, revision_id=1548881479, cases p3-25 and p3-29).
    #[test]
    fn wikidot_iftags_non_recursive_nested_math_and_crossed_inline_siblings() {
        let info = PageInfo::dummy();
        let legacy = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let mut text = source.to_owned();
            crate::preprocess_for_layout(&mut text, Layout::Wikidot);
            let tokenization = crate::tokenize(&text);
            let (tree, _) = crate::parse(&tokenization, &info, &legacy).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &info,
                &legacy,
            )
            .body
        };

        // #2532 (p3-25): truthy outer [[iftags -foo]] keeps nested [[iftags]] literal in block/inline math.
        let nested_math_block = concat!(
            "[[iftags -foo]]\n",
            "[[math]]\n",
            "[[iftags -foo]]x^2[[/iftags]][[iftags +foo]]y^2[[/iftags]]\n",
            "[[/math]]\n",
            "[[/iftags]]",
        );
        assert_eq!(
            render(nested_math_block),
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} [[iftags -foo]]x^2[[/iftags]][[iftags +foo]]y^2[[/iftags]] \\end{equation}</div>",
        );

        let nested_math_inline = concat!(
            "[[iftags -foo]]\n",
            "[[$ [[iftags -foo]]a+b[[/iftags]][[iftags +foo]]c+d[[/iftags]] $]]\n",
            "[[/iftags]]",
        );
        assert_eq!(
            render(nested_math_inline),
            "<p><span class=\"math-inline\">$[[iftags -foo]]a+b[[/iftags]][[iftags +foo]]c+d[[/iftags]]$</span></p>",
        );

        // Top-level math still evaluates top-level sibling [[iftags]] blocks.
        assert_eq!(
            render(
                "[[math]]\n[[iftags -foo]]x^2[[/iftags]][[iftags +foo]]y^2[[/iftags]]\n[[/math]]"
            ),
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x^2 \\end{equation}</div>",
        );
        assert_eq!(
            render("[[$ [[iftags -foo]]a+b[[/iftags]][[iftags +foo]]c+d[[/iftags]] $]]"),
            "<p><span class=\"math-inline\">$a+b$</span></p>",
        );
        assert_eq!(
            render("[[iftags -foo]][[$ A [[/iftags]] [[iftags -foo]]B[[/iftags]] $]]"),
            "<p><span class=\"math-inline\">$A B$</span></p>",
        );

        // #2533 (p3-29): inline formatting crossing sibling [[iftags]] blocks strips the second gate.
        assert_eq!(
            render(
                "[[iftags -foo]]**open[[/iftags]] mid [[iftags -foo]]close**[[/iftags]]"
            ),
            "<p><strong>open mid close</strong></p>",
        );
        assert_eq!(
            render(
                "[[iftags -foo]]//open[[/iftags]] mid [[iftags -foo]]close//[[/iftags]]"
            ),
            "<p><em>open mid close</em></p>",
        );
        assert_eq!(
            render(
                "[[iftags -foo]]**open[[/iftags]] mid [[iftags +foo]]drop[[/iftags]][[iftags -foo]]close**[[/iftags]]"
            ),
            "<p><strong>open mid close</strong></p>",
        );
        let p3_29 = concat!(
            "**bold [[iftags -foo]]mid[[/iftags]][[iftags +foo]]no[[/iftags]] end**\n",
            "[[iftags -foo]]**open[[/iftags]] mid [[iftags -foo]]close**[[/iftags]]\n",
            "> [[iftags -foo]]quoted\n",
            "> line2[[/iftags]]\n",
            "[[iftags -foo]]\n",
            "> quoted-block\n",
            "[[/iftags]]",
        );
        assert_eq!(
            render(p3_29),
            "<p><strong>bold mid end</strong><br />\n<strong>open mid close</strong></p><blockquote><p>quoted<br />\nline2</p></blockquote><blockquote><p>quoted-block</p></blockquote>",
        );
    }

    // Live pin: https://sandbox-for-codex.wikidot.com/n10-en-triage-20261208-120156-5cf1a104
    // rev 0 (revision_id=1548880178, case n10_17_iftags_nested_if).
    #[test]
    fn wikidot_iftags_nested_hash_if_wrapping_div_open_and_close() {
        let info = PageInfo::dummy();
        let legacy = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut text = concat!(
            "[[iftags [[#if {$x} | - | + ]]]]\n",
            "[[div class=\"w\"]]\n",
            "[[/iftags]]\n",
            "[[iftags [[#if {$y} | - | + ]]]]\n",
            "[[/div]]\n",
            "[[/iftags]]",
        )
        .to_owned();
        crate::preprocess_for_layout(&mut text, Layout::Wikidot);
        let tokenization = crate::tokenize(&text);
        let (tree, errors) = crate::parse(&tokenization, &info, &legacy).into();
        let html = crate::render::Render::render(
            &crate::render::html::HtmlRender,
            &tree,
            &info,
            &legacy,
        )
        .body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html, "<div class=\"w\"></div>");
    }

    #[test]
    fn wikidot_iftags_crossing_form_blocks() {
        let info = PageInfo {
            tags: Vec::new(),
            ..PageInfo::dummy()
        };
        let legacy = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut text = input.to_owned();
            crate::preprocess_for_layout(&mut text, Layout::Wikidot);
            let tokenization = crate::tokenize(&text);
            let (tree, _) = crate::parse(&tokenization, &info, &legacy).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &info,
                &legacy,
            )
            .body
        };

        assert_eq!(
            render("[[iftags +nonexistent]]\n[[form]]\n[[/iftags]]\n**bold**\n[[/form]]"),
            "<p>[[iftags +nonexistent]]<br />\n<span style=\"white-space: pre-wrap;\">[[form]]</span><br />\n<span style=\"white-space: pre-wrap;\">[[/iftags]]</span><br />\n<span style=\"white-space: pre-wrap;\">**bold**</span><br />\n<span style=\"white-space: pre-wrap;\">[[/form]]</span></p>",
        );
        assert_eq!(
            render("[[iftags -nonexistent]]\n[[form]]\n[[/iftags]]\n**bold**\n[[/form]]"),
            "<p>[[iftags -nonexistent]]<br />\n<span style=\"white-space: pre-wrap;\">[[form]]</span><br />\n<span style=\"white-space: pre-wrap;\">[[/iftags]]</span><br />\n<span style=\"white-space: pre-wrap;\">**bold**</span><br />\n<span style=\"white-space: pre-wrap;\">[[/form]]</span></p>",
        );
        assert_eq!(
            render(
                "[[iftags +nonexistent]]\n[[form]]\n[[/iftags]]\n**bold**\n[[/form]]\n[[/iftags]]"
            ),
            "",
        );
        assert_eq!(
            render(
                "[[iftags -nonexistent]]\n[[form]]\n[[/iftags]]\n**bold**\n[[/form]]\n[[/iftags]]"
            ),
            "<p><span style=\"white-space: pre-wrap;\">[[form]]</span><br />\n<span style=\"white-space: pre-wrap;\">[[/iftags]]</span><br />\n<span style=\"white-space: pre-wrap;\">**bold**</span><br />\n<span style=\"white-space: pre-wrap;\">[[/form]]</span></p>",
        );
        assert_eq!(
            render("[[iftags +nonexistent]]\n[[form]]\n[[/iftags]]\n**bold**"),
            "<p><strong>bold</strong></p>",
        );
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_iftags_tests {
    use super::*;
    use crate::layout::Layout;
    use crate::parsing::{ExtractedToken, Parser, Token};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn token<'a>(
        kind: Token,
        slice: &'a str,
        span: std::ops::Range<usize>,
    ) -> ExtractedToken<'a> {
        ExtractedToken {
            token: kind,
            slice,
            span,
        }
    }

    #[test]
    fn literal_unit_elements_covers_break_runs_and_plain_breaks() {
        let source = "a\n\nb";
        let breaks = [
            LiteralLineBreak {
                start: 1,
                end: 2,
                is_paragraph_break: true,
            },
            LiteralLineBreak {
                start: 2,
                end: 3,
                is_paragraph_break: true,
            },
        ];
        let (elements, split) = literal_unit_elements(source, 0, 4, &breaks);
        assert!(matches!(elements, Elements::Multiple(_)));
        assert!(split.is_some());

        let (elements, split) = literal_unit_elements(
            "a\nb",
            0,
            3,
            &[LiteralLineBreak {
                start: 1,
                end: 2,
                is_paragraph_break: false,
            }],
        );
        assert!(matches!(elements, Elements::Multiple(_)));
        assert!(split.is_none());

        let (elements, split) = literal_unit_elements(
            "a\n\nb",
            0,
            4,
            &[
                LiteralLineBreak {
                    start: 1,
                    end: 2,
                    is_paragraph_break: false,
                },
                LiteralLineBreak {
                    start: 2,
                    end: 3,
                    is_paragraph_break: false,
                },
            ],
        );
        assert!(matches!(elements, Elements::Multiple(_)));
        assert!(split.is_none());

        let (elements, split) = literal_unit_elements("plain", 0, 5, &[]);
        assert!(matches!(elements, Elements::Single(_)));
        assert!(split.is_none());
    }

    #[test]
    fn gate_pre_break_and_head_matching_cover_edge_positions() {
        assert!(gate_pre_break(b"prev\r\n[[iftags", 6));
        assert!(!gate_pre_break(b"\n  [[iftags", 3));
        assert!(!gate_pre_break(b"x[[iftags", 1));
        assert!(!gate_pre_break(b"[[iftags", 0));
        assert!(!gate_pre_break(b"\n> [[iftags", 3));

        assert!(!opener_head_matches("short", 9, "iftags"));
        assert!(!opener_head_matches("not-brackets", 0, "iftags"));
        assert!(opener_head_matches("[[IfTags]]", 0, "iftags"));

        assert_eq!(fused_comment_head_close_at("[[]]", 0), None);
        assert_eq!(
            fused_comment_head_close_at("[[iftags [!--x--]--]]", 0),
            None
        );
        assert_eq!(
            fused_comment_head_close_at("[[iftags [!--x--]]", 0),
            Some(18)
        );
        assert_eq!(fused_comment_head_close_at("[[iftags]]]", 0), None);
    }

    #[test]
    fn prepend_head_leftover_covers_single_none_multiple_and_error() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[iftags]]x[[/iftags]]");
        let parser = Parser::new(&tokenization, &page_info, &settings);

        let mut success = crate::parsing::ParseSuccess::new(
            Elements::Single(text!("x")),
            Vec::new(),
            true,
        );
        success.paragraph_split = Some(vec![(1, true, ParagraphSplitKind::Paragraph)]);
        let result = prepend_head_leftover(Ok(success));
        assert!(
            matches!(result, Ok(success) if matches!(success.item, Elements::Multiple(_)))
        );

        let success = crate::parsing::ParseSuccess::new(Elements::None, Vec::new(), true);
        let result = prepend_head_leftover(Ok(success));
        assert!(
            matches!(result, Ok(success) if matches!(success.item, Elements::Single(_)))
        );

        let success = crate::parsing::ParseSuccess::new(
            Elements::Multiple(vec![text!("x")]),
            Vec::new(),
            true,
        );
        let result = prepend_head_leftover(Ok(success));
        assert!(
            matches!(result, Ok(success) if matches!(success.item, Elements::Multiple(_)))
        );

        let result =
            prepend_head_leftover(Err(parser.make_err(ParseErrorKind::RuleFailed)));
        assert!(result.is_err());
    }

    #[test]
    fn head_keeps_inline_body_rejects_comment_spec_and_missing_opener() {
        let page_info = PageInfo {
            tags: vec![Cow::Borrowed("tag")],
            ..PageInfo::dummy()
        };
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[iftags +tag [!--x--]]body[[/iftags]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 8 {
            parser.step().expect("advance into iftags head");
        }
        assert!(!iftags_head_keeps_inline_body(&parser));

        let source = "[[iftags +tag]]body[[/iftags]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 8 {
            parser.step().expect("advance into iftags head");
        }
        assert!(iftags_head_keeps_inline_body(&parser));

        let source = "x[[iftags +tag]]body[[/iftags]]";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!opener_starts_line(&parser, "iftags", 1));
        let source = "  [[iftags +tag]]body[[/iftags]]";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(opener_starts_line(&parser, "iftags", 2));
    }

    #[test]
    fn skip_discarded_iftags_segment_covers_false_and_malformed_shapes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for (source, same_line) in [
            ("plain", false),
            ("[[div]]x[[/div]]", false),
            ("[[iftags +missing]]body[[/iftags]]", false),
            ("[[iftags *x]]body[[/iftags]]", false),
            ("[[iftags -x\n]]body[[/iftags]]", false),
            ("[[iftags -x]]body", false),
            ("[[iftags -x]]body\nmore[[/iftags]]", true),
            (
                "[[iftags -x]][[iftags -x]]body[[/iftags]][[/iftags]]",
                false,
            ),
            ("[[iftags -missing]]body[[/iftags]] ", false),
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token != Token::LeftBlock
                && parser.current().token != Token::InputEnd
            {
                parser.step().expect("advance to left block");
            }
            let skipped = parser.skip_discarded_iftags_segment(same_line);
            if source.starts_with("[[iftags +missing]]body[[/iftags]]") && !same_line {
                assert!(skipped, "{source}");
            }
        }
    }

    #[test]
    fn iftags_parse_branches_cover_spacing_crlf_and_nested_shapes() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[iftags +missing]] \nbody\n[[/iftags]]",
            "[[iftags +missing]]\nbody\n[[/iftags]]",
            "prev\r\n[[iftags +missing]]\nbody\n[[/iftags]]",
            "[[iftags +missing]]\r\nbody\r\n[[/iftags]]",
            "[[iftags +missing]]\nbody\n [[/iftags]]",
            "[[iftags +missing]]\nbody\n [[/iftags]]\r\n",
            "[[iftags +missing]]body [[/iftags]] ",
            "[[iftags +missing]]\nbody\n [[/iftags]]",
            "[[iftags +missing]][[iftags +missing2]]body[[/iftags]][[/iftags]]",
            "[[iftags +missing]]\n> quote\n[[/iftags]]",
            "> [[iftags +missing]]\n> body\n> [[/iftags]]",
            "> [[iftags +missing]]quote[[/iftags]]",
            "[[iftags +missing]] [[/iftags]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (_tree, _errors) = crate::parse(&tokenization, &info, &settings).into();
        }
        let modern = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        for source in [
            "[[iftags +missing]]body[[/iftags]]",
            "[[iftags +missing]]body",
            "[[iftags]]body[[/iftags]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (_tree, _errors) = crate::parse(&tokenization, &info, &modern).into();
        }
    }

    #[test]
    fn iftags_literal_and_head_helpers_cover_false_and_comment_paths() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("plain");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(literal_span_gate(&mut parser, "iftags", 0).is_err());
        assert!(!opener_starts_line(&parser, "iftags", 0));
        let tokenization = crate::tokenize("[[iftags +tag [!--x--]]body[[/iftags]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 8 {
            parser.step().expect("advance into head");
        }
        assert!(!iftags_head_keeps_inline_body(&parser));
        let tagged = PageInfo {
            tags: vec![Cow::Borrowed("tag")],
            ..PageInfo::dummy()
        };
        let tokenization = crate::tokenize("[[iftags +tag]]body[[/iftags]]");
        let mut parser = Parser::new(&tokenization, &tagged, &settings);
        while parser.current().span_start() < 8 {
            parser.step().expect("advance into head");
        }
        assert!(iftags_head_keeps_inline_body(&parser));

        let (elements, split) = literal_unit_elements(
            "a\n\nb",
            0,
            4,
            &[
                LiteralLineBreak {
                    start: 1,
                    end: 2,
                    is_paragraph_break: false,
                },
                LiteralLineBreak {
                    start: 2,
                    end: 3,
                    is_paragraph_break: true,
                },
            ],
        );
        assert!(matches!(elements, Elements::Multiple(_)));
        assert!(split.is_some());
        let (elements, _) = literal_unit_elements(
            "a\n",
            0,
            2,
            &[LiteralLineBreak {
                start: 1,
                end: 2,
                is_paragraph_break: false,
            }],
        );
        assert!(matches!(elements, Elements::Multiple(_)));
    }

    #[test]
    fn iftags_hidden_and_designated_bodies_cover_spacing_crlf_and_quotes() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "prev\n[[iftags -missing]] \n[[/iftags]]",
            "[[iftags -missing]] \n[[/iftags]]",
            "prev\r\n[[iftags -missing]]\nbody\n[[/iftags]]",
            "[[iftags -missing]]\r\nbody\r\n[[/iftags]]",
            "prev\r\n[[iftags -missing]]\r\nbody\r\n[[/iftags]]",
            "[[iftags -missing]]\nbody\r\n[[/iftags]]",
            "[[iftags -missing]]\nbody\r\n [[/iftags]]",
            "[[iftags -missing]]\nbody\n [[/iftags]]",
            "[[iftags -missing]]body[[/iftags]] ",
            "[[iftags -missing]]body[[/iftags]]\t",
            "[[iftags -missing]]\nbody\n[[/iftags]] ",
            "[[iftags -missing]]\nbody\n[[/iftags]]\n",
            "[[iftags -missing]]\n> quote\n[[/iftags]]",
            "> [[iftags -missing]]\n> body\n> [[/iftags]]",
            "[[iftags -missing]]\n> line1\n> line2\n[[/iftags]]",
            "> [[iftags -missing]]\n> line1\n> > line2\n> [[/iftags]]",
            "[[iftags -missing]]\n> a\n> > b\n[[/iftags]]",
            "[[iftags -missing]]\n> a\n> b\n[[/iftags]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (_tree, _errors) = crate::parse(&tokenization, &info, &settings).into();
        }
    }

    #[test]
    fn iftags_skip_and_parse_cover_more_malformed_shapes() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for (source, same_line) in [
            ("[[iftags -x]]body[[/iftags]]", false),
            ("[[iftags -x]]body[[/iftags]]x", false),
            ("[[iftags -x]]body[[/iftags]] ", false),
            ("[[iftags -x]]body[[/iftags", false),
            ("[[iftags -x]]body[[/iftag]]", false),
            ("[[iftags -x]]\nbody\n[[/iftags]]", false),
            ("[[iftags -x]]\nbody\n[[/iftags]]", true),
            ("[[iftags -x]]body\n[[/iftags]]", true),
            ("[[iftags]]body[[/iftags]]", false),
            (
                "[[iftags -x]]body[[/iftags]]\n[[iftags -y]]z[[/iftags]]",
                false,
            ),
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &info, &settings);
            while parser.current().token != Token::LeftBlock
                && parser.current().token != Token::InputEnd
            {
                parser.step().expect("advance to left block");
            }
            let _ = parser.skip_discarded_iftags_segment(same_line);
        }
        for source in [
            "[[iftags -missing]]\n[[div]]\n[[/iftags]]",
            "[[iftags -missing]]\n[[div]]x[[/iftags]]",
            "[[iftags -missing]]\n[[div]]x[[/div]]\n[[/iftags]]",
            "[[iftags -missing]]\n[[div]]\n[[/div]]\n[[/iftags]]",
            "[[iftags -missing]]\n> quote\n> more\n[[/iftags]]",
            "[[iftags -missing]]\n> > quote\n[[/iftags]]",
            "[[iftags -missing]]\n> quote\n> > nested\n[[/iftags]]",
            "[[iftags -missing]]\n> \n[[/iftags]]",
            "[[iftags -missing]]\n> [[/iftags]]",
            "[[iftags -missing]]\n> a\n> [[/iftags]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (_tree, _errors) = crate::parse(&tokenization, &info, &settings).into();
        }
    }

    #[test]
    fn iftags_head_keeps_inline_body_token_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let source = "x";
        let custom =
            crate::tokenize(source).with_tokens(vec![token(Token::Other, "x", 0..1)]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!iftags_head_keeps_inline_body(&parser));

        let custom = crate::tokenize(source).with_tokens(vec![
            token(Token::Other, "x", 5..6),
            token(Token::RightBlock, "]]", 3..5),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!iftags_head_keeps_inline_body(&parser));

        let source = "[!--x--]]";
        let custom = crate::tokenize(source).with_tokens(vec![
            token(Token::Other, &source[0..8], 0..8),
            token(Token::RightBlock, &source[8..9], 8..9),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!iftags_head_keeps_inline_body(&parser));

        let mut tagged = PageInfo::dummy();
        tagged.tags = vec![cow!("tag")];
        let source = "\u{5b}\u{5b}iftags +tag]]x";
        let custom = crate::tokenize(source).with_tokens(vec![
            token(Token::Identifier, &source[10..13], 10..13),
            token(Token::RightBlock, &source[13..15], 13..15),
        ]);
        let parser = Parser::new(&custom, &tagged, &settings);
        assert!(iftags_head_keeps_inline_body(&parser));
    }

    #[test]
    fn iftags_skip_discarded_segment_ends_without_input_end() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\u{5b}\u{5b}iftags +missing]]",
            "\u{5b}\u{5b}iftags +missing]]body\u{5b}\u{5b}/iftags]]",
        ] {
            let tokenization = crate::tokenize(source);
            let tokens: Vec<_> = tokenization
                .tokens()
                .iter()
                .filter(|token| token.token != Token::InputEnd)
                .cloned()
                .collect();
            let custom = tokenization.with_tokens(tokens);
            let mut parser = Parser::new(&custom, &page_info, &settings);
            while parser.current().token != Token::LeftBlock {
                parser.step().expect("advance to left block");
            }
            assert!(!parser.skip_discarded_iftags_segment(false));
        }
    }

    #[test]
    fn iftags_parse_crlf_hidden_spacing_and_trailing_space_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "prev\n\u{5b}\u{5b}iftags +missing]]body\u{5b}\u{5b}/iftags]] \nx";
        let tokenization = crate::tokenize(source);
        let _ = crate::parse(&tokenization, &page_info, &settings);

        let mut tagged = PageInfo::dummy();
        tagged.tags = vec![cow!("x")];
        for source in [
            "prev\r\n\u{5b}\u{5b}iftags +x]]\nbody\n\u{5b}\u{5b}/iftags]]",
            "\u{5b}\u{5b}iftags +x]]\nbody\r\n \u{5b}\u{5b}/iftags]]",
            "\u{5b}\u{5b}iftags +x]]\nbody\n \u{5b}\u{5b}/iftags]]",
        ] {
            let tokenization = crate::tokenize(source);
            let _ = crate::parse(&tokenization, &tagged, &settings);
        }

        let source = "\u{5b}\u{5b}iftags +x]]\nbody\n\u{5b}\u{5b}/iftags]] ";
        let tokenization = crate::tokenize(source);
        let tokens: Vec<_> = tokenization
            .tokens()
            .iter()
            .filter(|token| {
                !(token.token == Token::Whitespace
                    && token.span_start() == source.len() - 1)
            })
            .cloned()
            .collect();
        let custom = tokenization.with_tokens(tokens);
        let _ = crate::parse(&custom, &tagged, &settings);
    }

    #[test]
    fn iftags_parse_body_and_quote_error_paths() {
        let mut tagged = PageInfo::dummy();
        tagged.tags = vec![cow!("x")];
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}iftags +x]]\nbody\n\u{5b}\u{5b}/iftags]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new_with_recursion_limit_and_user_info(
            &tokenization,
            &tagged,
            &settings,
            0,
            &crate::render::SHARED_HANDLE,
        );
        while parser.current().span_start() < 9 {
            parser.step().expect("advance to head spec");
        }
        assert!(parse_fn(&mut parser, "iftags", 0, false, false, true).is_err());

        let mut parser = Parser::new_with_recursion_limit_and_user_info(
            &tokenization,
            &tagged,
            &settings,
            0,
            &crate::render::SHARED_HANDLE,
        );
        while parser.current().span_start() < 9 {
            parser.step().expect("advance to head spec");
        }
        parser.install_quote_body_cursor(1);
        assert!(parse_fn(&mut parser, "iftags", 0, false, false, true).is_err());
    }

    #[test]
    fn iftags_quoted_escape_shapes_cover_plain_segments() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "> \u{5b}\u{5b}iftags -missing]]\nplain\n> \u{5b}\u{5b}/iftags]]",
            "> \u{5b}\u{5b}iftags -missing]]\n> body\nplain\n> \u{5b}\u{5b}/iftags]]",
            "> \u{5b}\u{5b}iftags -missing]]\n> body\n\nplain\n> \u{5b}\u{5b}/iftags]]",
            "> \u{5b}\u{5b}iftags -missing]]\n> > deeper\n> body\n> \u{5b}\u{5b}/iftags]]",
        ] {
            let tokenization = crate::tokenize(source);
            let _ = crate::parse(&tokenization, &page_info, &settings);
        }
    }
    fn run_iftags_direct<'r, 't>(
        source: &'t str,
        page_info: &'r PageInfo<'t>,
        settings: &'r WikitextSettings,
        max_depth: Option<usize>,
    ) -> Option<usize> {
        let tokenization = crate::tokenize(source);
        let mut parser = match max_depth {
            Some(depth) => Parser::new_with_recursion_limit_and_user_info(
                &tokenization,
                page_info,
                settings,
                depth,
                &crate::render::SHARED_HANDLE,
            ),
            None => Parser::new(&tokenization, page_info, settings),
        };
        let opener_start = source.find("\u{5b}\u{5b}iftags").expect("iftags opener");
        let mut head_start = opener_start + 8;
        head_start += usize::from(source.as_bytes().get(head_start) == Some(&b' '));
        while parser.current().span_start() < head_start {
            parser.step().expect("advance to head spec");
        }
        parse_fn(&mut parser, "iftags", opener_start, false, false, true)
            .ok()
            .map(|success| success.item.as_ref().iter().count())
    }

    #[test]
    fn iftags_direct_parse_fn_crlf_hidden_and_fused_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        assert_eq!(
            run_iftags_direct(
                "prev\n\u{5b}\u{5b}iftags +missing]]body\u{5b}\u{5b}/iftags]] \nx",
                &page_info,
                &settings,
                None,
            ),
            Some(3),
        );

        let mut tagged = PageInfo::dummy();
        tagged.tags = vec![cow!("x")];
        for source in [
            "prev\r\n\u{5b}\u{5b}iftags +x]]\nbody\n\u{5b}\u{5b}/iftags]]",
            "\u{5b}\u{5b}iftags +x]]\nbody\r\n \u{5b}\u{5b}/iftags]]",
            "\u{5b}\u{5b}iftags +x]]\nbody\n \u{5b}\u{5b}/iftags]]",
        ] {
            assert!(run_iftags_direct(source, &tagged, &settings, None).is_some());
        }

        let source = "\u{5b}\u{5b}iftags +x]]\nbody\n\u{5b}\u{5b}/iftags]] ";
        let tokenization = crate::tokenize(source);
        let tokens: Vec<_> = tokenization
            .tokens()
            .iter()
            .filter(|token| {
                !(token.token == Token::Whitespace
                    && token.span_start() == source.len() - 1)
            })
            .cloned()
            .collect();
        let custom = tokenization.with_tokens(tokens);
        let mut parser = Parser::new(&custom, &tagged, &settings);
        while parser.current().span_start() < 9 {
            parser.step().expect("advance to head spec");
        }
        let _ = parse_fn(&mut parser, "iftags", 0, false, false, true);

        let source = "\u{5b}\u{5b}iftags +x]]\nbody\n\u{5b}\u{5b}/iftags]]]";
        assert!(run_iftags_direct(source, &tagged, &settings, Some(0)).is_none());

        let source = "> \u{5b}\u{5b}iftags +x]]\nplain\\";
        let tokenization = crate::tokenize(source);
        let opener = source.find("\u{5b}\u{5b}iftags").expect("iftags opener");
        let head_end = source[opener..]
            .find("]]")
            .map(|offset| opener + offset + 2)
            .expect("iftags head");
        let mut parser = Parser::new(&tokenization, &tagged, &settings);
        while parser.current().span_start() < head_end {
            parser.step().expect("advance to body");
        }
        parser.set_native_blockquote_depth(Some(1));
        parser.set_wikidot_iftags_body_end(Some(source.len()));
        parser.set_in_wikidot_iftags_span(true);
        let result =
            gather_iftags_body_in_quote(&mut parser, 1, BlockBodyStart::NextPhysicalLine);
        let success = result.expect("quote gate body");
        assert!(matches!(success.item, Elements::None));
        let units = format!("{:?}", parser.take_quote_escaped_units());
        assert!(units.contains("plain"), "{units}");
        assert!(!units.contains("LineBreak"), "{units}");
    }

    #[test]
    fn iftags_quote_gate_empty_body_and_trailing_input_end() {
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tagged = PageInfo {
            tags: vec![cow!("x")],
            ..PageInfo::dummy()
        };

        let source = "> \u{5b}\u{5b}iftags +x]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &tagged, &settings);
        while parser.current().token != Token::InputEnd {
            parser.step().expect("advance to end");
        }
        parser.set_native_blockquote_depth(Some(1));
        parser.set_wikidot_iftags_body_end(Some(source.len()));
        parser.set_in_wikidot_iftags_span(true);
        let result =
            gather_iftags_body_in_quote(&mut parser, 1, BlockBodyStart::NextPhysicalLine);
        assert!(matches!(
            result.expect("empty quote body").item,
            Elements::None
        ));

        for source in [
            "\u{5b}\u{5b}iftags +x]]\nbody\n\u{5b}\u{5b}/iftags",
            "\u{5b}\u{5b}iftags +x]]\nbody",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) = crate::parse(&tokenization, &tagged, &settings).into();
            let _ = tree;
        }
    }

    #[test]
    fn iftags_fold_escaped_quote_gate_segments_flushes_on_in_run() {
        use crate::parsing::rule::impls::block::parser::{
            QuoteGateBoundary, QuoteGateSegment, QuoteGateSegmentKind,
        };

        let units = fold_escaped_quote_gate_segments(
            vec![
                QuoteGateSegment {
                    elements: vec![Element::Text(Cow::Borrowed("q"))],
                    paragraph_safe: true,
                    kind: QuoteGateSegmentKind::EscapedQuote {
                        depth: 2,
                        stripped: false,
                    },
                    boundary: QuoteGateBoundary::Start,
                    split_kind: ParagraphSplitKind::Paragraph,
                },
                QuoteGateSegment {
                    elements: vec![Element::Text(Cow::Borrowed("ignored"))],
                    paragraph_safe: true,
                    kind: QuoteGateSegmentKind::InRun,
                    boundary: QuoteGateBoundary::NewRun,
                    split_kind: ParagraphSplitKind::Paragraph,
                },
                QuoteGateSegment {
                    elements: vec![Element::Text(Cow::Borrowed("p")), Element::LineBreak],
                    paragraph_safe: true,
                    kind: QuoteGateSegmentKind::EscapedPlain,
                    boundary: QuoteGateBoundary::NewRun,
                    split_kind: ParagraphSplitKind::Paragraph,
                },
                QuoteGateSegment {
                    elements: vec![Element::Text(Cow::Borrowed("r"))],
                    paragraph_safe: true,
                    kind: QuoteGateSegmentKind::QuoteRow(1),
                    boundary: QuoteGateBoundary::NewRun,
                    split_kind: ParagraphSplitKind::Paragraph,
                },
            ],
            1,
        );
        assert_eq!(units.len(), 3);
    }

    #[test]
    fn iftags_batch31_direct_quote_empty_in_run_and_unclosed_closer() {
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tagged = PageInfo {
            tags: vec![cow!("x")],
            ..PageInfo::dummy()
        };

        let source = "> \u{5b}\u{5b}iftags +x]]\n";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &tagged, &settings);
        while parser.current().token != Token::InputEnd {
            parser.step().expect("advance to end");
        }
        parser.set_native_blockquote_depth(Some(1));
        parser.set_wikidot_iftags_body_end(Some(source.len()));
        let result = gather_iftags_body_in_quote(&mut parser, 1, BlockBodyStart::Inline);
        assert!(result.is_ok());

        for source in [
            "> \u{5b}\u{5b}iftags +x]]\n> body\n> \u{5b}\u{5b}/iftags",
            "\u{5b}\u{5b}iftags +x]]\nbody\n\u{5b}\u{5b}/iftags",
            "\u{5b}\u{5b}iftags +x]]body\u{5b}\u{5b}/iftags]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) = crate::parse(&tokenization, &tagged, &settings).into();
            let _ = tree;
        }
        let ftml_settings =
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        for source in [
            "\u{5b}\u{5b}iftags +x]]\na\n \u{5b}\u{5b}/iftags]]\n\n",
            "\u{5b}\u{5b}iftags +x]]\na\n \u{5b}\u{5b}/iftags]]",
            "\u{5b}\u{5b}iftags +x]]\na\n \u{5b}\u{5b}/iftags]]\u{5b}\u{5b}/div]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &tagged, &ftml_settings).into();
            let _ = tree;
        }
    }
}
