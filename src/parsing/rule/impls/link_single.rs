/*
 * parsing/rule/impls/link_single.rs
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

use super::RULE_COMMENT;
use super::math::wikidot_date_block_opens;
use super::prelude::*;
use super::rawold::{backtick_starts_rawold, contains_wikidot_code_token};
use crate::delayed::{DelayedElement, GeneratedKind};
use crate::parsing::collect::{
    collect_comment_elided_keep, collect_comment_elided_keep_from,
    collect_text_resolved_fused, consume_iftags_segment_fused, consume_valid_comment,
    iftags_segment_fused, is_table_column_token,
};
use crate::parsing::consume::{
    try_consume_wikidot_divprefilter_join, wikidot_divprefilter_bare_join,
};
use crate::parsing::unmatched_close_scan::{LinkLabelScanMemo, LinkTargetScanMemo};
use crate::parsing::{
    ParseSuccess, discard_wikidot_controls, is_discarded_control, trim_cow,
    trim_wikidot_ascii_cow, trim_wikidot_ascii_end_cow,
};
use crate::tree::{AnchorTarget, LinkLabel, LinkLocation, LinkType};
use crate::url::is_url;
use std::borrow::Cow;

const MAX_WIKIDOT_SINGLE_LINK_TARGET_BYTES: usize = 64 * 1024;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum WikidotLinkDisposition {
    Link,
    LabelOnly,
    Literal,
}

#[derive(Debug)]
struct WikidotLabel<'t> {
    text: Cow<'t, str>,
    residual_closer: &'t str,
}

#[derive(Debug, Copy, Clone, Default)]
enum WikidotBibciteOwnerScan {
    #[default]
    Search,
    Name,
    Separator,
    Label {
        nonempty: bool,
    },
}

#[derive(Debug, Copy, Clone, Default)]
enum WikidotNamedAnchorOwnerScan {
    #[default]
    Search,
    Separator,
    Name {
        nonempty: bool,
        valid: bool,
    },
}

pub const RULE_LINK_SINGLE: Rule = Rule {
    name: "link-single",
    position: LineRequirement::Any,
    try_consume_fn: link,
};

pub const RULE_LINK_SINGLE_NEW_TAB: Rule = Rule {
    name: "link-single-new-tab",
    position: LineRequirement::Any,
    try_consume_fn: link_new_tab,
};

fn link<'r, 't>(parser: &mut Parser<'r, 't>) -> ParseResult<'r, 't, Elements<'t>> {
    assert_step(parser, Token::LeftBracket)?;
    try_consume_link(parser, RULE_LINK_SINGLE, None)
}

fn try_consume_wikidot_star_link_after_opener<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    if parser.current().slice == "#" {
        return super::link_anchor::try_consume_wikidot_star_anchor(parser);
    }
    let mut attempt = parser.clone();
    match try_consume_wikidot_link(&mut attempt, Some(AnchorTarget::NewTab)) {
        Ok(success) => {
            parser.update(&attempt);
            Ok(success)
        }
        Err(error) => match super::url::wikidot_star_link_fallback(parser) {
            Some(result) => result,
            None => Err(error),
        },
    }
}

fn link_new_tab<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    assert_step(parser, Token::LeftBracketStar)?;
    if parser.settings().layout.legacy() {
        return try_consume_wikidot_star_link_after_opener(parser);
    }
    try_consume_link(parser, RULE_LINK_SINGLE_NEW_TAB, Some(AnchorTarget::NewTab))
}

#[inline(never)]
pub fn try_consume_wikidot_block_star_link<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<Option<Elements<'t>>, ParseError>
where
    'r: 't,
{
    if !parser.settings().layout.legacy()
        || parser.current().token != Token::LeftBlockStar
    {
        return Ok(None);
    }

    let mut attempt = parser.clone();
    attempt.step()?;
    let Ok(success) = try_consume_wikidot_star_link_after_opener(&mut attempt) else {
        return Ok(None);
    };
    parser.update(&attempt);
    let mut elements = Vec::new();
    elements.push(text!("["));
    match success.item {
        Elements::None => {}
        Elements::Single(element) => elements.push(element),
        Elements::Multiple(list) => elements.extend(list),
    }
    Ok(Some(Elements::Multiple(elements)))
}

pub(super) fn wikidot_single_link_matches<'r, 't>(parser: &mut Parser<'r, 't>) -> bool
where
    'r: 't,
{
    let state = parser.get_mutable_state();
    let mut probe = parser.clone();
    let matched = match probe.current().token {
        Token::LeftBracket => RULE_LINK_SINGLE.try_consume(&mut probe).is_ok(),
        Token::LeftBracketAnchor => super::link_anchor::RULE_LINK_ANCHOR
            .try_consume(&mut probe)
            .is_ok(),
        Token::LeftBracketStar => {
            probe.step().is_ok()
                && if probe.current().slice == "#" {
                    super::link_anchor::try_consume_wikidot_star_anchor(&mut probe)
                        .is_ok()
                } else {
                    try_consume_wikidot_link(&mut probe, Some(AnchorTarget::NewTab))
                        .is_ok()
                }
        }
        _ => false,
    };
    drop(probe);
    parser.reset_mutable_state(state);
    matched
}

fn try_consume_link<'r, 't>(
    parser: &mut Parser<'r, 't>,
    rule: Rule,
    target: Option<AnchorTarget>,
) -> ParseResult<'r, 't, Elements<'t>> {
    if parser.settings().layout.legacy() {
        return try_consume_wikidot_link(parser, target);
    }

    if single_link_raw_forbids_link(parser)? {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let source = parser.full_text().inner();
    let start = parser.current().span.start.saturating_sub(1);
    let rest = &source[parser.current().span.start..];
    let target_raw: String = rest
        .chars()
        .take_while(|&ch| {
            ch != ' ' && ch != '\t' && ch != '\n' && ch != '\r' && ch != ']'
        })
        .collect();
    if wikidot_target_has_discarded_control_inside_scheme_prefix(&target_raw)
        && let Some(end_rel) = rest.find(']')
    {
        let end = parser.current().span.start + end_rel + 1;
        let mut attempt = parser.clone();
        while attempt.current().span.start < end {
            if attempt.current().token == Token::InputEnd {
                return Err(parser.make_err(ParseErrorKind::EndOfInput));
            }
            attempt.step()?;
        }
        parser.update(&attempt);
        let literal = discard_wikidot_controls(Cow::Borrowed(&source[start..end]));
        return success_elements(Element::Text(literal));
    }

    let url_close = [ParseCondition::current(Token::Whitespace)];
    let url_invalid = [
        ParseCondition::current(Token::RightBracket),
        ParseCondition::current(Token::ParagraphBreak),
        ParseCondition::current(Token::LineBreak),
    ];
    let (url, _) =
        collect_text_resolved_fused(parser, rule, &url_close, &url_invalid, None, false)?;

    if !url_valid(&url)
        && let Some(expanded) = parser.settings().interwiki.build(&url)
    {
        let label_close = [ParseCondition::current(Token::RightBracket)];
        let label_invalid = [
            ParseCondition::current(Token::ParagraphBreak),
            ParseCondition::current(Token::LineBreak),
        ];
        let (label, _) = collect_text_resolved_fused(
            parser,
            rule,
            &label_close,
            &label_invalid,
            None,
            false,
        )?;
        return success_elements(Element::Link {
            ltype: LinkType::Interwiki,
            link: LinkLocation::Url(Cow::Owned(expanded)),
            label: LinkLabel::Text(trim_cow(label)),
            target,
        });
    }

    if !url_valid(&url) {
        return Err(parser.make_err(ParseErrorKind::InvalidUrl));
    }

    if target.is_none()
        && let Some(generated) = parser.current_generated().cloned()
        && generated.kind == GeneratedKind::TagLinks
    {
        parser.step()?;
        if parser.current().token != Token::RightBracket {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        parser.step()?;
        return success_elements(Element::Delayed(DelayedElement::tag_external_label(
            generated.id,
            url,
        )));
    }

    let label_close = [ParseCondition::current(Token::RightBracket)];
    let label_invalid = [
        ParseCondition::current(Token::ParagraphBreak),
        ParseCondition::current(Token::LineBreak),
    ];
    let (label, _) = collect_text_resolved_fused(
        parser,
        rule,
        &label_close,
        &label_invalid,
        None,
        false,
    )?;

    let element = Element::Link {
        ltype: LinkType::Direct,
        link: LinkLocation::Url(url),
        label: LinkLabel::Text(trim_cow(label)),
        target,
    };

    success_elements(element)
}

fn try_consume_wikidot_link<'r, 't>(
    parser: &mut Parser<'r, 't>,
    target: Option<AnchorTarget>,
) -> ParseResult<'r, 't, Elements<'t>>
where
    'r: 't,
{
    if target.is_none()
        && let Some(elements) = wikidot_described_email_claim(parser)
    {
        return success_elements(elements);
    }

    if single_link_raw_forbids_link(parser)? {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if target.is_none()
        && let Some(elements) = wikidot_described_email(parser)
    {
        return success_elements(elements);
    }

    if let Some(elements) = wikidot_unlabeled_interwiki(parser, target) {
        return success_elements(elements);
    }

    let source = parser.full_text().inner();
    let start = parser.current().span.start.saturating_sub(1);
    let rest = &source[parser.current().span.start..];
    let target_raw: String = rest
        .chars()
        .take_while(|&ch| {
            ch != ' ' && ch != '\t' && ch != '\n' && ch != '\r' && ch != ']'
        })
        .collect();
    if wikidot_target_has_discarded_control_inside_scheme_prefix(&target_raw)
        && let Some(end_rel) = rest.find(']')
    {
        let end = parser.current().span.start + end_rel + 1;
        let mut attempt = parser.clone();
        while attempt.current().span.start < end {
            if attempt.current().token == Token::InputEnd {
                return Err(parser.make_err(ParseErrorKind::EndOfInput));
            }
            attempt.step()?;
        }
        parser.update(&attempt);
        let literal = discard_wikidot_controls(Cow::Borrowed(&source[start..end]));
        return success_elements(Element::Text(literal));
    }

    let target_start_parser = parser.clone();
    let WikidotTarget {
        url,
        authored_prefix_has_link_authority,
        target_end,
    } = collect_wikidot_target(parser)?;
    if wikidot_link_disposition(&url) == WikidotLinkDisposition::Link
        && (url.contains("[[") || url.contains("(("))
        && wikidot_target_has_complete_owner(&target_start_parser)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let preserve_leading_space = url.ends_with('|');
    wikidot_link_from_target(
        parser,
        target,
        url,
        target_end,
        WikidotLinkTargetOptions {
            link_start: start,
            authored_prefix_has_link_authority,
            link_memo: false,
            preserve_leading_space,
        },
    )
}

fn wikidot_described_email<'r, 't>(parser: &mut Parser<'r, 't>) -> Option<Elements<'t>>
where
    'r: 't,
{
    if parser.current().token != Token::Email {
        return None;
    }
    let email = cow!(parser.current().slice);

    let mut attempt = parser.clone();
    attempt.step().ok()?;
    if attempt.current().token != Token::Whitespace {
        return None;
    }
    let ws_len = attempt.current().slice.len();
    attempt.step().ok()?;

    let WikidotDescribedEmailLabel {
        text: label,
        residual_closer,
        placeholders,
    } = collect_wikidot_described_email_label(&mut attempt).ok()?;
    if label.is_empty() && ws_len < 2 {
        return None;
    }

    let newline_placeholders = if placeholders.is_empty() {
        Vec::new()
    } else {
        wikidot_email_placeholder_indices(parser, &placeholders)
    };

    parser.update(&attempt);
    let element = Element::EmailDescribed {
        email,
        label,
        claimed_placeholder: None,
        newline_placeholders,
    };
    if residual_closer.is_empty() {
        Some(Elements::Single(element))
    } else {
        Some(Elements::Multiple(vec![element, text!(residual_closer)]))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WikidotEmailPlaceholder {
    Newline(usize),
    MathInline(usize),
}

struct WikidotDescribedEmailLabel<'t> {
    text: Cow<'t, str>,
    residual_closer: &'t str,
    placeholders: Vec<WikidotEmailPlaceholder>,
}

fn collect_wikidot_described_email_label<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<WikidotDescribedEmailLabel<'t>, ParseError>
where
    'r: 't,
{
    if wikidot_label_has_complete_owner_with_math(parser, false) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let source = parser.full_text().inner();
    let start = parser.current().span.start;
    let mut copied_until = start;
    let mut output = None::<String>;
    let mut placeholders = Vec::new();

    loop {
        match parser.current().token {
            token
                if parser.in_wikidot_simple_table_cell()
                    && is_table_column_token(token) =>
            {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            Token::RightBracket | Token::RightBlock | Token::RightLink => {
                let end = parser.current().span.start;
                if let Some(buf) = output.as_mut() {
                    buf.push_str(&source[copied_until..end]);
                }
                let residual_closer = &parser.current().slice[1..];
                parser.step()?;
                return Ok(WikidotDescribedEmailLabel {
                    text: match output {
                        Some(buf) => Cow::Owned(buf),
                        None => Cow::Borrowed(&source[start..end]),
                    },
                    residual_closer,
                    placeholders,
                });
            }
            Token::LeftMath => {
                // In PHP's Text_Wiki rule order, Mathinline runs before Email,
                // replacing complete same-line `[[$...$]]` spans with delimited
                // token placeholders before Email captures its label.
                let math_start = parser.current().span.start;
                let mut probe = parser.clone();
                probe.step()?;
                let mut closed = false;
                loop {
                    match probe.current().token {
                        Token::RightMath => {
                            probe.step()?;
                            closed = true;
                            break;
                        }
                        token
                            if parser.in_wikidot_simple_table_cell()
                                && is_table_column_token(token) =>
                        {
                            break;
                        }
                        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                            break;
                        }
                        _ => {
                            probe.step()?;
                        }
                    }
                }
                if closed {
                    let buf = output.get_or_insert_with(|| {
                        String::with_capacity(math_start - start + 1)
                    });
                    buf.push_str(&source[copied_until..math_start]);
                    buf.push('\n');
                    placeholders.push(WikidotEmailPlaceholder::MathInline(math_start));
                    parser.update(&probe);
                    copied_until = parser.current().span.start;
                } else {
                    parser.step()?;
                }
            }
            Token::RightMath => {
                // Stray `$]]` without a preceding `[[$` was not tokenized by
                // Mathinline, so Email closes lazily at the first `]`, keeping
                // `$` in the label and leaving the trailing `]` outside.
                let end = parser.current().span.start + 1;
                if let Some(buf) = output.as_mut() {
                    buf.push_str(&source[copied_until..end]);
                }
                let residual_closer = &parser.current().slice[2..];
                parser.step()?;
                return Ok(WikidotDescribedEmailLabel {
                    text: match output {
                        Some(buf) => Cow::Owned(buf),
                        None => Cow::Borrowed(&source[start..end]),
                    },
                    residual_closer,
                    placeholders,
                });
            }
            Token::LeftComment => {
                let comment_start = parser.current().span.start;
                let buf = output
                    .get_or_insert_with(|| String::with_capacity(comment_start - start));
                buf.push_str(&source[copied_until..comment_start]);

                let mut comment = parser.clone();
                consume_valid_comment(&mut comment)?;
                parser.update(&comment);
                copied_until = parser.current().span.start;
            }
            Token::LeftBlock => match consume_iftags_segment_fused(parser)? {
                Some(segment) => {
                    {
                        let buf = output.get_or_insert_with(|| {
                            String::with_capacity(segment.range.start - start)
                        });
                        buf.push_str(&source[copied_until..segment.range.start]);
                        if segment.include_body {
                            buf.push_str(&source[segment.body.clone()]);
                        }
                    }
                    copied_until = segment.range.end;

                    if segment.fused_closer {
                        return Ok(WikidotDescribedEmailLabel {
                            text: Cow::Owned(output.take().unwrap()),
                            residual_closer: "",
                            placeholders,
                        });
                    }
                }
                None => {
                    parser.step()?;
                }
            },
            Token::LineBreak => {
                if parser.in_wikidot_simple_table_cell() {
                    return Err(parser.make_err(ParseErrorKind::RuleFailed));
                }
                let nl_start = parser.current().span.start;
                let buf = output
                    .get_or_insert_with(|| String::with_capacity(nl_start - start + 1));
                buf.push_str(&source[copied_until..nl_start]);
                buf.push('\n');
                placeholders.push(WikidotEmailPlaceholder::Newline(nl_start));
                parser.step()?;
                copied_until = parser.current().span.start;
            }
            Token::ParagraphBreak => {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            Token::LeftBlockEnd if parser.at_body_end_boundary() => {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            Token::InputEnd => return Err(parser.make_err(ParseErrorKind::EndOfInput)),
            Token::GeneratedPageLink | Token::GeneratedTagLinks | Token::RuntimeText => {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            _ => {
                parser.step()?;
            }
        }
    }
}

fn wikidot_email_placeholder_indices(
    parser: &Parser<'_, '_>,
    placeholders: &[WikidotEmailPlaceholder],
) -> Vec<usize> {
    #[derive(Clone, Copy)]
    enum PlaceholderRank {
        Newline(usize),
        MathInline(usize),
    }

    let source = parser.full_text().inner();
    let tokenization = crate::tokenize(source);
    let tokens = tokenization.tokens();

    let mut raw_total = 0usize;
    let mut table_total = 0usize;
    let mut in_simple_table = false;
    let mut on_simple_table_line = false;
    let mut line_start = true;
    let mut raw_state = 0u8;
    let mut skip_until = 0usize;
    let mut had_content_on_line = false;
    let mut had_content_in_para = false;
    let mut paragraph_blocks = 0usize;
    let mut newline_count = 0usize;
    let mut math_count = 0usize;
    let mut ranks = Vec::with_capacity(placeholders.len());
    let mut target_idx = 0usize;

    let mut i = 0usize;
    while i < tokens.len() {
        let token = &tokens[i];
        if token.span.start < skip_until {
            i += 1;
            continue;
        }
        if raw_state == 0 && line_start {
            line_start = false;
            if is_table_column_token(token.token) {
                // Check if this line is a simple table row ending with a table column token.
                let mut delim_count = 0usize;
                let mut last_non_ws_is_delim = false;
                let mut j = i;
                while j < tokens.len() {
                    match tokens[j].token {
                        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                            break;
                        }
                        Token::Whitespace => {}
                        tok if is_table_column_token(tok) => {
                            delim_count += 1;
                            last_non_ws_is_delim = true;
                        }
                        _ => {
                            last_non_ws_is_delim = false;
                        }
                    }
                    j += 1;
                }
                if delim_count >= 2 && last_non_ws_is_delim {
                    if !in_simple_table {
                        if had_content_in_para {
                            paragraph_blocks += 1;
                            had_content_in_para = false;
                        }
                        in_simple_table = true;
                        table_total += 2; // table_start + table_end
                    }
                    on_simple_table_line = true;
                    // row_start + row_end + 2 tokens per cell
                    table_total += 2 + 2 * (delim_count - 1);
                } else {
                    in_simple_table = false;
                    on_simple_table_line = false;
                }
            } else if !matches!(
                token.token,
                Token::InputStart
                    | Token::InputEnd
                    | Token::LineBreak
                    | Token::ParagraphBreak
            ) {
                in_simple_table = false;
                on_simple_table_line = false;
            }
        }

        match raw_state {
            1 => match token.token {
                Token::Raw => {
                    raw_state = 0;
                    raw_total += 1;
                    had_content_on_line = true;
                    if !on_simple_table_line {
                        had_content_in_para = true;
                    }
                }
                Token::LineBreak => {
                    raw_state = 0;
                    if !on_simple_table_line && had_content_on_line {
                        newline_count += 1;
                        while target_idx < placeholders.len()
                            && placeholders[target_idx]
                                == WikidotEmailPlaceholder::Newline(token.span.start)
                        {
                            ranks.push(PlaceholderRank::Newline(newline_count));
                            target_idx += 1;
                        }
                    }
                    had_content_on_line = false;
                    on_simple_table_line = false;
                    line_start = true;
                }
                Token::ParagraphBreak => {
                    raw_state = 0;
                    if had_content_in_para {
                        paragraph_blocks += 1;
                        had_content_in_para = false;
                    }
                    had_content_on_line = false;
                    in_simple_table = false;
                    on_simple_table_line = false;
                    line_start = true;
                }
                _ => {}
            },
            2 => {
                if token.token == Token::RightRaw {
                    raw_state = 0;
                    raw_total += 1;
                    had_content_on_line = true;
                    if !on_simple_table_line {
                        had_content_in_para = true;
                    }
                }
            }
            _ => match token.token {
                Token::LeftComment => {
                    if let Some(rel) = source[token.span.end..].find("--]") {
                        skip_until = token.span.end + rel + "--]".len();
                    } else {
                        had_content_on_line = true;
                        if !on_simple_table_line {
                            had_content_in_para = true;
                        }
                    }
                }
                Token::Raw => {
                    raw_state = 1;
                    had_content_on_line = true;
                    if !on_simple_table_line {
                        had_content_in_para = true;
                    }
                }
                Token::LeftRaw => {
                    raw_state = 2;
                    had_content_on_line = true;
                    if !on_simple_table_line {
                        had_content_in_para = true;
                    }
                }
                Token::LeftMath => {
                    let mut close_idx = None;
                    let mut j = i + 1;
                    while j < tokens.len() {
                        match tokens[j].token {
                            Token::RightMath => {
                                close_idx = Some(j);
                                break;
                            }
                            tok if on_simple_table_line && is_table_column_token(tok) => {
                                break;
                            }
                            Token::LineBreak
                            | Token::ParagraphBreak
                            | Token::InputEnd => break,
                            _ => {
                                j += 1;
                            }
                        }
                    }
                    had_content_on_line = true;
                    if !on_simple_table_line {
                        had_content_in_para = true;
                    }
                    if let Some(end_idx) = close_idx {
                        math_count += 1;
                        while target_idx < placeholders.len()
                            && placeholders[target_idx]
                                == WikidotEmailPlaceholder::MathInline(token.span.start)
                        {
                            ranks.push(PlaceholderRank::MathInline(math_count));
                            target_idx += 1;
                        }
                        i = end_idx;
                    }
                }
                Token::LineBreak => {
                    if !on_simple_table_line && had_content_on_line {
                        newline_count += 1;
                        while target_idx < placeholders.len()
                            && placeholders[target_idx]
                                == WikidotEmailPlaceholder::Newline(token.span.start)
                        {
                            ranks.push(PlaceholderRank::Newline(newline_count));
                            target_idx += 1;
                        }
                    }
                    had_content_on_line = false;
                    on_simple_table_line = false;
                    line_start = true;
                }
                Token::ParagraphBreak => {
                    if had_content_in_para {
                        paragraph_blocks += 1;
                        had_content_in_para = false;
                    }
                    had_content_on_line = false;
                    in_simple_table = false;
                    on_simple_table_line = false;
                    line_start = true;
                }
                Token::InputStart => {
                    line_start = true;
                }
                Token::InputEnd => {
                    if had_content_in_para {
                        paragraph_blocks += 1;
                        had_content_in_para = false;
                    }
                }
                _ => {
                    had_content_on_line = true;
                    if !on_simple_table_line {
                        had_content_in_para = true;
                    }
                }
            },
        }
        i += 1;
    }

    let math_base = raw_total + table_total + newline_count + 2 * paragraph_blocks;
    ranks
        .into_iter()
        .map(|rank| match rank {
            PlaceholderRank::Newline(r) => raw_total + table_total + r,
            PlaceholderRank::MathInline(r) => math_base + r,
        })
        .collect()
}

fn wikidot_described_email_claim<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<Elements<'t>>
where
    'r: 't,
{
    use super::raw::RULE_RAW;

    if parser.current().token != Token::Email {
        return None;
    }
    let email = cow!(parser.current().slice);

    let mut attempt = parser.clone();
    attempt.step().ok()?;
    if attempt.current().token != Token::Whitespace {
        return None;
    }
    attempt.step().ok()?;

    let claim_start = attempt.current().span.start;
    let (label, claimed_raw, residual_closer) = match attempt.current().token {
        Token::Url => {
            let label = cow!(attempt.current().slice);
            attempt.step().ok()?;
            if !matches!(
                attempt.current().token,
                Token::RightBracket | Token::RightBlock | Token::RightLink
            ) {
                return None;
            }
            let residual_closer = &attempt.current().slice[1..];
            attempt.step().ok()?;
            (label, false, residual_closer)
        }
        Token::Raw | Token::LeftRaw => {
            let mut raw_attempt = attempt.clone();
            let elements = RULE_RAW.try_consume(&mut raw_attempt).ok()?.item;
            let Elements::Single(Element::Raw(label)) = elements else {
                return None;
            };
            if !matches!(
                raw_attempt.current().token,
                Token::RightBracket | Token::RightBlock | Token::RightLink
            ) {
                return None;
            }
            let residual_closer = &raw_attempt.current().slice[1..];
            raw_attempt.step().ok()?;
            attempt = raw_attempt;
            (label, true, residual_closer)
        }
        _ => return None,
    };

    let index = wikidot_claimed_placeholder_index(parser, claim_start, claimed_raw);
    parser.update(&attempt);
    let element = Element::EmailDescribed {
        email,
        label,
        claimed_placeholder: Some(index),
        newline_placeholders: Vec::new(),
    };
    if residual_closer.is_empty() {
        Some(Elements::Single(element))
    } else {
        Some(Elements::Multiple(vec![element, text!(residual_closer)]))
    }
}

fn wikidot_claimed_placeholder_index(
    parser: &Parser<'_, '_>,
    claim_start: usize,
    claimed_raw: bool,
) -> usize {
    let mut raw_total = 0usize;
    let mut raw_before = 0usize;
    let mut url_before = 0usize;
    let mut paragraphs = 1usize;
    let mut raw_state = 0u8;
    let mut raw_opener_before_claim = false;

    let tokenization = crate::tokenize(parser.full_text().inner());
    for token in tokenization.tokens() {
        match raw_state {
            1 => {
                if token.token == Token::Raw {
                    raw_state = 0;
                    raw_total += 1;
                    if raw_opener_before_claim {
                        raw_before += 1;
                    }
                }
            }
            2 => {
                if token.token == Token::RightRaw {
                    raw_state = 0;
                    raw_total += 1;
                    if raw_opener_before_claim {
                        raw_before += 1;
                    }
                }
            }
            _ => match token.token {
                Token::Raw => {
                    raw_state = 1;
                    raw_opener_before_claim = token.span.start < claim_start;
                }
                Token::LeftRaw => {
                    raw_state = 2;
                    raw_opener_before_claim = token.span.start < claim_start;
                }
                Token::Url => {
                    if token.span.start < claim_start {
                        url_before += 1;
                    }
                }
                Token::ParagraphBreak => paragraphs += 1,
                _ => {}
            },
        }
    }

    if claimed_raw {
        raw_before + 1
    } else {
        raw_total + 2 * paragraphs + url_before + 1
    }
}

// Live's unlabeled form ("[wikipedia:Albert_Einstein]") links the article and
// uses the path as the label. Its target walk ends at the closing bracket
// instead of at a whitespace, so it is consumed before the labeled walk below
// (probe on a clone: a whitespace first means the labeled form).
fn wikidot_unlabeled_interwiki<'r, 't>(
    parser: &mut Parser<'r, 't>,
    target: Option<AnchorTarget>,
) -> Option<Elements<'t>>
where
    'r: 't,
{
    if target.is_some() {
        return None;
    }

    let source = parser.full_text().inner();
    let rest = source.get(parser.current().span.start..)?;
    let mut prefix_len = 0;
    for byte in rest.bytes().take(64) {
        if byte == b':' {
            break;
        }
        if !byte.is_ascii_alphabetic() && byte != b'.' {
            return None;
        }
        prefix_len += 1;
    }
    if prefix_len == 0 || rest.as_bytes().get(prefix_len) != Some(&b':') {
        return None;
    }
    if parser.link_target_reaches_input_end(parser.current().span.start, false) {
        return None;
    }

    let mut attempt = parser.clone();
    let closes = [
        ParseCondition::current(Token::RightBracket),
        ParseCondition::current(Token::RightBlock),
        ParseCondition::current(Token::RightLink),
    ];
    let invalids = [
        ParseCondition::current(Token::Whitespace),
        ParseCondition::current(Token::LineBreak),
        ParseCondition::current(Token::ParagraphBreak),
    ];
    let (field, last) =
        collect_comment_elided_keep(&mut attempt, &closes, &invalids, None, None).ok()?;
    if !matches!(
        last.token,
        Token::RightBracket | Token::RightBlock | Token::RightLink
    ) {
        return None;
    }

    let raw_url = field.into_cow();
    if wikidot_target_has_discarded_control_in_scheme_prefix(raw_url.as_ref()) {
        return None;
    }
    let url = discard_wikidot_controls(raw_url);
    if url.is_empty()
        || url.len() > MAX_WIKIDOT_SINGLE_LINK_TARGET_BYTES
        || wikidot_link_disposition(&url) != WikidotLinkDisposition::LabelOnly
        || !wikidot_interwiki_source_valid(&url)
    {
        return None;
    }

    if wikidot_interwiki_path_starts_with_colon(&url) {
        return None;
    }
    let expanded = attempt.settings().interwiki.build(&url)?;
    let label = wikidot_interwiki_path_label(&url);
    parser.update(&attempt);
    let link = Element::Link {
        ltype: LinkType::Interwiki,
        link: LinkLocation::Url(Cow::Owned(expanded)),
        label: LinkLabel::Text(label),
        target: None,
    };
    if last.token == Token::RightBracket {
        Some(Elements::Single(link))
    } else {
        Some(Elements::Multiple(vec![link, text!(&last.slice[1..])]))
    }
}

fn try_consume_wikidot_divprefilter_join_link<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<Option<Elements<'t>>, ParseError>
where
    'r: 't,
{
    if !parser.settings().layout.legacy()
        || parser.discarding_hidden_body()
        || parser.current().token != Token::LeftBlockEnd
    {
        return Ok(None);
    }
    let source = parser.full_text().inner();
    let start = parser.current().span.start;
    let Some((end, literal)) = wikidot_divprefilter_bare_join(source, start) else {
        return Ok(None);
    };
    if !matches!(source.as_bytes().get(end), Some(b' ' | b'\t')) {
        return Ok(None);
    }
    let wide_separator = source
        .get(end..)
        .is_some_and(|rest| rest.chars().take(2).filter(|c| *c == ' ').count() == 2);
    let mut attempt = parser.clone();
    while attempt.current().span.start < end {
        attempt.step()?;
    }
    let Ok(parsed) = wikidot_link_from_target(
        &mut attempt,
        None,
        Cow::Owned(literal[2..].to_owned()),
        end,
        WikidotLinkTargetOptions {
            link_start: start,
            authored_prefix_has_link_authority: true,
            link_memo: true,
            preserve_leading_space: false,
        },
    ) else {
        return Ok(None);
    };
    let consumed_end = attempt.current().span.start;
    let tokens = parser.remaining();
    let crossed = tokens
        .iter()
        .take_while(|token| token.span.start < consumed_end)
        .enumerate()
        .any(|(index, token)| {
            token.token == Token::LeftBlockEnd
                && token.span.start > start
                && end_block_name_at(tokens, index)
                    .is_some_and(|name| end_block_scope_blocked(parser, &name))
        });
    if crossed {
        return Ok(None);
    }
    let (elements, _, _) = parsed.into();
    let mut elements = match elements {
        Elements::Multiple(elements) => elements,
        Elements::Single(element) => vec![element],
        Elements::None => Vec::new(),
    };
    elements.insert(0, text!("["));
    if wide_separator {
        elements.insert(1, text!(" "));
    }
    parser.update(&attempt);
    Ok(Some(Elements::Multiple(elements)))
}

pub fn try_consume_wikidot_end_block_link<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<Option<Elements<'t>>, ParseError>
where
    'r: 't,
{
    if parser.current().token != Token::LeftBlockEnd
        || (parser.at_body_end_boundary() && !voided_wikidot_line_owned_close(parser))
    {
        return Ok(None);
    }
    if let Some(elements) = try_consume_wikidot_divprefilter_join_link(parser)? {
        return Ok(Some(elements));
    }
    if let Some(elements) = try_consume_wikidot_divprefilter_join(parser)? {
        return Ok(Some(elements));
    }
    if end_block_name_at(parser.remaining(), 0)
        .is_some_and(|name| end_block_scope_blocked(parser, &name))
    {
        return Ok(None);
    }
    let start = parser.current().span.start;
    let tokens = parser.remaining();
    let region_end =
        parser.cached_end_block_link_region(parser.full_text().inner(), start);
    if legacy_anchor_body_closer_is_owned(parser) {
        return Ok(None);
    }
    // The head probe speculates later blocks on a clone that shares the
    // footnote list; a footnote registered by a probe block that does not own
    // this closer must not survive into the real parse.
    let footnote_count = parser.footnote_count();
    let context = parser.end_block_link_head_context();
    let head_claimed = if let Some(outcome) =
        parser.end_block_link_head_outcome(tokens, region_end, context)
    {
        outcome
    } else {
        let mut saw_left_block = false;
        let mut claimed_index = None;
        for (index, token) in tokens
            .iter()
            .take_while(|token| token.span.start < region_end)
            .enumerate()
        {
            if token.span.start <= start {
                continue;
            }
            let anchor = token.token == Token::LeftBlockAnchor;
            if token.token != Token::LeftBlock && !anchor {
                continue;
            }
            saw_left_block = true;
            let mut probe = parser.clone();
            probe.step_to_remaining(index);
            let claimed = if anchor {
                super::RULE_ANCHOR
                    .try_consume(&mut probe)
                    .ok()
                    .is_some_and(|success| {
                        let (elements, _, _) = success.into();
                        elements.into_iter().any(|element| {
                            matches!(element, crate::tree::Element::AnchorName(_))
                        })
                    })
            } else if let Ok(success) = super::RULE_BLOCK.try_consume(&mut probe) {
                let (elements, _, _) = success.into();
                elements
                    .into_iter()
                    .any(|element| !matches!(element, crate::tree::Element::Text(_)))
            } else {
                false
            };
            if claimed {
                claimed_index = Some(index);
                break;
            }
        }
        #[cfg(test)]
        parser.add_unmatched_close_scan_visits(
            tokens
                .iter()
                .take_while(|token| token.span.start < region_end)
                .count(),
        );
        parser.cache_end_block_link_head_outcome(
            tokens,
            region_end,
            saw_left_block,
            context,
            claimed_index,
        );
        claimed_index.is_some()
    };
    if parser.footnote_count() != footnote_count {
        parser.truncate_footnotes(footnote_count);
    }
    if head_claimed {
        return Ok(None);
    }
    let mut attempt = parser.clone();
    let Ok((success, _target_end)) = link_end_block(&mut attempt) else {
        return Ok(None);
    };
    let (elements, _, _) = success.into();
    let end = attempt.current().span.start;
    let crossed = tokens
        .iter()
        .take_while(|token| token.span.start < end)
        .enumerate()
        .any(|(index, token)| {
            token.token == Token::LeftBlockEnd
                && token.span.start > start
                && end_block_name_at(tokens, index)
                    .is_some_and(|name| end_block_scope_blocked(parser, &name))
        });
    if crossed {
        return Ok(None);
    }
    parser.update(&attempt);
    Ok(Some(elements))
}

fn voided_wikidot_line_owned_close<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    if !parser.settings().layout.legacy() || parser.current().token != Token::LeftBlockEnd
    {
        return false;
    }
    let mut probe = parser.clone();
    let Ok(name) = probe.get_end_block() else {
        return false;
    };
    if !name.eq_ignore_ascii_case("bibliography") {
        return false;
    }
    if matches!(
        probe.current().token,
        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
    ) {
        return false;
    }
    let source = parser.full_text().inner();
    let tail = &source[probe.current().span.start..];
    let line = tail.split(['\r', '\n']).next().unwrap_or(tail);
    !line.bytes().all(|byte| matches!(byte, b' ' | b'\t'))
}

pub(crate) fn legacy_anchor_body_closer_is_owned(parser: &Parser<'_, '_>) -> bool {
    if !parser.settings().layout.legacy()
        || !parser.in_wikidot_anchor_body()
        || parser.current().token != Token::LeftBlockEnd
    {
        return false;
    }
    let start = parser.current().span.start;
    let tokens = parser.remaining();
    let name = end_block_name_at(tokens, 0).unwrap_or_default();
    if legacy_anchor_body_has_literalized_opener(parser, start, &name) {
        return true;
    }
    tokens
        .iter()
        .enumerate()
        .take_while(|(_, token)| {
            !matches!(
                token.token,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
            )
        })
        .any(|(index, token)| {
            token.span.start > start
                && token.token == Token::LeftBlockEnd
                && end_block_name_at(tokens, index).is_some_and(|later| {
                    later.eq_ignore_ascii_case("a")
                        || later.eq_ignore_ascii_case("anchor")
                })
        })
}

fn legacy_anchor_body_has_literalized_opener(
    parser: &Parser<'_, '_>,
    start: usize,
    name: &str,
) -> bool {
    if name.is_empty() {
        return false;
    }
    let source = parser.full_text().inner();
    let Some(prefix) = source.get(..start) else {
        return false;
    };
    let mut cursor = 0;
    let mut in_anchor = false;
    while let Some(rel) = prefix.get(cursor..).and_then(|rest| rest.find("[[")) {
        let head_start = cursor + rel;
        let Some(rest) = prefix.get(head_start + 2..) else {
            break;
        };
        let Some(head_len) = rest.find("]]") else {
            break;
        };
        let head = &rest[..head_len];
        cursor = head_start + 2 + head_len + 2;
        let first = head
            .split(|ch: char| ch.is_whitespace() || ch == ']')
            .next()
            .unwrap_or("");
        if let Some(close_name) = first.strip_prefix('/') {
            if close_name.eq_ignore_ascii_case("a")
                || close_name.eq_ignore_ascii_case("anchor")
            {
                in_anchor = false;
            }
            continue;
        }
        if first.eq_ignore_ascii_case("a") || first.eq_ignore_ascii_case("anchor") {
            in_anchor = true;
        } else if in_anchor && first.eq_ignore_ascii_case(name) {
            return true;
        }
    }
    false
}

fn end_block_scope_blocked(parser: &Parser<'_, '_>, name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    parser.body_end_boundary_accepts(&name)
        || (name == "span"
            && (parser.in_wikidot_span_body() || parser.in_wikidot_literal_alias_body()))
        || (name == "a"
            && (parser.in_wikidot_anchor_body()
                || parser.in_wikidot_literal_alias_body()))
        || (name == "div"
            && (parser.in_wikidot_div_body() || parser.in_wikidot_literal_alias_body()))
        || (name == "size" && parser.in_wikidot_size_body())
        || (name == "center" && parser.in_wikidot_center_body())
}

fn end_block_name_at(tokens: &[ExtractedToken<'_>], index: usize) -> Option<String> {
    let mut name = String::new();
    for token in &tokens[index + 1..] {
        match token.token {
            Token::RightBlock => {
                return if name.is_empty() { None } else { Some(name) };
            }
            Token::Whitespace | Token::LineBreak | Token::ParagraphBreak => {
                return None;
            }
            _ => name.push_str(token.slice),
        }
    }
    None
}

fn link_end_block<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<(ParseSuccess<'r, 't, Elements<'t>>, usize), ParseError> {
    if !parser.settings().layout.legacy() || parser.discarding_hidden_body() {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.current().token != Token::LeftBlockEnd {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if single_link_raw_forbids_link(parser)? {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let link_start = parser.current().span.start;
    let target_start = link_start + 2;
    let WikidotTarget {
        url,
        authored_prefix_has_link_authority,
        target_end,
    } = collect_wikidot_target_from(parser, target_start)?;
    let wide_separator = parser
        .full_text()
        .inner()
        .get(target_end..)
        .is_some_and(|rest| rest.chars().take(2).filter(|c| *c == ' ').count() == 2);
    if parser.in_wikidot_bibliography_body()
        && !parser.in_wikidot_div_body()
        && wikidot_bibliography_local_close_target(&url)
        && wikidot_bibliography_code_follower(parser.full_text().inner(), target_end)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let parsed = wikidot_link_from_target(
        parser,
        None,
        url,
        target_end,
        WikidotLinkTargetOptions {
            link_start,
            authored_prefix_has_link_authority,
            link_memo: true,
            preserve_leading_space: false,
        },
    )?;

    Ok((
        parsed.map(move |elements| {
            let mut elements = match elements {
                Elements::Multiple(elements) => elements,
                Elements::Single(element) => vec![element],
                Elements::None => Vec::new(),
            };
            elements.insert(0, text!("["));
            if wide_separator {
                elements.insert(1, text!(" "));
            }
            Elements::Multiple(elements)
        }),
        target_end,
    ))
}

fn wikidot_bibliography_local_close_target(url: &str) -> bool {
    let Some(target) = url.strip_prefix('/') else {
        return false;
    };
    if target.starts_with('#') {
        return false;
    }
    let lower = target.to_ascii_lowercase();
    ![
        "http://",
        "https://",
        "ftp://",
        "mailto:",
        "gopher://",
        "news://",
        "mms://",
        "ssh://",
        "git://",
        "sftp://",
        "svn://",
        "telnet://",
        "cvs://",
    ]
    .into_iter()
    .any(|scheme| lower.starts_with(scheme))
}

fn find_wikidot_code_close(source: &str) -> Option<usize> {
    source
        .as_bytes()
        .windows("[[/code]]".len())
        .position(|window| window.eq_ignore_ascii_case(b"[[/code]]"))
}

fn wikidot_bibliography_code_follower(source: &str, target_end: usize) -> bool {
    let Some(rest) = source.get(target_end..) else {
        return false;
    };
    let Some(rest) = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'))
    else {
        return false;
    };
    let Some(head) = rest.strip_prefix("[[") else {
        return false;
    };
    let Some(head_len) = head.find("]]") else {
        return false;
    };
    let name = head[..head_len]
        .split(|character: char| character.is_whitespace())
        .next()
        .unwrap_or("");
    if !name.eq_ignore_ascii_case("code") {
        return false;
    }
    let body_start = 2 + head_len + 2;
    let Some(close) = find_wikidot_code_close(&rest[body_start..]) else {
        return false;
    };
    let after_close = &rest[body_start + close + "[[/code]]".len()..];
    let Some(follower) = after_close
        .strip_prefix("\r\n")
        .or_else(|| after_close.strip_prefix('\n'))
    else {
        return false;
    };
    let line = follower.split(['\r', '\n']).next().unwrap_or(follower);
    if line.trim_matches([' ', '\t']).is_empty() {
        return false;
    }
    const BIBLIOGRAPHY_CLOSER: &str = "[[/bibliography]]";
    !line.get(..BIBLIOGRAPHY_CLOSER.len()).is_some_and(|prefix| {
        prefix.eq_ignore_ascii_case(BIBLIOGRAPHY_CLOSER)
            && line[prefix.len()..].trim_matches([' ', '\t']).is_empty()
    })
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct WikidotLinkTargetOptions {
    link_start: usize,
    authored_prefix_has_link_authority: bool,
    link_memo: bool,
    preserve_leading_space: bool,
}

/// REFCORR253 (#681): a described URL only yields to `Mathinline` when it
/// swallows a `$]]` closer for an unclosed `[[$` earlier on the same line.
pub(crate) fn wikidot_described_link_swallows_math_closer(
    parser: &Parser<'_, '_>,
    link_start: usize,
    url: &str,
    label: &str,
    residual_closer: &str,
) -> bool {
    let source = parser.full_text().inner();
    let after_is_bracket = residual_closer.starts_with(']')
        || source.as_bytes().get(parser.current().span.start) == Some(&b']');
    let url_math_close = url.find("$]]");
    let swallowed_closer =
        (label.ends_with('$') && after_is_bracket) || url_math_close.is_some();
    if !swallowed_closer {
        return false;
    }
    if let Some(close_pos) = url_math_close
        && url[..close_pos].contains("[[$")
    {
        return true;
    }
    if label.ends_with('$')
        && after_is_bracket
        && url
            .rfind("[[$")
            .is_some_and(|open| !url[open + 3..].contains("$]]"))
    {
        return true;
    }
    let prefix = &source[..link_start.min(source.len())];
    let line_start = prefix.rfind('\n').map_or(0, |nl| nl + 1);
    let line_prefix = &prefix[line_start..];
    line_prefix
        .rfind("[[$")
        .is_some_and(|open| !line_prefix[open + 3..].contains("$]]"))
}

fn wikidot_link_from_target<'r, 't>(
    parser: &mut Parser<'r, 't>,
    target: Option<AnchorTarget>,
    url: Cow<'t, str>,
    target_end: usize,
    options: WikidotLinkTargetOptions,
) -> ParseResult<'r, 't, Elements<'t>>
where
    'r: 't,
{
    let WikidotLinkTargetOptions {
        link_start,
        authored_prefix_has_link_authority,
        link_memo,
        preserve_leading_space,
    } = options;
    let disposition = wikidot_link_disposition(&url);
    let disposition = if disposition == WikidotLinkDisposition::Link
        && !authored_prefix_has_link_authority
    {
        WikidotLinkDisposition::Literal
    } else {
        disposition
    };
    if disposition == WikidotLinkDisposition::Literal {
        return Err(parser.make_err(ParseErrorKind::InvalidUrl));
    }

    // A starred single link only takes a destination live renders as a link
    // ("[*/path label]", "[*https://example.com/ label]"). Live keeps the whole
    // bracket literal for a scheme-shaped target ("[*wikipedia:X label]",
    // "[*foo:bar label]"), where the unstarred form still keeps the label.
    if disposition == WikidotLinkDisposition::LabelOnly && target.is_some() {
        return Err(parser.make_err(ParseErrorKind::InvalidUrl));
    }

    if target.is_none()
        && let Cow::Borrowed(url) = &url
        && let Some(generated) = parser.current_generated().cloned()
        && generated.kind == GeneratedKind::TagLinks
    {
        parser.step()?;
        if parser.current().token != Token::RightBracket {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        parser.step()?;
        return success_elements(Element::Delayed(DelayedElement::tag_external_label(
            generated.id,
            Cow::Borrowed(url),
        )));
    }

    // This walk reaches a label: live resolves a scheme-shaped target against
    // its interwiki table without regard to ASCII case when a label is
    // authored ("[WIKIPEDIA:Albert_Einstein Upper]" links). The unlabeled form
    // is consumed by wikidot_unlabeled_interwiki before this walk.
    if disposition == WikidotLinkDisposition::LabelOnly
        && wikidot_interwiki_path_starts_with_colon(&url)
    {
        return Err(parser.make_err(ParseErrorKind::InvalidUrl));
    }

    let interwiki_url = match disposition {
        WikidotLinkDisposition::LabelOnly => wikidot_interwiki_url(parser, &url),
        WikidotLinkDisposition::Link | WikidotLinkDisposition::Literal => None,
    };
    if disposition == WikidotLinkDisposition::LabelOnly
        && interwiki_url.is_none()
        && parser
            .settings()
            .interwiki
            .build_ignore_ascii_case(&url)
            .is_some()
    {
        return Err(parser.make_err(ParseErrorKind::InvalidUrl));
    }

    if disposition == WikidotLinkDisposition::LabelOnly
        && wikidot_label_has_autolink(parser)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let empty_label_run_forms = match parser.full_text().inner().get(target_end..) {
        Some(rest) => {
            let run_len = rest
                .bytes()
                .take_while(|byte| matches!(byte, b' ' | b'\t'))
                .count();
            !link_memo && (run_len > 1 || rest[..run_len].contains('\t'))
        }
        None => false,
    };

    let label_start = preserve_leading_space
        .then(|| {
            parser
                .full_text()
                .inner()
                .get(target_end..)
                .and_then(|rest| rest.chars().next())
                .filter(|ch| matches!(ch, ' ' | '\t'))
                .map(|ch| target_end + ch.len_utf8())
        })
        .flatten();
    let WikidotLabel {
        text: label,
        residual_closer,
    } = collect_wikidot_label(parser, link_memo, label_start)?;
    if disposition == WikidotLinkDisposition::Link
        && (label.contains("[[$")
            || wikidot_described_link_swallows_math_closer(
                parser,
                link_start,
                &url,
                &label,
                residual_closer,
            ))
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if disposition == WikidotLinkDisposition::LabelOnly && label.contains('[') {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let had_discarded_control_label = label.chars().any(is_discarded_control);
    let label = discard_wikidot_link_label_controls(label);
    let had_trailing_ws = (link_memo || !residual_closer.is_empty())
        && label
            .as_bytes()
            .last()
            .is_some_and(|byte| matches!(byte, b' ' | b'\t'));
    let label = if label_start.is_some() {
        trim_wikidot_ascii_end_cow(label)
    } else {
        trim_wikidot_ascii_cow(label)
    };
    let label = if disposition == WikidotLinkDisposition::Link {
        collapse_wikidot_described_label_whitespace(label)
    } else {
        label
    };
    let emit_trailing_space = had_trailing_ws && !label.is_empty();

    let allow_empty_label = empty_label_run_forms || had_discarded_control_label;
    let element = match (disposition, interwiki_url) {
        (WikidotLinkDisposition::LabelOnly, Some(expanded)) => {
            if label.is_empty() && !allow_empty_label {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            Element::Link {
                ltype: LinkType::Interwiki,
                link: LinkLocation::Url(Cow::Owned(expanded)),
                label: LinkLabel::Text(label),
                target,
            }
        }
        (WikidotLinkDisposition::LabelOnly, None) => {
            if label.is_empty() && !allow_empty_label {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            Element::Text(label)
        }
        (WikidotLinkDisposition::Link, _) => {
            if label.is_empty() && !allow_empty_label {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            Element::Link {
                ltype: LinkType::Direct,
                link: LinkLocation::Url(url),
                label: LinkLabel::Text(label),
                target,
            }
        }
        (WikidotLinkDisposition::Literal, _) => unreachable!(),
    };

    if !emit_trailing_space && residual_closer.is_empty() {
        return success_elements(element);
    }
    let mut elements = vec![element];
    if emit_trailing_space {
        elements.push(text!(" "));
    }
    if !residual_closer.is_empty() {
        elements.push(text!(residual_closer));
    }
    success_elements(elements)
}

pub(super) fn collapse_wikidot_described_label_whitespace<'a>(
    value: Cow<'a, str>,
) -> Cow<'a, str> {
    if !value.contains("  ") && !value.contains('\t') {
        return value;
    }
    let mut collapsed = String::with_capacity(value.len());
    let mut prev_space = false;
    for ch in value.chars() {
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
}

fn discard_wikidot_link_target_controls<'a>(value: Cow<'a, str>) -> Cow<'a, str> {
    discard_wikidot_controls(value)
}

fn discard_wikidot_link_label_controls<'a>(value: Cow<'a, str>) -> Cow<'a, str> {
    discard_wikidot_controls(value)
}

