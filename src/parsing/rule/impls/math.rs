/*
 * parsing/rule/impls/math.rs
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

use super::anchor::RULE_ANCHOR;
use super::bibcite::RULE_BIBCITE;
use super::block::blocks::check_iftags;
use super::block::{RULE_BLOCK, get_block_rule_with_name_for_layout};
use super::link_triple::{RULE_LINK_TRIPLE_NEW_TAB, RULE_LINK_TRIPLE_ONLY};
use super::prelude::*;
use super::raw::RULE_RAW;
use crate::parsing::ElementCondition;
use crate::parsing::collect::consume_valid_comment;
use crate::parsing::parser::closer_scan::count_scan_token_visit;
use crate::parsing::{discard_wikidot_controls, trim_wikidot_ascii_cow};
use crate::tree::PartialElement;
use std::borrow::Cow;

pub const RULE_MATH: Rule = Rule {
    name: "math",
    position: LineRequirement::Any,
    try_consume_fn,
};

#[derive(Debug)]
struct WikidotMathSource<'t> {
    latex_source: Cow<'t, str>,
    residual_closer: &'t str,
    closed_outer_span: bool,
    closed_outer_size: bool,
    closed_outer_anchor: bool,
}

fn wikidot_line_rule_ends_before_math_closer(
    parser: &Parser<'_, '_>,
    math_start: usize,
) -> bool {
    if !(parser.in_wikidot_single_line_content()
        || parser.in_wikidot_definition_list_line()
        || parser.in_wikidot_center_line()
        || parser.in_wikidot_simple_table_cell())
    {
        return false;
    }
    let source = &parser.full_text().inner()[math_start..];
    let closer = source.find("$]]").unwrap_or(source.len());
    source[..closer].match_indices('\n').any(|(newline, _)| {
        parser.in_wikidot_heading_line() || !source[..newline].ends_with(" _")
    })
}

fn try_consume_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Trying to create inline math equation");
    let math_start = parser.current().span_start();
    if wikidot_line_rule_ends_before_math_closer(parser, math_start) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    assert_step(parser, Token::LeftMath)?;
    consume_after_math_opener(parser, math_start)
}

pub(super) fn consume_after_math_opener<'r, 't>(
    parser: &mut Parser<'r, 't>,
    math_start: usize,
) -> ParseResult<'r, 't, Elements<'t>> {
    let WikidotMathSource {
        latex_source,
        residual_closer,
        closed_outer_span,
        closed_outer_size,
        closed_outer_anchor,
    } = if parser.settings().layout.legacy() {
        collect_wikidot_math_source(parser)?
    } else {
        let close = [ParseCondition::current(Token::RightMath)];
        let invalid = [
            ParseCondition::current(Token::ParagraphBreak),
            ParseCondition::current(Token::LineBreak),
        ];
        WikidotMathSource {
            latex_source: Cow::Borrowed(
                collect_text(parser, RULE_MATH, &close, &invalid, None)?.trim(),
            ),
            residual_closer: "",
            closed_outer_span: false,
            closed_outer_size: false,
            closed_outer_anchor: false,
        }
    };
    let latex_source = if parser.settings().layout.legacy() {
        rewrite_math_iftags(latex_source, parser, math_start)
    } else {
        latex_source
    };

    let element = Element::MathInline { latex_source };
    if residual_closer.is_empty()
        && !closed_outer_span
        && !closed_outer_size
        && !closed_outer_anchor
    {
        success_elements(element)
    } else {
        let mut out = vec![element];
        if !residual_closer.is_empty() {
            out.push(text!(residual_closer));
        }
        if closed_outer_span {
            out.push(Element::Partial(PartialElement::InlineSpanClose(Box::new(cow!(
                "[[/span]]"
            )))));
        }
        if closed_outer_size {
            out.push(Element::Partial(PartialElement::InlineSizeClose(Box::new(cow!(
                "[[/size]]"
            )))));
        }
        if closed_outer_anchor {
            out.push(Element::Partial(PartialElement::InlineAnchorClose(Box::new(cow!(
                "[[/a]]"
            )))));
        }
        success_elements(out)
    }
}

fn math_iftags_pending_before(source: &str, math_start: usize) -> usize {
    let lower = source[..math_start.min(source.len())].to_ascii_lowercase();
    let opens = lower.match_indices("[[iftags").count();
    let closes = lower.match_indices("[[/iftags").count();
    opens.saturating_sub(closes)
}

fn find_balanced_iftags_close(lower: &str, body_start: usize) -> Option<usize> {
    let mut depth = 1_usize;
    let mut scan = body_start;
    let mut last_close = None;
    while scan < lower.len() {
        let next_open = lower[scan..].find("[[iftags").map(|rel| scan + rel);
        let next_close = lower[scan..].find("[[/iftags").map(|rel| scan + rel);
        match (next_open, next_close) {
            (Some(open), Some(close)) if open < close => {
                depth += 1;
                scan = open + "[[iftags".len();
            }
            (_, Some(close)) => {
                depth -= 1;
                last_close = Some(close);
                if depth == 0 {
                    return Some(close);
                }
                scan = close + "[[/iftags".len();
            }
            _ => break,
        }
    }
    last_close
}

fn rewrite_math_iftags<'t>(
    formula: Cow<'t, str>,
    parser: &Parser<'_, 't>,
    math_start: usize,
) -> Cow<'t, str> {
    if parser.wikidot_iftags_resolved() {
        return trim_wikidot_ascii_cow(formula);
    }
    let math_end = parser.current().span_start();
    let mut skip_nested_closes = 0_usize;
    let mut pending_outer = if parser.in_wikidot_iftags_span_at(math_start) {
        match parser.wikidot_iftags_body_end() {
            None => return trim_wikidot_ascii_cow(formula),
            Some(designated) if designated >= math_end => {
                return trim_wikidot_ascii_cow(formula);
            }
            Some(designated) => {
                let source = parser.full_text().inner();
                let prefix =
                    &source[math_start.min(source.len())..designated.min(source.len())];
                skip_nested_closes = prefix
                    .to_ascii_lowercase()
                    .match_indices("[[/iftags")
                    .count();
                1
            }
        }
    } else {
        math_iftags_pending_before(parser.full_text().inner(), math_start)
    };
    let mut text = formula.into_owned();
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut pos = 0;
    loop {
        let lower = text.to_ascii_lowercase();
        let open = lower[pos..].find("[[iftags").map(|rel| pos + rel);
        let next_close = lower[pos..].find("[[/iftags").map(|rel| pos + rel);
        let close_end =
            |close: usize| lower[close..].find("]]").map(|rel| close + rel + 2);
        if pending_outer > 0 {
            let Some(close) = next_close else {
                break;
            };
            let Some(end) = close_end(close) else {
                break;
            };
            if skip_nested_closes > 0 {
                skip_nested_closes -= 1;
                pos = end;
                continue;
            }
            edits.push((close, end, String::new()));
            pending_outer -= 1;
            pos = end;
            continue;
        }
        let paired = open.and_then(|open| {
            let head_end = lower[open..].find("]]").map(|rel| open + rel)?;
            let close = find_balanced_iftags_close(&lower, head_end + 2)?;
            Some((open, head_end, close))
        });
        if let Some((open, head_end, close)) = paired {
            let Some(end) = close_end(close) else {
                break;
            };
            let spec = text[open + "[[iftags".len()..head_end].to_owned();
            let conditions = ElementCondition::parse_cow_with_commas(Cow::Owned(spec));
            let body = text[head_end + 2..close].to_owned();
            let replacement = if check_iftags(parser.page_info(), &conditions) {
                body
            } else {
                String::new()
            };
            edits.push((open, end, replacement));
            pos = end;
            continue;
        }
        match next_close {
            Some(close) => match close_end(close) {
                Some(end) => pos = end,
                None => break,
            },
            None => break,
        }
    }
    for (start, end, replacement) in edits.into_iter().rev() {
        text.replace_range(start..end, &replacement);
    }
    trim_wikidot_ascii_cow(Cow::Owned(text))
}

fn collect_wikidot_math_source<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<WikidotMathSource<'t>, ParseError>
where
    'r: 't,
{
    let scan_start = parser.current_token_index();
    if !parser.discarding_hidden_body() && parser.math_close_absent(scan_start) {
        return Err(parser.make_end_of_input_err());
    }

    let source = parser.full_text().inner();
    let start = parser.current().span_start();
    let mut segment_start = start;
    let mut comment_elided = None::<String>;
    let mut suppress_formula = false;
    let mut span_open = false;
    let mut size_open = false;
    let mut a_open = false;
    let in_span = parser.in_wikidot_span_body();
    let in_size = parser.in_wikidot_size_body();
    let in_anchor = parser.in_wikidot_anchor_body();
    let mut closed_outer_span = false;
    let mut closed_outer_size = false;
    let mut closed_outer_anchor = false;
    let mut saw_jump = false;
    let mut swallowed_footnotes: Vec<Parser<'r, 't>> = Vec::new();

    loop {
        count_scan_token_visit();
        if parser.discarding_hidden_body() && parser.at_hidden_body_boundary() {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        match parser.current().token {
            Token::RightMath => {
                let end = parser.current().span_start();
                parser.step()?;
                register_swallowed_wikidot_footnotes(source, swallowed_footnotes, end);
                let open_scopes = super::inline_delimiter::OpenInlineScopes {
                    span: span_open,
                    size: size_open,
                    anchor: a_open,
                };
                if !suppress_formula
                    && open_scopes.any()
                    && super::inline_delimiter::wikidot_tail_closes_open_inline(
                        parser,
                        open_scopes,
                    )
                {
                    suppress_formula = true;
                }
                if suppress_formula {
                    return Ok(WikidotMathSource {
                        latex_source: Cow::Borrowed(""),
                        residual_closer: "",
                        closed_outer_span,
                        closed_outer_size,
                        closed_outer_anchor,
                    });
                }
                let latex_source = match comment_elided {
                    Some(mut formula) => {
                        formula.push_str(&source[segment_start..end]);
                        trim_wikidot_ascii_cow(discard_wikidot_controls(Cow::Owned(
                            formula,
                        )))
                    }
                    None => trim_wikidot_ascii_cow(Cow::Borrowed(&source[start..end])),
                };
                return Ok(WikidotMathSource {
                    latex_source,
                    residual_closer: "",
                    closed_outer_span,
                    closed_outer_size,
                    closed_outer_anchor,
                });
            }

            Token::ParagraphBreak => {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            Token::InputEnd => {
                if !saw_jump {
                    parser.record_math_close_absent(scan_start);
                }
                return Err(parser.make_err(ParseErrorKind::EndOfInput));
            }

            Token::RuntimeText | Token::GeneratedPageLink | Token::GeneratedTagLinks => {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }

            Token::DiscardedControl => {
                let control_start = parser.current().span_start();
                comment_elided
                    .get_or_insert_with(String::new)
                    .push_str(&source[segment_start..control_start]);
                parser.step()?;
                segment_start = parser.current().span_start();
            }

            Token::LeftComment => {
                saw_jump = true;
                let comment_start = parser.current().span_start();
                let mut comment = parser.clone();
                if consume_valid_comment(&mut comment).is_err() {
                    parser.step()?;
                    continue;
                }

                comment_elided
                    .get_or_insert_with(String::new)
                    .push_str(&source[segment_start..comment_start]);
                parser.update(&comment);
                segment_start = parser.current().span_start();

                let formula = comment_elided
                    .as_mut()
                    .expect("valid comments initialize the elided formula");
                if let Some((visible_close_bytes, current_close_bytes)) =
                    comment_joined_math_close(parser, formula)
                {
                    let close_start = parser.current().span_start();
                    formula.truncate(formula.len() - visible_close_bytes);
                    let residual_closer = &parser.current_slice()[current_close_bytes..];
                    parser.step()?;
                    register_swallowed_wikidot_footnotes(
                        source,
                        swallowed_footnotes,
                        close_start,
                    );
                    let latex_source = if suppress_formula {
                        Cow::Borrowed("")
                    } else {
                        let cleaned =
                            discard_wikidot_controls(Cow::Borrowed(formula.as_str()));
                        Cow::Owned(
                            crate::parsing::trim_wikidot_ascii(&cleaned).to_owned(),
                        )
                    };
                    return Ok(WikidotMathSource {
                        latex_source,
                        residual_closer,
                        closed_outer_span,
                        closed_outer_size,
                        closed_outer_anchor,
                    });
                }
            }

            Token::LineBreak => {
                if wikidot_math_line_break_starts_block(parser) {
                    return Err(parser.make_err(ParseErrorKind::RuleFailed));
                }
                suppress_formula = true;
                parser.step()?;
            }

            Token::LeftLink | Token::LeftLinkStar => {
                let rule = if parser.current().token == Token::LeftLinkStar {
                    RULE_LINK_TRIPLE_NEW_TAB
                } else {
                    RULE_LINK_TRIPLE_ONLY
                };
                let mut link = parser.clone();
                if rule.try_consume(&mut link).is_ok() {
                    suppress_formula = true;
                }
                parser.step()?;
            }

            Token::LeftBlock => {
                let construct_start = parser.current().span_start();
                if let Some(kept) = wikidot_math_try_scored_div(parser) {
                    saw_jump = true;
                    match kept {
                        Some(text) => {
                            let buf = comment_elided.get_or_insert_with(String::new);
                            buf.push_str(&source[segment_start..construct_start]);
                            buf.push_str(&text);
                            segment_start = parser.current().span_start();
                        }
                        None => suppress_formula = true,
                    }
                    continue;
                }
                if wikidot_math_multiline_container_block_opens(parser) {
                    return Err(parser.make_err(ParseErrorKind::RuleFailed));
                }
                if wikidot_math_suppresses_block(source, construct_start) {
                    suppress_formula = true;
                }
                if !parser.in_footnote()
                    && !parser.discarding_hidden_body()
                    && parser
                        .block_head_name_here()
                        .is_some_and(|name| name == "footnote")
                {
                    swallowed_footnotes.push(parser.clone());
                }
                let block_open = wikidot_math_block_open(parser);
                if block_open.image {
                    suppress_formula = true;
                    parser.mark_wikidot_math_image_occupied();
                } else if block_open.placeholder || wikidot_date_block_opens(parser) {
                    suppress_formula = true;
                } else if let Some((name, actionable)) =
                    wikidot_math_inline_block_open(parser)
                    && actionable
                {
                    let name = name.strip_suffix('_').unwrap_or(&name);
                    span_open |= name.eq_ignore_ascii_case("span");
                    size_open |= name.eq_ignore_ascii_case("size");
                    a_open |= name.eq_ignore_ascii_case("a");
                }
                parser.step()?;
            }

            Token::TableColumn
            | Token::TableColumnRight
            | Token::TableColumnCenter
            | Token::TableColumnTitle
                if parser.in_wikidot_simple_table_cell() =>
            {
                suppress_formula = true;
                parser.step()?;
            }

            Token::LeftBlockEnd => {
                let mut close = parser.clone();
                if let Ok((name, _)) = close.get_wikidot_end_block_with_residual() {
                    if parser.in_footnote() && name.eq_ignore_ascii_case("footnote") {
                        return Err(parser.make_err(ParseErrorKind::RuleFailed));
                    }
                    if !span_open && in_span && name.eq_ignore_ascii_case("span") {
                        suppress_formula = true;
                        closed_outer_span = true;
                    } else if !size_open && in_size && name.eq_ignore_ascii_case("size") {
                        suppress_formula = true;
                        closed_outer_size = true;
                    } else if !a_open && in_anchor && name.eq_ignore_ascii_case("a") {
                        suppress_formula = true;
                        closed_outer_anchor = true;
                    } else if (span_open && name.eq_ignore_ascii_case("span"))
                        || (size_open && name.eq_ignore_ascii_case("size"))
                        || (a_open && name.eq_ignore_ascii_case("a"))
                    {
                        suppress_formula = true;
                    }
                }
                parser.step()?;
            }

            Token::RightBlock
                if comment_elided.is_none()
                    && parser.current_slice() == "]]"
                    && parser.current().span_start() > start
                    && source.as_bytes()[parser.current().span_start() - 1] == b'$' =>
            {
                let end = parser.current().span_start();
                parser.step()?;
                register_swallowed_wikidot_footnotes(
                    source,
                    swallowed_footnotes,
                    end - 1,
                );
                let latex_source = if suppress_formula {
                    Cow::Borrowed("")
                } else {
                    trim_wikidot_ascii_cow(Cow::Borrowed(&source[start..end - 1]))
                };
                return Ok(WikidotMathSource {
                    latex_source,
                    residual_closer: "",
                    closed_outer_span,
                    closed_outer_size,
                    closed_outer_anchor,
                });
            }

            Token::LeftBlockAnchor => {
                let construct_start = parser.current().span_start();
                let mut anchor = parser.clone();
                if RULE_ANCHOR.try_consume(&mut anchor).is_ok() {
                    comment_elided
                        .get_or_insert_with(String::new)
                        .push_str(&source[segment_start..construct_start]);
                    parser.update(&anchor);
                    segment_start = parser.current().span_start();
                    suppress_formula = true;
                    saw_jump = true;
                } else {
                    parser.step()?;
                }
            }

            Token::LeftParentheses => {
                let construct_start = parser.current().span_start();
                let mut bibcite = parser.clone();
                if RULE_BIBCITE.try_consume(&mut bibcite).is_ok() {
                    comment_elided
                        .get_or_insert_with(String::new)
                        .push_str(&source[segment_start..construct_start]);
                    parser.update(&bibcite);
                    segment_start = parser.current().span_start();
                    suppress_formula = true;
                    saw_jump = true;
                } else {
                    parser.step()?;
                }
            }

            Token::Raw | Token::LeftRaw => {
                saw_jump = true;
                let mut raw = parser.clone();
                if RULE_RAW.try_consume(&mut raw).is_err() {
                    parser.step()?;
                    continue;
                }

                let raw_end = raw.current().span_start();
                let mut owner = parser.clone();
                while owner.current().span_start() < raw_end {
                    if owner.current().token == Token::RightMath {
                        return Err(parser.make_err(ParseErrorKind::RuleFailed));
                    }
                    if owner.current_generated().is_some()
                        || matches!(
                            owner.current().token,
                            Token::RuntimeText
                                | Token::GeneratedPageLink
                                | Token::GeneratedTagLinks
                        )
                    {
                        return Err(parser.make_err(ParseErrorKind::RuleFailed));
                    }
                    owner.step()?;
                }

                suppress_formula = true;
                parser.update(&raw);
            }

            Token::Other if parser.current_slice() == "`" => {
                let mut rawold = parser.clone();
                if super::rawold::RULE_RAWOLD.try_consume(&mut rawold).is_err() {
                    parser.step()?;
                    continue;
                }

                saw_jump = true;
                let rawold_end = rawold.current().span_start();
                let mut owner = parser.clone();
                while owner.current().span_start() < rawold_end {
                    if owner.current().token == Token::RightMath {
                        return Err(parser.make_err(ParseErrorKind::RuleFailed));
                    }
                    if owner.current_generated().is_some()
                        || matches!(
                            owner.current().token,
                            Token::RuntimeText
                                | Token::GeneratedPageLink
                                | Token::GeneratedTagLinks
                        )
                    {
                        return Err(parser.make_err(ParseErrorKind::RuleFailed));
                    }
                    owner.step()?;
                }

                suppress_formula = true;
                parser.update(&rawold);
            }

            _ => {
                parser.step()?;
            }
        }
    }
}

fn wikidot_math_line_break_starts_block<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    let quote_aware = parser.quote_body_cursor().is_some();
    let native_bq_depth = parser.native_blockquote_depth();
    let snapshot = parser.snapshot_shared_registries();
    let result = parser.evaluate_fn(|probe| {
        probe.step()?;
        if quote_aware {
            probe.prepare_quote_body_line()?;
            if !probe.start_of_line() {
                return Ok(false);
            }
        } else if let Some(bq_depth) = native_bq_depth {
            if probe.current().token != Token::Quote {
                return Ok(true);
            }
            let line_depth = probe.current_slice().len();
            if line_depth != bq_depth {
                return Ok(true);
            }
            probe.step()?;
            probe.get_optional_space()?;
            probe.mark_virtual_start_of_line();
        }

        let token = probe.current().token;
        if token == Token::Heading
            && probe.look_ahead(0).map(|t| t.token) != Some(Token::Whitespace)
        {
            return Ok(false);
        }

        let own_rules = super::line_break::own_line_rules(token);
        if !own_rules.is_empty() {
            let footnote_count = probe.footnote_count();
            for rule in own_rules {
                let mut attempt = probe.clone();
                if rule.try_consume(&mut attempt).is_ok() {
                    return Ok(true);
                }
                probe.truncate_footnotes(footnote_count);
            }
            return Ok(false);
        }

        if token == Token::LeftBlock
            && let Some(name) = probe.block_head_name_here()
            && is_wikidot_math_line_start_breaking_block(&name)
        {
            let start = probe.current().span_start();
            let footnote_count = probe.footnote_count();
            let mut attempt = probe.clone();
            if RULE_BLOCK.try_consume(&mut attempt).is_ok() {
                let end = attempt.current().span_start();
                if is_wikidot_math_single_line_breaking_block(&name)
                    || probe
                        .full_text()
                        .inner()
                        .get(start..end)
                        .is_some_and(|slice| slice.contains('\n'))
                {
                    return Ok(true);
                }
            }
            probe.truncate_footnotes(footnote_count);
        }

        Ok(false)
    });
    parser.restore_shared_registries(snapshot);
    result
}

fn is_wikidot_math_line_start_breaking_block(name: &str) -> bool {
    matches!(
        name,
        "code"
            | "div"
            | "div_"
            | "collapsible"
            | "tabview"
            | "note"
            | "table"
            | "math"
            | "toc"
            | "f<toc"
            | "f>toc"
            | "footnoteblock"
            | "bibliography"
            | "html"
            | "=image"
            | "<image"
            | ">image"
            | "f<image"
            | "f>image"
    )
}

fn is_wikidot_math_single_line_breaking_block(name: &str) -> bool {
    matches!(
        name,
        "toc"
            | "f<toc"
            | "f>toc"
            | "footnoteblock"
            | "=image"
            | "<image"
            | ">image"
            | "f<image"
            | "f>image"
    )
}

fn is_wikidot_scored_div_head(parser: &Parser<'_, '_>) -> bool {
    let mut rem = parser.remaining();
    if rem.first().is_some_and(|t| t.token == Token::Whitespace) {
        rem = &rem[1..];
    }
    let mut name = String::new();
    for token in rem {
        match token.token {
            Token::Whitespace | Token::RightBlock => break,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => return false,
            _ => name.push_str(parser.token_slice(token)),
        }
    }
    name.eq_ignore_ascii_case("div_")
}

fn wikidot_math_try_scored_div<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<Option<String>>
where
    'r: 't,
{
    if !is_wikidot_scored_div_head(parser) {
        return None;
    }
    let start_idx = parser.current_token_index();
    let start = parser.current().span_start();
    let source = parser.full_text().inner();
    let snapshot = parser.snapshot_shared_registries();
    let mut attempt = parser.clone();
    let consumed = RULE_BLOCK.try_consume(&mut attempt).is_ok();
    parser.restore_shared_registries(snapshot);
    if !consumed
        || !source
            .get(start..attempt.current().span_start())?
            .contains('\n')
    {
        return None;
    }
    let end_idx = attempt.current_token_index();
    let mut scan = parser.clone();
    let mut tokens = Vec::with_capacity(end_idx.saturating_sub(start_idx));
    while scan.current_token_index() < end_idx {
        tokens.push((scan.current().token, scan.current().span()));
        scan.step().ok()?;
    }
    let kept = extract_wikidot_math_scored_div_text(source, &tokens)?;
    parser.update(&attempt);
    parser.mark_wikidot_math_image_occupied();
    Some(kept)
}

fn extract_wikidot_math_scored_div_text(
    source: &str,
    tokens: &[(Token, std::ops::Range<usize>)],
) -> Option<Option<String>> {
    let open_end = tokens
        .iter()
        .position(|(token, _)| *token == Token::RightBlock)?
        + 1;
    let close_start = tokens
        .iter()
        .rposition(|(token, _)| *token == Token::LeftBlockEnd)?;
    let inner = tokens.get(open_end..close_start)?;
    let mut i = 0;
    let mut seen_content = false;
    let mut seen_blank_after_content = false;
    let mut pending_break = false;
    let mut suppress = false;
    let mut kept = String::new();
    while i < inner.len() {
        let (token, ref span) = inner[i];
        let slice = &source[span.clone()];
        match token {
            Token::LeftComment => {
                let close_end =
                    span.end + source[span.end..].find("--]").map_or(1, |rel| rel + 3);
                while i < inner.len() && inner[i].1.start < close_end {
                    i += 1;
                }
            }
            Token::ParagraphBreak => {
                if seen_content {
                    seen_blank_after_content = true;
                }
                i += 1;
            }
            Token::LineBreak => {
                if seen_content {
                    pending_break = true;
                }
                i += 1;
            }
            Token::LeftBlock => {
                let head = read_block_head_name(source, inner, i + 1);
                if head.eq_ignore_ascii_case("div") {
                    return None;
                }
                if !head.eq_ignore_ascii_case("div_") {
                    suppress = true;
                }
                while i < inner.len() && inner[i].0 != Token::RightBlock {
                    i += 1;
                }
                i += usize::from(i < inner.len());
            }
            Token::LeftBlockEnd => {
                let head = read_block_head_name(source, inner, i + 1);
                if !head.eq_ignore_ascii_case("div") {
                    suppress = true;
                }
                while i < inner.len() && inner[i].0 != Token::RightBlock {
                    i += 1;
                }
                i += usize::from(i < inner.len());
            }
            Token::Raw | Token::LeftRaw => {
                suppress = true;
                i += 1;
            }
            _ => {
                if !slice.trim_matches([' ', '\t']).is_empty() {
                    if seen_blank_after_content {
                        return None;
                    }
                    if pending_break {
                        suppress = true;
                    }
                    seen_content = true;
                }
                if seen_content && !suppress {
                    kept.push_str(slice);
                }
                i += 1;
            }
        }
    }
    if !seen_content || suppress {
        Some(None)
    } else {
        Some(Some(crate::parsing::trim_wikidot_ascii(&kept).to_owned()))
    }
}

fn read_block_head_name(
    source: &str,
    tokens: &[(Token, std::ops::Range<usize>)],
    start: usize,
) -> String {
    let mut name = String::new();
    for (token, span) in &tokens[start..] {
        if matches!(token, Token::Whitespace | Token::RightBlock) {
            break;
        }
        name.push_str(&source[span.clone()]);
    }
    name
}

fn wikidot_math_multiline_container_block_opens<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    let Some(name) = parser.block_head_name_here() else {
        return false;
    };
    if !matches!(
        name.as_ref(),
        "div" | "div_" | "collapsible" | "table" | "note" | "bibliography"
    ) {
        return false;
    }
    let start = parser.current().span_start();
    let snapshot = parser.snapshot_shared_registries();
    let result = parser.evaluate_fn(|probe| {
        let mut attempt = probe.clone();
        if RULE_BLOCK.try_consume(&mut attempt).is_ok() {
            let end = attempt.current().span_start();
            return Ok(probe
                .full_text()
                .inner()
                .get(start..end)
                .is_some_and(|slice| slice.contains('\n')));
        }
        Ok(false)
    });
    parser.restore_shared_registries(snapshot);
    result
}

fn wikidot_math_suppresses_block(source: &str, start: usize) -> bool {
    let bytes = source.as_bytes();
    let mut end = start + 2;
    while bytes
        .get(end)
        .is_some_and(|byte| byte.is_ascii_alphabetic())
    {
        end += 1;
    }
    let name = &source[start + 2..end];
    ["footnote", "eref", "user", "button"]
        .iter()
        .any(|accepted| name.eq_ignore_ascii_case(accepted))
}

fn register_swallowed_wikidot_footnotes<'r, 't>(
    source: &str,
    swallowed_footnotes: Vec<Parser<'r, 't>>,
    close_start: usize,
) where
    'r: 't,
{
    let mut last_end = 0;
    for mut footnote_parser in swallowed_footnotes {
        let fn_start = footnote_parser.current().span_start();
        if fn_start < last_end || fn_start >= close_start {
            continue;
        }
        let Some(slice) = source.get(fn_start..close_start) else {
            continue;
        };
        if !slice.contains("[[/footnote]]") {
            continue;
        }
        if RULE_BLOCK.try_consume(&mut footnote_parser).is_ok() {
            last_end = footnote_parser.current().span_start();
        }
    }
}

fn wikidot_math_inline_block_open<'r, 't>(
    parser: &Parser<'r, 't>,
) -> Option<(String, bool)>
where
    'r: 't,
{
    let mut opener = parser.clone();
    let crate::parsing::rule::impls::block::BlockHeadName {
        name,
        in_head,
        had_segment: segment,
    } = opener.get_block_name(false).ok()?;
    let name_owned = name.into_owned();
    let borrowed = matches!(
        name_owned.as_str(),
        "span" | "size" | "a" | "SPAN" | "SIZE" | "A"
    );
    if in_head {
        loop {
            match opener.current().token {
                Token::RightBlock => {
                    let _ = opener.step();
                    break;
                }
                Token::RightLink if opener.current_slice() == "]]]" => {
                    let _ = opener.step();
                    break;
                }
                Token::RightBracket
                | Token::RightLink
                | Token::LineBreak
                | Token::ParagraphBreak
                | Token::InputEnd => return None,
                _ => {
                    opener.step().ok()?;
                }
            }
        }
    }
    let actionable = opener.head_word_is_actionable(&name_owned, borrowed, segment);
    Some((name_owned, actionable))
}

pub(super) fn wikidot_date_block_opens(parser: &Parser<'_, '_>) -> bool {
    let source = parser.full_text().inner();
    let Some(rest) = source[parser.current().span_start()..].strip_prefix("[[date")
    else {
        return false;
    };
    let line = rest.split('\n').next().unwrap_or(rest);
    let trimmed =
        line.trim_start_matches(|character: char| character.is_ascii_whitespace());
    if trimmed.len() == line.len() {
        return false;
    }
    if trimmed.starts_with("]]") {
        return true;
    }
    if line.len() - trimmed.len() >= 2 && trimmed.contains("]]") {
        return true;
    }
    let bytes = trimmed.as_bytes();
    let mut index = usize::from(bytes.first() == Some(&b'-'));
    let digits_start = index;
    while bytes.get(index).is_some_and(u8::is_ascii_digit) {
        index += 1;
    }
    if index == digits_start {
        return false;
    }
    let after_number = &trimmed[index..];
    after_number.starts_with("]]")
        || (after_number.starts_with(|character: char| character.is_ascii_whitespace())
            && after_number.contains("]]"))
}

#[derive(Default)]
struct WikidotMathBlockOpen {
    image: bool,
    placeholder: bool,
}

fn wikidot_math_block_open<'r, 't>(parser: &Parser<'r, 't>) -> WikidotMathBlockOpen
where
    'r: 't,
{
    let Some(name) = parser.block_head_name_here() else {
        return WikidotMathBlockOpen::default();
    };
    let rule = get_block_rule_with_name_for_layout(&name, parser.settings().layout);
    let image_rule = matches!(rule, Some(rule) if rule.name() == "block-image");
    let placeholder_rule = matches!(
        rule,
        Some(rule)
            if matches!(
                rule.name(),
                "block-iframe"
                    | "block-file"
                    | "block-embed"
                    | "block-embed-audio"
                    | "block-embedvideo"
            )
    );
    if !image_rule && !placeholder_rule {
        return WikidotMathBlockOpen::default();
    }
    let mut block = parser.clone();
    let Ok(parsed) = RULE_BLOCK.try_consume(&mut block) else {
        return WikidotMathBlockOpen::default();
    };
    let mut open = WikidotMathBlockOpen::default();
    for element in parsed.item.as_ref().iter() {
        open.image |= matches!(element, Element::Image { .. });
        open.placeholder |= matches!(
            element,
            Element::Iframe { .. } | Element::FileLink { .. } | Element::Embed(_)
        );
    }
    open
}

fn comment_joined_math_close<'r, 't>(
    parser: &Parser<'r, 't>,
    visible: &str,
) -> Option<(usize, usize)>
where
    'r: 't,
{
    if parser.current_generated().is_some()
        || !matches!(
            parser.current().token,
            Token::RightBracket | Token::RightBlock | Token::RightLink
        )
    {
        return None;
    }

    let current = parser.current_slice().as_bytes();
    if visible.ends_with("$]") && current.starts_with(b"]") {
        Some((2, 1))
    } else if visible.ends_with('$') && current.starts_with(b"]]") {
        Some((1, 2))
    } else {
        None
    }
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn render(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn date_block_inside_inline_math_suppresses_formula() {
        for source in [
            "[[$x [[date 0]] y$]]",
            "[[$x [[date ]] y$]]",
            "[[$x [[date -5 format=\"%Y\"]] y$]]",
        ] {
            assert_eq!(
                render(source),
                "<p><span class=\"math-inline\">$$</span></p>",
                "{source}",
            );
        }

        for source in [
            "[[$x [[date]] y$]]",
            "[[$x [[date 2020-01-01]] y$]]",
            "[[$x [[date abc]] y$]]",
        ] {
            let html = render(source);
            assert!(!html.contains("$$"), "{source}: {html}");
        }
    }

    #[test]
    fn inline_math_passes_apostrophe_and_typography() {
        assert_eq!(
            render("[[$ a'b $]]"),
            "<p><span class=\"math-inline\">$a'b$</span></p>",
        );
        assert_eq!(
            render("[[$ a—b…c«d»e $]]"),
            "<p><span class=\"math-inline\">$a—b…c«d»e$</span></p>",
        );
        assert_eq!(
            render("[[$ a\"b&c<d>e $]]"),
            "<p><span class=\"math-inline\">$a&quot;b&amp;c&lt;d&gt;e$</span></p>",
        );
    }

    #[test]
    fn inline_math_suppresses_placeholder_blocks() {
        for source in [
            "[[$ x [[footnote]]f[[/footnote]] y $]]",
            "[[$ x [[user Rokurolize]] y $]]",
            "[[$ x [[eref 1]] y $]]",
            "[[$ x [[button edit text=\"Edit\"]] y $]]",
        ] {
            let html = render(source);
            assert!(
                html.contains("<span class=\"math-inline\">$$</span>"),
                "{source}: {html}",
            );
        }
    }

    #[test]
    fn inline_math_suppresses_anchor_bibcite_and_break() {
        for source in [
            "[[$ x [[# anch]] y $]]",
            "[[$ x ((bibcite key)) y $]]",
            "[[$ a _\n b $]]",
        ] {
            let html = render(source);
            assert!(
                html.contains("<span class=\"math-inline\">$$</span>"),
                "{source}: {html}",
            );
        }
    }

    #[test]
    fn unclosed_math_in_discarded_iftags_does_not_poison_outer_math() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[$ a\n[[iftags +none]]\n[[$ b\n[[/iftags]]\n[[$ c";
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(!errors.is_empty());
        assert!(html.contains("[[$ a"), "{html}");
        assert!(!html.contains("[[$ b"), "{html}");
        assert!(!html.contains("[[/iftags]]"), "{html}");
        assert!(html.contains("[[$ c"), "{html}");
    }

    fn render_preprocessed(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn wave46_issue_2759_math_in_footnote_and_inline_div_eref() {
        let html =
            render_preprocessed("Text[[footnote]][[math]]\nx=1\n[[/math]][[/footnote]]");
        assert_eq!(
            html,
            concat!(
                "<p>Text<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p>",
                "<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div>",
                "<div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. [[math]]<br />\nx=1<br />\n[[/math]]</div></div>",
            )
        );

        let html = render_preprocessed(
            "[[math m1]]\nx=1\n[[/math]]\n\n[[div]][[eref m1]][[/div]]",
        );
        assert_eq!(
            html,
            concat!(
                "<span class=\"equation-number\">(1)</span>\n",
                "<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x=1 \\end{equation}</div>",
                "<p>[[div]]<a class=\"eref\" href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('equation-1')\">1</a>[[/div]]</p>",
            )
        );
    }

    #[test]
    fn wave46_issue_2762_bibliography_continuation_title_and_inline_wrappers() {
        let html = render_preprocessed(
            "Cite ((bibcite a)).\n\n[[bibliography]]\n: a : line1 _\nline2\n: b : Ref B\n[[/bibliography]]",
        );
        assert!(
            html.contains(
                "<div class=\"bibitems\"><div class=\"title\">Bibliography</div><div class=\"bibitem\" id=\"bibitem-1\">1. line1 _</div>\nline2\n<div class=\"bibitem\" id=\"bibitem-2\">2. Ref B</div></div>"
            ),
            "{html}",
        );

        let html = render_preprocessed(
            "[[bibliography title=\"   \"]]\n: a : A\n[[/bibliography]]",
        );
        assert_eq!(
            html,
            "<div class=\"bibitems\"><div class=\"title\"></div><div class=\"bibitem\" id=\"bibitem-1\">1. A</div></div>",
        );

        let html = render_preprocessed(
            "Cite ((bibcite a))\n\n[[div]][[bibliography]]\n: a : Ref A\n[[/bibliography]][[/div]]",
        );
        assert!(
            html.contains(
                "\n[[div]][[bibliography]]<br />\n<dl>\n<dt>a</dt>\n<dd>Ref A</dd>\n</dl>\n<p>[[/bibliography]][[/div]]</p>"
            ),
            "{html}",
        );

        let html = render_preprocessed(
            "Cite ((bibcite a))\n\n[[span]][[bibliography]]\n: a : Ref A\n[[/bibliography]][[/span]]",
        );
        assert!(
            html.ends_with("</dl>\n<p><span>[[/bibliography]]</span></p>"),
            "{html}",
        );
    }

    #[test]
    fn wave46_issue_2763_footnoteblock_div_table_whitespace_and_title() {
        let html = render_preprocessed(
            "Ref[[footnote]]n[[/footnote]]\n\n[[div]][[footnoteblock]][[/div]]",
        );
        assert_eq!(
            html,
            concat!(
                "<p>Ref<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p>",
                "<div><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div>",
                "<div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. n</div></div></div>",
            )
        );

        let html = render_preprocessed(
            "Text[[footnote]]One[[/footnote]].\n\n|| [[footnoteblock]] ||",
        );
        assert!(html.ends_with("</div><br />\n||"), "{html}");

        let html = render_preprocessed(
            "Text[[footnote]]One[[/footnote]]. Before [[footnoteblock title=\"Notes\"]] after.",
        );
        assert!(html.ends_with("</div><br />\nafter."), "{html}");

        let html =
            render_preprocessed("A[[footnote]]1[[/footnote]]\n\n  [[footnoteblock]]");
        assert!(
            html.contains("</p><br />\n<div class=\"footnotes-footer\">"),
            "{html}",
        );

        let html = render_preprocessed(
            "A[[footnote]]1[[/footnote]]\n\n[[footnoteblock]]  \nAfter",
        );
        assert!(html.ends_with("</div><br />\n<br />\nAfter"), "{html}");

        let html = render_preprocessed(
            "A[[footnote]]1[[/footnote]]\n\n[[footnoteblock title=\"   \"]]",
        );
        assert!(html.contains("<div class=\"title\"></div>"), "{html}");
    }

    #[test]
    fn wave46_refcorr134_math_opaque_suppression_and_mathinline_footnotes() {
        for source in [
            "[[math]]\nx + [[date 0]]\n[[/math]]",
            "[[math]]\n[[code]]\nx\n[[/code]]\n[[/math]]",
            "[[math]]\n[[html]]\n<b>x</b>\n[[/html]]\n[[/math]]",
            "[[math]]\nx + [[iframe http://example.com width=\"100\"]]\n[[/math]]",
            "[[math]]\nx + @@raw@@\n[[/math]]",
            "[[math]]\nx + ``rawold``\n[[/math]]",
        ] {
            assert_eq!(
                render_preprocessed(source),
                "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\"></div>",
                "{source}",
            );
        }

        let combined = render_preprocessed(
            "[[math]]\n[[code]]\nx\n[[/code]]\n[[/math]]\n\n[[math]]\n[[html]]\n<b>x</b>\n[[/html]]\n[[/math]]\n\n[[math]]\nx + [[iframe http://example.com width=\"100\"]]\n[[/math]]",
        );
        assert_eq!(
            combined,
            concat!(
                "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\"></div>\n",
                "<span class=\"equation-number\">(2)</span>\n<div class=\"math-equation\" id=\"equation-2\"></div>\n",
                "<span class=\"equation-number\">(3)</span>\n<div class=\"math-equation\" id=\"equation-3\"></div>",
            ),
        );

        assert_eq!(
            render_preprocessed("[[$ [[footnote]]only fn[[/footnote]] $]]"),
            concat!(
                "<p><span class=\"math-inline\">$$</span></p>",
                "<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div>",
                "<div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. only fn</div></div>",
            ),
        );

        assert_eq!(
            render_preprocessed(
                "Real[[footnote]]a[[/footnote]] [[$ [[footnote]]b[[/footnote]] $]]"
            ),
            concat!(
                "<p>Real<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup> <span class=\"math-inline\">$$</span></p>",
                "<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div>",
                "<div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. a</div>",
                "<div class=\"footnote-footer\" id=\"footnote-2\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-2')\">2</a>. b</div></div>",
            ),
        );

        assert_eq!(
            render_preprocessed(
                "[[$ [[span]] [[footnote]]span only[[/footnote]] [[/span]] $]]"
            ),
            concat!(
                "<p><span class=\"math-inline\">$$</span></p>",
                "<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div>",
                "<div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. span only</div></div>",
            ),
        );

        assert_eq!(
            render_preprocessed(
                "[[$ [http://example.com text [[footnote]]url only[[/footnote]]] $]]"
            ),
            concat!(
                "<p><span class=\"math-inline\">$$</span></p>",
                "<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div>",
                "<div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. url only</div></div>",
            ),
        );

        assert_eq!(
            render_preprocessed("[[$ [[span]]x[[/span]] $]]"),
            "<p><span class=\"math-inline\">$$</span></p>",
        );
    }

    #[test]
    fn inline_math_breaks_at_own_line_and_block_boundaries() {
        // Own-line block rules after a single newline break [[$ ... $]].
        assert_eq!(
            render("[[$ a\n+ b $]]"),
            "<p>[[$ a</p><h1 id=\"toc0\"><span>b $]]</span></h1>",
        );
        assert_eq!(render("[[$ a\n----\nb $]]"), "<p>[[$ a</p><hr><p>b $]]</p>",);
        assert_eq!(
            render("[[$ a\n> b $]]"),
            "<p>[[$ a</p><blockquote><p>b $]]</p></blockquote>",
        );
        assert_eq!(
            render("[[$ a\n* b $]]"),
            "<p>[[$ a</p><ul>\n<li>b $]]</li>\n</ul>",
        );
        assert_eq!(
            render("[[$ a\n# b $]]"),
            "<p>[[$ a</p><ol>\n<li>b $]]</li>\n</ol>",
        );
        assert_eq!(
            render("[[$ a\n|| b || $]]"),
            "[[$ a<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>b</td>\n</tr>\n</table>",
        );
        assert_eq!(
            render("[[$ a\n====\nb $]]"),
            "<p>[[$ a</p><div class=\"content-separator\" style=\"display: none:\"></div><p>b $]]</p>",
        );
        assert_eq!(
            render("[[$ a\n~~~~\nb $]]"),
            "<p>[[$ a</p><div style=\"clear:both; height: 0px; font-size: 1px\"></div><p>b $]]</p>",
        );
        assert_eq!(
            render("[[$ a\n= b $]]"),
            "<p>[[$ a</p><p style=\"text-align: center;\">b $]]</p>",
        );

        // Non-matching own-line controls and indented lines stay suppressed as $$.
        for source in [
            "[[$ a\nb $]]",
            "[[$ a\n+b $]]",
            "[[$ a\n---\nb $]]",
            "[[$ a\n*b $]]",
            "[[$ a\n=b $]]",
            "[[$ a\n  + b $]]",
            "[[$ a\n  ----\nb $]]",
            "[[$ a\n  > b $]]",
            "[[$ a\n  * b $]]",
            "[[$ a\n  || b || $]]",
            "[[$ a\n  [[code]]\nb\n[[/code]] $]]",
        ] {
            assert_eq!(
                render(source),
                "<p><span class=\"math-inline\">$$</span></p>",
                "{source}",
            );
        }

        // Block-tag boundaries after a newline or multi-line container blocks on the same line.
        assert_eq!(
            render("[[$ a\n[[code]]\nb\n[[/code]] $]]"),
            "<p>[[$ a</p><div class=\"code\">\n<pre><code>b</code></pre></div>\n$]]",
        );
        assert_eq!(
            render("[[$ a\n[[div]]\nb\n[[/div]] $]]"),
            "<p>[[$ a</p><div><p>b</p></div>\n$]]",
        );
        assert_eq!(
            render("[[$ a [[div]]\nb\n[[/div]] $]]"),
            "[[$ a\n<div><p>b</p></div>\n$]]",
        );
        assert_eq!(
            render(
                "[[$ a\n[[table]]\n[[row]]\n[[cell]]b[[/cell]]\n[[/row]]\n[[/table]] $]]"
            ),
            "<p>[[$ a</p><table>\n<tr>\n<td>b</td>\n</tr>\n</table><p>$]]</p>",
        );
        assert_eq!(
            render("[[$ a\n[[note]]\nb\n[[/note]] $]]"),
            "<p>[[$ a</p><div class=\"wiki-note\"><p>b</p></div>\n$]]",
        );
        assert_eq!(
            render("[[$ a\n[[=image http://example.com/a.png]] $]]"),
            "<p>[[$ a</p><div class=\"image-container aligncenter\"><img src=\"http://example.com/a.png\" alt=\"a.png\" class=\"image\"></div><p>$]]</p>",
        );

        // Unclosed or single-line non-breaking blocks stay suppressed as $$ (or inline).
        assert_eq!(
            render("[[$ a [[div]]b[[/div]] $]]"),
            "<p><span class=\"math-inline\">$a [[div]]b[[/div]]$</span></p>",
        );
        for source in [
            "[[$ a\n[[code]]\nb $]]",
            "[[$ a\n[[div]]\nb $]]",
            "[[$ a\n[[div]]b[[/div]] $]]",
            "[[$ a\n[[collapsible show=\"S\" hide=\"H\"]]\nb $]]",
            "[[$ a\n[[=]]\nb\n[[/=]] $]]",
            "[[$ a\n[[span]]b[[/span]] $]]",
            "[[$ a\n[[size 120%]]b[[/size]] $]]",
            "[[$ a\n[[button edit]] $]]",
            "[[$ a\n[[date 0]] $]]",
            "[[$ a\n[[embed]]\n<div>b</div>\n[[/embed]] $]]",
        ] {
            assert_eq!(
                render(source),
                "<p><span class=\"math-inline\">$$</span></p>",
                "{source}",
            );
        }

        // Blockquote nesting & exit semantics.
        assert_eq!(
            render("> [[$ a\n> b $]]"),
            "<blockquote><p><span class=\"math-inline\">$$</span></p></blockquote>",
        );
        assert_eq!(
            render("> [[$ a\n>> b $]]"),
            "<blockquote><p>[[$ a</p><blockquote><p>b $]]</p></blockquote></blockquote>",
        );
        assert_eq!(
            render("> [[$ a\nb $]]"),
            "<blockquote><p>[[$ a</p></blockquote><p>b $]]</p>",
        );
        assert_eq!(
            render(">> [[$ a\n> b $]]"),
            "<blockquote><blockquote><p>[[$ a</p></blockquote><p>b $]]</p></blockquote>",
        );
        assert_eq!(
            render("> [[$ a\n> + b $]]"),
            "<blockquote><p>[[$ a</p><h1 id=\"toc0\"><span>b $]]</span></h1></blockquote>",
        );

        // Multi-byte UTF-8 (CJK & emoji) across block boundaries.
        assert_eq!(
            render("[[$ 日本語\n+ 見出し $]]"),
            "<p>[[$ 日本語</p><h1 id=\"toc0\"><span>見出し $]]</span></h1>",
        );
        assert_eq!(
            render("[[$ 🦀\n----\n🎉 $]]"),
            "<p>[[$ 🦀</p><hr><p>🎉 $]]</p>",
        );
    }

    #[test]
    fn refcorr369_mathinline_scored_div_variants() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };
        assert_eq!(
            render("[[$ [[div_]]\nq\n[[/div]] $]]"),
            "<span class=\"math-inline\">$q$</span>",
        );
        assert_eq!(
            render("[[$ [[div_]]\n[[=]]\nq\n[[/=]]\n[[/div]] $]]"),
            "<span class=\"math-inline\">$$</span>",
        );
        assert_eq!(
            render("[[$ [[div_]]\na\nb\n[[/div]] $]]"),
            "<span class=\"math-inline\">$$</span>",
        );
        assert_eq!(
            render("[[$ [[div_]]\n* a\n[[/div]] $]]"),
            "<span class=\"math-inline\">$* a$</span>",
        );
        assert_eq!(
            render("[[$ [[div_]]\n@@x@@\n[[/div]] $]]"),
            "<span class=\"math-inline\">$$</span>",
        );
        assert_eq!(
            render("[[$ a [[div_]]\nq\n[[/div]] $]]"),
            "<span class=\"math-inline\">$a q$</span>",
        );
        assert_eq!(
            render("[[$ [[div_]]\n[[div_]]\nq\n[[/div]]\n[[/div]] $]]"),
            "<span class=\"math-inline\">$q$</span>",
        );
        assert_eq!(
            render("[[$ [[div_]]\n\n[[/div]] $]]"),
            "<span class=\"math-inline\">$$</span>",
        );
        assert_eq!(
            render("[[$ [[div_]]\n[!--c--]\nq\n[[/div]] $]]"),
            "<span class=\"math-inline\">$q$</span>",
        );
        assert_eq!(
            render("[[$ [[div_]]\na\n\nb\n[[/div]] $]]"),
            "[[$\n<div>ab</div>\n$]]",
        );
        assert_eq!(
            render("[[$ [[div_]]\n[[div]]\nf\n[[/div]]\n[[/div]] $]]"),
            "[[$\n<div><div><p>f</p></div></div>\n$]]",
        );
        assert_eq!(
            render("[[$ [[div]]\nq\n[[/div_]] $]]"),
            "<p><span class=\"math-inline\">$$</span></p>",
        );
        assert_eq!(
            render("[[$ [[div_]]q[[/div]] $]]"),
            "<p><span class=\"math-inline\">$[[div_]]q[[/div]]$</span></p>",
        );
        assert_eq!(
            render("[[$ [[ div_]]\nq\n[[/div]] $]]"),
            "<p><span class=\"math-inline\">$$</span></p>",
        );
        assert_eq!(
            render("[[$ [[div\n_]] $]]"),
            "<p><span class=\"math-inline\">$$</span></p>",
        );
        assert_eq!(
            render("[[$ [[div_]]\nq $]]"),
            "<p><span class=\"math-inline\">$$</span></p>",
        );
        assert_eq!(
            render("[[$ [[div_]]\n[!--x\n[[/div]] $]]"),
            "<span class=\"math-inline\">$[!--x$</span>",
        );
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_math_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::{ExtractedToken, Parser};
    use crate::render::Render;
    use crate::render::html::HtmlRender;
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
    fn rewrite_math_iftags_covers_iftags_span_and_unpaired_closers() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let source = "formula$";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.set_in_wikidot_iftags_span(true);
        parser.set_wikidot_iftags_body_end(None);
        let formula = Cow::Borrowed(" formula ");
        assert_eq!(rewrite_math_iftags(formula, &parser, 0).as_ref(), "formula");

        let source = "[[/iftags]]x$";
        let tokenization =
            crate::tokenize(source).with_tokens(vec![tok(Token::RightMath, "$", 12..13)]);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.set_in_wikidot_iftags_span(true);
        parser.set_wikidot_iftags_body_end(Some(11));
        let formula = Cow::Borrowed("[[/iftags]]");
        assert_eq!(
            rewrite_math_iftags(formula, &parser, 0).as_ref(),
            "[[/iftags]]"
        );

        let formula_text = "[[iftags +x]][[/iftags";
        let source = format!("{formula_text}$");
        let math_end = formula_text.len();
        let tokenization = crate::tokenize(&source).with_tokens(vec![tok(
            Token::RightMath,
            "$",
            math_end..math_end + 1,
        )]);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert_eq!(
            rewrite_math_iftags(Cow::Borrowed(formula_text), &parser, 0).as_ref(),
            formula_text
        );

        let formula_text = "[[iftags +none]]hidden[[/iftags]]";
        let source = format!("{formula_text}$");
        let math_end = formula_text.len();
        let tokenization = crate::tokenize(&source).with_tokens(vec![tok(
            Token::RightMath,
            "$",
            math_end..math_end + 1,
        )]);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert_eq!(
            rewrite_math_iftags(Cow::Borrowed(formula_text), &parser, 0).as_ref(),
            ""
        );
    }

    #[test]
    fn comment_joined_math_close_with_suppressed_formula() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[$ a\nb $[!--c--]]]");
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(html.contains("math-inline\">$$"), "{html}");
    }

    #[test]
    fn math_line_break_starts_block_quote_body_mid_line() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("\n>>").with_tokens(vec![
            tok(Token::LineBreak, "\n", 0..1),
            tok(Token::Quote, ">", 1..2),
            tok(Token::Quote, ">", 2..3),
        ]);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.install_quote_body_cursor_with_literal_residuals(1);
        assert!(!wikidot_math_line_break_starts_block(&parser));
    }

    #[test]
    fn swallowed_footnote_registration_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let source = "[[footnote]]x[[/footnote]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("left block");
        register_swallowed_wikidot_footnotes(source, vec![parser.clone()], 0);
        register_swallowed_wikidot_footnotes(source, vec![parser.clone()], source.len());

        let source = "é";
        let tokenization =
            crate::tokenize(source).with_tokens(vec![tok(Token::Other, "", 1..2)]);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        register_swallowed_wikidot_footnotes(source, vec![parser], 2);

        let source = "abc";
        let tokenization =
            crate::tokenize(source).with_tokens(vec![tok(Token::Other, "a", 0..1)]);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        register_swallowed_wikidot_footnotes(source, vec![parser], 2);
    }

    #[test]
    fn date_block_open_after_multiple_leading_spaces() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[date  x]]";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(wikidot_date_block_opens(&parser));
    }
    #[test]
    fn rewrite_math_iftags_pending_outer_removes_close() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "a x$";
        let tokenization =
            crate::tokenize(source).with_tokens(vec![tok(Token::RightMath, "$", 3..4)]);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.set_in_wikidot_iftags_span(true);
        parser.set_wikidot_iftags_body_end(Some(1));
        let formula = Cow::Borrowed("[[/iftags]]");
        assert_eq!(rewrite_math_iftags(formula, &parser, 0).as_ref(), "");
    }

    #[test]
    fn math_rawold_owner_rejects_runtime_token() {
        use crate::delayed::{
            DelayedInput, InputSegment, TextOrigin, parse_delayed_list,
        };
        let source = "[[$ ``x`` $]]";
        let start = source.find('x').expect("x");
        let end = start + 1;
        let input = DelayedInput::new(
            source,
            vec![
                InputSegment::text(0..start, TextOrigin::Authored),
                InputSegment::text(start..end, TextOrigin::RuntimeLiteral),
                InputSegment::text(end..source.len(), TextOrigin::Authored),
            ],
        )
        .expect("valid delayed input");
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::List, Layout::Wikidot);
        let _ = parse_delayed_list(&input, &page_info, &settings);
    }

    #[test]
    fn swallowed_footnote_registration_parses_block() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[footnote]]x[[/footnote]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlock {
            parser.step().expect("left block");
        }
        let result = crate::parsing::rule::impls::block::RULE_BLOCK
            .try_consume(&mut parser.clone());
        assert!(result.is_ok(), "{result:?}");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlock {
            parser.step().expect("left block");
        }
        register_swallowed_wikidot_footnotes(source, vec![parser], source.len());
    }

    #[test]
    fn math_batch5_rawold_owner_runtime_and_failing_footnote() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "``x``$";
        let custom = crate::tokenize(source).with_tokens(vec![
            tok(Token::Other, "`", 0..1),
            tok(Token::Other, "`", 1..2),
            tok(Token::RuntimeText, "x", 2..3),
            tok(Token::Other, "`", 3..4),
            tok(Token::Other, "`", 4..5),
            tok(Token::RightMath, "$", 5..6),
            tok(Token::InputEnd, "", 6..6),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert!(collect_wikidot_math_source(&mut parser).is_err());

        let source = "x\u{5b}\u{5b}/footnote]]";
        let custom = crate::tokenize(source).with_tokens(vec![
            tok(Token::Other, "x", 0..1),
            tok(Token::InputEnd, "", source.len()..source.len()),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        register_swallowed_wikidot_footnotes(source, vec![parser], source.len());
    }
}
