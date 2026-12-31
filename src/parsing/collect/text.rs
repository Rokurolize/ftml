/*
 * parsing/collect/text.rs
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

use super::comment::consume_valid_comment;
use super::iftags::{
    bracket_close_text, complete_fused_bracket_close, consume_iftags_segment,
    consume_iftags_segment_fused, iftags_segment, iftags_segment_fused,
};
use super::prelude::*;
use std::borrow::Cow;

/// Cache key for the collect-to-`InputEnd` absence proof, or `None` when a
/// condition is not a plain current-token test (those can depend on more
/// than the token stream ahead, so their walks are never short-circuited).
fn collect_input_end_key(
    parser: &Parser<'_, '_>,
    closes: &[ParseCondition],
    invalids: &[ParseCondition],
    mode: u64,
) -> Option<(Vec<Token>, Vec<Token>, u64)> {
    fn tokens(conditions: &[ParseCondition]) -> Option<Vec<Token>> {
        conditions
            .iter()
            .map(|condition| match condition {
                ParseCondition::CurrentToken(token) => Some(*token),
                _ => None,
            })
            .collect()
    }
    Some((
        tokens(closes)?,
        tokens(invalids)?,
        mode * 2 + u64::from(parser.settings().layout.legacy()),
    ))
}

#[inline]
pub fn collect_text<'p, 'r, 't>(
    parser: &'p mut Parser<'r, 't>,
    rule: Rule,
    closes: &[ParseCondition],
    invalids: &[ParseCondition],
    kind: Option<ParseErrorKind>,
) -> Result<&'t str, ParseError>
where
    'r: 't,
{
    let result = collect_text_keep(parser, rule, closes, invalids, kind)?;
    let (slice, _) = result;
    Ok(slice)
}

pub fn collect_text_keep<'p, 'r, 't>(
    parser: &'p mut Parser<'r, 't>,
    _rule: Rule,
    closes: &[ParseCondition],
    invalids: &[ParseCondition],
    kind: Option<ParseErrorKind>,
) -> Result<(&'t str, &'r ExtractedToken<'t>), ParseError>
where
    'r: 't,
{
    let (start, mut end) = (parser.current(), None);
    let input_end_key = collect_input_end_key(parser, closes, invalids, 1);
    if let Some(key) = &input_end_key
        && parser.collect_resolved_reaches_input_end(key, start.span_start())
    {
        parser.jump_to_input_end();
        return Err(parser.make_err(ParseErrorKind::EndOfInput));
    }

    loop {
        if matches!(
            parser.current().token,
            Token::GeneratedPageLink | Token::GeneratedTagLinks
        ) {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }

        if parser.evaluate_any(closes) {
            let last = parser.current();
            let slice = match (start, end) {
                (start, Some(end)) => parser.full_text().slice(start, end),

                (_, None) => "",
            };

            if parser.current().token != Token::InputEnd {
                parser.step()?;
            }

            return Ok((slice, last));
        }

        if parser.evaluate_any(invalids) {
            return Err(parser.make_err(kind.unwrap_or(ParseErrorKind::RuleFailed)));
        }

        if parser.current().token == Token::InputEnd {
            if let Some(key) = &input_end_key {
                parser.record_collect_resolved_input_end(key, start.span_start());
            }
            return Err(parser.make_err(ParseErrorKind::EndOfInput));
        }

        end = Some(parser.current());
        parser.step()?;
    }
}

pub fn collect_text_resolved<'p, 'r, 't>(
    parser: &'p mut Parser<'r, 't>,
    rule: Rule,
    closes: &[ParseCondition],
    invalids: &[ParseCondition],
    kind: Option<ParseErrorKind>,
) -> Result<(Cow<'t, str>, &'r ExtractedToken<'t>), ParseError>
where
    'r: 't,
{
    let ResolvedText { text, last, .. } = collect_text_resolved_impl(
        parser,
        rule,
        closes,
        invalids,
        kind,
        ResolvedCollect {
            allow_fused_closer: false,
            fused_name_close: FusedNameClose::Never,
            quote_terminator: false,
        },
    )?;
    Ok((text, last))
}

/// Resolved head text for a bespoke head scan that has already
/// located the head's closing token itself (the standalone-button
/// and social scans). Collects from the parser's current position
/// with the standard block-head conditions and returns the text
/// only when collection terminates at the expected closing token,
/// so a disagreement with the caller's own scan falls back to the
/// raw head instead of changing the head's extent.
pub fn collect_text_resolved_head<'p, 'r, 't>(
    parser: &'p mut Parser<'r, 't>,
    rule: Rule,
    closing_start: usize,
) -> Option<Cow<'t, str>>
where
    'r: 't,
{
    let end_conditions = [ParseCondition::current(Token::RightBlock)];
    let reject_conditions = [
        ParseCondition::current(Token::ParagraphBreak),
        ParseCondition::current(Token::LineBreak),
    ];
    let (text, last) = collect_text_resolved_fused(
        parser,
        rule,
        &end_conditions,
        &reject_conditions,
        Some(ParseErrorKind::BlockMalformedArguments),
        false,
    )
    .ok()?;
    (last.span_start() == closing_start).then_some(text)
}

pub fn collect_text_resolved_fused<'p, 'r, 't>(
    parser: &'p mut Parser<'r, 't>,
    rule: Rule,
    closes: &[ParseCondition],
    invalids: &[ParseCondition],
    kind: Option<ParseErrorKind>,
    allow_fused_name_close: bool,
) -> Result<(Cow<'t, str>, &'r ExtractedToken<'t>), ParseError>
where
    'r: 't,
{
    let fused_name_close = if allow_fused_name_close {
        FusedNameClose::Asserted
    } else {
        FusedNameClose::Never
    };
    let ResolvedText { text, last, .. } = collect_text_resolved_impl(
        parser,
        rule,
        closes,
        invalids,
        kind,
        ResolvedCollect {
            allow_fused_closer: true,
            fused_name_close,
            quote_terminator: false,
        },
    )?;
    Ok((text, last))
}

#[derive(Debug)]
pub struct ResolvedText<'r, 't> {
    pub text: Cow<'t, str>,
    pub last: &'r ExtractedToken<'t>,
    pub had_segment: bool,
}

pub fn collect_text_resolved_fused_tracked<'p, 'r, 't>(
    parser: &'p mut Parser<'r, 't>,
    rule: Rule,
    closes: &[ParseCondition],
    invalids: &[ParseCondition],
    kind: Option<ParseErrorKind>,
) -> Result<ResolvedText<'r, 't>, ParseError>
where
    'r: 't,
{
    collect_text_resolved_fused_tracked_with_mode(
        parser,
        rule,
        closes,
        invalids,
        kind,
        FusedNameClose::OnSegment,
    )
}

pub fn collect_text_resolved_fused_tracked_asserted<'p, 'r, 't>(
    parser: &'p mut Parser<'r, 't>,
    rule: Rule,
    closes: &[ParseCondition],
    invalids: &[ParseCondition],
    kind: Option<ParseErrorKind>,
) -> Result<ResolvedText<'r, 't>, ParseError>
where
    'r: 't,
{
    collect_text_resolved_fused_tracked_with_mode(
        parser,
        rule,
        closes,
        invalids,
        kind,
        FusedNameClose::Asserted,
    )
}

fn collect_text_resolved_fused_tracked_with_mode<'p, 'r, 't>(
    parser: &'p mut Parser<'r, 't>,
    rule: Rule,
    closes: &[ParseCondition],
    invalids: &[ParseCondition],
    kind: Option<ParseErrorKind>,
    fused_name_close: FusedNameClose,
) -> Result<ResolvedText<'r, 't>, ParseError>
where
    'r: 't,
{
    collect_text_resolved_impl(
        parser,
        rule,
        closes,
        invalids,
        kind,
        ResolvedCollect {
            allow_fused_closer: true,
            fused_name_close,
            quote_terminator: false,
        },
    )
}

pub fn collect_text_resolved_fused_tracked_quoted<'p, 'r, 't>(
    parser: &'p mut Parser<'r, 't>,
    rule: Rule,
    closes: &[ParseCondition],
    invalids: &[ParseCondition],
    kind: Option<ParseErrorKind>,
) -> Result<ResolvedText<'r, 't>, ParseError>
where
    'r: 't,
{
    collect_text_resolved_impl(
        parser,
        rule,
        closes,
        invalids,
        kind,
        ResolvedCollect {
            allow_fused_closer: true,
            fused_name_close: FusedNameClose::OnSegment,
            quote_terminator: true,
        },
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FusedNameClose {
    Never,
    OnSegment,
    Asserted,
}

#[derive(Clone, Copy)]
struct ResolvedCollect {
    allow_fused_closer: bool,
    fused_name_close: FusedNameClose,
    quote_terminator: bool,
}

fn collect_text_resolved_impl<'p, 'r, 't>(
    parser: &'p mut Parser<'r, 't>,
    _rule: Rule,
    closes: &[ParseCondition],
    invalids: &[ParseCondition],
    kind: Option<ParseErrorKind>,
    collect: ResolvedCollect,
) -> Result<ResolvedText<'r, 't>, ParseError>
where
    'r: 't,
{
    let source = parser.full_text().inner();
    let start = parser.current().span_start();
    let mut copied_until = start;
    let mut output = None::<String>;
    let mut segment_consumed = false;
    let mut fused_close = None::<(usize, usize)>;
    let mut in_quote = false;
    let mut seen_double_quote = false;
    let input_end_key = collect_input_end_key(
        parser,
        closes,
        invalids,
        2 + u64::from(collect.allow_fused_closer) * 4
            + (collect.fused_name_close as u64) * 8
            + u64::from(collect.quote_terminator) * 32,
    );
    if let Some(key) = &input_end_key
        && parser.collect_resolved_reaches_input_end(key, start)
    {
        parser.jump_to_input_end();
        return Err(parser.make_err(ParseErrorKind::EndOfInput));
    }

    loop {
        let quoted = collect.quote_terminator && in_quote;
        if let Some((bracket_start, segment_end)) = fused_close.take() {
            let current = parser.current();
            if current.token == Token::RightBracket
                && current.span_start() == bracket_start
            {
                let text = finish_resolved_text(
                    output,
                    source,
                    start,
                    copied_until,
                    segment_end,
                );

                parser.step()?;
                return Ok(ResolvedText {
                    text,
                    last: current,
                    had_segment: segment_consumed,
                });
            }
        }

        if matches!(
            parser.current().token,
            Token::GeneratedPageLink | Token::GeneratedTagLinks
        ) {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }

        if !quoted && parser.evaluate_any(closes) {
            let last = parser.current();
            let end = last.span_start();
            let text = finish_resolved_text(output, source, start, copied_until, end);

            if last.token != Token::InputEnd {
                parser.step()?;
            }

            return Ok(ResolvedText {
                text,
                last,
                had_segment: segment_consumed,
            });
        }

        if parser.evaluate_any(invalids) {
            return Err(parser.make_err(kind.unwrap_or(ParseErrorKind::RuleFailed)));
        }

        if !quoted
            && collect.fused_name_close != FusedNameClose::Never
            && parser.settings().layout.legacy()
            && parser.current().token == Token::RightLink
            && (collect.fused_name_close == FusedNameClose::Asserted
                || segment_consumed
                || output.is_some())
            && closes.iter().any(|close| {
                matches!(close, ParseCondition::CurrentToken(Token::RightBlock))
            })
            && !closes.iter().any(|close| {
                matches!(close, ParseCondition::CurrentToken(Token::RightLink))
            })
        {
            let last = parser.current();
            let end = last.span_start();
            let text = finish_resolved_text(output, source, start, copied_until, end);

            parser.note_fused_name_residual(last.span_end());
            parser.step()?;
            return Ok(ResolvedText {
                text,
                last,
                had_segment: segment_consumed,
            });
        }

        if parser.current().token == Token::InputEnd {
            // Record the absence proof only for a plain step-over walk: a
            // consumed comment or segment, or a quote that suppressed a
            // closer, means a later start could behave differently.
            if let Some(key) = &input_end_key
                && output.is_none()
                && !segment_consumed
                && !(collect.quote_terminator && seen_double_quote)
            {
                parser.record_collect_resolved_input_end(key, start);
            }
            return Err(parser.make_err(ParseErrorKind::EndOfInput));
        }

        if parser.current().token == Token::LeftComment {
            let range = consume_valid_comment(parser)?;
            let output = output.get_or_insert_with(String::new);
            output.push_str(&source[copied_until..range.start]);
            copied_until = range.end;
            continue;
        }

        if parser.current().token == Token::LeftBlock
            && let Some(segment) = (if collect.allow_fused_closer {
                iftags_segment_fused(parser)
            } else {
                iftags_segment(parser)
            })
        {
            // The token a fused segment ends inside, captured before
            // consumption moves past it: a caller matching on the
            // terminating token may need it below.
            let straddle = if segment.fused_closer {
                std::iter::once(parser.current())
                    .chain(parser.remaining())
                    .find(|token| {
                        token.span_start() < segment.range.end
                            && token.span_end() > segment.range.end
                    })
            } else {
                None
            };
            let segment = (if collect.allow_fused_closer {
                consume_iftags_segment_fused(parser)?
            } else {
                consume_iftags_segment(parser)?
            })
            .expect("segment presence was just checked");
            segment_consumed = true;

            {
                let output = output.get_or_insert_with(String::new);
                output.push_str(&source[copied_until..segment.range.start]);
                if segment.include_body {
                    output.push_str(&source[segment.body.clone()]);
                }
            }
            copied_until = segment.range.end;
            if segment.fused_closer {
                let head_close = closes.iter().any(|close| {
                    matches!(close, ParseCondition::CurrentToken(Token::RightBlock))
                });
                if head_close {
                    fused_close = Some((segment.range.end + 1, segment.range.end));
                } else if let Some(last) = straddle.and_then(|straddle| {
                    try_resolve_fused_straddle_close(parser, closes, straddle)
                }) {
                    return Ok(ResolvedText {
                        text: Cow::Owned(output.take().unwrap()),
                        last,
                        had_segment: segment_consumed,
                    });
                }
            }
            continue;
        }

        if parser.current().token == Token::DoubleQuote {
            seen_double_quote = true;
            in_quote = !in_quote;
        }
        parser.step()?;
    }
}

fn try_resolve_fused_straddle_close<'r, 't>(
    parser: &mut Parser<'r, 't>,
    closes: &[ParseCondition],
    straddle: &'r ExtractedToken<'t>,
) -> Option<&'r ExtractedToken<'t>>
where
    'r: 't,
{
    let fused = closes.iter().find_map(|close| match close {
        ParseCondition::CurrentToken(token) => {
            let close_text = bracket_close_text(*token)?;
            if close_text.len() == 1 {
                return Some(straddle);
            }
            let last = complete_fused_bracket_close(parser, close_text)?;
            Some(select_fused_close_token(*token, straddle, last))
        }
        ParseCondition::TokenPair(..) => None,
        ParseCondition::CurrentTokenAtSourceLineStart(_)
        | ParseCondition::AtSourceByte(_)
        | ParseCondition::QuotePreparedListMarker
        | ParseCondition::SplitClose(_)
        | ParseCondition::PaddedSplitClose(_)
        | ParseCondition::TripleRunClose { .. } => None,
    });
    if fused.is_some() {
        return fused;
    }
    let only_brackets_left = std::iter::once(parser.current())
        .chain(parser.remaining())
        .all(|token| {
            matches!(
                token.token,
                Token::RightBracket
                    | Token::RightBlock
                    | Token::RightLink
                    | Token::InputEnd
            )
        });
    (only_brackets_left
        && closes.iter().any(|close| {
            matches!(close, ParseCondition::CurrentToken(token) if *token == straddle.token)
        }))
    .then_some(straddle)
}

fn select_fused_close_token<'r, 't>(
    expected: Token,
    straddle: &'r ExtractedToken<'t>,
    last: &'r ExtractedToken<'t>,
) -> &'r ExtractedToken<'t> {
    if expected == straddle.token {
        straddle
    } else {
        last
    }
}

fn finish_resolved_text<'t>(
    output: Option<String>,
    source: &'t str,
    start: usize,
    copied_until: usize,
    end: usize,
) -> Cow<'t, str> {
    match output {
        Some(mut output) => {
            if end >= copied_until {
                output.push_str(&source[copied_until..end]);
            }
            Cow::Owned(output)
        }
        None => Cow::Borrowed(&source[start..end]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::rule::impls::RULE_TEXT;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn collect_text_entrypoints_return_slice_and_terminator() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let tokenization = crate::tokenize("alpha]]tail");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("identifier should follow input start");

        let slice = collect_text(
            &mut parser,
            RULE_TEXT,
            &[ParseCondition::current(Token::RightBlock)],
            &[],
            None,
        )
        .expect("text should collect until the right block token");

        assert_eq!(slice, "alpha");
        assert_eq!(parser.token_slice(parser.current()), "tail");

        let tokenization = crate::tokenize("]]tail");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser
            .step()
            .expect("right block should follow input start");

        let (slice, last) = collect_text_keep(
            &mut parser,
            RULE_TEXT,
            &[ParseCondition::current(Token::RightBlock)],
            &[],
            None,
        )
        .expect("empty text should still stop at the right block token");

        assert_eq!(slice, "");
        assert_eq!(last.token, Token::RightBlock);
        assert_eq!(parser.token_slice(parser.current()), "tail");

        let tokenization = crate::tokenize("alpha");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("identifier should follow input start");

        let (slice, last) = collect_text_keep(
            &mut parser,
            RULE_TEXT,
            &[ParseCondition::current(Token::InputEnd)],
            &[],
            None,
        )
        .expect("input end may terminate text collection");

        assert_eq!(slice, "alpha");
        assert_eq!(last.token, Token::InputEnd);
        assert_eq!(parser.current().token, Token::InputEnd);
    }

    #[test]
    fn collect_text_keep_reports_invalid_tokens_and_end_of_input() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let tokenization = crate::tokenize("alpha\n\n");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("identifier should follow input start");
        let error = collect_text_keep(
            &mut parser,
            RULE_TEXT,
            &[ParseCondition::current(Token::RightBlock)],
            &[ParseCondition::current(Token::ParagraphBreak)],
            None,
        )
        .expect_err("paragraph break should abort text collection");
        assert_eq!(error.kind(), ParseErrorKind::RuleFailed);

        let tokenization = crate::tokenize("alpha");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("identifier should follow input start");
        let error = collect_text_keep(
            &mut parser,
            RULE_TEXT,
            &[ParseCondition::current(Token::RightBlock)],
            &[],
            None,
        )
        .expect_err("missing close token should reach end of input");
        assert_eq!(error.kind(), ParseErrorKind::EndOfInput);

        // A token-pair close (the crossed bold/italics shape) is not a
        // plain current-token condition, so the walk to end of input is
        // never recorded in the absence-proof cache.
        let tokenization = crate::tokenize("alpha");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("identifier should follow input start");
        let error = collect_text_keep(
            &mut parser,
            RULE_TEXT,
            &[ParseCondition::token_pair(Token::Italics, Token::Bold)],
            &[ParseCondition::current(Token::ParagraphBreak)],
            None,
        )
        .expect_err("missing token-pair close should reach end of input");
        assert_eq!(error.kind(), ParseErrorKind::EndOfInput);
    }

    #[test]
    fn collect_text_resolved_fused_overshoot_leaves_trailing_brackets() {
        let mut page_info = PageInfo::dummy();
        page_info.tags = vec!["a".into()];
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("alpha[[iftags +a]]beta[[/iftags]]]]]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("identifier should follow input start");
        let (text, last) = collect_text_resolved_fused(
            &mut parser,
            RULE_TEXT,
            &[ParseCondition::current(Token::RightLink)],
            &[],
            None,
            true,
        )
        .expect("fused overshoot with only brackets left should resolve at fused token");

        assert_eq!(text, "alphabeta");
        assert_eq!(last.token, Token::RightLink);
    }
}

#[cfg(test)]
mod targeted_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::delayed::{
        GeneratedInput, GeneratedKind, InputSegment, SlotId, TextOrigin,
    };
    use crate::layout::Layout;
    use crate::parsing::condition::SplitDelimiter;
    use crate::parsing::rule::impls::RULE_TEXT;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tokenizer::tokenize_delayed_segments;

    #[test]
    fn collect_text_keep_rejects_generated_tokens() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = tokenize_delayed_segments(
            "ab",
            &[
                InputSegment::generated(GeneratedInput {
                    source_range: 0..1,
                    id: SlotId::new(1),
                    kind: GeneratedKind::PageLink,
                    occurrence: 0,
                }),
                InputSegment::text(1..2, TextOrigin::Authored),
            ],
        );
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let error = collect_text_keep(
            &mut parser,
            RULE_TEXT,
            &[ParseCondition::current(Token::InputEnd)],
            &[],
            None,
        )
        .expect_err("generated token must fail text collection");
        assert_eq!(error.kind(), ParseErrorKind::RuleFailed);
    }

    #[test]
    fn collect_text_resolved_elides_comment_and_consumes_closer() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("alpha[!--c--]tail]]rest");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("identifier should follow input start");
        let (text, last) = collect_text_resolved(
            &mut parser,
            RULE_TEXT,
            &[ParseCondition::current(Token::RightBlock)],
            &[],
            None,
        )
        .expect("comment should be elided and block close consumed");
        assert_eq!(text, "alphatail");
        assert_eq!(last.token, Token::RightBlock);
        assert_eq!(parser.token_slice(parser.current()), "rest");
    }

    #[test]
    fn collect_text_resolved_fused_skips_other_close_conditions() {
        let mut page_info = PageInfo::dummy();
        page_info.tags = vec!["a".into()];
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("alpha[[iftags +a]]beta[[/iftags]]]]]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("identifier should follow input start");
        let closes = [
            ParseCondition::TokenPair(Token::Identifier, Token::Identifier),
            ParseCondition::CurrentTokenAtSourceLineStart(Token::RightBracket),
            ParseCondition::AtSourceByte(usize::MAX),
            ParseCondition::QuotePreparedListMarker,
            ParseCondition::SplitClose(SplitDelimiter::Bold),
            ParseCondition::PaddedSplitClose(SplitDelimiter::Bold),
            ParseCondition::TripleRunClose {
                token: Token::RightBracket,
                open_end: 0,
                run_start: 0,
                close_byte: 0,
            },
            ParseCondition::current(Token::RightLink),
        ];
        let (text, last) =
            collect_text_resolved_fused(&mut parser, RULE_TEXT, &closes, &[], None, true)
                .expect("fused iftags segment should resolve at the link closer");
        assert_eq!(text, "alphabeta");
        assert_eq!(last.token, Token::RightLink);
    }

    #[test]
    fn collect_text_resolved_keeps_input_end_closer_after_comment() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("alpha[!--c--]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("identifier should follow input start");
        let (text, last) = collect_text_resolved(
            &mut parser,
            RULE_TEXT,
            &[ParseCondition::current(Token::InputEnd)],
            &[],
            None,
        )
        .expect("input end should terminate after an elided comment");
        assert_eq!(text, "alpha");
        assert_eq!(last.token, Token::InputEnd);
    }

    #[test]
    fn collect_text_resolved_fused_completes_different_bracket_close() {
        let mut page_info = PageInfo::dummy();
        page_info.tags = vec!["a".into()];
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "alpha\u{5b}\u{5b}iftags +a]]beta\u{5b}\u{5b}/iftags]]]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("identifier");
        let (text, _last) = collect_text_resolved_fused(
            &mut parser,
            RULE_TEXT,
            &[ParseCondition::current(Token::RightBlock)],
            &[],
            None,
            true,
        )
        .expect("fused close");
        assert_eq!(text, "alphabeta");
    }

    #[test]
    fn finish_resolved_text_handles_borrowed_and_owned_outputs() {
        assert_eq!(finish_resolved_text(None, "abcdef", 1, 0, 4), "bcd");
        assert_eq!(
            finish_resolved_text(Some("x".to_owned()), "abcdef", 0, 2, 5),
            "xcde"
        );
        assert_eq!(
            finish_resolved_text(Some("x".to_owned()), "abcdef", 0, 5, 2),
            "x"
        );
        let tokens = crate::tokenize("]]").tokens().to_vec();
        let right_block = &tokens[0];
        let input_end = &tokens[1];
        assert_eq!(
            select_fused_close_token(right_block.token, right_block, input_end).token,
            right_block.token
        );
        assert_eq!(
            select_fused_close_token(Token::RightLink, right_block, input_end).token,
            input_end.token
        );
    }

    #[test]
    fn try_resolve_fused_straddle_close_returns_none_without_matching_close_b55() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("plain");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("identifier");
        let straddle = &tokenization.tokens()[1];
        assert!(
            try_resolve_fused_straddle_close(
                &mut parser,
                &[ParseCondition::current(Token::RightLink)],
                straddle,
            )
            .is_none()
        );
        assert!(
            try_resolve_fused_straddle_close(
                &mut parser,
                &[ParseCondition::current(Token::RightBracket)],
                straddle,
            )
            .is_some()
        );
        let tok_rb = crate::tokenize("]]");
        let base_rb = tok_rb.tokens();
        let synthetic_rb = tok_rb.with_tokens(vec![
            ExtractedToken {
                token: Token::RightBracket,
                slice: "]",
                span: 0..1,
            },
            ExtractedToken {
                token: Token::RightBracket,
                slice: "]",
                span: 1..2,
            },
            base_rb.last().expect("input end").clone(),
        ]);
        let mut p_rb = Parser::new(&synthetic_rb, &page_info, &settings);
        p_rb.step().expect("first bracket");
        assert!(
            try_resolve_fused_straddle_close(
                &mut p_rb,
                &[ParseCondition::current(Token::RightBlock)],
                &synthetic_rb.tokens()[0],
            )
            .is_some()
        );
    }
}