fn wikidot_interwiki_url(parser: &Parser<'_, '_>, url: &str) -> Option<String> {
    if !wikidot_interwiki_source_valid(url) {
        return None;
    }
    parser.settings().interwiki.build_ignore_ascii_case(url)
}

fn wikidot_interwiki_path_starts_with_colon(url: &str) -> bool {
    url.split_once(':')
        .is_some_and(|(_, path)| path.starts_with(':'))
}

fn wikidot_label_has_autolink<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    let mut scan = parser.clone();
    loop {
        match scan.current().token {
            Token::Url | Token::UrlStar => return true,
            Token::LeftComment => {
                let mut comment = scan.clone();
                if consume_valid_comment(&mut comment).is_err() {
                    return false;
                }
                scan.update(&comment);
                continue;
            }
            Token::RightBracket
            | Token::RightBlock
            | Token::RightLink
            | Token::LineBreak
            | Token::ParagraphBreak
            | Token::InputEnd => return false,
            _ => {
                if scan.step().is_err() {
                    return false;
                }
            }
        }
    }
}

fn wikidot_interwiki_path_label<'t>(url: &Cow<'t, str>) -> Cow<'t, str> {
    match url {
        Cow::Borrowed(url) => match url.split_once(':') {
            Some((_, path)) => Cow::Borrowed(path),
            None => Cow::Borrowed(""),
        },
        Cow::Owned(url) => match url.split_once(':') {
            Some((_, path)) => Cow::Owned(path.to_owned()),
            None => Cow::Owned(String::new()),
        },
    }
}

