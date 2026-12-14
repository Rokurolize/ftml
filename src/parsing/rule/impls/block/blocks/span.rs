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
    WIKIDOT_SCORE_KEEP_PRECEDING_BREAK_ATTRIBUTE, WIKIDOT_SCORE_SPAN_UNWRAPPED_ATTRIBUTE,
};
use crate::parsing::strip_newlines;
use crate::tree::{
    AttributeMap, PartialElement, WIKIDOT_FOOTNOTE_BLANK_SPAN_MARKER,
    WIKIDOT_GENERATED_EMPTY_CLASS_MARKER,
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
    let body_start = parser.current().span.start;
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
            if source[parser.current().span.start..]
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
            while close_len > 2 && parser.current().span.start < end {
                parser.step()?;
            }
        }
    }
    let head_source = if wikidot_head_source(parser, opener_start).is_empty() {
        Cow::Borrowed("")
    } else {
        Cow::Borrowed(
            &parser.full_text().inner()[opener_start..parser.current().span.start],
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
    let generated_attributes = generated
        .iter()
        .map(|slot| delayed_attribute_key(parser.full_text().inner(), slot))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| parser.make_err(ParseErrorKind::RuleFailed))?;
    if generated_attributes
        .iter()
        .any(|key| !matches!(*key, "class" | "title"))
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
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
        if !has_close && !post_footnoteblock_close {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        let open_depth = usize::from(parser.wikidot_span_body_depth())
            + usize::from(parser.in_wikidot_scored_span_body());
        if open_depth > 0
            && !post_footnoteblock_close
            && !wikidot_span_has_sufficient_closers(parser, open_depth + 1)
        {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        let mut attributes =
            arguments.take_wikidot_block_attribute_map(parser.settings());
        super::super::arguments::retain_wikidot_html_attributes(&mut attributes);
        arguments.insert_explicit_empty_marker(&mut attributes);
        for key in generated_attributes {
            match key {
                "title" => {
                    attributes.remove("title");
                }
                "class" => {
                    attributes.insert("class", cow!(""));
                    attributes.insert(WIKIDOT_GENERATED_EMPTY_CLASS_MARKER, cow!(""));
                }
                _ => unreachable!(),
            }
        }
        if wikidot_blank_body_span_in_footnote(parser) {
            attributes.insert(WIKIDOT_FOOTNOTE_BLANK_SPAN_MARKER, cow!(""));
        }
        if flag_score
            && !post_footnoteblock_close
            && !parser.in_wikidot_anchor_body()
            && !parser.in_wikidot_single_line_content()
            && parser.native_blockquote_depth().is_none()
            && parser.current().token == Token::LineBreak
            && let Some((first_line_end, close_start, resume_after_close)) =
                wikidot_scored_span_demoted_first_list_line(
                    parser.full_text().inner(),
                    opener_start,
                    parser.current().span.start,
                )
        {
            return parse_wikidot_scored_span_demoted_first_list_line(
                parser,
                attributes,
                first_line_end,
                close_start,
                resume_after_close,
            );
        }
        if flag_score
            && !post_footnoteblock_close
            && parser.in_wikidot_anchor_body()
            && let Some(close_start) =
                wikidot_scored_span_single_list_line_before_blank_list(
                    parser.full_text().inner(),
                    parser.current().span.start,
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
                && parser.current().span.start < close_start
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
            return ok!(true; Element::Container(container), errors);
        }
        if flag_score
            && !post_footnoteblock_close
            && wikidot_scored_span_list_before_blockquote(
                parser.full_text().inner(),
                opener_start,
                parser.current().span.start,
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
                    Elements::Single(Element::Container(Container::new(
                        ContainerType::Span,
                        inline,
                        attributes,
                    ))),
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
                && bytes[bytes.len() - 1] == b'_'
                && matches!(bytes[bytes.len() - 2], b' ' | b'\t')
            {
                attributes.insert(WIKIDOT_SCORE_KEEP_PRECEDING_BREAK_ATTRIBUTE, cow!(""));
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
            head_source,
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
                parser.current().span.start,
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
            if flag_score
                && !parser.wikidot_alias_has_compatible_close(&BLOCK_SPAN, opener_start)
            {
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
    if let Ok(success) = result.as_mut() {
        success.paragraph_split = paragraph_split;
    }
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
    let start_pos = parser.current().span.start;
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
            visited_for_lt2.push((scan.current().span.start, false));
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
                let close_start = scan.current().span.start;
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
    let rest_start = close.current().span.start;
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
        let token_start = scan.current().span.start;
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
    let key_start = prefix[..equals]
        .rfind(|character: char| {
            !(character.is_ascii_alphanumeric() || matches!(character, '_' | '-'))
        })
        .map_or(0, |position| position + 1);
    let key = &prefix[key_start..equals];
    (!key.is_empty()).then_some(key)
}

#[inline(never)]
fn wikidot_scored_span_demoted_first_list_line(
    source: &str,
    opener_start: usize,
    body_start: usize,
) -> Option<(usize, usize, usize)> {
    // Only when `[[span_ ...]]` starts at BOF or line start, followed by `\n`,
    // a first `* `/`# ` line (which may contain `\\\n` continuations), at least
    // one more `* `/`# ` line, then `\n[[/span]]\n` (not EOF).
    let before = &source[..opener_start];
    if !before.is_empty() && !before.ends_with('\n') {
        return None;
    }
    let rest = source.get(body_start..)?;
    let (nl_len, after_nl) = if let Some(s) = rest.strip_prefix("\r\n") {
        (2usize, s)
    } else {
        (1usize, rest.strip_prefix('\n')?)
    };
    let close_rel = find_ascii_case_insensitive(after_nl, b"[[/span]]")?;
    let body_with_nl = &after_nl[..close_rel];
    if find_ascii_case_insensitive(body_with_nl, b"[[span").is_some() {
        return None;
    }
    let body = body_with_nl
        .strip_suffix('\n')
        .map(|s| s.strip_suffix('\r').unwrap_or(s))?;
    let after_close = &after_nl[close_rel + "[[/span]]".len()..];
    let trailing_nl_len = if after_close.starts_with("\r\n") {
        2usize
    } else if after_close.starts_with('\n') {
        1usize
    } else {
        return None;
    };
    let first_trimmed = body.trim_start_matches([' ', '\t']);
    if !(first_trimmed.starts_with("* ") || first_trimmed.starts_with("# ")) {
        return None;
    }
    // Require non-empty following content on the line after `[[/span]]\n`,
    // and split off the first native list line from the remaining list lines.
    let after_trailing_nl = &after_close[trailing_nl_len..];
    if after_trailing_nl.trim_start_matches([' ', '\t']).is_empty() {
        return None;
    }
    let ll = body.find('\n')?;
    let offset = ll + 1;
    let remaining = &body[offset..];
    if remaining.is_empty() {
        return None;
    }
    // Every remaining line must be a native list item line.
    for line in remaining.split('\n') {
        let t = line.trim_start_matches([' ', '\t']);
        if !(t.starts_with("* ") || t.starts_with("# ")) {
            return None;
        }
    }
    let first_line_end = body_start + nl_len + offset - 1;
    let close_start = body_start + nl_len + close_rel;
    let resume_after_close = close_start + "[[/span]]".len() + trailing_nl_len;
    Some((first_line_end, close_start, resume_after_close))
}

#[inline(never)]
fn parse_wikidot_scored_span_demoted_first_list_line<'r, 't>(
    parser: &mut Parser<'r, 't>,
    attributes: AttributeMap<'t>,
    first_line_end: usize,
    close_start: usize,
    resume_after_close: usize,
) -> ParseResult<'r, 't, Elements<'t>>
where
    'r: 't,
{
    // Step past the single leading `\n` and clear start-of-line so the first
    // `* `/`# ` line is parsed as literal inline text wrapped in `<p><span>...</span></p>`.
    parser.step()?;
    parser.clear_start_of_line();
    let mut first_elements = Vec::new();
    let mut errors = Vec::new();
    let prev_single = parser.in_wikidot_single_line_content();
    parser.set_in_wikidot_single_line_content(true);
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < first_line_end
    {
        if parser.current().token == Token::LineBreak {
            parser.step()?;
            continue;
        }
        let before = parser.current().span.start;
        let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        first_elements.extend(elems);
        if parser.current().span.start == before {
            parser.step()?;
        }
    }
    parser.set_in_wikidot_single_line_content(prev_single);
    while matches!(
        first_elements.last(),
        Some(Element::LineBreak | Element::LineBreaks(_))
    ) {
        first_elements.pop();
    }
    // Step past the newline separating logical line 1 from the remaining list items.
    while parser.current().token != Token::InputEnd
        && parser.current().span.start <= first_line_end
    {
        parser.step()?;
    }
    let mut out = Vec::new();
    out.push(Element::Container(Container::new(
        ContainerType::Paragraph,
        vec![Element::Container(Container::new(
            ContainerType::Span,
            first_elements,
            attributes.clone(),
        ))],
        AttributeMap::new(),
    )));

    // Parse remaining native list items up to `[[/span]]` and wrap each item's
    // inline elements in `attributes`.
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < close_start
    {
        if parser.current().token == Token::LineBreak {
            parser.step()?;
            continue;
        }
        let before = parser.current().span.start;
        let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        for mut el in elems {
            if let Element::List { ref mut items, .. } = el {
                for item in items.iter_mut() {
                    if let crate::tree::ListItem::Elements {
                        elements: item_els, ..
                    } = item
                    {
                        let inner = std::mem::take(item_els);
                        item_els.push(Element::Container(Container::new(
                            ContainerType::Span,
                            inner,
                            attributes.clone(),
                        )));
                    }
                }
            }
            out.push(el);
        }
        if parser.current().span.start == before {
            parser.step()?;
        }
    }
    // Advance past `[[/span]]\n`.
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < resume_after_close
    {
        parser.step()?;
    }
    // Because `[[/span]]\n` strips its trailing newline in Wikidot, an
    // immediately following inline `[[size ...]]\n` opener is glued onto the
    // end of the last list item so the newline after `[[size ...]]` terminates
    // the list item rather than emitting a leading `<br />` inside the size span.
    if parser
        .full_text()
        .inner()
        .get(parser.current().span.start..)
        .is_some_and(|rest| {
            rest.len() > 7 && rest.as_bytes()[..7].eq_ignore_ascii_case(b"[[size ")
        })
    {
        let (size_elems, size_errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(size_errs);
        let prev_len = out.len();
        out.extend(size_elems);
        let opened_inline_size = out.len() == prev_len + 1
            && matches!(
                out.last(),
                Some(Element::Partial(PartialElement::InlineSizeOpen(..)))
            );
        if opened_inline_size {
            if parser.current().token == Token::LineBreak {
                parser.step()?;
            }
            let mut success = ParseSuccess::new(Elements::Multiple(out), errors, false);
            success.paragraph_split = Some(vec![
                (
                    prev_len,
                    false,
                    crate::parsing::ParagraphSplitKind::Paragraph,
                ),
                (1, true, crate::parsing::ParagraphSplitKind::Paragraph),
            ]);
            return Ok(success);
        }
    }
    ok!(false; Elements::Multiple(out), errors)
}

#[inline(never)]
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
    source[..parser.current().span.start]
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
    let end = parser.current().span.start;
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
    use crate::render::Render;
    use crate::render::html::HtmlRender;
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

    #[test]
    fn wikidot_span_close_after_deep_nesting_stays_structural() {
        let mut source = "[[span]]".repeat(300);
        source.push('x');
        source.push_str(&"[[/span]]".repeat(260));
        source.push_str("[[/span]] label ]");
        source.push_str(&"[[/span]]".repeat(40));
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(html.contains("[[/span]] label ]"), "{html}");
        assert!(!html.contains("<a href=\"/span"), "{html}");
    }

    #[test]
    fn wikidot_span_unmatched_close_after_full_nesting_becomes_link() {
        let mut source = "[[span]]".repeat(300);
        source.push('x');
        source.push_str(&"[[/span]]".repeat(300));
        source.push_str(" [[/span]] label ]");
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(html.contains("<a href=\"/span]]\">label</a>"), "{html}");
        assert!(!html.contains("[[/span</a>"), "{html}");
    }

    #[test]
    fn wikidot_span_keeps_unmatched_end_blocks_literal() {
        for (source, expected) in [
            (
                "x [[span]]y [[/foo]] w[[/span]]",
                "<p>x <span>y [[/foo]] w</span></p>",
            ),
            (
                "x [[span]]y [[/div]] w[[/span]]",
                "<p>x <span>y [[/div]] w</span></p>",
            ),
            (
                "x [[span]]y [[html]]z[[/html]] w[[/span]]",
                "<p>x <span>y [[html]]z[[/html]] w</span></p>",
            ),
        ] {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert_eq!(html, expected, "{source}");
        }
    }

    #[test]
    fn wikidot_span_bold_markers_pair_across_span_boundary() {
        let source = "[[span class=\"a\"]]**X[[/span]][[span class=\"b\"]]:** [[/span]]";
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(
            html,
            "<p><span class=\"a\"><strong>X</strong></span><strong><span class=\"b\">:</span></strong></p>",
        );
    }

    #[test]
    fn wikidot_span_space_before_final_close_is_dropped() {
        let source = "[[span]]x [[/span]]";
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(html, "<p><span>x</span></p>");
    }

    #[test]
    fn wikidot_span_space_before_mid_text_close_is_kept() {
        let source = "[[span]]x [[/span]] y";
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(html, "<p><span>x</span> y</p>");
    }

    #[test]
    fn wikidot_span_bold_open_inside_close_outside_pairs() {
        let source = "[[span]]**X[[/span]]Y**";
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(
            html,
            "<p><span><strong>X</strong></span><strong>Y</strong></p>"
        );
    }

    #[test]
    fn wikidot_span_unmatched_bold_marker_stays_literal() {
        let source = "[[span]]**X[[/span]]";
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(html, "<p><span>**X</span></p>");
    }

    #[test]
    fn score_span_strips_line_breaks_from_body() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization =
            crate::tokenize("[[span_ class=\"compact\"]]\nalpha\n[[/span]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
        let [Element::Container(span)] = tree.elements.as_slice() else {
            panic!("expected one scored span, got {:?}", tree.elements);
        };
        assert_eq!(span.ctype(), ContainerType::Span);

        assert_eq!(span.elements(), &[text!("alpha")]);
        assert_eq!(
            span.attributes()
                .get()
                .get("class")
                .map(|value| value.as_ref()),
            Some("compact"),
        );
    }

    #[test]
    fn wikidot_score_span_joins_only_its_adjacent_paragraph_boundaries() {
        let source = "PREVIOUS\n\nEMPTY [[span_]][[/span]]\nBASIC [[span_]]durian[[/span]]\n\nNEWLINES\n\n[[span_]]eggplant\nrafflesia[[/span]]\n\n[[span_]]\nparagraph\n\nin span\n[[/span]]\n\n[[span_ id=\"this-thing\"]]span2[[/span]]";
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(
            html,
            "<p>PREVIOUS</p><p>EMPTY BASIC <span>durian</span>NEWLINES<span>eggplant<br />\nrafflesia</span><span>paragraph</span></p><span>in span</span><span id=\"u-this-thing\">span2</span>",
        );
    }

    #[test]
    fn wikidot_span_does_not_duplicate_space_across_its_close_boundary() {
        let source = "[[span]]literal [[/span]] tail";
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(html, "<p><span>literal</span> tail</p>");
    }

    #[test]
    fn wikidot_span_wraps_continuation_after_paragraph_break() {
        let source = "[[span]]mango\n\npineapple\n[[/span]]";
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(
            html,
            "<p><span>mango</span></p><p><span>pineapple<br /></span></p>",
        );
    }

    #[test]
    fn wikidot_empty_span_removes_its_preceding_space() {
        let source = "EMPTY [[span]][[/span]]\nBASIC [[span]]apple[[/span]]";
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(html, "<p>EMPTY<br />\nBASIC <span>apple</span></p>");
    }

    #[test]
    fn wikidot_span_scope_resumes_without_a_paragraph_after_div() {
        let source = "[[span style=\"color: rgb(1, 2, 3);\"]]SPAN_BEFORE\n[[div class=\"span-scope-block\"]]\nSPAN_INSIDE\n[[/div]]\nSPAN_AFTER[[/span]]";
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(
            html,
            "<p><span style=\"color: rgb(1, 2, 3);\">SPAN_BEFORE</span></p><div class=\"span-scope-block\"><p><span style=\"color: rgb(1, 2, 3);\">SPAN_INSIDE</span></p></div><span style=\"color: rgb(1, 2, 3);\"><br />\nSPAN_AFTER</span>",
        );
    }

    #[test]
    fn wikidot_span_scope_stays_open_across_unsupported_inline_aliases() {
        let source = "[[b]]Nested [[span]]blocks [[bold]][[span]]even[[strong]]more[[/strong]][[/span]][[/bold]][[/span]][[/b]]";
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(
            html,
            "<p>[[b]]Nested <span>blocks [[bold]]<span>even[[strong]]more[[/strong]]</span>[[/bold]]</span>[[/b]]</p>",
        );
    }

    #[test]
    fn wikijump_underclosed_nested_spans_reuse_failure_cache() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);

        let semantic_control = "[[span]][[span]]X[[/span]]";
        let tokenization = crate::tokenize(semantic_control);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(html, "<p><span>[[span]]X</span></p>");
        assert_eq!(
            errors
                .iter()
                .map(|error| (error.rule(), error.kind()))
                .collect::<Vec<_>>(),
            Vec::new(),
        );

        for (openers, closers) in [(32, 0), (64, 32), (128, 64)] {
            let source = format!(
                "{}X{}",
                "[[span]]".repeat(openers),
                "[[/span]]".repeat(closers),
            );
            let tokenization = crate::tokenize(&source);
            crate::reset_work();
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();

            assert!(
                crate::work_within_linear_bound(256, 4096),
                "work {} exceeded linear bound for {} input bytes",
                crate::work_units(),
                crate::input_bytes(),
            );
            assert!(!tree.elements.is_empty());
            if closers == 0 {
                assert!(
                    errors
                        .iter()
                        .any(|error| error.kind() == ParseErrorKind::EndOfInput),
                    "{errors:#?}",
                );
            } else {
                assert!(errors.is_empty(), "{errors:#?}");
            }
        }
    }

    #[test]
    fn wikidot_adjacent_span_scopes_remain_distinct_elements() {
        let source = "[[span]]one[[/span]][[span]]two[[/span]]";
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(html, "<p><span>one</span><span>two</span></p>");
    }

    #[test]
    fn wikidot_nested_scored_span_claims_closer_before_outer_plain_span() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        // Live Wikidot (refcorr176 #392): when only one [[/span]] remains,
        // the outer [[span]] claims it and the inner unclosed [[span_]] stays literal.
        assert_eq!(
            render("[[span class=\"a\"]]hi [[span_ class=\"b\"]]yo[[/span]]"),
            "<p><span class=\"a\">hi [[span_ class=&quot;b&quot;]]yo</span></p>",
        );
        assert_eq!(
            render("[[span class=\"a\"]]hi [[span_ class=\"b\"]]yo[[/span]] tail"),
            "<p><span class=\"a\">hi [[span_ class=&quot;b&quot;]]yo</span> tail</p>",
        );
        assert_eq!(
            render(
                "[[span class=\"a\"]]hi [[span_ class=\"b\"]]yo[[/span]] end[[/span]]"
            ),
            "<p><span class=\"a\">hi <span class=\"b\">yo</span> end</span></p>",
        );
        assert_eq!(
            render("[[span class=\"a\"]]hi [[span class=\"b\"]]yo[[/span]]"),
            "<p><span class=\"a\">hi [[span class=&quot;b&quot;]]yo</span></p>",
        );
    }

    #[test]
    fn wikidot_scored_span_leading_space_and_whitespace_only_body() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        assert_eq!(
            render("x[[span_ class=\"sp\"]] a\nb\n[[/span]]"),
            "x<span class=\"sp\">a<br />\nb</span>",
        );
        assert_eq!(render("a[[span_ class=\"sp\"]]   [[/span]]b"), "<p>ab</p>");
        assert_eq!(
            render("[[span_ class=\"sp\"]] \na\nb\n[[/span]]"),
            "<span class=\"sp\">a<br />\nb</span>",
        );
        assert_eq!(
            render("foo \n[[span_ class=\"sc\"]]bar[[/span]]"),
            "foo <span class=\"sc\">bar</span>",
        );
    }

    #[test]
    fn wikidot_refcorr218_scored_span_never_hoists_leading_ws() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let cases = [
            (
                "i526-scored-span-inline-lead-trail-ws",
                "a[[span_ class=\"s\"]]  foo  [[/span]]b",
                "<p>a<span class=\"s\">foo</span>b</p>",
            ),
            (
                "i526-scored-span-ws-only-attr",
                "a[[span_ class=\"w\"]]   [[/span]]b",
                "<p>ab</p>",
            ),
            (
                "i526-scored-span-unattr-lead-trail-ws",
                "a[[span_]]  foo  [[/span]]b",
                "<p>a<span>foo</span>b</p>",
            ),
            (
                "i526-scored-span-ws-only-unattr",
                "a[[span_]]   [[/span]]b",
                "<p>ab</p>",
            ),
            (
                "i526-scored-span-multiline-lead-space",
                "x[[span_ class=\"sp\"]] a\nb\n[[/span]]",
                "x<span class=\"sp\">a<br />\nb</span>",
            ),
            (
                "i526-scored-span-ws-only-refcorr146",
                "a[[span_ class=\"sp\"]]   [[/span]]b",
                "<p>ab</p>",
            ),
            (
                "i526-var-scored-span-tab-lead-trail",
                "a[[span_ class=\"s\"]]\tfoo\t[[/span]]b",
                "<p>a<span class=\"s\">foo</span>b</p>",
            ),
            (
                "i526-var-scored-span-bq-and-deflist",
                "> a[[span_ class=\"s1\"]]  foo  [[/span]]b\n\n: k : c[[span_ class=\"w1\"]]   [[/span]]d",
                "<blockquote><p>a<span class=\"s1\">foo</span>b</p></blockquote><dl>\n<dt>k</dt>\n<dd>cd</dd>\n</dl>\n",
            ),
            (
                "i526-ctrl-plain-span-lead-trail-ws",
                "a[[span class=\"p\"]]  foo  [[/span]]b",
                "<p>a <span class=\"p\">foo</span> b</p>",
            ),
            (
                "i526-ctrl-plain-span-ws-only-attr",
                "a[[span class=\"w\"]]   [[/span]]b",
                "<p>a b</p>",
            ),
            (
                "i526-ctrl-plain-span-unattr-lead-ws",
                "a[[span]]  foo  [[/span]]b",
                "<p>a <span>foo</span> b</p>",
            ),
            (
                "i526-ctrl-scored-span-outer-space-kept",
                "a [[span_ class=\"s\"]]  foo  [[/span]]b",
                "<p>a <span class=\"s\">foo</span>b</p>",
            ),
        ];
        for (name, source, expected) in cases {
            assert_eq!(render(source), expected, "{name}");
        }
    }

    #[test]
    fn wikidot_refcorr221_span_collapsible_deflist_heading_parity() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let cases = [
            (
                "i539-span-ws-only-id",
                "a[[span id=\"x\"]]   [[/span]]b",
                "<p>a <span id=\"u-x\"></span>b</p>",
            ),
            (
                "i539-scored-span-ws-only-id",
                "a[[span_ id=\"x\"]]   [[/span]]b",
                "<p>a<span id=\"u-x\"></span>b</p>",
            ),
            (
                "i539-var-span-ws-only-id-multi-attr",
                "c[[span_ id=\"myid2\" data-Foo=\"  bar  \" role=\"note\"]]   [[/span]]d",
                "<p>c<span id=\"u-myid2\" role=\"note\" data-foo=\"bar\"></span>d</p>",
            ),
            (
                "i539-ctrl-span-ws-only-no-id",
                "a[[span role=\"note\" style=\"color:red\"]]   [[/span]]b",
                "<p>a b</p>",
            ),
            (
                "i540-nested-size-collapsible",
                "[[size 120%]][[size 80%]][[collapsible]]body[[/collapsible]][[/size]][[/size]]",
                "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;show&nbsp;block</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">–&nbsp;hide&nbsp;block</a></span></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:120%;\">body</span></p></div></div></div>",
            ),
            (
                "i540-nested-size-collapsible-both",
                "[[size 120%]][[size 80%]][[collapsible show=\"nest\" hide=\"hnest\" hideLocation=\"both\"]]\nnested size body\n[[/collapsible]][[/size]][[/size]]",
                "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">nest</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">hnest</a></span></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:120%;\">nested size body</span></p></div><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">hnest</a></span></div></div></div>",
            ),
            (
                "i540-var-triple-size-collapsible",
                "[[size 150%]][[size 120%]][[size 80%]][[collapsible]]deep[[/collapsible]][[/size]][[/size]][[/size]]",
                "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:150%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;show&nbsp;block</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:150%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">–&nbsp;hide&nbsp;block</a></span></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:150%;\">deep</span></p></div></div></div>",
            ),
            (
                "i540-ctrl-single-size-collapsible",
                "[[size 120%]][[collapsible show=\"s\" hide=\"h\"]]body[[/collapsible]][[/size]]",
                "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">s</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">h</a></span></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:120%;\">body</span></p></div></div></div>",
            ),
            (
                "i541-deflist-plain-span-colon-class",
                ": c [[span class=\"y\"]] : [[/span]] d : def2",
                "<dl>\n<dt>c</dt>\n<dd>d : def2</dd>\n</dl>\n",
            ),
            (
                "i541-deflist-plain-span-colon-id",
                ": c [[span id=\"y\"]] : [[/span]] d : def2",
                "<dl>\n<dt>c <span id=\"u-y\"></span></dt>\n<dd><span id=\"u-y\"></span> d : def2</dd>\n</dl>\n",
            ),
            (
                "i541-var-deflist-plain-span-lead-colon",
                ": c [[span class=\"y\"]] : bar[[/span]] d : def2",
                "<dl>\n<dt>c</dt>\n<dd><span class=\"y\">bar</span> d : def2</dd>\n</dl>\n",
            ),
            (
                "i541-ctrl-deflist-scored-span-colon",
                ": a [[span_ class=\"x\"]] : [[/span]] b : def1",
                "<dl>\n<dt>a <span class=\"x\">:</span> b</dt>\n<dd>def1</dd>\n</dl>\n",
            ),
            (
                "i553-heading-trail-space-empty-raw",
                "+ Head2 @@@@",
                "<h1 id=\"toc0\"><span>Head2 </span></h1>",
            ),
            (
                "i553-var-heading-notoc-trail-space-empty-raw",
                "+* Head2 @@@@",
                "<h1><span>Head2 </span></h1>",
            ),
            (
                "i553-var-heading-h2-multi-space-empty-raw",
                "++ Head2   @@@@",
                "<h2 id=\"toc0\"><span>Head2 </span></h2>",
            ),
            (
                "i553-ctrl-heading-plain-trail-space",
                "+ Head2",
                "<h1 id=\"toc0\"><span>Head2</span></h1>",
            ),
        ];
        for (name, source, expected) in cases {
            assert_eq!(render(source), expected, "{name}");
        }
    }

    #[test]
    fn wikidot_refcorr159_score_span_inside_size() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let cases = [
            (
                "i303-live-witness-raw-size-span-scored-ol",
                "@@ @<lead>@ @@  \n\n[[size 1.2em]] \n[[span_]]\n\nb\n[[/span]]\n[[/size]]  \n\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]",
                "<span style=\"font-size:1.2em;\"><span>b</span></span><ol>\n<li>a</li>\n</ol>",
            ),
            (
                "i303-probe-size-span-scored-ol-no-lead",
                "[[size 1.2em]] \n[[span_]]\n\nb\n[[/span]]\n[[/size]]  \n\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]",
                "<span style=\"font-size:1.2em;\"><span>b</span></span><ol>\n<li>a</li>\n</ol>",
            ),
            (
                "ctrl-i303-probe-raw-size-span-no-list",
                "@@ @<lead>@ @@  \n\n[[size 1.2em]] \n[[span_]]\n\nb\n[[/span]]\n[[/size]]",
                "<p><span style=\"font-size:1.2em;\"><span>b</span></span></p>",
            ),
        ];
        for (name, source, expected) in cases {
            assert_eq!(render(source), expected, "{name}");
        }
    }

    #[test]
    fn wikidot_refcorr176_unclosed_scored_span_pairing() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let cases = [
            (
                "i392-w61-s1-min-03-unclosed-scored-span-before-plain-span",
                "[[span_ class=\"s1\"]]\na\n[[span class=\"s2\"]]\nb\n[[/span]]",
                "<span class=\"s1\">a<br />\n[[span class=&quot;s2&quot;]]<br />\nb</span>",
            ),
            (
                "i392-var-inline-unclosed-scored-span-before-plain-span",
                "[[span_ class=\"s1\"]]a [[span class=\"s2\"]]b[[/span]]",
                "<span class=\"s1\">a [[span class=&quot;s2&quot;]]b</span>",
            ),
            (
                "i392-var-two-scored-spans-single-close",
                "[[span_ class=\"s1\"]]\na\n[[span_ class=\"s2\"]]\nb\n[[/span]]",
                "<span class=\"s1\">a<br />\n[[span_ class=&quot;s2&quot;]]<br />\nb</span>",
            ),
            (
                "i392-var-plain-span-before-scored-span-single-close",
                "[[span class=\"s1\"]]\na\n[[span_ class=\"s2\"]]\nb\n[[/span]]",
                "<p><span class=\"s1\"><br />\na<br />\n[[span_ class=&quot;s2&quot;]]<br />\nb<br /></span></p>",
            ),
            (
                "ctrl-i392-balanced-scored-span-nested-plain-span",
                "[[span_ class=\"s1\"]]\na\n[[span class=\"s2\"]]\nb\n[[/span]]\nc\n[[/span]]",
                "<span class=\"s1\">a<br />\n<span class=\"s2\"><br />\nb<br /></span><br />\nc</span>",
            ),
        ];
        let mut failures = Vec::new();
        for (name, source, expected) in cases {
            let actual = render(source);
            if actual != expected {
                failures.push(format!(
                    "{name}:\n  expected: {expected:?}\n  actual:   {actual:?}"
                ));
            }
        }
        assert!(failures.is_empty(), "failures:\n{}", failures.join("\n"));
    }

    #[test]
    fn wikidot_refcorr190_scored_span_trailing_ws_before_break() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let cases = [
            (
                "i425-min-01-scored-span-before-newline",
                "[[div_ class=\"a\"]]\nd\n[[/div]]\n[[span_ class=\"b\"]]  span inner  [[/span]]\nafter",
                "<div class=\"a\">d</div><span class=\"b\">span inner</span>after",
            ),
            (
                "i425-min-03-scored-span-blank-line-math",
                "[[code]]\nx\n[[/code]]\n\n[[span_ class=\"rs\"]]s [[/span]]\n\n[[math]]\ny = 1\n[[/math]]",
                "<div class=\"code\">\n<pre><code>x</code></pre></div><span class=\"rs\">s</span><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} y = 1 \\end{equation}</div>",
            ),
            (
                "i425-var-01-scored-span-tabs-blank-line",
                "[[span_ class=\"b\"]]\tspan inner\t[[/span]]\n\nafter",
                "<p><span class=\"b\">span inner</span>after</p>",
            ),
            (
                "i425-var-03-scored-span-unattributed-newline",
                "[[span_]]inner [[/span]]\nafter",
                "<p><span>inner</span>after</p>",
            ),
            (
                "i425-var-04-scored-span-newline-strong",
                "[[span_ class=\"b\"]]inner [[/span]]\n**after**",
                "<p><span class=\"b\">inner</span><strong>after</strong></p>",
            ),
            (
                "i425-ctrl-01-unscored-span-before-newline",
                "[[div_ class=\"a\"]]\nd\n[[/div]]\n[[span class=\"b\"]]  span inner  [[/span]]\nafter",
                "<div class=\"a\">d</div><br />\n<span class=\"b\">span inner</span><br />\nafter",
            ),
            (
                "i425-ctrl-03-scored-span-outer-space-before-newline",
                "[[div_ class=\"a\"]]\nd\n[[/div]]\n[[span_ class=\"b\"]]  span inner  [[/span]] \nafter",
                "<div class=\"a\">d</div><span class=\"b\">span inner</span><br />\nafter",
            ),
        ];
        for (name, source, expected) in cases {
            assert_eq!(render(source), expected, "{name}");
        }
    }

    #[test]
    fn wikidot_refcorr192_scored_span_lead_ws_after_break() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        for (name, source, expected) in [
            (
                "i438-min-02-span-nl-scored-span-lead-ws",
                "[[span_]]a[[/span]]\n[[span_]]  x  [[/span]]",
                "<span>a</span><span>x</span>",
            ),
            (
                "i438-var-02-text-nl-scored-span-lead-ws",
                "a\n[[span_]]  x  [[/span]]",
                "a<span>x</span>",
            ),
            (
                "i438-ctrl-02-unscored-span-lead-ws",
                "a[[span]]  x  [[/span]]",
                "<p>a <span>x</span></p>",
            ),
        ] {
            assert_eq!(render(source), expected, "{name}");
        }
    }

    #[test]
    fn wikidot_refcorr195_span_anchor_blockquote_deflist_parity() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        for (name, source, expected) in [
            (
                "i445-list-scored-anchor-empty-bq",
                "* Bullet\n\n[[a_ href=\"https://example.com\"]]\n[[/a]]\n> Blockquote line",
                "<ul>\n<li>Bullet<a href=\"https://example.com\"></a></li>\n</ul><p>Blockquote line</p>",
            ),
            (
                "i445-list-scored-anchor-nonempty-bq",
                "* Bullet\n\n[[a_ href=\"https://example.com\"]]\nX\n[[/a]]\n> Blockquote line",
                "<ul>\n<li>Bullet<a href=\"https://example.com\">X</a></li>\n</ul><p>Blockquote line</p>",
            ),
            (
                "i445-ol-scored-anchor-bq",
                "# Numbered\n\n[[a_ href=\"https://example.com\"]]\nX\n[[/a]]\n> Blockquote line",
                "<ol>\n<li>Numbered<a href=\"https://example.com\">X</a></li>\n</ol><p>Blockquote line</p>",
            ),
            (
                "i445-ctrl-para-scored-anchor-bq",
                "Para\n\n[[a_ href=\"https://example.com\"]]\n[[/a]]\n> Blockquote line",
                "Para<a href=\"https://example.com\"></a><blockquote><p>Blockquote line</p></blockquote>",
            ),
            (
                "i446-deflist-scored-span-prose",
                ": k2 : v2[[span_]]\n[[/span]]\nPlain after deflist",
                "<dl>\n<dt>k2</dt>\n<dd>v2Plain after deflist</dd>\n</dl>\n",
            ),
            (
                "i446-deflist-scored-span-nonempty-prose",
                ": k2 : v2[[span_]]x[[/span]]\nPlain after deflist",
                "<dl>\n<dt>k2</dt>\n<dd>v2<span>x</span>Plain after deflist</dd>\n</dl>\n",
            ),
            (
                "i446-ctrl-deflist-unscored-span-prose",
                ": k2 : v2[[span]]x[[/span]]\nPlain after deflist",
                "<dl>\n<dt>k2</dt>\n<dd>v2<span>x</span></dd>\n</dl>\n<p>Plain after deflist</p>",
            ),
            (
                "i447-scored-span-trail-space-inline",
                "[[span_]]b [[/span]]c",
                "<p><span>b</span>c</p>",
            ),
            (
                "i447-scored-span-emdash-trail-space",
                "[[span_]]b-- [[/span]]c",
                "<p><span>b&#8212;</span>c</p>",
            ),
            (
                "i447-ctrl-unscored-span-trail-space",
                "[[span]]b [[/span]]c",
                "<p><span>b</span> c</p>",
            ),
            (
                "i448-scored-anchor-trail-blank-prose",
                "[[a_ href=\"https://example.com/b2\"]]\n\nx\n\n[[/a]]\n\ny",
                "<p><a href=\"https://example.com/b2\">x</a>y</p>",
            ),
            (
                "i448-scored-anchor-multi-trail-blanks",
                "[[a_ href=\"https://example.com/b2\"]]\nx\n\n\n[[/a]]\ny",
                "<p><a href=\"https://example.com/b2\">x</a>y</p>",
            ),
            (
                "i448-ctrl-scored-anchor-internal-nl",
                "[[a_ href=\"https://example.com/b2\"]]\nx\nz\n[[/a]]\n\ny",
                "<p><a href=\"https://example.com/b2\">x<br />\nz</a>y</p>",
            ),
            (
                "i449-ws-only-scored-span-between-nl",
                "a\n[[span_]]  [[/span]]\nb",
                "<p>ab</p>",
            ),
            (
                "i449-tab-only-scored-span-between-nl",
                "a\n[[span_]]\t[[/span]]\nb",
                "<p>ab</p>",
            ),
            (
                "i449-ctrl-ws-only-unscored-span-inline",
                "a[[span]]  [[/span]]b",
                "<p>a b</p>",
            ),
            (
                "i450-list-scored-span-bq",
                "* a [[span_]]b[[/span]]\n\n> q",
                "<ul>\n<li>a <span>b</span></li>\n</ul><p>q</p>",
            ),
            (
                "i450-ctrl-para-scored-span-bq",
                "a [[span_]]b[[/span]]\n\n> q",
                "a <span>b</span><blockquote><p>q</p></blockquote>",
            ),
        ] {
            assert_eq!(render(source), expected, "{name}");
        }
    }

    #[test]
    fn wikidot_refcorr212_span_deflist_blockquote_collapsible_parity() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let cases = [
            (
                "i504-min-deflist-ml-span-next-deflist",
                ": t1 : [[span_]]\na\n[[/span]]\n: t2 : d2",
                "<dl>\n<dt>t1</dt>\n<dd><span>a</span>: t2 : d2</dd>\n</dl>\n",
            ),
            (
                "i504-var-deflist-ml-span-attr-next-deflist",
                ": t1 : [[span_ class=\"x\"]]\nline1\n[[/span]]\n: t2 : d2",
                "<dl>\n<dt>t1</dt>\n<dd><span class=\"x\">line1</span>: t2 : d2</dd>\n</dl>\n",
            ),
            (
                "i504-var-deflist-ml-span-blank-next-deflist",
                ": t1 : [[span_]]\na\n[[/span]]\n\n: t2 : d2",
                "<dl>\n<dt>t1</dt>\n<dd><span>a</span>: t2 : d2</dd>\n</dl>\n",
            ),
            (
                "i504-ctrl-standalone-ml-span-next-deflist",
                "[[span_]]\na\n[[/span]]\n: t2 : d2",
                "<p><span>a</span>: t2 : d2</p>",
            ),
            (
                "i506-min-plain-span-spaces-nl-scored-span",
                "[[span]]a[[/span]]   \n[[span_]]b[[/span]]",
                "<span>a</span> <span>b</span>",
            ),
            (
                "i506-var-plain-span-single-space-nl-scored-span",
                "[[span class=\"a\"]]p1[[/span]] \n[[span_ class=\"b\"]]p2[[/span]]",
                "<span class=\"a\">p1</span> <span class=\"b\">p2</span>",
            ),
            (
                "i506-var-plain-span-spaces-blank-scored-span",
                "[[span]]a[[/span]]   \n\n[[span_]]b[[/span]]",
                "<span>a</span> <span>b</span>",
            ),
            (
                "i506-ctrl-plain-span-nl-scored-span",
                "[[span]]a[[/span]]\n[[span_]]b[[/span]]",
                "<span>a</span><br />\n<span>b</span>",
            ),
            (
                "i506-ctrl-plain-span-blank-scored-span",
                "[[span]]a[[/span]]\n\n[[span_]]b[[/span]]",
                "<p><span>a</span></p><span>b</span>",
            ),
            (
                "i508-min-note-deflist-span-bq-collapsible",
                "[[note]]\n: Key : [[span_ class=\"val\"]]Value   [[/span]]\n> [[collapsible show=\"More\"]]\n> > nested quote @@[[/collapsible]]@@\n> [!-- indented --]\n> [[/collapsible]]\n[[/note]]",
                "<div class=\"wiki-note\"><dl>\n<dt>Key</dt>\n<dd><span class=\"val\">Value</span></dd>\n</dl>\n<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">More</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">–&nbsp;hide&nbsp;block</a></div><div class=\"collapsible-block-content\"><p>&gt; nested quote <span style=\"white-space: pre-wrap;\">[[/collapsible]]</span></p></div></div></div></div>",
            ),
            (
                "i508-var-deflist-span-bq-collapsible",
                ": Key : [[span_]]Value[[/span]]\n> [[collapsible show=\"Open\"]]\n> body\n> [[/collapsible]]",
                "<dl>\n<dt>Key</dt>\n<dd><span>Value</span></dd>\n</dl>\n<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Open</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">–&nbsp;hide&nbsp;block</a></div><div class=\"collapsible-block-content\"><p>body</p></div></div></div>",
            ),
            (
                "i508-var-deflist-span-bq-plain",
                ": Key : [[span_]]Value[[/span]]\n> quoted line",
                "<dl>\n<dt>Key</dt>\n<dd><span>Value</span></dd>\n</dl>\n<p>quoted line</p>",
            ),
            (
                "i508-var-deflist-span-blank-bq-collapsible",
                ": Key : [[span_]]Value[[/span]]\n\n> [[collapsible show=\"Open\"]]\n> body\n> [[/collapsible]]",
                "<dl>\n<dt>Key</dt>\n<dd><span>Value</span></dd>\n</dl>\n<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Open</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">–&nbsp;hide&nbsp;block</a></div><div class=\"collapsible-block-content\"><p>body</p></div></div></div>",
            ),
            (
                "i508-ctrl-note-deflist-plain-bq-collapsible",
                "[[note]]\n: Key : Value\n> [[collapsible show=\"More\"]]\n> > nested quote @@[[/collapsible]]@@\n> [!-- indented --]\n> [[/collapsible]]\n[[/note]]",
                "<div class=\"wiki-note\"><dl>\n<dt>Key</dt>\n<dd>Value</dd>\n</dl>\n<blockquote><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">More</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">–&nbsp;hide&nbsp;block</a></div><div class=\"collapsible-block-content\"><p>&gt; nested quote <span style=\"white-space: pre-wrap;\">[[/collapsible]]</span></p></div></div></div></blockquote></div>",
            ),
        ];
        let mut failures = Vec::new();
        for (name, source, expected) in cases {
            let actual = render(source);
            if actual != expected {
                failures.push(format!(
                    "{name}:\n  expected: {expected:?}\n  actual:   {actual:?}"
                ));
            }
        }
        assert!(failures.is_empty(), "failures:\n{}", failures.join("\n"));
    }

    #[test]
    fn wikidot_refcorr215_span_deflist_comments_parity() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let cases = [
            (
                "i521-min-deflist-two-items",
                ": [[span_ class=\"x\"]]t1[[/span]] : [[span_ class=\"y\"]]d1[[/span]]\n: t2 : d2",
                "<dl>\n<dt><span class=\"x\">t1</span></dt>\n<dd><span class=\"y\">d1</span>: t2 : d2</dd>\n</dl>\n",
            ),
            (
                "i521-min-deflist-then-para",
                ": [[span_ class=\"x\"]]t1[[/span]] : [[span_ class=\"y\"]]d1[[/span]]\n\nafter",
                "<dl>\n<dt><span class=\"x\">t1</span></dt>\n<dd><span class=\"y\">d1</span>after</dd>\n</dl>\n",
            ),
            (
                "i521-var-deflist-blank-divalign",
                ": t2 : [[span_]]b[[/span]]\n\n[[>]]\nright\n[[/>]]",
                "<dl>\n<dt>t2</dt>\n<dd><span>b</span>[[&gt;]]</dd>\n</dl>\n<p>right<br />\n[[/&gt;]]</p>",
            ),
            (
                "i521-var-deflist-adjacent-spans",
                ": t1 : [[span_]]a[[/span]][[span_]]b[[/span]]\n: t2 : d2",
                "<dl>\n<dt>t1</dt>\n<dd><span>a</span><span>b</span>: t2 : d2</dd>\n</dl>\n",
            ),
            (
                "i521-var-deflist-eof",
                ": [[span_ class=\"x\"]]term[[/span]] : [[span_ class=\"y\"]]def[[/span]]",
                ": <span class=\"x\">term</span> : <span class=\"y\">def</span>",
            ),
            (
                "i521-ctrl-deflist-trail-space",
                ": t1 : [[span_]]a[[/span]] \n: t2 : d2",
                "<dl>\n<dt>t1</dt>\n<dd><span>a</span></dd>\n<dt>t2</dt>\n<dd>d2</dd>\n</dl>\n",
            ),
            (
                "i522-min-scored-span-spaces-nl-scored-span",
                "[[span_]]c[[/span]]   \n[[span_]]d[[/span]]",
                "<span>c</span> <span>d</span>",
            ),
            (
                "i522-min-scored-span-spaces-blank-scored-span",
                "[[span_]]e[[/span]]   \n\n[[span_]]f[[/span]]",
                "<span>e</span> <span>f</span>",
            ),
            (
                "i522-var-scored-span-single-space-nl-scored-span",
                "[[span_ class=\"a\"]]x[[/span]] \n[[span_ class=\"b\"]]y[[/span]]",
                "<span class=\"a\">x</span> <span class=\"b\">y</span>",
            ),
            (
                "i522-ctrl-scored-span-spaces-nl-text",
                "[[span_]]c[[/span]]   \nd",
                "<p><span>c</span><br />\nd</p>",
            ),
            (
                "i518-min-scored-span-indented-comments-both",
                "[[span_]]\n   [!-- in s --]\ns\n   [!-- end s --]\n[[/span]]",
                "<span>s</span>",
            ),
            (
                "i518-var-scored-span-indented-comment-lead",
                "[[span_ class=\"s\"]]\n   [!-- lead --]\nbody\n[[/span]]",
                "<span class=\"s\">body</span>",
            ),
            (
                "i518-var-scored-span-indented-comment-trail",
                "[[span_ class=\"s\"]]\nbody\n   [!-- trail --]\n[[/span]]",
                "<span class=\"s\">body</span>",
            ),
            (
                "i518-ctrl-plain-span-indented-comment",
                "[[span]]\n   [!-- in plain --]\ns\n[[/span]]",
                "<p><span><br />\n<br />\ns<br /></span></p>",
            ),
            (
                "refcorr334-12-scored-span-list-in-anchor",
                "[[a href=\"#w170\"]]\n# o170\n## oo170 [[span_ class=\"s170\"]]y170[[/span]]\n\n[[span_ class=\"s171\"]]\n# sl171\n[[/span]]\n\n* u172\n[[/a]]",
                "<p><a href=\"#w170\"></a></p><ol>\n<li><a href=\"#w170\">o170</a></li>\n</ol><p><a href=\"#w170\">## oo170 <span class=\"s170\">y170</span><span class=\"s171\"># sl171</span>* u172<br /></a></p>",
            ),
            (
                "scored-span-demoted-first-list-line-glued-size",
                "[[span_ class=\"w0\"]]\n* a\n* b\n[[/span]]\n[[size 110%]]\n[[a href=\"#a0\"]]\n* c\n[[/a]]\n[[/size]]",
                "<p><span class=\"w0\">* a</span></p><ul>\n<li><span class=\"w0\">b</span></li>\n</ul><p><span style=\"font-size:110%;\"><a href=\"#a0\"></a></span></p><ul>\n<li><span style=\"font-size:110%;\"><a href=\"#a0\">c</a></span></li>\n</ul><p><span style=\"font-size:110%;\"><a href=\"#a0\"></a><br /></span></p>",
            ),
        ];
        let mut failures = Vec::new();
        for (name, source, expected) in cases {
            let actual = render(source);
            if actual != expected {
                failures.push(format!(
                    "{name}:\n  expected: {expected:?}\n  actual:   {actual:?}"
                ));
            }
        }
        assert!(failures.is_empty(), "failures:\n{}", failures.join("\n"));
    }
}
