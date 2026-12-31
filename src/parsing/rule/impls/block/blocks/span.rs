/*
 * parsing/rule/impls/block/blocks/span.rs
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
use super::{
    clear_wikidot_space_only_fused_open, follows_separator_or_line_start,
    is_ascii_separator,
};
use crate::delayed::DelayedElement;
use crate::parsing::collect::consume_valid_comment;
use crate::parsing::inline_scope::{
    WIKIDOT_SCORE_KEEP_CLOSING_BREAK_ATTRIBUTE,
    WIKIDOT_SCORE_KEEP_PRECEDING_BREAK_ATTRIBUTE, WIKIDOT_SCORE_SPAN_UNWRAPPED_ATTRIBUTE,
};
use crate::parsing::strip_newlines;
use crate::parsing::wikidot_scored::ScoredConstruct;
use crate::tree::{
    PartialElement, WIKIDOT_FOOTNOTE_BLANK_SPAN_MARKER,
    WIKIDOT_GENERATED_EMPTY_CLASS_MARKER, WIKIDOT_SPAN_BORROWS_CLOSER_MARKER,
};
use std::borrow::Cow;

pub const BLOCK_SPAN: BlockRule = BlockRule {
    kind: BlockKind::Span,
    name: "block-span",
    accepts_names: &["span"],
    accepts_star: false,
    accepts_score: true,
    accepts_newlines_outside_body: false,
    parse_fn,
};

pub(super) fn wikidot_literal_with_empty_scored_spans_elided<'t>(
    source: &str,
) -> Option<Elements<'t>> {
    const EMPTY_SCORED_SPAN: &str = "[[span_]][[/span]]";

    let lowercase = source.to_ascii_lowercase();
    let mut cursor = 0;
    let mut output = String::with_capacity(source.len());
    let mut found = false;
    while let Some(relative) = lowercase[cursor..].find(EMPTY_SCORED_SPAN) {
        let start = cursor + relative;
        output.push_str(&source[cursor..start]);
        cursor = start + EMPTY_SCORED_SPAN.len();
        if source[cursor..].starts_with("\r\n") {
            cursor += 2;
        } else if source[cursor..].starts_with('\n') {
            cursor += 1;
        }
        found = true;
    }
    if !found {
        return None;
    }
    output.push_str(&source[cursor..]);

    let mut elements = Vec::new();
    for chunk in output.split_inclusive('\n') {
        let has_newline = chunk.ends_with('\n');
        let line = chunk
            .strip_suffix('\n')
            .unwrap_or(chunk)
            .strip_suffix('\r')
            .unwrap_or_else(|| chunk.strip_suffix('\n').unwrap_or(chunk));
        if !line.is_empty() {
            elements.push(Element::Text(Cow::Owned(line.to_owned())));
        }
        if has_newline {
            elements.push(Element::LineBreak);
        }
    }
    Some(Elements::Multiple(elements))
}

fn wikidot_blank_body_span_in_footnote(parser: &Parser<'_, '_>) -> bool {
    if !parser.settings().layout.legacy() || !parser.in_footnote() {
        return false;
    }
    let source = parser.full_text().inner();
    let body_start = parser.current().span_start();
    let Some(rest) = source.get(body_start..) else {
        return false;
    };
    let Some(close) = rest.to_ascii_lowercase().find("[[/span]]") else {
        return false;
    };
    let body = &rest[..close];
    body.chars().all(|character| character.is_whitespace())
        && body.bytes().filter(|byte| *byte == b'\n').count() >= 2
}

fn find_ascii_case_insensitive(haystack: &str, needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .as_bytes()
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle))
}

fn wikidot_footnote_span_has_post_footnoteblock_close(parser: &Parser<'_, '_>) -> bool {
    let source = parser.full_text().inner();
    let Some(fnb_pos) = find_ascii_case_insensitive(source, b"[[footnoteblock") else {
        return false;
    };
    let rest = &source[fnb_pos + "[[footnoteblock".len()..];
    find_ascii_case_insensitive(rest, b"[[/span]]").is_some()
}

struct SpeculativeSpanFailureCache {
    enabled: bool,
    owner_start: usize,
}

impl SpeculativeSpanFailureCache {
    fn new(parser: &Parser<'_, '_>, owner_start: usize) -> Self {
        SpeculativeSpanFailureCache {
            enabled: !parser.settings().layout.legacy(),
            owner_start,
        }
    }

    fn replays_cached_failure(&self, parser: &Parser<'_, '_>) -> bool {
        self.enabled
            && parser.underclosed_block_failure_cached(BLOCK_SPAN.name, self.owner_start)
    }

    fn record_failure(&self, parser: &mut Parser<'_, '_>, error: &ParseError) {
        if self.enabled && error.kind() == ParseErrorKind::EndOfInput {
            parser.cache_underclosed_block_failure(BLOCK_SPAN.name, self.owner_start);
        }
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
    debug!("Parsing span block (name '{name}', in-head {in_head})");
    assert!(!flag_star, "Span doesn't allow star flag");
    assert_block_name(&BLOCK_SPAN, name);

    let speculative_failure_cache =
        SpeculativeSpanFailureCache::new(parser, opener_start);
    if speculative_failure_cache.replays_cached_failure(parser) {
        return Err(parser.make_end_of_input_err());
    }
    let generated = parser.generated_until_right_block();
    let mut arguments = parser.get_head_map_wikidot(&BLOCK_SPAN, in_head)?;
    if parser.settings().layout.legacy() {
        let source = parser.full_text().inner();
        let head_start = opener_start + 2 + name.len();
        let space_only_head = source[head_start..].find("]]").is_some_and(|end| {
            end > 0
                && source[head_start..head_start + end]
                    .bytes()
                    .all(|byte| matches!(byte, b' ' | b'\t'))
        });
        if space_only_head {
            clear_wikidot_space_only_fused_open(parser, opener_start, name)?;
            if source[parser.current().span_start()..]
                .starts_with("[!--ftml-residual-bracket--]]")
            {
                consume_valid_comment(parser)?;
                if matches!(
                    parser.current().token,
                    Token::RightBracket | Token::RightBlock | Token::RightLink
                ) {
                    parser.step()?;
                }
            }
            let close_start = source[head_start..]
                .find(']')
                .map_or(head_start, |offset| head_start + offset);
            let close_len = source[close_start..]
                .bytes()
                .take_while(|byte| *byte == b']')
                .count();
            let end = close_start + close_len;
            while close_len > 2 && parser.current().span_start() < end {
                parser.step()?;
            }
        }
    }
    let head_source = if wikidot_head_source(parser, opener_start).is_empty() {
        Cow::Borrowed("")
    } else {
        Cow::Borrowed(
            &parser.full_text().inner()[opener_start..parser.current().span_start()],
        )
    };
    let scored_starts_next_physical_line = flag_score
        && matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak
        );
    if generated
        .iter()
        .any(|slot| slot.kind == crate::delayed::GeneratedKind::TagLinks)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let mut generated_class = false;
    let mut generated_title = false;
    for slot in &generated {
        match delayed_attribute_key(parser.full_text().inner(), slot) {
            Some("class") => generated_class = true,
            Some("title") => generated_title = true,
            _ => return Err(parser.make_err(ParseErrorKind::RuleFailed)),
        }
    }

    let has_close = parser.has_body_end_block(&BLOCK_SPAN)
        || parser.settings().layout.legacy()
            && has_wikidot_composite_span_close_on_line(parser);
    let post_footnoteblock_close = !has_close
        && parser.settings().layout.legacy()
        && parser.in_footnote()
        && !flag_score
        && wikidot_footnote_span_has_post_footnoteblock_close(parser);

    if parser.settings().layout.legacy() {
        let footnote_spans = parser.wikidot_footnote_span_plan();
        if footnote_spans.keeps_head_literal(opener_start) {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        let paired_on_page = footnote_spans.pairs_page_head(opener_start);
        if !has_close && !post_footnoteblock_close && !paired_on_page {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        let open_depth = usize::from(parser.wikidot_span_body_depth())
            + usize::from(parser.in_wikidot_scored_span_body());
        if open_depth > 0
            && !post_footnoteblock_close
            && !paired_on_page
            && !wikidot_span_has_sufficient_closers(parser, open_depth + 1)
        {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        let mut attributes =
            arguments.take_wikidot_block_attribute_map(parser.settings());
        super::super::arguments::retain_wikidot_html_attributes(&mut attributes);
        arguments.insert_explicit_empty_marker(&mut attributes);
        if generated_title {
            attributes.remove("title");
        }
        if generated_class {
            attributes.insert("class", cow!(""));
            attributes.insert(WIKIDOT_GENERATED_EMPTY_CLASS_MARKER, cow!(""));
        }
        if footnote_spans.borrows_closer(opener_start) {
            attributes.insert(WIKIDOT_SPAN_BORROWS_CLOSER_MARKER, cow!(""));
        }
        if wikidot_blank_body_span_in_footnote(parser) {
            attributes.insert(WIKIDOT_FOOTNOTE_BLANK_SPAN_MARKER, cow!(""));
        }
        if flag_score
            && !post_footnoteblock_close
            && parser.in_wikidot_anchor_body()
            && let Some(close_start) =
                wikidot_scored_span_single_list_line_before_blank_list(
                    parser.full_text().inner(),
                    parser.current().span_start(),
                )
        {
            if parser.current().token == Token::LineBreak {
                parser.step()?;
            }
            parser.clear_start_of_line();
            let mut body_elements = Vec::new();
            let mut errors = Vec::new();
            let prev_single = parser.in_wikidot_single_line_content();
            parser.set_in_wikidot_single_line_content(true);
            while parser.current().token != Token::InputEnd
                && parser.current().span_start() < close_start
            {
                let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
                errors.extend(errs);
                body_elements.extend(elems);
            }
            parser.set_in_wikidot_single_line_content(prev_single);
            while matches!(
                body_elements.last(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            ) {
                body_elements.pop();
            }
            let _ = parser.get_end_block()?;
            while matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak
            ) {
                parser.step()?;
            }
            parser.clear_start_of_line();
            let container =
                Container::new(ContainerType::Span, body_elements, attributes);
            return ok!(true; Element::Container(Box::new(container)), errors);
        }
        if flag_score
            && !post_footnoteblock_close
            && !parser.in_wikidot_single_line_content()
            && !parser.in_wikidot_anchor_body()
            && parser.body_end_boundary_depth() == 0
            && let Some(close_start) = wikidot_scored_span_ends_list_into_size_line(
                parser.full_text().inner(),
                parser.current().span_start(),
            )
            && let Some((elems, errs)) =
                parse_wikidot_scored_span_ends_list_into_size_line(
                    parser,
                    attributes.clone(),
                    head_source.clone(),
                    close_start,
                )
        {
            return ok!(false; elems, errs);
        }
        if flag_score
            && !post_footnoteblock_close
            && wikidot_scored_span_list_before_blockquote(
                parser.full_text().inner(),
                opener_start,
                parser.current().span_start(),
            )
        {
            let prev_single_line = parser.in_wikidot_single_line_content();
            parser.set_in_wikidot_single_line_content(false);
            let (body_elements, errors, _) =
                parser.get_body_elements(&BLOCK_SPAN, false)?.into();
            parser.set_in_wikidot_single_line_content(prev_single_line);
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
            return if inline.is_empty() && attributes.get().is_empty() {
                ok!(true; Elements::None, errors)
            } else {
                ok!(
                    true;
                    Elements::Single(Element::Container(Box::new(Container::new(
                        ContainerType::Span,
                        inline,
                        attributes,
                    )))),
                    errors
                )
            };
        }
        if flag_score {
            attributes.insert("data-ftml-score-span", cow!(""));
            let prefix = &parser.full_text().inner()[..opener_start];
            let trimmed = prefix.trim_end_matches(['\r', '\n']);
            let bytes = trimmed.as_bytes();
            if prefix.len() > trimmed.len()
                && bytes.len() >= 2
                && bytes.last().copied() == Some(b'_')
                && matches!(bytes.iter().rev().nth(1).copied(), Some(b' ' | b'\t'))
            {
                attributes.insert(WIKIDOT_SCORE_KEEP_PRECEDING_BREAK_ATTRIBUTE, cow!(""));
            }
            let source = parser.full_text().inner();
            if ScoredConstruct::Span
                .nested_closer(source, parser.current().span_start())
                .is_some_and(|closer| {
                    super::anchor::wikidot_preceded_by_underscore_break(
                        source,
                        closer,
                        usize::MAX,
                    )
                })
            {
                attributes.insert(WIKIDOT_SCORE_KEEP_CLOSING_BREAK_ATTRIBUTE, cow!(""));
            }
            if scored_starts_next_physical_line || arguments.has_empty_key() {
                attributes.insert(WIKIDOT_SCORE_SPAN_UNWRAPPED_ATTRIBUTE, cow!(""));
            }
        }
        let leading_break_separator = in_head
            && !flag_score
            && parser.current().token == Token::Whitespace
            && parser
                .look_ahead(0)
                .is_some_and(|token| token.token == Token::LineBreak)
            && wikidot_body_leading_separator(parser, opener_start);
        let leading_separator = (!in_head
            && !flag_score
            && wikidot_body_leading_separator(parser, opener_start))
            || leading_break_separator;
        let span = Element::Partial(PartialElement::InlineSpanOpen(
            attributes,
            Box::new(head_source),
            leading_separator,
        ));
        if in_head
            && parser.current().token == Token::Whitespace
            && (flag_score
                || (follows_separator_or_line_start(
                    &parser.full_text().inner()[..opener_start],
                ) && !parser.look_ahead(0).is_some_and(|token| {
                    matches!(token.token, Token::LineBreak | Token::ParagraphBreak)
                }) && !(parser
                    .look_ahead(0)
                    .is_some_and(|token| token.token == Token::Colon)
                    && parser
                        .look_ahead(1)
                        .is_some_and(|token| token.token == Token::Whitespace))))
        {
            parser.step()?;
        }
        if flag_score
            && parser.wikidot_line_follows_block()
            && parser.full_text().inner()[..opener_start].ends_with('\n')
            && !wikidot_close_followed_by_horiz_ws_break(
                parser.full_text().inner(),
                parser.current().span_start(),
                b"[[/span]]",
            )
        {
            parser.mark_wikidot_bare_div_literal();
        }
        if flag_score {
            let starts_with_blank_line = parser.current().token == Token::ParagraphBreak
                || (parser.current().token == Token::Whitespace
                    && parser
                        .look_ahead(0)
                        .is_some_and(|token| token.token == Token::ParagraphBreak));
            if starts_with_blank_line {
                loop {
                    if parser.current().token == Token::Whitespace
                        && parser.look_ahead(0).is_some_and(|token| {
                            matches!(
                                token.token,
                                Token::LineBreak | Token::ParagraphBreak
                            )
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
            }
        }
        if !post_footnoteblock_close {
            if flag_score && !parser.wikidot_span_has_compatible_close(opener_start) {
                wikidot_mark_scored_span_close(parser);
            }
            parser.enter_wikidot_span_body(flag_score);
        }
        return if generated.is_empty() {
            ok!(span)
        } else {
            ok!(Elements::Multiple(vec![
                span,
                Element::Delayed(DelayedElement::suppressed(&generated)),
            ]))
        };
    }

    let body = parser.get_body_element_segments(&BLOCK_SPAN);
    let (mut segments, errors, paragraph_safe) = match body {
        Ok(body) => body.into(),
        Err(error) => {
            speculative_failure_cache.record_failure(parser, &error);
            return Err(error);
        }
    };

    if flag_score {
        for segment in &mut segments {
            strip_newlines(segment);
        }
    }

    let (elements, paragraph_split) = parser.wrap_body_segments(
        segments,
        ContainerType::Span,
        arguments.take_wikidot_block_attribute_map(parser.settings()),
        paragraph_safe,
    );

    let mut result =
        success_elements_with_paragraph_safety(paragraph_safe, elements, errors);
    let Ok(success) = result.as_mut() else {
        unreachable!("success_elements_with_paragraph_safety always returns Ok");
    };
    success.paragraph_split = paragraph_split;
    result
}

fn wikidot_span_has_sufficient_closers<'r, 't>(
    parser: &Parser<'r, 't>,
    needed: usize,
) -> bool
where
    'r: 't,
{
    const CACHE_LT2: &str = "wikidot-span-closers-lt2";
    let start_pos = parser.current().span_start();
    if needed >= 2
        && parser.block_end_scan_outcome((CACHE_LT2, start_pos, false)) == Some(false)
    {
        return false;
    }

    let mut scan = parser.clone();
    let mut found = 0usize;
    let mut visited_for_lt2 = Vec::new();
    loop {
        crate::work::record_work(1);
        if needed == 2 {
            visited_for_lt2.push((scan.current().span_start(), false));
        }
        if scan.skip_discarded_iftags_segment(false) {
            continue;
        }
        if scan.skip_raw_segment() {
            continue;
        }
        if scan.current().token == Token::LeftComment {
            let mut comment = scan.clone();
            if consume_valid_comment(&mut comment).is_ok() {
                scan.update(&comment);
                continue;
            }
        }
        match scan.current().token {
            Token::InputEnd => {
                if needed == 2 {
                    parser.cache_block_end_scan_outcomes(
                        CACHE_LT2,
                        &visited_for_lt2,
                        false,
                    );
                }
                return false;
            }
            Token::LeftBlockEnd => {
                let mut close = scan.clone();
                if let Ok((name, _)) = close.get_wikidot_end_block_with_residual()
                    && name.eq_ignore_ascii_case("span")
                {
                    found += 1;
                    if found >= needed {
                        return true;
                    }
                    scan.update(&close);
                    continue;
                }
            }
            _ => {}
        }
        if scan.step().is_err() {
            if needed == 2 {
                parser.cache_block_end_scan_outcomes(CACHE_LT2, &visited_for_lt2, false);
            }
            return false;
        }
    }
}

fn wikidot_mark_scored_span_close<'r, 't>(parser: &Parser<'r, 't>)
where
    'r: 't,
{
    let mut scan = parser.clone();
    loop {
        crate::work::record_work(1);
        if scan.skip_discarded_iftags_segment(false) {
            continue;
        }
        if scan.skip_raw_segment() {
            continue;
        }
        if scan.current().token == Token::LeftComment {
            let mut comment = scan.clone();
            if consume_valid_comment(&mut comment).is_ok() {
                scan.update(&comment);
                continue;
            }
        }
        match scan.current().token {
            Token::InputEnd => return,
            Token::LeftBlockEnd => {
                let close_start = scan.current().span_start();
                let mut close = scan.clone();
                if let Ok((name, _)) = close.get_wikidot_end_block_with_residual()
                    && name.eq_ignore_ascii_case("span")
                {
                    parser.cache_wikidot_span_alias_close_score(close_start, true);
                    return;
                }
            }
            _ => {}
        }
        if scan.step().is_err() {
            return;
        }
    }
}

fn wikidot_span_close_then_simple_table_delimiter_on_same_line(
    close: &mut Parser,
) -> bool {
    let text = close.full_text().inner();
    let rest_start = close.current().span_start();
    let line_end = text[rest_start..]
        .find(['\r', '\n'])
        .map(|offset| rest_start + offset)
        .unwrap_or(text.len());
    let mut index = rest_start;
    while index < line_end && text.as_bytes()[index].is_ascii_whitespace() {
        index += 1;
    }
    text.get(index..line_end)
        .is_some_and(|suffix| suffix.starts_with("||"))
}

fn has_wikidot_composite_span_close_on_line<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    let mut scan = parser.clone();
    let mut traversed_token_starts = Vec::new();
    loop {
        let token_start = scan.current().span_start();
        if let Some(outcome) = parser.wikidot_composite_span_close_outcome(token_start) {
            parser.cache_wikidot_composite_span_close_outcomes(
                &traversed_token_starts,
                outcome,
            );
            return outcome;
        }
        traversed_token_starts.push(token_start);
        #[cfg(test)]
        parser.increment_composite_span_close_scan_token_visits();
        if scan.skip_discarded_iftags_segment(true) {
            continue;
        }
        if scan.skip_raw_segment() {
            continue;
        }
        match scan.current().token {
            Token::LeftBlockEnd => {
                let mut close = scan.clone();
                if let Ok((name, residual)) = close.get_wikidot_end_block_with_residual()
                    && name.eq_ignore_ascii_case("span")
                    && (residual
                        || wikidot_span_close_then_simple_table_delimiter_on_same_line(
                            &mut close,
                        ))
                {
                    parser.cache_wikidot_composite_span_close_outcomes(
                        &traversed_token_starts,
                        true,
                    );
                    return true;
                }
            }
            Token::ParagraphBreak | Token::InputEnd => {
                parser.cache_wikidot_composite_span_close_outcomes(
                    &traversed_token_starts,
                    false,
                );
                return false;
            }
            Token::LineBreak => {}
            _ => {}
        }
        if scan.step().is_err() {
            parser.cache_wikidot_composite_span_close_outcomes(
                &traversed_token_starts,
                false,
            );
            return false;
        }
    }
}

fn delayed_attribute_key<'a>(
    source: &'a str,
    slot: &crate::delayed::GeneratedInput,
) -> Option<&'a str> {
    let prefix = &source[..slot.source_range.start];
    let equals = prefix.rfind('=')?;
    if !prefix[equals + 1..]
        .chars()
        .all(|character| matches!(character, '"' | '\''))
    {
        return None;
    }
    let head = &prefix[..equals];
    let before = head.trim_end_matches(|character: char| {
        character.is_ascii_alphanumeric() || matches!(character, '_' | '-')
    });
    let key = &head[before.len()..];
    (!key.is_empty()).then_some(key)
}

fn wikidot_scored_span_single_list_line_before_blank_list(
    source: &str,
    from: usize,
) -> Option<usize> {
    let rest = source.get(from..)?;
    let (body_offset, after_nl) = if let Some(s) = rest.strip_prefix('\n') {
        (1usize, s)
    } else {
        (0usize, rest)
    };
    let close_rel = after_nl
        .as_bytes()
        .windows(9)
        .position(|w| w.eq_ignore_ascii_case(b"[[/span]]"))?;
    let body = after_nl[..close_rel].strip_suffix('\n')?;
    if body.contains('\n') {
        return None;
    }
    let trimmed = body.trim_start_matches([' ', '\t']);
    if !(trimmed.starts_with("* ") || trimmed.starts_with("# ")) {
        return None;
    }
    let after_close = &after_nl[close_rel + 9..];
    if !after_close.starts_with("\n\n") {
        return None;
    }
    let next = after_close.trim_start_matches('\n');
    let next_trimmed = next.trim_start_matches([' ', '\t']);
    if !(next_trimmed.starts_with("* ") || next_trimmed.starts_with("# ")) {
        return None;
    }
    Some(from + body_offset + close_rel)
}

fn wikidot_body_leading_separator(parser: &Parser<'_, '_>, opener_start: usize) -> bool {
    if wikidot_separator_hits_segment_edge(parser) {
        return false;
    }
    let source = parser.full_text().inner();
    source[..parser.current().span_start()]
        .rfind("]]")
        .map(|close| close + 2)
        .is_some_and(|body_start| {
            source[body_start..].starts_with(is_ascii_separator)
                && !follows_separator_or_line_start(&source[..opener_start])
        })
}

fn wikidot_close_followed_by_horiz_ws_break(
    source: &str,
    from: usize,
    close_tag: &[u8],
) -> bool {
    let Some(rest) = source.get(from..) else {
        return false;
    };
    let Some(pos) = find_ascii_case_insensitive(rest, close_tag) else {
        return false;
    };
    let after = &rest[pos + close_tag.len()..];
    let trimmed = after.trim_start_matches([' ', '\t']);
    trimmed.len() != after.len() && trimmed.starts_with(['\n', '\r'])
}

fn wikidot_separator_hits_segment_edge(parser: &Parser<'_, '_>) -> bool {
    match parser.current().token {
        Token::ParagraphBreak => true,
        Token::LineBreak => matches!(
            parser.look_ahead(0).map(|token| token.token),
            Some(
                Token::BulletItem
                    | Token::NumberedItem
                    | Token::TableColumn
                    | Token::TableColumnRight
                    | Token::TableColumnCenter
                    | Token::TableColumnTitle
                    | Token::Heading
                    | Token::Quote
            )
        ),
        _ => false,
    }
}

// REFCORR195 (#450): when a scored `[[span_]]...[[/span]]` ends a native `*`/`#`
// list item right before `\n+> `, parse it as a complete span element so `list.rs`
// does not swallow `> ` as literal text inside `<li>`; `blockquote.rs` then unwraps
// the following blockquote to `<p>...</p>`.
fn wikidot_scored_span_ends_list_into_size_line(
    source: &str,
    from: usize,
) -> Option<usize> {
    let rest = source.get(from..)?;
    let trimmed_lead = rest.trim_start_matches([' ', '\t']);
    let lead_ws = rest.len() - trimmed_lead.len();
    let after_lead_nl = trimmed_lead.strip_prefix('\n')?;
    if after_lead_nl.starts_with('\n') {
        return None;
    }
    let body_offset = lead_ws + 1;
    let close_rel = find_ascii_case_insensitive(after_lead_nl, b"[[/span]]")?;
    let raw_body = &after_lead_nl[..close_rel];
    if find_ascii_case_insensitive(raw_body, b"[[span").is_some() {
        return None;
    }
    let body = raw_body.strip_suffix('\n')?;
    let last_nl = body.rfind('\n')?;
    let last_line = body[last_nl + 1..].trim_start_matches([' ', '\t']);
    if !(last_line.starts_with("* ") || last_line.starts_with("# ")) {
        return None;
    }
    let after_close = &after_lead_nl[close_rel + "[[/span]]".len()..];
    let after_close_nl = after_close.strip_prefix('\n')?;
    if after_close_nl.starts_with('\n') {
        return None;
    }
    if !(after_close_nl.len() >= 7
        && after_close_nl.as_bytes()[..6].eq_ignore_ascii_case(b"[[size")
        && after_close_nl.as_bytes()[6].is_ascii_whitespace())
    {
        return None;
    }
    let size_end = after_close_nl.find("]]")?;
    if after_close_nl[..size_end].contains('\n') {
        return None;
    }
    let after_size = &after_close_nl[size_end + 2..];
    if !after_size.starts_with('\n') || after_size.starts_with("\n\n") {
        return None;
    }
    Some(from + body_offset + close_rel)
}

fn parse_wikidot_scored_span_ends_list_into_size_line<'r, 't>(
    parser: &mut Parser<'r, 't>,
    mut attributes: crate::tree::AttributeMap<'t>,
    head_source: Cow<'t, str>,
    close_start: usize,
) -> Option<(Elements<'t>, Vec<ParseError>)>
where
    'r: 't,
{
    let mut probe = parser.clone();
    if probe.current().token == Token::Whitespace {
        probe.step().ok()?;
    }
    if probe.current().token != Token::LineBreak {
        return None;
    }
    probe.step().ok()?;
    probe.clear_start_of_line();

    attributes.insert("data-ftml-score-span", cow!(""));
    attributes.insert(WIKIDOT_SCORE_SPAN_UNWRAPPED_ATTRIBUTE, cow!(""));
    let open_span = Element::Partial(PartialElement::InlineSpanOpen(
        attributes,
        Box::new(head_source),
        false,
    ));

    let mut stack = crate::parsing::paragraph::ParagraphStack::new_wikidot();
    stack.push_element(open_span, true);
    let mut errors = Vec::new();
    probe.enter_wikidot_span_body(true);

    while probe.current().token != Token::InputEnd
        && probe.current().span_start() < close_start
    {
        if probe.current().token == Token::LineBreak {
            let next_start = probe.current().span_end();
            probe.step().ok()?;
            if next_start >= close_start {
                break;
            }
            stack.push_element(Element::LineBreak, true);
            continue;
        }
        let before = probe.current().span_start();
        let Ok(parsed) = crate::parsing::consume::consume(&mut probe) else {
            return None;
        };
        let (elems, errs, paragraph_safe) = parsed.into();
        if probe.current().span_start() == before {
            return None;
        }
        errors.extend(errs);
        if !paragraph_safe {
            stack.pop_line_break();
        }
        for elem in elems {
            stack.push_element(elem, paragraph_safe);
        }
    }
    if probe.current().span_start() != close_start {
        return None;
    }
    let _ = probe.get_end_block().ok()?;
    probe.leave_wikidot_span_body(true);
    if probe.current().token != Token::LineBreak {
        return None;
    }
    probe.step().ok()?;

    let mut out = stack.into_elements();
    out.push(Element::Partial(PartialElement::InlineSpanClose(
        Box::new(Cow::Borrowed("[[/span]]")),
    )));

    let Ok(size_parsed) = super::super::RULE_BLOCK.try_consume(&mut probe) else {
        return None;
    };
    let (size_elems, size_errs, _) = size_parsed.into();
    errors.extend(size_errs);

    if probe.current().token == Token::LineBreak {
        probe.step().ok()?;
    }

    let mut next_para_elems: Vec<Element<'t>> = size_elems.into_iter().collect();
    while !matches!(
        probe.current().token,
        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
    ) {
        let before = probe.current().span_start();
        let Ok(parsed) = crate::parsing::consume::consume(&mut probe) else {
            return None;
        };
        let (elems, errs, paragraph_safe) = parsed.into();
        if !paragraph_safe || probe.current().span_start() == before {
            return None;
        }
        errors.extend(errs);
        next_para_elems.extend(elems);
    }
    if probe.current().token == Token::LineBreak {
        probe.step().ok()?;
    }
    out.push(Element::Container(Box::new(Container::new(
        ContainerType::Paragraph,
        next_para_elems,
        crate::tree::AttributeMap::new(),
    ))));

    parser.update(&probe);
    Some((Elements::Multiple(out), errors))
}

fn wikidot_scored_span_list_before_blockquote(
    source: &str,
    opener_start: usize,
    body_start: usize,
) -> bool {
    let before = &source[..opener_start];
    let line_start = before.rfind('\n').map_or(0, |idx| idx + 1);
    let line_before = before[line_start..].trim_start_matches([' ', '\t']);
    let markers = line_before
        .bytes()
        .take_while(|byte| matches!(byte, b'*' | b'#'))
        .count();
    if markers == 0 || line_before.as_bytes().get(markers) != Some(&b' ') {
        return false;
    }
    let rest = &source[body_start..];
    let Some(close_rel) = find_ascii_case_insensitive(rest, b"[[/span]]") else {
        return false;
    };
    let raw_body = &rest[..close_rel];
    if find_ascii_case_insensitive(raw_body, b"[[span").is_some()
        || raw_body.contains('\n')
    {
        return false;
    }
    let mut after = &rest[close_rel + "[[/span]]".len()..];
    let mut saw_nl = false;
    while let Some(stripped) = after
        .strip_prefix('\r')
        .or_else(|| after.strip_prefix('\n'))
    {
        if after.starts_with('\n') {
            saw_nl = true;
        }
        after = stripped;
    }
    saw_nl && after.starts_with('>')
}

pub(super) fn wikidot_head_source<'r, 't>(
    parser: &Parser<'r, 't>,
    opener_start: usize,
) -> Cow<'t, str> {
    let source = parser.full_text().inner();
    let end = parser.current().span_start();
    if opener_start > end {
        return Cow::Borrowed("");
    }
    let slice = source[opener_start..end].trim_end_matches([' ', '\t']);
    if slice.ends_with("]]") {
        Cow::Borrowed(slice)
    } else {
        Cow::Borrowed("")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::Parser;
    use crate::parsing::token::Token;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn composite_span_close_scan_visits_scale_with_input_tokens() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for depth in [32, 64, 128, 256, 512] {
            let input = "[[span]]".repeat(depth);
            let tokenization = crate::tokenize(&input);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token != Token::InputEnd {
                if parser.current().token == Token::LeftBlock {
                    assert!(!has_wikidot_composite_span_close_on_line(&parser));
                }
                parser.step().expect("input end must remain available");
            }
            assert!(
                parser.composite_span_close_scan_token_visits()
                    <= tokenization.tokens().len() * 2,
                "{depth} unclosed openers visited {} tokens for {} input tokens",
                parser.composite_span_close_scan_token_visits(),
                tokenization.tokens().len(),
            );
        }
    }
}

#[cfg(test)]
mod targeted_span_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::delayed::{GeneratedInput, GeneratedKind, SlotId};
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

    fn slot(range: std::ops::Range<usize>) -> GeneratedInput {
        GeneratedInput {
            source_range: range,
            id: SlotId::new(1),
            kind: GeneratedKind::PageLink,
            occurrence: 0,
        }
    }

    #[test]
    fn literal_empty_scored_span_elision_handles_crlf_lf_and_missing_span() {
        assert!(wikidot_literal_with_empty_scored_spans_elided("plain").is_none());
        let crlf =
            wikidot_literal_with_empty_scored_spans_elided("a[[span_]][[/span]]\r\nb")
                .expect("crlf elision");
        let lf = wikidot_literal_with_empty_scored_spans_elided("a[[span_]][[/span]]\nb")
            .expect("lf elision");
        assert_eq!(format!("{crlf:?}"), format!("{lf:?}"));
    }

    #[test]
    fn delayed_attribute_key_covers_invalid_prefix_and_key_extraction() {
        assert_eq!(delayed_attribute_key("class=x", &slot(7..7)), None);
        assert_eq!(
            delayed_attribute_key("class=\"v\"", &slot(7..8)),
            Some("class")
        );
        assert_eq!(
            delayed_attribute_key("data-x='v'", &slot(8..9)),
            Some("data-x")
        );
        assert_eq!(delayed_attribute_key("=\"v\"", &slot(1..2)), None);
    }

    #[test]
    fn single_list_line_before_blank_list_requires_blank_and_following_list() {
        assert_eq!(
            wikidot_scored_span_single_list_line_before_blank_list(
                "* a\n[[/span]]\nx",
                0
            ),
            None
        );
        assert_eq!(
            wikidot_scored_span_single_list_line_before_blank_list(
                "* a\n[[/span]]\n\nplain",
                0
            ),
            None
        );
        assert_eq!(
            wikidot_scored_span_single_list_line_before_blank_list(
                "* a\n[[/span]]\n\n# b",
                0
            ),
            Some(4)
        );
    }

    #[test]
    fn close_followed_by_horiz_ws_break_covers_out_of_range_and_missing_close() {
        assert!(!wikidot_close_followed_by_horiz_ws_break(
            "abc",
            10,
            b"[[/span]]"
        ));
        assert!(!wikidot_close_followed_by_horiz_ws_break(
            "abc",
            0,
            b"[[/span]]"
        ));
        assert!(wikidot_close_followed_by_horiz_ws_break(
            "x[[/span]]  \ny",
            0,
            b"[[/span]]"
        ));
        assert!(!wikidot_close_followed_by_horiz_ws_break(
            "x[[/span]] y",
            0,
            b"[[/span]]"
        ));
    }

    #[test]
    fn scored_span_ends_list_into_size_line_rejects_missing_size_and_blank_tail() {
        assert_eq!(
            wikidot_scored_span_ends_list_into_size_line(
                "\nintro\n* a\n[[/span]]\nplain",
                0
            ),
            None
        );
        assert_eq!(
            wikidot_scored_span_ends_list_into_size_line(
                "\nintro\n* a\n[[/span]]\n[[size 1em]]\n\nnext",
                0
            ),
            None
        );
        assert_eq!(
            wikidot_scored_span_ends_list_into_size_line(
                "\nintro\n* a\n[[/span]]\n[[size 1em]]\nnext",
                0
            ),
            Some(11)
        );
    }

    #[test]
    fn list_before_blockquote_requires_close_and_newline_quote() {
        assert!(!wikidot_scored_span_list_before_blockquote(
            "* [[span_]]x",
            2,
            11
        ));
        assert!(wikidot_scored_span_list_before_blockquote(
            "* [[span_]]x[[/span]]\n> quote",
            2,
            11
        ));
        assert!(!wikidot_scored_span_list_before_blockquote(
            "* [[span_]]x[[/span]]\r\nplain",
            2,
            11
        ));
    }

    #[test]
    fn head_source_returns_empty_when_opener_follows_current_token() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[span]]x");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert_eq!(wikidot_head_source(&parser, 4), Cow::Borrowed(""));
        assert_eq!(wikidot_head_source(&parser, 0), Cow::Borrowed(""));
    }

    #[test]
    fn scored_span_parse_branches_cover_space_head_and_blank_lines() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[span ]]x[[/span]]",
            "[[span ]]]x[[/span]]",
            "* [[span_]]a[[/span]]\n> quote",
            "[[span_]]\n\nx[[/span]]",
            "[[span_]] x\n\n[[/span]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (_tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
        }
    }

    #[test]
    fn scored_span_ends_list_parser_helper_covers_early_returns() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[span_]]x[[/span]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("advance past start");
        let attributes = crate::tree::AttributeMap::new();
        let head_source = Cow::Borrowed("[[span_]]");
        assert!(
            parse_wikidot_scored_span_ends_list_into_size_line(
                &mut parser,
                attributes.clone(),
                head_source.clone(),
                0
            )
            .is_none()
        );

        let tokenization = crate::tokenize("[[span_]] \nx[[/span]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 9 {
            parser.step().expect("advance to body");
        }
        let result = parse_wikidot_scored_span_ends_list_into_size_line(
            &mut parser,
            attributes,
            head_source,
            18,
        );
        assert!(result.is_none());
    }

    #[test]
    fn span_elision_footnote_and_scan_helpers_cover_edge_paths() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let _ = wikidot_literal_with_empty_scored_spans_elided("a[[span_]][[/span]]b");
        let _ = wikidot_literal_with_empty_scored_spans_elided("[[span_]][[/span]]\n");
        let tokenization = crate::tokenize("plain");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.set_footnote_flag(true);
        assert!(!wikidot_blank_body_span_in_footnote(&parser));

        let source = "[[iftags -missing]]x[[/iftags]][[/span]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token == Token::InputStart {
            parser.step().expect("advance past input start");
        }
        assert!(wikidot_span_has_sufficient_closers(&parser, 1));
        wikidot_mark_scored_span_close(&parser);
        let _ = has_wikidot_composite_span_close_on_line(&parser);

        let tokenization = crate::tokenize("[!--");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token == Token::InputStart {
            parser.step().expect("advance past input start");
        }
        let _ = wikidot_span_has_sufficient_closers(&parser, 1);
        wikidot_mark_scored_span_close(&parser);

        let tokenization = crate::tokenize("[[/span]]  || x");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("advance to span closer");
        }
        let mut close = parser.clone();
        let _ = close.get_end_block();
        assert!(wikidot_span_close_then_simple_table_delimiter_on_same_line(
            &mut close
        ));
    }

    #[test]
    fn scored_span_size_line_parser_covers_break_and_error_paths() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let attributes = crate::tree::AttributeMap::new();
        let head_source = Cow::Borrowed("[[span_]]");
        for (source, close_rel) in [
            ("[[span_]]\n* a\n[[/span]]\n[[size 1em]]\nnext", 0usize),
            ("[[span_]]\n* a\n[[/span]]x", 0),
            ("[[span_]]\n* a\n[[/span]]\n[[size 1em]]\nnext", 0),
            ("[[span_]]\n* a\n[[/span]]\n[[size 1em]]x[[/size]]", 0),
            (
                "[[span_]]\n* a\n[[/span]]\n[[size 1em]]\n[[div]]x[[/div]]",
                0,
            ),
            ("[[span_]]\n* a\n[[/span]]\n[[size 1em]]\nnext", 0),
        ] {
            let close_start = source.find("[[/span]]").expect("span closer") + close_rel;
            let body_start = source.find("[[span_]]").map(|i| i + 9).unwrap_or(0);
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().span_start() < body_start {
                parser.step().expect("advance to body");
            }
            let _ = parse_wikidot_scored_span_ends_list_into_size_line(
                &mut parser,
                attributes.clone(),
                head_source.clone(),
                close_start,
            );
        }
    }

    #[test]
    fn scored_span_parse_covers_blank_lines_residual_comment_and_blockquote() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let modern = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        for source in [
            "[[span ]][!--ftml-residual-bracket--]]x[[/span]]",
            "[[span ]]]]]x[[/span]]",
            "[[span_]] \n\nx[[/span]]",
            "[[span_]] \nx[[/span]]",
            "[[span_]]\n \nx[[/span]]",
            "* [[span_]] [[/span]]\n> quote",
            "* [[span_]]\n[[/span]]\n> quote",
            "[[a_ href=\"#x\"]]\n[[span_]]\n* a\n[[/span]]\n\n* b[[/a]]",
            "[[a_ href=\"#x\"]]\n[[span_]]\n* a\n[[/span]]\n\n# b[[/a]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (_tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
        }
        let tokenization = crate::tokenize("[[span]]x");
        let (_tree, _errors) = crate::parse(&tokenization, &page_info, &modern).into();
    }

    #[test]
    fn scored_span_parse_covers_extra_blockquote_and_blank_shapes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[span ]]]x[[/span]]",
            "[[span ]]]]]x[[/span]]",
            "[[span ]][!--ftml-residual-bracket--]]x[[/span]]",
            "* [[span_]][[/span]]\n> quote",
            "* [[span_]][[div]]x[[/div]][[/span]]\n> quote",
            "* [[span_]]\n[[/span]]\n> quote",
            "[[span_]] \n\n[[/span]]",
            "[[span_]] \n\nx[[/span]]",
            "[[span_]] \n\n[[/span]] tail",
            "[[span_]]\n\n x[[/span]]",
            "[[a_ href=\"#x\"]]\n[[span_]]\n* a\n[[/span]]\n\n* b[[/a]]",
            "[[a_ href=\"#x\"]]\n[[span_]]\n* a\n[[/span]]\n\n[[span_]]x[[/span]][[/a]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (_tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
        }
    }

    #[test]
    fn empty_scored_span_elision_keeps_empty_line_chunks() {
        let result = wikidot_literal_with_empty_scored_spans_elided(
            "\n\u{5b}\u{5b}span_]]\u{5b}\u{5b}/span]]\nb",
        )
        .expect("elision result");
        assert!(matches!(result, Elements::Multiple(_)));
    }

    #[test]
    fn blank_body_span_in_footnote_handles_out_of_range_start() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "x";
        let tokenization = crate::tokenize(source).with_tokens(vec![
            token(Token::Other, "x", 5..5),
            token(Token::InputEnd, "", 5..5),
        ]);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.set_footnote_flag(true);
        assert!(!wikidot_blank_body_span_in_footnote(&parser));
    }

    #[test]
    fn span_parse_custom_tokens_cover_comment_and_bracket_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source =
            "\u{5b}\u{5b}span ]][!--ftml-residual-bracket--]]x\u{5b}\u{5b}/span]]";
        let tokenization = crate::tokenize(source);
        let mut tokens = tokenization.tokens().to_vec();
        for token in &mut tokens {
            if token.token == Token::RightBracket && token.span_start() == 37 {
                token.token = Token::Identifier;
            }
        }
        let custom = tokenization.with_tokens(tokens);
        let (_tree, _errors) = crate::parse(&custom, &page_info, &settings).into();

        let source = "\u{5b}\u{5b}span ]]]x\u{5b}\u{5b}/span]]";
        let custom = crate::tokenize(source).with_tokens(vec![
            token(Token::InputStart, "", 0..0),
            token(Token::LeftBlock, "\u{5b}\u{5b}", 0..2),
            token(Token::Identifier, "span", 2..6),
            token(Token::Whitespace, " ", 6..7),
            token(Token::RightBlock, "]]", 7..9),
            token(Token::RightBracket, "]", 9..10),
            token(Token::Identifier, "x", 10..11),
            token(Token::LeftBlockEnd, "\u{5b}\u{5b}/", 11..14),
            token(Token::Identifier, "span", 14..18),
            token(Token::RightBlock, "]]", 18..20),
            token(Token::InputEnd, "", 20..20),
        ]);
        let (_tree, _errors) = crate::parse(&custom, &page_info, &settings).into();
    }

    #[test]
    fn span_parse_blank_line_and_scored_span_shapes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\u{5b}\u{5b}a_ href=\"#x\"]]\n\u{5b}\u{5b}span_]]* a\n\u{5b}\u{5b}/span]]\n\n* b\u{5b}\u{5b}/a]]",
            "* \u{5b}\u{5b}span_]]\u{5b}\u{5b}p]]x\u{5b}\u{5b}/p]]\u{5b}\u{5b}/span]]\n> quote",
            "* \u{5b}\u{5b}span_]]\u{5b}\u{5b}p]]\rx\r\u{5b}\u{5b}/p]]\u{5b}\u{5b}/span]]\n> quote",
        ] {
            let tokenization = crate::tokenize(source);
            let (_tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
        }

        let source = "\u{5b}\u{5b}span_]] \n\nx\u{5b}\u{5b}/span]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 9 {
            parser.step().expect("advance to whitespace");
        }
        let _ = parse_fn(&mut parser, "span", 0, false, true, false);
    }

    #[test]
    fn span_close_scanners_cover_iftags_comments_and_step_errors() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\u{5b}\u{5b}iftags +missing]]x\u{5b}\u{5b}/iftags]]\u{5b}\u{5b}/span]]",
            "[!-- c --]\u{5b}\u{5b}/span]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token == Token::InputStart {
                parser.step().expect("advance past input start");
            }
            assert!(wikidot_span_has_sufficient_closers(&parser, 1));
            wikidot_mark_scored_span_close(&parser);
            let _ = has_wikidot_composite_span_close_on_line(&parser);
        }

        let source = "x";
        let custom =
            crate::tokenize(source).with_tokens(vec![token(Token::Other, "x", 0..1)]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!wikidot_span_has_sufficient_closers(&parser, 2));
        wikidot_mark_scored_span_close(&parser);
        assert!(!has_wikidot_composite_span_close_on_line(&parser));
    }

    #[test]
    fn scored_span_size_line_parser_handles_body_and_size_errors() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let attributes = crate::tree::AttributeMap::new();
        let head_source = Cow::Borrowed("\u{5b}\u{5b}span_]]");
        let nested = format!(
            "{}x{}",
            "\u{5b}\u{5b}span]]".repeat(120),
            "\u{5b}\u{5b}/span]]".repeat(120)
        );
        for source in [
            format!("\u{5b}\u{5b}span_]]\n{nested}\n\u{5b}\u{5b}/span]]\n\u{5b}\u{5b}size 1em]]x\u{5b}\u{5b}/size]]\nnext"),
            format!("\u{5b}\u{5b}span_]]\n* a\n\u{5b}\u{5b}/span]]\n\u{5b}\u{5b}size 1em]]x\u{5b}\u{5b}/size]]\n{nested}"),
            "\u{5b}\u{5b}span_]]\n* a\n\u{5b}\u{5b}/span]]\n\u{5b}\u{5b}size 1em]]x\u{5b}\u{5b}/size]]\n\u{5b}\u{5b}div]]x\u{5b}\u{5b}/div]]".to_owned(),
        ] {
            let close_start = source.find("\u{5b}\u{5b}/span]]").expect("span closer");
            let body_start = source.find("\u{5b}\u{5b}span_]]").expect("span opener") + 9;
            let tokenization = crate::tokenize(&source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().span_start() < body_start {
                parser.step().expect("advance to body");
            }
            let _ = parse_wikidot_scored_span_ends_list_into_size_line(
                &mut parser,
                attributes.clone(),
                head_source.clone(),
                close_start,
            );
        }

        let source = "\u{5b}\u{5b}span_]]\nX\n\u{5b}\u{5b}/span]]\n\u{5b}\u{5b}size 1em]]x\u{5b}\u{5b}/size]]\nnext";
        let custom = crate::tokenize(source).with_tokens(vec![
            token(Token::LineBreak, "\n", 9..10),
            token(Token::DiscardedControl, "", 10..10),
            token(Token::Identifier, "X", 10..11),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let result = parse_wikidot_scored_span_ends_list_into_size_line(
            &mut parser,
            attributes,
            head_source,
            100,
        );
        assert!(result.is_none());
    }
    #[test]
    fn span_direct_parse_custom_tokens_and_comment_failures() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}span  ]]]x\u{5b}\u{5b}/span]]";
        let custom = crate::tokenize(source).with_tokens(vec![
            token(Token::InputStart, "", 0..0),
            token(Token::LeftBlock, "\u{5b}\u{5b}", 0..2),
            token(Token::Identifier, "span", 2..6),
            token(Token::Whitespace, "  ", 6..8),
            token(Token::RightBlock, "]]", 8..10),
            token(Token::RightBracket, "]", 10..11),
            token(Token::Identifier, "x", 11..12),
            token(Token::LeftBlockEnd, "\u{5b}\u{5b}/", 12..15),
            token(Token::Identifier, "span", 15..19),
            token(Token::RightBlock, "]]", 19..21),
            token(Token::InputEnd, "", 21..21),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        while parser.current().span_start() < 8 {
            parser.step().expect("advance to head");
        }
        let _ = parse_fn(&mut parser, "span", 0, false, false, true);

        let source = "[!--";
        let custom = crate::tokenize(source).with_tokens(vec![token(
            Token::LeftComment,
            "[!--",
            0..4,
        )]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!wikidot_span_has_sufficient_closers(&parser, 1));
        assert!(!wikidot_span_has_sufficient_closers(&parser, 2));
        wikidot_mark_scored_span_close(&parser);

        let source = "x";
        let custom =
            crate::tokenize(source).with_tokens(vec![token(Token::Other, "x", 0..1)]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!wikidot_span_has_sufficient_closers(&parser, 1));
        assert!(!wikidot_span_has_sufficient_closers(&parser, 2));
    }

    #[test]
    fn scored_span_list_before_blockquote_unwraps_paragraph_and_breaks() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "* \u{5b}\u{5b}span_]]\r\u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]\u{5b}\u{5b}/span]]\n> quote\nX\r\u{5b}\u{5b}/span]]";
        let opener_start = source.find("\u{5b}\u{5b}span_]]").expect("span opener");
        let body_start = opener_start + 9;
        assert!(wikidot_scored_span_list_before_blockquote(
            source,
            opener_start,
            body_start,
        ));
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < body_start {
            parser.step().expect("advance to body");
        }
        let success = parse_fn(&mut parser, "span", opener_start, false, true, false)
            .expect("scored span list-before-blockquote parse failed");
        assert!(
            matches!(
                &success.item,
                Elements::Single(Element::Container(container))
                    if container.ctype() == ContainerType::Span
                        && container
                            .elements()
                            .iter()
                            .all(|element| !matches!(element, Element::LineBreak))
                        && container.elements().iter().any(|element| matches!(
                            element,
                            Element::Text(text) if text.as_ref() == "quote"
                        ))
            ),
            "expected scored span container without line breaks containing quote, got {:?}",
            success.item
        );
    }

    #[test]
    fn scored_span_size_line_parser_low_depth_and_empty_body_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let attributes = crate::tree::AttributeMap::new();
        let head_source = Cow::Borrowed("\u{5b}\u{5b}span_]]");

        let source = "\u{5b}\u{5b}span_]]\n* a\n\u{5b}\u{5b}/span]]\n\u{5b}\u{5b}size 1em]]x\u{5b}\u{5b}/size]]\nnext";
        let close_start = source.find("\u{5b}\u{5b}/span]]").expect("span closer");
        let body_start = source.find("\u{5b}\u{5b}span_]]").expect("span opener") + 9;
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new_with_recursion_limit_and_user_info(
            &tokenization,
            &page_info,
            &settings,
            0,
            &crate::render::SHARED_HANDLE,
        );
        while parser.current().span_start() < body_start {
            parser.step().expect("advance to body");
        }
        assert!(
            parse_wikidot_scored_span_ends_list_into_size_line(
                &mut parser,
                attributes.clone(),
                head_source.clone(),
                close_start,
            )
            .is_none()
        );

        let source = "\u{5b}\u{5b}span_]]\n\u{5b}\u{5b}/span]]\n\u{5b}\u{5b}size 1em]]x\u{5b}\u{5b}/size]]\u{5b}\u{5b}div]]\nx\n\u{5b}\u{5b}/div]]";
        let close_start = source.find("\u{5b}\u{5b}/span]]").expect("span closer");
        let body_start = source.find("\u{5b}\u{5b}span_]]").expect("span opener") + 9;
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new_with_recursion_limit_and_user_info(
            &tokenization,
            &page_info,
            &settings,
            0,
            &crate::render::SHARED_HANDLE,
        );
        while parser.current().span_start() < body_start {
            parser.step().expect("advance to body");
        }
        assert!(
            parse_wikidot_scored_span_ends_list_into_size_line(
                &mut parser,
                attributes.clone(),
                head_source.clone(),
                close_start,
            )
            .is_none()
        );

        let source = "\u{5b}\u{5b}span_]]\n\u{5b}\u{5b}/span]]\n\u{5b}\u{5b}size 1em]]x\u{5b}\u{5b}/size]]\u{5b}\u{5b}div]]\nx\n\u{5b}\u{5b}/div]]";
        let close_start = source.find("\u{5b}\u{5b}/span]]").expect("span closer");
        let body_start = source.find("\u{5b}\u{5b}span_]]").expect("span opener") + 9;
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < body_start {
            parser.step().expect("advance to body");
        }
        assert!(
            parse_wikidot_scored_span_ends_list_into_size_line(
                &mut parser,
                attributes,
                head_source,
                close_start,
            )
            .is_none()
        );
    }
}