struct WikidotTarget<'t> {
    url: Cow<'t, str>,
    authored_prefix_has_link_authority: bool,
    target_end: usize,
}

fn collect_wikidot_target<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<WikidotTarget<'t>, ParseError>
where
    'r: 't,
{
    collect_wikidot_target_inner(parser, None, false, false)
}

fn collect_wikidot_target_from<'r, 't>(
    parser: &mut Parser<'r, 't>,
    start: usize,
) -> Result<WikidotTarget<'t>, ParseError>
where
    'r: 't,
{
    let line_break_separator = parser.in_wikidot_bibliography_body();
    collect_wikidot_target_inner(parser, Some(start), line_break_separator, true)
}

fn collect_wikidot_target_inner<'r, 't>(
    parser: &mut Parser<'r, 't>,
    start: Option<usize>,
    line_break_separator: bool,
    link_memo: bool,
) -> Result<WikidotTarget<'t>, ParseError>
where
    'r: 't,
{
    if !link_memo
        && parser.link_target_reaches_input_end(parser.current().span.start, false)
    {
        return Err(parser.make_end_of_input_err());
    }
    let closes: &[ParseCondition] = if line_break_separator {
        &[
            ParseCondition::current(Token::Whitespace),
            ParseCondition::current(Token::LineBreak),
        ]
    } else {
        &[ParseCondition::current(Token::Whitespace)]
    };
    let in_table_cell = parser.in_wikidot_simple_table_cell();
    let invalids: &[ParseCondition] = match (line_break_separator, in_table_cell) {
        (true, false) => &[
            ParseCondition::current(Token::ParagraphBreak),
            ParseCondition::current(Token::DoubleQuote),
        ],
        (false, false) => &[
            ParseCondition::current(Token::LineBreak),
            ParseCondition::current(Token::ParagraphBreak),
            ParseCondition::current(Token::DoubleQuote),
        ],
        (true, true) => &[
            ParseCondition::current(Token::ParagraphBreak),
            ParseCondition::current(Token::DoubleQuote),
            ParseCondition::current(Token::TableColumn),
            ParseCondition::current(Token::TableColumnRight),
            ParseCondition::current(Token::TableColumnCenter),
            ParseCondition::current(Token::TableColumnTitle),
        ],
        (false, true) => &[
            ParseCondition::current(Token::LineBreak),
            ParseCondition::current(Token::ParagraphBreak),
            ParseCondition::current(Token::DoubleQuote),
            ParseCondition::current(Token::TableColumn),
            ParseCondition::current(Token::TableColumnRight),
            ParseCondition::current(Token::TableColumnCenter),
            ParseCondition::current(Token::TableColumnTitle),
        ],
    };
    let memo = link_memo.then(|| LinkTargetScanMemo {
        line_break_separator,
        in_table_cell,
        in_iftags_span: parser.in_wikidot_iftags_span(),
    });
    let (target, _) = match start {
        Some(start) => {
            collect_comment_elided_keep_from(parser, start, closes, invalids, None, memo)?
        }
        None => collect_comment_elided_keep(parser, closes, invalids, None, memo)?,
    };
    if target.span().len() > MAX_WIKIDOT_SINGLE_LINK_TARGET_BYTES {
        return Err(parser.make_err(ParseErrorKind::InvalidUrl));
    }
    let target_end = target.span().end;
    let authored_prefix_has_link_authority = target.comment_ranges().is_empty()
        || wikidot_link_disposition(target.prefix_before_first_comment())
            == WikidotLinkDisposition::Link;
    let raw_target = target.into_cow();
    if wikidot_target_has_discarded_control_in_scheme_prefix(raw_target.as_ref()) {
        return Err(parser.make_err(ParseErrorKind::InvalidUrl));
    }
    let target = discard_wikidot_link_target_controls(raw_target);
    if target.len() > MAX_WIKIDOT_SINGLE_LINK_TARGET_BYTES {
        return Err(parser.make_err(ParseErrorKind::InvalidUrl));
    }
    Ok(WikidotTarget {
        url: target,
        authored_prefix_has_link_authority,
        target_end,
    })
}

fn collect_wikidot_label<'r, 't>(
    parser: &mut Parser<'r, 't>,
    link_memo: bool,
    label_start: Option<usize>,
) -> Result<WikidotLabel<'t>, ParseError>
where
    'r: 't,
{
    let memo = if link_memo
        && parser.body_end_boundaries_is_empty()
        && !parser.in_wikidot_span_body()
        && !parser.in_wikidot_size_body()
        && !parser.in_wikidot_anchor_body()
    {
        Some(LinkLabelScanMemo {
            in_table_cell: parser.in_wikidot_simple_table_cell(),
            in_triple_link: parser.in_wikidot_literal_triple_link(),
            in_iftags_span: parser.in_wikidot_iftags_span(),
        })
    } else {
        None
    };
    let mut traversed = Vec::new();
    let result = collect_wikidot_label_inner(parser, memo, &mut traversed, label_start);
    if let (Some(memo), Err(_)) = (memo, &result) {
        parser.cache_link_label_scan_failed(&traversed, memo);
    }
    result
}

fn collect_wikidot_label_inner<'r, 't>(
    parser: &mut Parser<'r, 't>,
    link_memo: Option<LinkLabelScanMemo>,
    traversed: &mut Vec<usize>,
    label_start: Option<usize>,
) -> Result<WikidotLabel<'t>, ParseError>
where
    'r: 't,
{
    if wikidot_label_has_complete_owner(parser) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let source = parser.full_text().inner();
    let start = label_start.unwrap_or_else(|| parser.current().span.start);
    let mut copied_until = start;
    let mut without_comments = None::<String>;

    loop {
        if let Some(memo) = link_memo {
            let addr = parser.current() as *const ExtractedToken as usize;
            traversed.push(addr);
            #[cfg(test)]
            parser.add_unmatched_close_scan_visits(1);
            if parser.link_label_scan_failed(addr, memo) {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
        }

        match parser.current().token {
            token
                if parser.in_wikidot_simple_table_cell()
                    && is_table_column_token(token) =>
            {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            Token::RightBracket | Token::RightBlock | Token::RightLink => {
                let end = parser.current().span.start;
                if let Some(output) = without_comments.as_mut() {
                    output.push_str(&source[copied_until..end]);
                }
                let residual_closer = &parser.current().slice[1..];
                parser.step()?;
                return Ok(WikidotLabel {
                    text: match without_comments {
                        Some(output) => Cow::Owned(output),
                        None => Cow::Borrowed(&source[start..end]),
                    },
                    residual_closer,
                });
            }
            Token::RightMath => {
                let end = parser.current().span.start + 1;
                if let Some(output) = without_comments.as_mut() {
                    output.push_str(&source[copied_until..end]);
                }
                let residual_closer = &parser.current().slice[2..];
                parser.step()?;
                return Ok(WikidotLabel {
                    text: match without_comments {
                        Some(output) => Cow::Owned(output),
                        None => Cow::Borrowed(&source[start..end]),
                    },
                    residual_closer,
                });
            }
            Token::LeftComment => {
                let comment_start = parser.current().span.start;
                let output = without_comments
                    .get_or_insert_with(|| String::with_capacity(comment_start - start));
                output.push_str(&source[copied_until..comment_start]);

                let mut comment = parser.clone();
                consume_valid_comment(&mut comment)?;
                parser.update(&comment);
                copied_until = parser.current().span.start;
            }
            Token::LeftBlock => match consume_iftags_segment_fused(parser)? {
                Some(segment) => {
                    {
                        let output = without_comments.get_or_insert_with(|| {
                            String::with_capacity(segment.range.start - start)
                        });
                        output.push_str(&source[copied_until..segment.range.start]);
                        if segment.include_body {
                            output.push_str(&source[segment.body.clone()]);
                        }
                    }
                    copied_until = segment.range.end;

                    if segment.fused_closer {
                        return Ok(WikidotLabel {
                            text: Cow::Owned(without_comments.take().unwrap()),
                            residual_closer: "",
                        });
                    }
                }
                None => {
                    parser.step()?;
                }
            },
            Token::LineBreak | Token::ParagraphBreak => {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            Token::LeftBlockEnd if parser.at_body_end_boundary() => {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            Token::InputEnd => return Err(parser.make_err(ParseErrorKind::EndOfInput)),
            Token::GeneratedPageLink | Token::GeneratedTagLinks | Token::RuntimeText => {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            _ => {
                parser.step()?;
            }
        }
    }
}

fn scan_wikidot_block_head<'r, 't>(
    opener: &mut Parser<'r, 't>,
    in_head: bool,
) -> (bool, bool)
where
    'r: 't,
{
    let mut head_complete = !in_head;
    let mut head_has_content = false;
    if in_head {
        loop {
            match opener.current().token {
                Token::RightBlock => {
                    let _ = opener.step();
                    head_complete = true;
                    break;
                }
                Token::RightLink if opener.current().slice == "]]]" => {
                    let _ = opener.step();
                    head_complete = true;
                    break;
                }
                Token::RightBracket
                | Token::RightLink
                | Token::LineBreak
                | Token::ParagraphBreak
                | Token::InputEnd => break,
                Token::Whitespace => {
                    if opener.step().is_err() {
                        break;
                    }
                }
                _ => {
                    head_has_content = true;
                    if opener.step().is_err() {
                        break;
                    }
                }
            }
        }
    }
    (head_complete, head_has_content)
}

fn wikidot_target_triple_link_closes<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    let mut scan = parser.clone();
    if scan.step().is_err() {
        return false;
    }
    loop {
        match scan.current().token {
            Token::RightLink => return true,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => return false,
            _ => {
                if scan.step().is_err() {
                    return false;
                }
            }
        }
    }
}

fn wikidot_target_has_complete_owner<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    let in_table_cell = parser.in_wikidot_simple_table_cell();
    let footnote_may_own = !parser.in_footnote();
    let mut scan = parser.clone();
    loop {
        match scan.current().token {
            Token::Whitespace
            | Token::LineBreak
            | Token::ParagraphBreak
            | Token::DoubleQuote
            | Token::InputEnd => return false,
            token if in_table_cell && is_table_column_token(token) => return false,
            Token::LeftComment => {
                let mut comment = scan.clone();
                if consume_valid_comment(&mut comment).is_err() {
                    return false;
                }
                scan.update(&comment);
                continue;
            }
            Token::LeftLink | Token::LeftLinkStar => {
                if wikidot_target_triple_link_closes(&scan) {
                    return true;
                }
            }
            Token::LeftBlockAnchor => {
                if wikidot_label_has_complete_named_anchor_owner(&scan) {
                    return true;
                }
            }
            Token::LeftParentheses => {
                if wikidot_label_has_complete_bibcite_owner(&scan) {
                    return true;
                }
            }
            Token::LeftBlock => {
                if wikidot_date_block_opens(&scan) {
                    return true;
                }
                let mut opener = scan.clone();
                if let Ok(crate::parsing::rule::impls::block::BlockHeadName {
                    name,
                    in_head,
                    had_segment: segment,
                }) = opener.get_block_name(false)
                {
                    let (head_complete, head_has_content) =
                        scan_wikidot_block_head(&mut opener, in_head);
                    if head_complete
                        && opener.head_word_is_actionable(
                            &name,
                            matches!(name, Cow::Borrowed(_)),
                            segment,
                        )
                    {
                        if head_has_content
                            && (name.eq_ignore_ascii_case("image")
                                || name.eq_ignore_ascii_case("user")
                                || name == "eref"
                                || name.eq_ignore_ascii_case("button")
                                || name.eq_ignore_ascii_case("file"))
                        {
                            return true;
                        }
                        if footnote_may_own
                            && name.eq_ignore_ascii_case("footnote")
                            && !head_has_content
                            && opener
                                .has_body_end_block(&super::block::blocks::BLOCK_FOOTNOTE)
                        {
                            return true;
                        }
                        let size_operative = name.eq_ignore_ascii_case("size") && {
                            let size_scan =
                                scan.wikidot_size_opener_scan(scan.current().span.start);
                            size_scan.valid() && !size_scan.demoted()
                        };
                        let open_scopes = super::inline_delimiter::OpenInlineScopes {
                            span: name.eq_ignore_ascii_case("span"),
                            size: size_operative,
                            anchor: name.eq_ignore_ascii_case("a"),
                        };
                        if open_scopes.any()
                            && super::inline_delimiter::wikidot_tail_closes_open_inline(
                                &opener,
                                open_scopes,
                            )
                        {
                            return true;
                        }
                    }
                }
            }
            Token::LeftBlockStar => {
                let mut opener = scan.clone();
                if let Ok(crate::parsing::rule::impls::block::BlockHeadName {
                    name,
                    in_head,
                    had_segment: segment,
                }) = opener.get_block_name(true)
                {
                    let (head_complete, head_has_content) =
                        scan_wikidot_block_head(&mut opener, in_head);
                    if head_complete
                        && head_has_content
                        && opener.head_word_is_actionable(
                            &name,
                            matches!(name, Cow::Borrowed(_)),
                            segment,
                        )
                        && name.eq_ignore_ascii_case("user")
                    {
                        return true;
                    }
                }
            }
            _ => {}
        }
        if scan.step().is_err() {
            return false;
        }
    }
}

pub(super) fn wikidot_label_has_complete_owner<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    wikidot_label_has_complete_owner_with_math(parser, true)
}

fn wikidot_label_has_complete_owner_with_math<'r, 't>(
    parser: &Parser<'r, 't>,
    check_math: bool,
) -> bool
where
    'r: 't,
{
    let start = parser.current().span.start;
    let in_span = parser.in_wikidot_span_body();
    let in_size = parser.in_wikidot_size_body();
    let in_anchor = parser.in_wikidot_anchor_body();
    let use_cache = check_math && !in_span && !in_size && !in_anchor;
    if use_cache && let Some(outcome) = parser.single_link_label_owner_scan_outcome(start)
    {
        return outcome;
    }

    if wikidot_label_has_complete_named_anchor_owner(parser)
        || wikidot_label_has_complete_bibcite_owner(parser)
        || (check_math && wikidot_label_has_math_opener(parser))
    {
        if use_cache {
            parser.cache_single_link_label_owner_scan_outcomes(&[start], true);
        }
        return true;
    }

    let mut scan = parser.clone();
    let mut traversed = Vec::new();
    let mut raw_open = false;
    let mut alternate_raw_open = false;
    let mut triple_link_open = false;
    let mut span_open = false;
    let mut footnote_open = false;
    let footnote_may_own = !parser.in_footnote();
    let mut size_open = false;
    let mut a_open = false;
    loop {
        traversed.push(scan.current().span.start);
        match scan.current().token {
            Token::Raw if raw_open => {
                if use_cache {
                    parser.cache_single_link_label_owner_scan_outcomes(&traversed, true);
                }
                return true;
            }
            Token::Raw => raw_open = true,
            Token::LeftRaw => alternate_raw_open = true,
            Token::RightRaw if alternate_raw_open => {
                if use_cache {
                    parser.cache_single_link_label_owner_scan_outcomes(&traversed, true);
                }
                return true;
            }
            Token::Quote | Token::TableColumnRight | Token::ClearFloatRight
                if alternate_raw_open
                    && scan.current().slice.ends_with('>')
                    && scan.look_ahead(0).is_some_and(|trailing| {
                        ((trailing.token == Token::Other && trailing.slice == "@")
                            || (trailing.token == Token::Raw && trailing.slice == "@@"))
                            && scan.generated_for(trailing).is_none()
                    }) =>
            {
                if use_cache {
                    parser.cache_single_link_label_owner_scan_outcomes(&traversed, true);
                }
                return true;
            }
            Token::LeftLink | Token::LeftLinkStar => triple_link_open = true,
            Token::RightLink if triple_link_open => {
                if use_cache {
                    parser.cache_single_link_label_owner_scan_outcomes(&traversed, true);
                }
                return true;
            }
            Token::LeftBlock => {
                let head_start = scan.current().span.start;
                if wikidot_date_block_opens(&scan) {
                    if use_cache {
                        parser.cache_single_link_label_owner_scan_outcomes(
                            &traversed, true,
                        );
                    }
                    return true;
                }
                let mut opener = scan.clone();
                if let Ok(crate::parsing::rule::impls::block::BlockHeadName {
                    name,
                    in_head,
                    had_segment: segment,
                }) = opener.get_block_name(false)
                {
                    let footnote_head_exact = !in_head
                        || (opener.current().token == Token::RightLink
                            && opener.current().slice == "]]]"
                            && !opener.full_text().inner()
                                [head_start..opener.current().span.start]
                                .ends_with(|ch: char| ch.is_ascii_whitespace()));
                    let (head_complete, head_has_content) =
                        scan_wikidot_block_head(&mut opener, in_head);
                    if head_complete {
                        let actionable = opener.head_word_is_actionable(
                            &name,
                            matches!(name, Cow::Borrowed(_)),
                            segment,
                        );
                        if actionable
                            && (name.eq_ignore_ascii_case("image")
                                || name.eq_ignore_ascii_case("user")
                                || (head_has_content
                                    && (name == "eref"
                                        || name.eq_ignore_ascii_case("button")
                                        || name.eq_ignore_ascii_case("file"))))
                        {
                            if use_cache {
                                parser.cache_single_link_label_owner_scan_outcomes(
                                    &traversed, true,
                                );
                            }
                            return true;
                        }
                        if actionable {
                            span_open |= name.eq_ignore_ascii_case("span");
                            if footnote_may_own
                                && name == "footnote"
                                && footnote_head_exact
                            {
                                if opener.has_body_end_block(
                                    &super::block::blocks::BLOCK_FOOTNOTE,
                                ) {
                                    if use_cache {
                                        parser
                                            .cache_single_link_label_owner_scan_outcomes(
                                                &traversed, true,
                                            );
                                    }
                                    return true;
                                }
                                footnote_open = true;
                            }
                            size_open |= name.eq_ignore_ascii_case("size") && {
                                let size_scan = scan
                                    .wikidot_size_opener_scan(scan.current().span.start);
                                size_scan.valid() && !size_scan.demoted()
                            };
                            a_open |= name.eq_ignore_ascii_case("a");
                        }
                        scan.update(&opener);
                        continue;
                    }
                }
            }
            Token::LeftBlockStar => {
                let mut opener = scan.clone();
                if let Ok(crate::parsing::rule::impls::block::BlockHeadName {
                    name,
                    in_head,
                    had_segment: segment,
                }) = opener.get_block_name(true)
                {
                    let (head_complete, head_has_content) =
                        scan_wikidot_block_head(&mut opener, in_head);
                    if head_complete {
                        if head_has_content
                            && opener.head_word_is_actionable(
                                &name,
                                matches!(name, Cow::Borrowed(_)),
                                segment,
                            )
                            && name.eq_ignore_ascii_case("user")
                        {
                            parser.cache_single_link_label_owner_scan_outcomes(
                                &traversed, true,
                            );
                            return true;
                        }
                        scan.update(&opener);
                        continue;
                    }
                }
            }
            Token::LeftBlockEnd => {
                let mut close = scan.clone();
                if let Ok((name, _residual)) = close.get_wikidot_end_block_with_residual()
                {
                    if (span_open || in_span) && name.eq_ignore_ascii_case("span") {
                        if use_cache {
                            parser.cache_single_link_label_owner_scan_outcomes(
                                &traversed, true,
                            );
                        }
                        return true;
                    }
                    if (size_open || in_size) && name.eq_ignore_ascii_case("size") {
                        if use_cache {
                            parser.cache_single_link_label_owner_scan_outcomes(
                                &traversed, true,
                            );
                        }
                        return true;
                    }
                    if (a_open || in_anchor) && name.eq_ignore_ascii_case("a") {
                        if use_cache {
                            parser.cache_single_link_label_owner_scan_outcomes(
                                &traversed, true,
                            );
                        }
                        return true;
                    }
                    if footnote_open && name == "footnote" {
                        if use_cache {
                            parser.cache_single_link_label_owner_scan_outcomes(
                                &traversed, true,
                            );
                        }
                        return true;
                    }
                    if !(span_open
                        || size_open
                        || a_open
                        || in_span
                        || in_size
                        || in_anchor)
                    {
                        scan.update(&close);
                        continue;
                    }
                }
            }
            Token::RightBracket | Token::RightBlock | Token::RightLink => {
                let open_scopes = super::inline_delimiter::OpenInlineScopes {
                    span: span_open,
                    size: size_open,
                    anchor: a_open,
                };
                if open_scopes.any()
                    && super::inline_delimiter::wikidot_tail_closes_open_inline(
                        &scan,
                        open_scopes,
                    )
                {
                    if use_cache {
                        parser.cache_single_link_label_owner_scan_outcomes(
                            &traversed, true,
                        );
                    }
                    return true;
                }
                if use_cache {
                    parser.cache_single_link_label_owner_scan_outcomes(&traversed, false);
                }
                return false;
            }
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                if use_cache {
                    parser.cache_single_link_label_owner_scan_outcomes(&traversed, false);
                }
                return false;
            }
            _ => {}
        }
        if scan.step().is_err() {
            if use_cache {
                parser.cache_single_link_label_owner_scan_outcomes(&traversed, false);
            }
            return false;
        }
    }
}

fn wikidot_label_has_complete_named_anchor_owner<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    let mut scan = parser.clone();
    let mut anchor = WikidotNamedAnchorOwnerScan::default();
    loop {
        if scan.current().token == Token::LeftComment {
            anchor = WikidotNamedAnchorOwnerScan::Search;
            let mut comment = scan.clone_with_rule(RULE_COMMENT);
            if RULE_COMMENT.try_consume(&mut comment).is_ok() {
                scan.update(&comment);
                continue;
            }
        }
        if anchor.advance(scan.current()) {
            return true;
        }

        match scan.current().token {
            Token::RightBracket
            | Token::RightBlock
            | Token::RightLink
            | Token::LineBreak
            | Token::ParagraphBreak
            | Token::InputEnd
            | Token::RuntimeText
            | Token::GeneratedPageLink
            | Token::GeneratedTagLinks => return false,
            _ => {}
        }
        if scan.step().is_err() {
            return false;
        }
    }
}

fn wikidot_label_has_math_opener<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    let mut scan = parser.clone();
    loop {
        if scan.current().token == Token::LeftComment {
            let mut comment = scan.clone();
            if consume_valid_comment(&mut comment).is_ok() {
                scan.update(&comment);
                continue;
            }
        }

        match scan.current().token {
            Token::LeftMath => return true,
            Token::RightBracket
            | Token::RightBlock
            | Token::RightLink
            | Token::LineBreak
            | Token::ParagraphBreak
            | Token::InputEnd
            | Token::RuntimeText
            | Token::GeneratedPageLink
            | Token::GeneratedTagLinks => return false,
            _ => {}
        }
        if scan.step().is_err() {
            return false;
        }
    }
}

fn wikidot_label_has_complete_bibcite_owner<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    let mut scan = parser.clone();
    let mut bibcite = WikidotBibciteOwnerScan::default();
    loop {
        if scan.current().token == Token::LeftComment {
            bibcite = WikidotBibciteOwnerScan::Search;
            let mut comment = scan.clone_with_rule(RULE_COMMENT);
            if RULE_COMMENT.try_consume(&mut comment).is_ok() {
                scan.update(&comment);
                continue;
            }
        }
        if bibcite.advance(scan.current()) {
            return true;
        }

        match scan.current().token {
            Token::RightBracket
            | Token::RightBlock
            | Token::RightLink
            | Token::LineBreak
            | Token::ParagraphBreak
            | Token::InputEnd
            | Token::GeneratedPageLink
            | Token::GeneratedTagLinks => return false,
            _ => {}
        }
        if scan.step().is_err() {
            return false;
        }
    }
}

impl WikidotBibciteOwnerScan {
    fn advance(&mut self, token: &ExtractedToken<'_>) -> bool {
        let restart = || {
            if token.token == Token::LeftParentheses {
                Self::Name
            } else {
                Self::Search
            }
        };

        *self = match *self {
            Self::Search if token.token == Token::LeftParentheses => Self::Name,
            Self::Name
                if token.token == Token::Identifier
                    && token.slice.eq_ignore_ascii_case("bibcite") =>
            {
                Self::Separator
            }
            Self::Separator if token.token == Token::Whitespace => {
                Self::Label { nonempty: false }
            }
            Self::Label { nonempty }
                if token.token == Token::RightParentheses && nonempty =>
            {
                return true;
            }
            Self::Label { nonempty }
                if token.slice.chars().all(|character| {
                    character.is_ascii_alphanumeric() || character == '_'
                }) =>
            {
                Self::Label {
                    nonempty: nonempty || !token.slice.is_empty(),
                }
            }
            _ => restart(),
        };
        false
    }
}

impl WikidotNamedAnchorOwnerScan {
    fn advance(&mut self, token: &ExtractedToken<'_>) -> bool {
        let restart = || {
            if token.token == Token::LeftBlockAnchor {
                Self::Separator
            } else {
                Self::Search
            }
        };

        *self = match *self {
            Self::Search if token.token == Token::LeftBlockAnchor => Self::Separator,
            Self::Separator if token.token == Token::Whitespace => Self::Name {
                nonempty: false,
                valid: true,
            },
            Self::Name {
                nonempty: true,
                valid: true,
            } if matches!(token.token, Token::RightBlock | Token::RightLink) => {
                return true;
            }
            Self::Name { nonempty, valid }
                if !matches!(
                    token.token,
                    Token::RightBlock
                        | Token::RightLink
                        | Token::LineBreak
                        | Token::ParagraphBreak
                        | Token::InputEnd
                        | Token::RuntimeText
                        | Token::GeneratedPageLink
                        | Token::GeneratedTagLinks
                ) =>
            {
                Self::Name {
                    nonempty: nonempty || !token.slice.is_empty(),
                    valid: valid
                        && token.slice.chars().all(|character| {
                            character.is_ascii_alphanumeric()
                                || matches!(character, '-' | '_')
                        }),
                }
            }
            _ => restart(),
        };
        false
    }
}

pub(super) fn single_link_raw_forbids_link<'r, 't>(
    parser: &Parser<'r, 't>,
) -> Result<bool, ParseError>
where
    'r: 't,
{
    use super::raw::RULE_RAW;

    if parser.raw_forbids_link_reaches_input_end(parser.current().span.start) {
        return Ok(false);
    }

    let mut probe = parser.clone();
    let mut no_raw_close = false;
    let mut no_alt_raw_close = false;

    loop {
        match probe.current().token {
            Token::RightBracket
            | Token::LineBreak
            | Token::ParagraphBreak
            | Token::InputEnd => return Ok(false),

            Token::Url | Token::UrlStar
                if contains_wikidot_code_token(probe.current().slice) =>
            {
                return Ok(true);
            }

            Token::LeftBlock if iftags_segment_fused(&probe).is_some() => {
                consume_iftags_segment_fused(&mut probe)?;
            }

            Token::LeftComment => {
                let mut comment_probe = probe.clone();
                if consume_valid_comment(&mut comment_probe).is_err() {
                    return Ok(false);
                }
                probe.update(&comment_probe);
            }

            Token::Raw | Token::LeftRaw => {
                let alternate = probe.current().token == Token::LeftRaw;
                let known_unclosed = if alternate {
                    no_alt_raw_close
                } else {
                    no_raw_close
                };
                if known_unclosed {
                    probe.step()?;
                    continue;
                }

                let terminator = if alternate {
                    Token::RightRaw
                } else {
                    Token::Raw
                };
                let mut close_probe = probe.clone();
                close_probe.step()?;
                let mut has_close = false;
                loop {
                    match close_probe.current().token {
                        token if token == terminator => {
                            has_close = true;
                            break;
                        }
                        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                            break;
                        }
                        _ => {
                            close_probe.step()?;
                        }
                    }
                }
                if !has_close {
                    if alternate {
                        no_alt_raw_close = true;
                    } else {
                        no_raw_close = true;
                    }
                    probe.step()?;
                    continue;
                }

                let mut raw_probe = probe.clone();
                if RULE_RAW.try_consume(&mut raw_probe).is_ok() {
                    return Ok(true);
                }
                probe.step()?;
            }

            _ if probe.current().slice.starts_with('`')
                && backtick_starts_rawold(&probe) =>
            {
                return Ok(true);
            }

            _ => {
                probe.step()?;
            }
        }
    }
}

fn wikidot_scheme_prefix_len(url: &str) -> Option<usize> {
    for scheme in [
        "http://",
        "https://",
        "ftp://",
        "gopher://",
        "news://",
        "mms://",
        "ssh://",
        "git://",
        "sftp://",
        "svn://",
        "telnet://",
        "cvs://",
        "mailto:",
    ] {
        if url.starts_with(scheme) {
            return Some(scheme.len());
        }
    }
    let (scheme, rest) = url.split_once(':')?;
    if !valid_bounded_scheme(scheme) || rest.is_empty() {
        return None;
    }
    Some(scheme.len() + 1)
}

pub(crate) fn wikidot_target_has_discarded_control_in_scheme_prefix(raw: &str) -> bool {
    let clean: String = raw
        .chars()
        .filter(|&ch| !is_discarded_control(ch))
        .collect();
    let Some(prefix_len) = wikidot_scheme_prefix_len(&clean) else {
        return false;
    };
    let mut clean_len = 0usize;
    for ch in raw.chars() {
        if is_discarded_control(ch) {
            if clean_len < prefix_len {
                return true;
            }
        } else {
            clean_len += ch.len_utf8();
            if clean_len >= prefix_len {
                return false;
            }
        }
    }
    false
}

pub(crate) fn wikidot_target_has_discarded_control_inside_scheme_prefix(
    raw: &str,
) -> bool {
    let clean: String = raw
        .chars()
        .filter(|&ch| !is_discarded_control(ch))
        .collect();
    let Some(prefix_len) = wikidot_scheme_prefix_len(&clean) else {
        return false;
    };
    let mut clean_len = 0usize;
    for ch in raw.chars() {
        if is_discarded_control(ch) {
            if clean_len > 0 && clean_len < prefix_len {
                return true;
            }
        } else {
            clean_len += ch.len_utf8();
            if clean_len >= prefix_len {
                return false;
            }
        }
    }
    false
}

fn wikidot_link_disposition(url: &str) -> WikidotLinkDisposition {
    if url.is_empty() || url.len() > MAX_WIKIDOT_SINGLE_LINK_TARGET_BYTES {
        return WikidotLinkDisposition::Literal;
    }
    // Live renders the whole bracket literally when a slash target
    // contains a quote or an apostrophe ("[/foo\" label]" and
    // "[/foo'bar label]" stay text; sandbox probes muse-probe-g2enc-lq-*
    // and muse-probe-g2enc-lc-*, 2026-11-17). Every other probed
    // character in a slash target still links ("]", "[", "%", "?",
    // "*", ",", "@", "!", "^", "\\", a backtick, braces, "|", "<",
    // ">"), and quotes in the label are unrestricted.
    if url.starts_with('/') {
        if url.contains('"') || url.contains('\'') {
            return WikidotLinkDisposition::Literal;
        }
        return WikidotLinkDisposition::Link;
    }
    if url.starts_with("http://")
        || url.starts_with("https://")
        || url.starts_with("ftp://")
        || url.starts_with("gopher://")
        || url.starts_with("news://")
        || url.starts_with("mms://")
        || url.starts_with("ssh://")
        || url.starts_with("git://")
        || url.starts_with("sftp://")
        || url.starts_with("svn://")
        || url.starts_with("telnet://")
        || url.starts_with("cvs://")
        || url.starts_with("mailto:")
    {
        if wikidot_scheme_url_has_directory_apostrophe(url) {
            return WikidotLinkDisposition::Literal;
        }
        return WikidotLinkDisposition::Link;
    }

    let Some((scheme, rest)) = url.split_once(':') else {
        return WikidotLinkDisposition::Literal;
    };
    if !valid_bounded_scheme(scheme) {
        return WikidotLinkDisposition::Literal;
    }
    if rest.is_empty() || !wikidot_scheme_target_rest_is_visible(rest) {
        return WikidotLinkDisposition::Literal;
    }

    WikidotLinkDisposition::LabelOnly
}

fn wikidot_scheme_url_has_directory_apostrophe(url: &str) -> bool {
    let Some(last_slash) = url.rfind('/') else {
        return false;
    };
    url.match_indices('\'').any(|(index, _)| index < last_slash)
}

// Live keeps a scheme-shaped single-link target as text (and resolves it as an
// interwiki when the prefix is known) only when every character after the
// colon is one it accepts there. Saved-page probes (2026-11-06) show that a
// target containing "%", "?", "'", a quote, "*", ",", "@", "!", "^", "\", a
// backtick, braces, a pipe, "[", "<", ">" or a non-ASCII character renders the
// whole bracket literally instead, for both known and unknown prefixes.
fn wikidot_scheme_target_rest_is_visible(rest: &str) -> bool {
    rest.bytes().all(|byte| {
        byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'#' | b'&'
                    | b'('
                    | b')'
                    | b'+'
                    | b'-'
                    | b'.'
                    | b'/'
                    | b':'
                    | b';'
                    | b'='
                    | b'_'
                    | b'~'
            )
    })
}

pub(crate) fn wikidot_interwiki_source_valid(url: &str) -> bool {
    let Some((prefix, path)) = url.split_once(':') else {
        return false;
    };
    if prefix.is_empty() || path.is_empty() || path.starts_with(':') {
        return false;
    }
    prefix
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.'))
        && path.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b'_' | b'/'
                        | b'='
                        | b'&'
                        | b'~'
                        | b'#'
                        | b'.'
                        | b':'
                        | b';'
                        | b'-'
                        | b'+'
                        | b'('
                        | b')'
                )
        })
}

fn valid_bounded_scheme(scheme: &str) -> bool {
    !scheme.is_empty()
        && scheme
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.'))
}

fn url_valid(url: &str) -> bool {
    if url.is_empty() {
        return false;
    }

    if url.starts_with('/') {
        return true;
    }

    if is_url(url) {
        return true;
    }

    false
}

#[cfg(test)]
mod tests {
    use super::{WikidotLinkDisposition, valid_bounded_scheme, wikidot_link_disposition};
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn wikijump_single_bracket_interwiki_resolves_known_prefixes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let html = render("[wikipedia:Mallard The duck] [https://example.com/ Plain]");
        assert!(
            html.contains(r#"href="https://wikipedia.org/wiki/Mallard">The duck</a>"#),
            "{html}"
        );
        assert!(
            html.contains(r#"href="https://example.com/">Plain</a>"#),
            "{html}"
        );

        let html = render("[nosuchwiki:Mallard The duck]");
        assert!(!html.contains("<a "), "{html}");
    }

    #[test]
    fn wikidot_single_link_disposition_separates_compatibility_and_security() {
        for url in [
            "http://example.com",
            "https://example.com",
            "ftp://example.com/a",
            "gopher://example.com/g",
            "news://example.com/n",
            "mms://example.com/m",
            "mailto:user@example.com",
            "/start",
            "//example.com/a",
        ] {
            assert_eq!(
                wikidot_link_disposition(url),
                WikidotLinkDisposition::Link,
                "{url}",
            );
        }
        for url in [
            "HTTPS://example.com",
            "HtTpS://example.com",
            "https:example.com",
            "javascript:void(0)",
            "foo:bar",
        ] {
            assert_eq!(
                wikidot_link_disposition(url),
                WikidotLinkDisposition::LabelOnly,
                "{url}",
            );
        }
        for url in ["", "example.com", "data:text/plain,x", "DATA:text/html,x"] {
            assert_eq!(
                wikidot_link_disposition(url),
                WikidotLinkDisposition::Literal,
                "{url}",
            );
        }
    }

    #[test]
    fn wikidot_single_link_scheme_targets_require_live_visible_characters() {
        for url in [
            "foo:bar",
            "foo:Val/ue",
            "foo.bar:Value",
            "wikipedia:Albert_Einstein#Sec",
            "wikipedia:it:Albert_Einstein",
            "google:free+wiki",
            "dictionary:wiki",
        ] {
            assert_eq!(
                wikidot_link_disposition(url),
                WikidotLinkDisposition::LabelOnly,
                "{url}",
            );
        }

        for url in [
            "foo:",
            "foo:bar%20baz",
            "foo:Bar?x=1",
            "foo:A!B",
            "wikipedia:Albert,E",
            "wikipedia:A|B",
            "wikipedia:A<B",
            "wikipedia:日本",
        ] {
            assert_eq!(
                wikidot_link_disposition(url),
                WikidotLinkDisposition::Literal,
                "{url}",
            );
        }
    }

    #[test]
    fn wikidot_single_link_scheme_scan_accepts_long_valid_schemes() {
        assert!(!valid_bounded_scheme("web+demo"));
        assert!(!valid_bounded_scheme("foo-bar"));
        assert!(valid_bounded_scheme(&"a".repeat(65)));
        assert!(valid_bounded_scheme(&"a".repeat(1_024)));
        assert!(valid_bounded_scheme("1http"));
        assert!(valid_bounded_scheme("java_script"));
        assert!(valid_bounded_scheme("wikipedia.pl"));
    }

    #[test]
    fn wikidot_layout_does_not_weaken_dangerous_single_link_sanitization() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization =
            crate::tokenize("[javascript:alert(1) XSS] [data:text/html,alert(2) XSS]");
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(!html.contains("[javascript:alert(1) XSS]"), "{html}");
        assert!(html.contains("XSS"), "{html}");
        assert!(html.contains("[data:text/html,alert(2) XSS]"), "{html}");
        assert!(!html.contains("href=\"javascript:"), "{html}");
        assert!(!html.contains("href=\"data:"), "{html}");
    }

    #[test]
    fn wikidot_single_link_slash_targets_with_quotes_are_literal() {
        for url in ["/foo\"", "/foo\"bar", "/foo]]\"", "/foo'bar", "/iftags]]\""] {
            assert_eq!(
                wikidot_link_disposition(url),
                WikidotLinkDisposition::Literal,
                "{url}",
            );
        }
        for url in [
            "/foo",
            "/foo]]bar",
            "/foo]]",
            "/foo%bar",
            "/foo?bar",
            "/foo[bar",
        ] {
            assert_eq!(
                wikidot_link_disposition(url),
                WikidotLinkDisposition::Link,
                "{url}",
            );
        }

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        assert_eq!(
            render("[/iftags]]\" style=\"max-width: none;\"]]"),
            "<p>[/iftags]]&quot; style=&quot;max-width: none;&quot;]]</p>",
        );
        assert_eq!(
            render("[[/iftags]][[iftags +殿堂入り +jp]]"),
            "<p>[<a href=\"/iftags]][[iftags\">+殿堂入り +jp</a>]</p>",
        );

        let html = render(
            "[[iftags -殿堂入り]]\n[[image http://example.com/x.png link=\"[[iftags +殿堂入り]]archived:heritage-collection[[/iftags]]\" style=\"max-width: none;\"]]\n[[/iftags]]",
        );
        assert!(html.contains("<a href=\"/\">"), "{html}");
        assert!(
            html.contains(
                "archived:heritage-collection[[/iftags]]&quot; style=&quot;max-width: none;&quot;]]"
            ),
            "{html}"
        );
    }

    #[test]
    fn wikidot_single_link_labels_with_complete_blocks_do_not_form() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let html = render("[https://example.com/ [[span class=\"c\"]]Y[[/span]] end]");
        assert_eq!(
            html,
            "<p>[<a href=\"https://example.com/\">https://example.com/</a> <span class=\"c\">Y</span> end]</p>",
        );

        for (source, corrupt) in [
            (
                "[https://example.com [[image foo.gif]]]",
                "[[image foo.gif</a>",
            ),
            (
                "[https://example.com/ [[size 120%]]big[[/size]]]",
                "[[size 120%</a>",
            ),
            (
                "[https://example.com/ [[user SomeUser]]]",
                "[[user SomeUser</a>",
            ),
        ] {
            let html = render(source);
            assert!(!html.contains(corrupt), "{source} => {html}");
            assert!(
                html.contains("[<a href=\"https://example.com"),
                "{source} => {html}"
            );
        }

        let html = render("[https://example.com [[div]]A[[/div]]]");
        assert_eq!(
            html,
            "<p><a href=\"https://example.com\">[[div</a>]A[[/div]]]</p>",
        );

        let html = render("[https://example.com/ [[span class=\"c\"]]Y]");
        assert_eq!(
            html,
            "<p><a href=\"https://example.com/\">[[span class=&quot;c&quot;</a>]Y]</p>",
        );
    }

    #[test]
    fn wikidot_described_email_lazy_math_close_and_newline_placeholders() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        // #2047 / refcorr258: Mathinline runs before Email in PHP, so complete
        // same-line `[[$...$]]` spans become token placeholders inside the label.
        assert_eq!(
            render("[a@example.com [[$x$]] label]"),
            "<p><span class=\"wiki-email\">moc.elpmaxe|a#lebal \u{fffd}3\u{fffd}</span></p>",
        );
        assert_eq!(
            render("[a@example.com [[$x$]]]"),
            "<p><span class=\"wiki-email\">moc.elpmaxe|a#\u{fffd}3\u{fffd}</span></p>",
        );
        assert_eq!(
            render("[[$y$]] [a@example.com [[$x$]] label]"),
            "<p><span class=\"math-inline\">$y$</span> <span class=\"wiki-email\">moc.elpmaxe|a#lebal \u{fffd}4\u{fffd}</span></p>",
        );
        assert_eq!(
            render("[a@example.com [[$x$]] [[$y$]] label]"),
            "<p><span class=\"wiki-email\">moc.elpmaxe|a#lebal \u{fffd}4\u{fffd} \u{fffd}3\u{fffd}</span></p>",
        );
        // Unclosed `[[$` and stray `$]]` are not tokenized by Mathinline.
        assert_eq!(
            render("[a@example.com [[$x]]"),
            "<p><span class=\"wiki-email\">moc.elpmaxe|a#x$[[</span>]</p>",
        );
        assert_eq!(
            render("[a@example.com x$]]"),
            "<p><span class=\"wiki-email\">moc.elpmaxe|a#$x</span>]</p>",
        );
        assert_eq!(
            render("@@raw@@ [a@example.com [[$x$]]]"),
            "<p><span style=\"white-space: pre-wrap;\">raw</span> <span class=\"wiki-email\">moc.elpmaxe|a#\u{fffd}4\u{fffd}</span></p>",
        );
        assert_eq!(
            render("p1\n\n[a@example.com [[$x$]]]"),
            "<p>p1</p><p><span class=\"wiki-email\">moc.elpmaxe|a#\u{fffd}5\u{fffd}</span></p>",
        );
        // Negative control: ordinary single links still defer to complete inline math.
        assert_eq!(
            render("[http://example.com [[$x$]] label]"),
            "<p>[<a href=\"http://example.com\">http://example.com</a> <span class=\"math-inline\">$x$</span> label]</p>",
        );

        // #2034: Single newline tokens inside described-email labels remain placeholders.
        assert_eq!(
            render("[a@example.com a\nb]"),
            "<p><span class=\"wiki-email\">moc.elpmaxe|a#b\u{fffd}1\u{fffd}a</span></p>",
        );
        assert_eq!(
            render("[a@example.com a\nb\nc]"),
            "<p><span class=\"wiki-email\">moc.elpmaxe|a#c\u{fffd}2\u{fffd}b\u{fffd}1\u{fffd}a</span></p>",
        );
        assert_eq!(
            render("x\ny\n[a@example.com a\nb]"),
            "<p>x<br />\ny<br />\n<span class=\"wiki-email\">moc.elpmaxe|a#b\u{fffd}3\u{fffd}a</span></p>",
        );
        assert_eq!(
            render("p1\n\n[a@example.com a\nb]"),
            "<p>p1</p><p><span class=\"wiki-email\">moc.elpmaxe|a#b\u{fffd}1\u{fffd}a</span></p>",
        );
        assert_eq!(
            render("@@raw@@\n[a@example.com a\nb]"),
            "<p><span style=\"white-space: pre-wrap;\">raw</span><br />\n<span class=\"wiki-email\">moc.elpmaxe|a#b\u{fffd}3\u{fffd}a</span></p>",
        );
        assert_eq!(
            render("[a@example.com \n]"),
            "<p><span class=\"wiki-email\">moc.elpmaxe|a#\u{fffd}1\u{fffd}</span></p>",
        );
        assert_eq!(
            render("[a@example.com a\r\nb]"),
            "<p><span class=\"wiki-email\">moc.elpmaxe|a#b\u{fffd}1\u{fffd}a</span></p>",
        );
        assert_eq!(
            render("[a@example.com a\n[[$x$]] b]"),
            "<p><span class=\"wiki-email\">moc.elpmaxe|a#b \u{fffd}4\u{fffd}\u{fffd}1\u{fffd}a</span></p>",
        );
        assert_eq!(
            render("[a@example.com a\nb]\n[c@example.com d\ne]"),
            "<p><span class=\"wiki-email\">moc.elpmaxe|a#b\u{fffd}1\u{fffd}a</span><br />\n<span class=\"wiki-email\">moc.elpmaxe|c#e\u{fffd}3\u{fffd}d</span></p>",
        );
        assert_eq!(
            render("[a@example.com a\nb]\n@@raw@@"),
            "<p><span class=\"wiki-email\">moc.elpmaxe|a#b\u{fffd}2\u{fffd}a</span><br />\n<span style=\"white-space: pre-wrap;\">raw</span></p>",
        );
        assert_eq!(
            render("[!-- x\ny --]\n[a@example.com a\nb]"),
            "<p><span class=\"wiki-email\">moc.elpmaxe|a#b\u{fffd}1\u{fffd}a</span></p>",
        );
        assert_eq!(
            render("[a@example.com あ\nい]"),
            "<p><span class=\"wiki-email\">moc.elpmaxe|a#\u{fffd}\u{fffd}\u{fffd}\u{fffd}1\u{fffd}\u{fffd}\u{fffd}\u{fffd}</span></p>",
        );
        assert_eq!(
            render("||[a@example.com [[$x$]] label]||c||"),
            "<table class=\"wiki-content-table\">\n<tr>\n<td><span class=\"wiki-email\">moc.elpmaxe|a#lebal \u{fffd}9\u{fffd}</span></td>\n<td>c</td>\n</tr>\n</table>",
        );
        let twelve_lines = (0..12)
            .map(|i| format!("l{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            render(&format!("{twelve_lines}\n[a@example.com a\nb]")).contains(
                "<span class=\"wiki-email\">moc.elpmaxe|a#b\u{fffd}31\u{fffd}a</span>"
            ),
        );
        // Negative controls: paragraph break and empty single-space label still decline.
        assert_eq!(
            render("[a@example.com a\n\nb]"),
            "<p>[<span class=\"wiki-email\">moc.elpmaxe|a#moc.elpmaxe|a</span> a</p><p>b]</p>",
        );
        assert_eq!(
            render("[a@example.com ]"),
            "<p>[<span class=\"wiki-email\">moc.elpmaxe|a#moc.elpmaxe|a</span> ]</p>",
        );
    }

    #[test]
    fn wikidot_stray_size_closer_forms_local_path_single_link() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        for (source, expected) in [
            (
                "[[/size]][[size 120%]]",
                "<p>[<a href=\"/size]][[size\">120%</a>]</p>",
            ),
            (
                "x[[/size]][[size 120%]]",
                "<p>x[<a href=\"/size]][[size\">120%</a>]</p>",
            ),
            ("[[/size]] label]", "<p>[<a href=\"/size]]\">label</a></p>"),
            (
                "[[/size]]foo label]",
                "<p>[<a href=\"/size]]foo\">label</a></p>",
            ),
            (
                "[[/size_]][[size 120%]]",
                "<p>[<a href=\"/size_]][[size\">120%</a>]</p>",
            ),
            (
                "[[/SIZE]][[size 120%]]",
                "<p>[<a href=\"/SIZE]][[size\">120%</a>]</p>",
            ),
            (
                "[[size 120%]]a[[/size]][[/size]][[size 120%]]",
                "<p><span style=\"font-size:120%;\">a</span>[<a href=\"/size]][[size\">120%</a>]</p>",
            ),
            (
                "[[size bad]]a[[/size]] label]",
                "<p>[[size bad]]a[<a href=\"/size]]\">label</a></p>",
            ),
            (
                "[[/size]][[size 120%]]x[[/size]]",
                "<p>[[/size]]<span style=\"font-size:120%;\">x</span></p>",
            ),
            (
                "[[size 120%]]a[[/size]] label]",
                "<p><span style=\"font-size:120%;\">a</span> label]</p>",
            ),
        ] {
            assert_eq!(render(source), expected, "{source}");
        }

        let code_html =
            render("[[code]]\n[[size 120%]]\n[[/code]]\n[[/size]][[size 120%]]");
        assert!(
            code_html.contains("[<a href=\"/size]][[size\">120%</a>]"),
            "{code_html}",
        );
    }

    #[test]
    fn wikidot_nonexact_footnote_does_not_shield_single_link_or_tabview() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let mut preprocessed = source.to_owned();
            crate::preprocess_for_layout(&mut preprocessed, settings.layout);
            let tokenization = crate::tokenize(&preprocessed);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        for (source, expected) in [
            (
                "[/a [[FOOTNOTE]]x[[/FOOTNOTE]]",
                "<p><a href=\"/a\">[[FOOTNOTE</a>]x[[/FOOTNOTE]]</p>",
            ),
            (
                "[/a [[Footnote]]x[[/Footnote]]",
                "<p><a href=\"/a\">[[Footnote</a>]x[[/Footnote]]</p>",
            ),
            (
                "[/a [[footnote]]x[[/FOOTNOTE]]",
                "<p><a href=\"/a\">[[footnote</a>]x[[/FOOTNOTE]]</p>",
            ),
            (
                "[/a [[FOOTNOTE]]x[[/footnote]]",
                "<p><a href=\"/a\">[[FOOTNOTE</a>]x[[/footnote]]</p>",
            ),
            (
                "[/a [[footnote ]]x[[/footnote]]",
                "<p><a href=\"/a\">[[footnote</a> ]x[[/footnote]]</p>",
            ),
            (
                "[/a [[FOOTNOTE]]x[[/FOOTNOTE]]]",
                "<p><a href=\"/a\">[[FOOTNOTE</a>]x[[/FOOTNOTE]]]</p>",
            ),
            (
                "[/a label [[FOOTNOTE]]x[[/FOOTNOTE]]",
                "<p><a href=\"/a\">label [[FOOTNOTE</a>]x[[/FOOTNOTE]]</p>",
            ),
        ] {
            assert_eq!(render(source), expected, "{source}");
        }

        let valid = render("[/a [[footnote]]x[[/footnote]]");
        assert!(
            valid.starts_with("<p>[/a<sup class=\"footnoteref\">"),
            "{valid}",
        );
        assert!(valid.contains("class=\"footnotes-footer\""), "{valid}");

        let valid_with_label = render("[/a label [[footnote]]x[[/footnote]]");
        assert!(
            valid_with_label.starts_with("<p>[/a label<sup class=\"footnoteref\">"),
            "{valid_with_label}",
        );
        assert!(
            valid_with_label.contains("class=\"footnotes-footer\""),
            "{valid_with_label}",
        );

        let valid_extra_bracket = render("[/a [[footnote]]]x[[/footnote]]");
        assert!(
            valid_extra_bracket.starts_with("<p>[/a<sup class=\"footnoteref\">"),
            "{valid_extra_bracket}",
        );

        let tabview = render(
            "[[FOOTNOTE]]\n[[tabview]]\n[[tab a]]\nx\n[[/tab]]\n[[/tabview]]\n[[/FOOTNOTE]]",
        );
        assert!(tabview.contains("class=\"yui-navset\""), "{tabview}");
        assert!(!tabview.contains("class=\"footnoteref\""), "{tabview}");
    }

    #[test]
    fn wikidot_described_url_yields_on_unclosed_inline_math_opener_in_label() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        assert_eq!(
            render("[https://example.com pre [[$x post]"),
            "<p>[<a href=\"https://example.com\">https://example.com</a> pre [[$x post]</p>",
        );
        assert_eq!(
            render("[*https://example.com pre [[$x post]"),
            "<p>[<a href=\"https://example.com\" target=\"_blank\">https://example.com</a> pre [[$x post]</p>",
        );
        assert_eq!(
            render("[/page pre [[$x post]"),
            "<p>[/page pre [[$x post]</p>",
        );
        assert_eq!(
            render("[https://example.com pre [[[$x post]"),
            "<p>[<a href=\"https://example.com\">https://example.com</a> pre [[[$x post]</p>",
        );
        assert_eq!(
            render("[https://example.com pre $x post]"),
            "<p><a href=\"https://example.com\">pre $x post</a></p>",
        );
        assert_eq!(
            render("[https://example.com pre [[x post]"),
            "<p><a href=\"https://example.com\">pre [[x post</a></p>",
        );
        assert_eq!(
            render("[https://example.com/[[$x label]"),
            "<p><a href=\"https://example.com/[[$x\">label</a></p>",
        );
    }

    #[test]
    fn wikidot_described_url_yields_on_target_inline_math_closer() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        assert_eq!(
            render("[https://example.com/[[$x$]] label]"),
            "<p>[<a href=\"https://example.com/\">https://example.com/</a><span class=\"math-inline\">$x$</span> label]</p>",
        );
        assert_eq!(
            render("[*https://example.com/[[$x$]] label]"),
            "<p>[<a href=\"https://example.com/\" target=\"_blank\">https://example.com/</a><span class=\"math-inline\">$x$</span> label]</p>",
        );
        assert_eq!(
            render("[/page/[[$x$]] label]"),
            "<p>[/page/<span class=\"math-inline\">$x$</span> label]</p>",
        );
        // REFCORR253 (#681): without an unclosed `[[$` earlier on the same line,
        // described URLs containing `]]` and `$]` / `$]]` are claimed normally.
        assert_eq!(
            render("[https://example.com/a$]] label]"),
            "<p><a href=\"https://example.com/a$]]\">label</a></p>",
        );
        assert_eq!(
            render("[https://example.com/a]] label$]"),
            "<p><a href=\"https://example.com/a]]\">label$</a></p>",
        );
        assert_eq!(
            render("[http://example.com/a]]b foo$]]"),
            "<p><a href=\"http://example.com/a]]b\">foo$</a>]</p>",
        );
        assert_eq!(
            render("[*/a]]b foo$]"),
            "<p><a href=\"/a]]b\" target=\"_blank\">foo$</a></p>",
        );
        // With an unclosed `[[$` earlier on the same line, `$]]` still yields to Mathinline.
        assert_eq!(
            render("[[$ [http://example.com/a]]b foo$]]"),
            "<p><span class=\"math-inline\">$[http://example.com/a]]b foo$</span></p>",
        );
        assert_eq!(
            render("[https://example.com/a$ label]"),
            "<p><a href=\"https://example.com/a$\">label</a></p>",
        );
        assert_eq!(
            render("[https://example.com/a]] label]"),
            "<p><a href=\"https://example.com/a]]\">label</a></p>",
        );
        assert_eq!(
            render("[https://example.com/a]] label$ ]"),
            "<p><a href=\"https://example.com/a]]\">label$</a></p>",
        );
    }

    #[test]
    fn wikidot_described_url_yields_on_earlier_rule_constructs_in_target_or_label() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        assert_eq!(
            render("[https://example.com/[[date 0]] label]"),
            "<p>[<a href=\"https://example.com/\">https://example.com/</a><span class=\"odate time_0\">01 Jan 1970 00:00</span> label]</p>",
        );
        assert_eq!(
            render("[https://example.com pre [[date 0]] post]"),
            "<p>[<a href=\"https://example.com\">https://example.com</a> pre <span class=\"odate time_0\">01 Jan 1970 00:00</span> post]</p>",
        );
        assert_eq!(
            render("[https://example.com/[[span]]x[[/span]] label]"),
            "<p>[<a href=\"https://example.com/\">https://example.com/</a><span>x</span> label]</p>",
        );
        let footnote_html =
            render("[https://example.com/[[footnote]]N[[/footnote]] label]");
        assert!(
            footnote_html.contains(
                "<p>[<a href=\"https://example.com/\">https://example.com/</a><sup class=\"footnoteref\">"
            ),
            "{footnote_html}",
        );
        assert!(footnote_html.contains("label]</p>"), "{footnote_html}");
        assert_eq!(
            render("[/page/[[date 0]] label]"),
            "<p>[/page/<span class=\"odate time_0\">01 Jan 1970 00:00</span> label]</p>",
        );
        assert_eq!(
            render("[https://example.com/a][[date 0]] label]"),
            "<p>[<a href=\"https://example.com/a\">https://example.com/a</a>]<span class=\"odate time_0\">01 Jan 1970 00:00</span> label]</p>",
        );
        assert_eq!(
            render("[https://example.com/[[x]] label]"),
            "<p><a href=\"https://example.com/[[x]]\">label</a></p>",
        );
        assert_eq!(
            render("[https://example.com/[[date]] label]"),
            "<p><a href=\"https://example.com/[[date]]\">label</a></p>",
        );
        assert_eq!(
            render("[https://example.com/[[date notanumber]] label]"),
            "<p><a href=\"https://example.com/[[date\">notanumber</a>] label]</p>",
        );
        assert_eq!(
            render("[https://example.com/[[span]]x label]"),
            "<p><a href=\"https://example.com/[[span]]x\">label</a></p>",
        );
    }

    #[test]
    fn wikidot_single_link_live_parity_for_backslashes_spaces_raw_and_trailing_space() {
        let render = |source: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut source = source.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        // #2721: backslashes normalize to forward slashes in described, star, and relative URLs.
        assert_eq!(
            render(r#"[https://example.com/a\b\c Backslash]"#),
            r#"<p><a href="https://example.com/a/b/c">Backslash</a></p>"#,
        );
        assert_eq!(
            render(r#"[*https://example.com/a\b StarBS]"#),
            r#"<p><a href="https://example.com/a/b" target="_blank">StarBS</a></p>"#,
        );
        assert_eq!(
            render(r#"[/a\b RelBS]"#),
            r#"<p><a href="/a/b">RelBS</a></p>"#,
        );

        // #2722: multiple spaces and tabs in described URL labels collapse to a single space.
        assert_eq!(
            render("[https://example.com   Example  Text ]"),
            r#"<p><a href="https://example.com">Example Text</a></p>"#,
        );
        assert_eq!(
            render("[https://example.com a\tb]"),
            r#"<p><a href="https://example.com">a b</a></p>"#,
        );

        // #2723: @<...>@ angle-raw runs before described URL parsing.
        assert_eq!(
            render("[https://example.com @<<b>raw</b>>@]"),
            r#"<p>[<a href="https://example.com">https://example.com</a> <span style="white-space: pre-wrap;">&lt;b&gt;raw&lt;/b&gt;</span>]</p>"#,
        );

        // #2747: single-bracket link with trailing space inside [[/ code ]] preserves space before ].
        assert_eq!(
            render("[[ code ]]\nhello\n[[/ code ]]"),
            "<p>[[ code ]]<br />\nhello<br />\n[<a href=\"/\">code</a> ]</p>",
        );
    }

    #[test]
    fn wikidot_single_link_discarded_c0_control_only_labels_still_form_links() {
        let render = |source: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut source = source.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        // VT, FF, SOH, BS, FS, and US strip from href and label, while a
        // control-only label still recognizes the bracketed link.
        for ctrl in [
            '\u{000b}', '\u{000c}', '\u{0001}', '\u{0008}', '\u{001c}', '\u{001f}',
        ] {
            assert_eq!(
                render(&format!("[http://a{ctrl} x]")),
                r#"<p><a href="http://a">x</a></p>"#,
                "href control {ctrl:?}",
            );
            assert_eq!(
                render(&format!("[http://a x{ctrl}y]")),
                r#"<p><a href="http://a">xy</a></p>"#,
                "label control {ctrl:?}",
            );
            assert_eq!(
                render(&format!("[http://a {ctrl}]")),
                r#"<p><a href="http://a"></a></p>"#,
                "control-only label {ctrl:?}",
            );
        }

        // Controls: single trailing space without a control still stays literal,
        // double space still forms an empty-label link, and new-tab/non-discarded
        // controls preserve their existing semantics.
        assert_eq!(
            render("[http://a ]"),
            r#"<p>[<a href="http://a">http://a</a> ]</p>"#,
        );
        assert_eq!(render("[http://a  ]"), r#"<p><a href="http://a"></a></p>"#,);
        assert_eq!(
            render("[*http://a \u{000b}]"),
            r#"<p><a href="http://a" target="_blank"></a></p>"#,
        );
        assert_eq!(
            render("[http://a \u{001b}]"),
            "<p><a href=\"http://a\">\u{001b}</a></p>",
        );
        assert_eq!(
            render("[http://a \u{007f}]"),
            "<p><a href=\"http://a\">\u{007f}</a></p>",
        );
    }

    #[test]
    fn wikidot_refcorr75_labeled_link_refused_on_empty_raw_owner() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let mut preprocessed = source.to_owned();
            crate::preprocess_for_layout(&mut preprocessed, settings.layout);
            let tokenization = crate::tokenize(&preprocessed);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let cases = [
            (
                "1104-labeled-link-refused",
                "[http://x/ @@@@x@@]",
                r#"<p>[<a href="http://x/">http://x/</a> x@@]</p>"#,
            ),
            (
                "1104-labeled-link-three-at-closer",
                "[http://x/ @@@@x@@@]",
                r#"<p>[<a href="http://x/">http://x/</a> x@@@]</p>"#,
            ),
            (
                "1104-labeled-link-four-at-closer",
                "[http://x/ @@@@x@@@@]",
                r#"<p>[<a href="http://x/">http://x/</a> x]</p>"#,
            ),
            (
                "1104-described-email-refused",
                "[mailto:a@b.com @@@@x@@]",
                r#"<p>[<a href="mailto:a@b.com">mailto:a@b.com</a> x@@]</p>"#,
            ),
            (
                "control-labeled-link",
                "[http://x/ x]",
                r#"<p><a href="http://x/">x</a></p>"#,
            ),
            (
                "control-unclosed-double-at",
                "[http://x/ @@x]",
                r#"<p><a href="http://x/">@@x</a></p>"#,
            ),
            (
                "control-unclosed-triple-at",
                "[http://x/ @@@x]",
                r#"<p><a href="http://x/">@@@x</a></p>"#,
            ),
        ];

        for (name, source, expected) in cases {
            assert_eq!(render(source), expected, "{name}");
        }
    }

    #[test]
    fn wikidot_described_link_percent_encodes_esc_in_href() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            use crate::render::Render;
            crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body
        };

        for (name, source, expected) in [
            (
                "refcorr109::ak-080_ctrl_url_described_esc",
                "[http://example.com/a\u{1b}b label]",
                "<p><a href=\"http://example.com/a%1Bb\">label</a></p>",
            ),
            (
                "described-esc-new-tab",
                "[*http://example.com/a\u{1b}b label]",
                "<p><a href=\"http://example.com/a%1Bb\" target=\"_blank\">label</a></p>",
            ),
            (
                "control-plain-described",
                "[http://example.com/ab label]",
                "<p><a href=\"http://example.com/ab\">label</a></p>",
            ),
        ] {
            assert_eq!(render(source), expected, "{name}");
        }
    }

    #[test]
    fn wikidot_refcorr257_described_and_double_bracket_links_yield_to_inline_math() {
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            use crate::render::Render;
            crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body
        };

        for (name, source, expected) in [
            (
                "rc257-05",
                "[http://example.com/[[$x y$]] label]",
                r#"<p>[<a href="http://example.com/">http://example.com/</a><span class="math-inline">$x y$</span> label]</p>"#,
            ),
            (
                "rc257-13",
                "[[http://example.com/[[$x$]] label]]",
                r#"<p>[[<a href="http://example.com/">http://example.com/</a><span class="math-inline">$x$</span> label]]</p>"#,
            ),
        ] {
            assert_eq!(render(source), expected, "{name}");
        }
    }

    #[test]
    fn wikidot_block_star_falls_back_to_new_tab_single_link() {
        let render = |input: &str| {
            let mut source = input.to_string();
            use crate::prelude::{Layout, PageInfo, WikitextMode, WikitextSettings};
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            use crate::render::Render;
            crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body
        };

        for (source, expected) in [
            (
                "[[*https://example.com/b New]]",
                r#"<p>[<a href="https://example.com/b" target="_blank">New</a>]</p>"#,
            ),
            (
                "[[*https://example.com/b]]",
                r#"<p>[[<a href="https://example.com/b" target="_blank">https://example.com/b</a>]]</p>"#,
            ),
            (
                "[[*#anchor New]]",
                r##"<p>[<a href="#anchor" target="_blank">New</a>]</p>"##,
            ),
        ] {
            assert_eq!(render(source), expected, "{source}");
        }
    }
}
