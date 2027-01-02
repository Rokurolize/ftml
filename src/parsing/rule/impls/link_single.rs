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
use super::block::blocks::WikidotListRowTail;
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
    if parser.current_slice() == "#" {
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
) -> Result<Option<Elements<'t>>, ParseError> {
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
    let elements = elements_into_vec_with_open_bracket(success.item);
    Ok(Some(Elements::Multiple(elements)))
}

fn normalize_wikidot_interwiki_url<'t>(raw_url: Cow<'t, str>) -> Option<Cow<'t, str>> {
    if wikidot_target_has_discarded_control_in_scheme_prefix(raw_url.as_ref()) {
        return None;
    }
    let url = discard_wikidot_controls(raw_url);
    if url.is_empty()
        || url.len() > MAX_WIKIDOT_SINGLE_LINK_TARGET_BYTES
        || wikidot_link_disposition(&url) != WikidotLinkDisposition::LabelOnly
        || !wikidot_interwiki_source_valid(&url)
        || wikidot_interwiki_path_starts_with_colon(&url)
    {
        return None;
    }
    Some(url)
}

fn elements_into_vec_with_open_bracket<'t>(item: Elements<'t>) -> Vec<Element<'t>> {
    let mut elements = match item {
        Elements::Multiple(elements) => elements,
        Elements::Single(element) => vec![element],
        Elements::None => Vec::new(),
    };
    elements.insert(0, text!("["));
    elements
}

/// How a matched single-bracket link relates to live Wikidot's rule order.
/// Live claims described references (a bracketed URL, anchor, or path with
/// a label) in an early pass, before inline URLs are matched; every other
/// bracket form (interwiki links, page links, label-only fallbacks) is only
/// claimed by later rules, so a glued `[` is consumed by the inline URL
/// match first. The URL rule uses this class to decide whether it stops
/// before a bracket or absorbs the bracket run into the URL.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(super) enum WikidotSingleLinkClass {
    Described,
    Other,
}

pub(super) fn wikidot_single_link_class<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<WikidotSingleLinkClass> {
    let state = parser.get_mutable_state();
    let mut probe = parser.clone();
    let result = match probe.current().token {
        Token::LeftBracket => RULE_LINK_SINGLE.try_consume(&mut probe).ok(),
        Token::LeftBracketAnchor => super::link_anchor::RULE_LINK_ANCHOR
            .try_consume(&mut probe)
            .ok(),
        Token::LeftBracketStar => probe.step().map(|_| ()).ok().and_then(|()| {
            if probe.current_slice() == "#" {
                super::link_anchor::try_consume_wikidot_star_anchor(&mut probe).ok()
            } else {
                try_consume_wikidot_link(&mut probe, Some(AnchorTarget::NewTab)).ok()
            }
        }),
        _ => None,
    };
    drop(probe);
    parser.reset_mutable_state(state);
    result.map(|success| match &success.item {
        Elements::Single(Element::Link {
            ltype: LinkType::Direct | LinkType::Anchor,
            ..
        }) => WikidotSingleLinkClass::Described,
        Elements::Multiple(elements)
            if matches!(
                elements.first(),
                Some(Element::Link {
                    ltype: LinkType::Direct | LinkType::Anchor,
                    ..
                })
            ) =>
        {
            WikidotSingleLinkClass::Described
        }
        _ => WikidotSingleLinkClass::Other,
    })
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
    let start = parser.current().span_start().saturating_sub(1);
    let rest = &source[parser.current().span_start()..];
    let target_raw: String = rest
        .chars()
        .take_while(|&ch| {
            ch != ' ' && ch != '\t' && ch != '\n' && ch != '\r' && ch != ']'
        })
        .collect();
    if wikidot_target_has_discarded_control_inside_scheme_prefix(&target_raw)
        && let Some(end_rel) = rest.find(']')
    {
        let end = parser.current().span_start() + end_rel + 1;
        let mut attempt = parser.clone();
        while attempt.current().span_start() < end {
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
            link: Box::new(LinkLocation::Url(Cow::Owned(expanded))),
            label: Box::new(LinkLabel::Text(trim_cow(label))),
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
        link: Box::new(LinkLocation::Url(url)),
        label: Box::new(LinkLabel::Text(trim_cow(label))),
        target,
    };

    success_elements(element)
}

fn try_consume_wikidot_link<'r, 't>(
    parser: &mut Parser<'r, 't>,
    target: Option<AnchorTarget>,
) -> ParseResult<'r, 't, Elements<'t>> {
    if target.is_none()
        && let Some(elements) = wikidot_described_email_claim(parser)
    {
        return success_elements(elements);
    }

    // PHP's Email rule runs on the raw-substituted source, so a described
    // email whose label holds raw spans is still an email; the raw-forbids
    // check below only governs the link forms proper.
    if target.is_none()
        && let Some(elements) = wikidot_described_email(parser)
    {
        return success_elements(elements);
    }

    if single_link_raw_forbids_link(parser)? {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if let Some(elements) = wikidot_unlabeled_interwiki(parser, target) {
        return success_elements(elements);
    }

    let source = parser.full_text().inner();
    let start = parser.current().span_start().saturating_sub(1);
    let rest = &source[parser.current().span_start()..];
    let target_raw: String = rest
        .chars()
        .take_while(|&ch| {
            ch != ' ' && ch != '\t' && ch != '\n' && ch != '\r' && ch != ']'
        })
        .collect();
    if wikidot_target_has_discarded_control_inside_scheme_prefix(&target_raw)
        && let Some(end_rel) = rest.find(']')
    {
        let end = parser.current().span_start() + end_rel + 1;
        let mut attempt = parser.clone();
        while attempt.current().span_start() < end {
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

fn wikidot_described_email<'r, 't>(parser: &mut Parser<'r, 't>) -> Option<Elements<'t>> {
    if parser.current().token != Token::Email {
        return None;
    }
    let email = cow!(parser.current_slice());

    let mut attempt = parser.clone();
    attempt.step().ok()?;
    if attempt.current().token != Token::Whitespace {
        return None;
    }
    let ws_len = attempt.current_slice().len();
    attempt.step().ok()?;

    if let Some(raw_labelled) = wikidot_described_email_raw_label(parser, &attempt) {
        let WikidotRawLabelledEmail {
            text: label,
            placeholders,
            residual_closer,
            parser: advanced,
        } = raw_labelled;
        // The raw label always holds at least one placeholder marker, so
        // it is never empty and the ordinary path's empty-label gate
        // below cannot apply here.
        debug_assert!(!label.is_empty());
        parser.update(&advanced);
        let element = Element::EmailDescribed {
            email: Box::new(email),
            label: Box::new(Cow::Owned(label)),
            details: crate::tree::EmailDescriptionDetails::new(None, placeholders),
        };
        return Some(if residual_closer.is_empty() {
            Elements::Single(element)
        } else {
            Elements::Multiple(vec![element, text!(residual_closer)])
        });
    }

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
        email: Box::new(email),
        label: Box::new(label),
        details: crate::tree::EmailDescriptionDetails::new(None, newline_placeholders),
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
) -> Result<WikidotDescribedEmailLabel<'t>, ParseError> {
    if wikidot_label_has_complete_owner_with_math(parser, false) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let source = parser.full_text().inner();
    let start = parser.current().span_start();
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
                let end = parser.current().span_start();
                if let Some(buf) = output.as_mut() {
                    buf.push_str(&source[copied_until..end]);
                }
                let residual_closer = &parser.current_slice()[1..];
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
                let math_start = parser.current().span_start();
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
                    copied_until = parser.current().span_start();
                } else {
                    parser.step()?;
                }
            }
            Token::RightMath => {
                // Stray `$]]` without a preceding `[[$` was not tokenized by
                // Mathinline, so Email closes lazily at the first `]`, keeping
                // `$` in the label and leaving the trailing `]` outside.
                let end = parser.current().span_start() + 1;
                if let Some(buf) = output.as_mut() {
                    buf.push_str(&source[copied_until..end]);
                }
                let residual_closer = &parser.current_slice()[2..];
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
                let comment_start = parser.current().span_start();
                let buf = output
                    .get_or_insert_with(|| String::with_capacity(comment_start - start));
                buf.push_str(&source[copied_until..comment_start]);

                let mut comment = parser.clone();
                consume_valid_comment(&mut comment)?;
                parser.update(&comment);
                copied_until = parser.current().span_start();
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
                let nl_start = parser.current().span_start();
                let buf = output
                    .get_or_insert_with(|| String::with_capacity(nl_start - start + 1));
                buf.push_str(&source[copied_until..nl_start]);
                buf.push('\n');
                placeholders.push(WikidotEmailPlaceholder::Newline(nl_start));
                parser.step()?;
                copied_until = parser.current().span_start();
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

#[cfg(test)]
thread_local! {
    static WIKIDOT_EMAIL_PAIR_TOKEN_TOTAL_COMPUTATIONS: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

fn wikidot_pre_iftags_token_count(source: &str) -> usize {
    let bytes = source.as_bytes();
    let has_block = find_ascii_ci(bytes, b"[[code").is_some()
        || find_ascii_ci(bytes, b"[[form]]").is_some()
        || find_ascii_ci(bytes, b"[[module").is_some();
    if !has_block {
        return php_raw_substituted(source).3;
    }
    let mut buf = RewriteBuf::new(source, vec![0u8; source.len()]);
    let code_total = rewrite_code(&mut buf);
    let form_changed = rewrite_form(&mut buf);
    let raw_total = mark_raw_prot_flags(&mut buf);
    let (module_total, module_changed) = rewrite_module(&mut buf, false);
    let form_total = if form_changed {
        buf.orig.iter().filter(|&&o| o == ORIG_FORM_LINE).count()
    } else {
        0
    };
    let tail_raw = if module_changed {
        php_raw_substituted(&buf.cur).3
    } else {
        raw_total
    };
    code_total + form_total + module_total + tail_raw
}

fn wikidot_email_placeholder_indices(
    parser: &Parser<'_, '_>,
    placeholders: &[WikidotEmailPlaceholder],
) -> Vec<usize> {
    let source = parser.full_text().inner();
    let pre_iftags_offset = parser.wikidot_pre_iftags_source().map_or(0, |pre_source| {
        wikidot_pre_iftags_token_count(pre_source)
            .saturating_sub(wikidot_pre_iftags_token_count(source))
    });
    let tokenization = crate::tokenize(source);
    let tokens = tokenization.tokens();

    let (span_size_total, anchor_total) =
        parser.wikidot_email_pair_token_totals().unwrap_or_else(|| {
            #[cfg(test)]
            WIKIDOT_EMAIL_PAIR_TOKEN_TOTAL_COMPUTATIONS
                .with(|computations| computations.set(computations.get() + 1));
            let totals = (
                wikidot_span_size_token_total(tokens, source),
                wikidot_anchor_token_total(tokens, source),
            );
            parser.cache_wikidot_email_pair_token_totals(totals);
            totals
        });

    let mut numbering = WikidotTokenNumbering::new(tokens, source);
    numbering.pass_raw();
    numbering.pass_comment();
    numbering.pass_math_block();
    numbering.pass_equation_reference();
    numbering.pass_horiz();
    if let Some(rewritten) = numbering.block_rewrite() {
        let rewritten_tokens = crate::tokenize(&rewritten.source);
        let mut rewritten_numbering =
            WikidotTokenNumbering::new(rewritten_tokens.tokens(), &rewritten.source);
        rewritten_numbering.pre_list_block_total =
            rewritten.pre_list_block_total + pre_iftags_offset;
        rewritten_numbering.blockquote_total = rewritten.blockquote_total;
        rewritten_numbering.pass_raw();
        rewritten_numbering.pass_comment();
        rewritten_numbering.invalid_math_starts = numbering
            .invalid_math_starts
            .iter()
            .filter_map(|&pos| rewritten.orig_to_new.get(pos).copied())
            .filter(|&pos| pos != usize::MAX)
            .collect();
        rewritten_numbering.invalid_math_starts.sort_unstable();
        rewritten_numbering.pass_math_block();
        rewritten_numbering.pass_equation_reference();
        rewritten_numbering.pass_horiz();
        rewritten_numbering.mark_rewritten_tokens(&rewritten);
        rewritten_numbering.pass_list();
        rewritten_numbering.pass_heading();
        let (eff_span, eff_anchor) = rewritten
            .inline_pair_totals
            .unwrap_or((span_size_total, anchor_total));
        rewritten_numbering.span_size_total = eff_span;
        rewritten_numbering.anchor_total = eff_anchor;
        rewritten_numbering.pass_span_structure();
        let mapped: Vec<WikidotEmailPlaceholder> = placeholders
            .iter()
            .map(|&placeholder| match placeholder {
                WikidotEmailPlaceholder::Newline(pos) => {
                    WikidotEmailPlaceholder::Newline(
                        rewritten
                            .orig_to_new
                            .get(pos)
                            .copied()
                            .unwrap_or(usize::MAX),
                    )
                }
                WikidotEmailPlaceholder::MathInline(pos) => {
                    WikidotEmailPlaceholder::MathInline(
                        rewritten
                            .orig_to_new
                            .get(pos)
                            .copied()
                            .unwrap_or(usize::MAX),
                    )
                }
            })
            .collect();
        return rewritten_numbering.finish(&mapped);
    }
    numbering.pre_list_block_total = pre_iftags_offset;
    numbering.pass_list();
    numbering.pass_heading();
    numbering.span_size_total = span_size_total;
    numbering.anchor_total = anchor_total;
    numbering.pass_span_structure();
    numbering.finish(placeholders)
}

const ORIG_OPAQUE: usize = usize::MAX;
const ORIG_BOUNDARY: usize = usize::MAX - 1;
const ORIG_SCORED_DIV_START: usize = usize::MAX - 2;
const ORIG_SCORED_DIV_END: usize = usize::MAX - 3;
const ORIG_FORM_LINE: usize = usize::MAX - 4;
const ORIG_SCOPED_OPEN: usize = usize::MAX - 5;
const ORIG_SCOPED_CLOSE: usize = usize::MAX - 6;
const ORIG_ANCHOR_NL: usize = usize::MAX - 7;
const ORIG_SCORED_ANCHOR_END: usize = usize::MAX - 8;
const ORIG_TABLEADV_BOUNDARY: usize = usize::MAX - 9;
const ORIG_DIVALIGN_END: usize = usize::MAX - 10;
const ORIG_LITERAL_LIST: usize = usize::MAX - 11;
const FLAG_PROT: u8 = 1;
const FLAG_COMMENT: u8 = 2;
const FLAG_BIB: u8 = 4;
const FLAG_CODE: u8 = 8;
const FLAG_ANCHOR: u8 = 16;
const FLAG_DEFER_ANCHOR: u8 = 32;

struct BlockRewrite {
    source: String,
    orig_to_new: Vec<usize>,
    boundary_offsets: Vec<usize>,
    tableadv_boundary_offsets: Vec<usize>,
    scored_div_starts: Vec<usize>,
    scored_div_ends: Vec<usize>,
    scoped_block_starts: Vec<usize>,
    scoped_block_ends: Vec<usize>,
    anchor_nl_offsets: Vec<usize>,
    scored_anchor_ends: Vec<usize>,
    divalign_ends: Vec<usize>,
    literal_list_markers: Vec<usize>,
    bib_offsets: Vec<usize>,
    pre_list_block_total: usize,
    blockquote_total: usize,
    inline_pair_totals: Option<(usize, usize)>,
}

struct RewriteBuf {
    cur: String,
    orig: Vec<usize>,
    flags: Vec<u8>,
}

impl RewriteBuf {
    fn new(source: &str, flags: Vec<u8>) -> Self {
        let orig = (0..source.len()).collect();
        RewriteBuf {
            cur: source.to_owned(),
            orig,
            flags,
        }
    }

    fn empty_like(&self, extra: usize) -> Self {
        RewriteBuf {
            cur: String::with_capacity(self.cur.len() + extra),
            orig: Vec::with_capacity(self.orig.len() + extra),
            flags: Vec::with_capacity(self.flags.len() + extra),
        }
    }

    fn push_slice(&mut self, src: &RewriteBuf, start: usize, end: usize) {
        self.cur.push_str(&src.cur[start..end]);
        self.orig.extend_from_slice(&src.orig[start..end]);
        self.flags.extend_from_slice(&src.flags[start..end]);
    }

    fn push_slice_with_flag(
        &mut self,
        src: &RewriteBuf,
        start: usize,
        end: usize,
        flag: u8,
    ) {
        self.cur.push_str(&src.cur[start..end]);
        self.orig.extend_from_slice(&src.orig[start..end]);
        self.flags
            .extend(src.flags[start..end].iter().map(|&f| f | flag));
    }

    fn push_synthetic(&mut self, ch: char, orig: usize, prot: bool) {
        self.cur.push(ch);
        self.orig.push(orig);
        self.flags.push(if prot { FLAG_PROT } else { 0 });
    }

    fn push_newlines(&mut self, count: usize) {
        for _ in 0..count {
            self.push_synthetic('\n', ORIG_OPAQUE, false);
        }
    }

    fn push_boundary(&mut self) {
        self.push_synthetic('\x02', ORIG_BOUNDARY, true);
    }

    fn push_tableadv_boundary(&mut self) {
        self.push_synthetic('\x02', ORIG_TABLEADV_BOUNDARY, true);
    }

    fn push_scoped_open(&mut self) {
        self.push_synthetic('\x05', ORIG_SCOPED_OPEN, true);
    }

    fn push_scoped_close(&mut self) {
        self.push_synthetic('\x06', ORIG_SCOPED_CLOSE, true);
    }

    fn push_anchor_tok(&mut self, defer: bool) {
        self.cur.push('\x01');
        self.orig.push(ORIG_OPAQUE);
        self.flags
            .push(FLAG_PROT | FLAG_ANCHOR | if defer { FLAG_DEFER_ANCHOR } else { 0 });
    }

    fn push_scored_anchor_end(&mut self) {
        self.cur.push('\x01');
        self.orig.push(ORIG_SCORED_ANCHOR_END);
        self.flags.push(FLAG_PROT | FLAG_ANCHOR);
    }

    fn push_anchor_nl(&mut self) {
        self.push_synthetic('\x07', ORIG_ANCHOR_NL, true);
    }

    fn truncate_to(&mut self, len: usize) {
        self.cur.truncate(len);
        self.orig.truncate(len);
        self.flags.truncate(len);
    }

    fn pop_byte(&mut self) {
        self.cur.pop();
        self.orig.pop();
        self.flags.pop();
    }
}

fn find_ascii_ci(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|w| w.eq_ignore_ascii_case(needle))
}

fn find_bytes_rev(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).rposition(|w| w == needle)
}

fn is_comment_or_space_only(
    bytes: &[u8],
    flags: &[u8],
    start: usize,
    end: usize,
) -> bool {
    (start..end).all(|idx| {
        matches!(bytes[idx], b' ' | b'\t' | b'\r' | b'\n')
            || (flags[idx] & FLAG_COMMENT) != 0
    })
}

fn bib_def_value_range(
    line: &[u8],
    line_start: usize,
    next_start: usize,
) -> Option<(usize, usize)> {
    if !line.starts_with(b":") {
        return None;
    }
    let mut i = 1usize;
    if i < line.len() && line[i].is_ascii_whitespace() {
        i += 1;
    }
    let label_start = i;
    while i < line.len() && line[i].is_ascii_alphanumeric() {
        i += 1;
    }
    if i == label_start {
        return None;
    }
    if i < line.len() && line[i].is_ascii_whitespace() {
        i += 1;
    }
    if line.get(i) != Some(&b':') {
        return None;
    }
    i += 1;
    if !line.get(i).is_some_and(u8::is_ascii_whitespace) {
        return None;
    }
    i += 1;
    Some((line_start + i, next_start))
}

fn is_pcre_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b'\x0c')
}

fn is_module_name_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'/')
}

fn code_open_end(bytes: &[u8], pos: usize) -> Option<usize> {
    if pos + 8 > bytes.len() || !bytes[pos..pos + 6].eq_ignore_ascii_case(b"[[code") {
        return None;
    }
    if &bytes[pos + 6..pos + 8] == b"]]" {
        return Some(pos + 8);
    }
    if !is_pcre_ws(bytes[pos + 6]) {
        return None;
    }
    let mut i = pos + 7;
    while i + 1 < bytes.len() {
        if bytes[i] == b']' {
            return (bytes[i + 1] == b']').then_some(i + 2);
        }
        i += 1;
    }
    None
}

fn code_close_match(bytes: &[u8], pos: usize) -> Option<usize> {
    if pos + 9 > bytes.len() || !bytes[pos..pos + 9].eq_ignore_ascii_case(b"[[/code]]") {
        return None;
    }
    let after = pos + 9;
    if after == bytes.len() {
        return Some(after);
    }
    is_pcre_ws(bytes[after]).then_some(after + 1)
}

type CodeMemo = std::collections::HashMap<(usize, bool), Option<(usize, usize)>>;

fn code_scan_block(
    bytes: &[u8],
    pos: usize,
    memo: &mut CodeMemo,
) -> Option<(usize, usize)> {
    if let Some(&cached) = memo.get(&(pos, true)) {
        return cached;
    }
    crate::work::record_work(1);
    let body_start = code_open_end(bytes, pos)?;
    if find_ascii_ci(&bytes[body_start..], b"[[/code]]").is_none() {
        memo.insert((pos, true), None);
        return None;
    }
    let found = code_scan_body(bytes, body_start, memo);
    memo.insert((pos, true), found);
    found
}

fn code_scan_body(
    bytes: &[u8],
    start: usize,
    memo: &mut CodeMemo,
) -> Option<(usize, usize)> {
    if let Some(&cached) = memo.get(&(start, false)) {
        return cached;
    }
    let mut pos = start;
    let mut visited = Vec::new();
    let found = loop {
        crate::work::record_work(1);
        if pos != start
            && let Some(&cached) = memo.get(&(pos, false))
        {
            break cached;
        }
        visited.push((pos, false));
        if let Some(close_end) = code_close_match(bytes, pos) {
            break Some((pos, close_end));
        }
        if (pos == 0 || bytes[pos - 1] == b'\n')
            && let Some((_, sub_end)) = code_scan_block(bytes, pos, memo)
            && let Some(rest) = code_scan_body(bytes, sub_end, memo)
        {
            break Some(rest);
        }
        match bytes
            .get(pos + 1..)
            .and_then(|tail| find_bytes(tail, b"[["))
        {
            Some(rel) => pos = pos + 1 + rel,
            None => break None,
        }
    };
    for key in visited {
        memo.insert(key, found);
    }
    found
}

fn rewrite_code(buf: &mut RewriteBuf) -> usize {
    let bytes = buf.cur.as_bytes();
    if find_ascii_ci(bytes, b"[[code").is_none()
        || find_ascii_ci(bytes, b"[[/code]]").is_none()
    {
        return 0;
    }
    let mut memo = CodeMemo::new();
    let mut out = buf.empty_like(16);
    let mut total = 0usize;
    let mut last = 0usize;
    let mut pos = 0usize;
    while let Some(rel) = find_ascii_ci(&bytes[pos..], b"[[code") {
        let cand = pos + rel;
        if cand > 0 && bytes[cand - 1] != b'\n' {
            pos = cand + 1;
            continue;
        }
        let Some((close_start, close_end)) = code_scan_block(bytes, cand, &mut memo)
        else {
            pos = cand + 1;
            continue;
        };
        out.push_slice(buf, last, cand);
        out.push_newlines(2);
        out.cur.push('\x02');
        out.orig.push(ORIG_BOUNDARY);
        out.flags.push(FLAG_PROT | FLAG_CODE);
        let trailer_start = close_start + 9;
        if close_end > trailer_start {
            out.push_slice(buf, trailer_start, close_end);
        }
        total += 1;
        last = close_end;
        pos = close_end;
    }
    if total == 0 {
        return 0;
    }
    out.push_slice(buf, last, bytes.len());
    *buf = out;
    total
}

fn rewrite_form(buf: &mut RewriteBuf) -> bool {
    let bytes = buf.cur.as_bytes();
    if find_ascii_ci(bytes, b"[[form]]").is_none()
        || find_ascii_ci(bytes, b"[[/form]]").is_none()
    {
        return false;
    }
    let mut out = buf.empty_like(16);
    let mut changed = false;
    let mut last = 0usize;
    let mut pos = 0usize;
    while let Some(rel) = find_ascii_ci(&bytes[pos..], b"[[form]]") {
        let cand = pos + rel;
        if cand > 0 && bytes[cand - 1] != b'\n' {
            pos = cand + 1;
            continue;
        }
        let mut after_open = cand + 8;
        while after_open < bytes.len() && is_pcre_ws(bytes[after_open]) {
            after_open += 1;
        }
        if after_open == cand + 8 && bytes.get(cand + 8) != Some(&b'\n') {
            pos = cand + 1;
            continue;
        }
        let has_nl = bytes[cand + 8..after_open].contains(&b'\n');
        if !has_nl {
            pos = cand + 1;
            continue;
        }
        let mut close_scan = after_open;
        let mut close_end = None;
        while let Some(crel) = find_ascii_ci(&bytes[close_scan..], b"\n[[/form]]") {
            let cp = close_scan + crel;
            let ce = cp + 10;
            if ce == bytes.len() || bytes[ce] == b'\n' {
                close_end = Some(ce);
                break;
            }
            close_scan = cp + 1;
        }
        let Some(close_end) = close_end else {
            pos = cand + 1;
            continue;
        };
        out.push_slice(buf, last, cand);
        let nl_count = bytes[cand..close_end]
            .iter()
            .filter(|&&b| b == b'\n')
            .count();
        for idx in 0..=nl_count {
            out.push_synthetic('\x01', ORIG_FORM_LINE, true);
            if idx < nl_count {
                out.push_synthetic('\n', ORIG_OPAQUE, false);
            }
        }
        changed = true;
        last = close_end;
        pos = close_end;
    }
    if !changed {
        return false;
    }
    out.push_slice(buf, last, bytes.len());
    *buf = out;
    true
}

fn module_opener_end(bytes: &[u8], pos: usize, tag: &[u8]) -> Option<usize> {
    if pos + tag.len() + 4 > bytes.len()
        || !bytes[pos..pos + tag.len()].eq_ignore_ascii_case(tag)
    {
        return None;
    }
    let after_tag = pos + tag.len();
    if !is_pcre_ws(bytes[after_tag]) {
        return None;
    }
    let mut i = after_tag + 1;
    while i < bytes.len() && is_pcre_ws(bytes[i]) {
        i += 1;
    }
    let name_start = i;
    while i < bytes.len() && is_module_name_byte(bytes[i]) {
        i += 1;
    }
    if i == name_start {
        return None;
    }
    if bytes.get(i..i + 2) == Some(b"]]" as &[u8]) {
        return Some(i + 2);
    }
    if !bytes.get(i).is_some_and(|&b| is_pcre_ws(b)) {
        return None;
    }
    let rb = find_bytes(&bytes[i..], b"]]")?;
    Some(i + rb + 2)
}

fn module_opener_line_end(bytes: &[u8], pos: usize, tag: &[u8]) -> Option<usize> {
    let open_end = module_opener_end(bytes, pos, tag)?;
    let mut i = open_end;
    while i < bytes.len() && bytes[i] == b' ' {
        i += 1;
    }
    (bytes.get(i) == Some(&b'\n')).then_some(i + 1)
}

fn module654_opener_line_end(bytes: &[u8], pos: usize) -> Option<usize> {
    let open_end = module_opener_end(bytes, pos, b"[[module654")?;
    let mut i = open_end;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    (bytes.get(i) == Some(&b'\n')).then_some(i + 1)
}

fn is_module_protected(flag: u8) -> bool {
    (flag & FLAG_PROT) != 0 && (flag & FLAG_COMMENT) == 0
}

fn mark_raw_prot_flags(buf: &mut RewriteBuf) -> usize {
    let (_, spans, offsets, allocated) = php_raw_substituted(&buf.cur);
    for &(start, end) in &spans {
        let lo = offsets[start].min(buf.flags.len());
        let hi = offsets[end].min(buf.flags.len());
        for flag in &mut buf.flags[lo..hi] {
            *flag |= FLAG_PROT;
        }
    }
    allocated
}

fn find_module_line_closer(
    bytes: &[u8],
    flags: &[u8],
    start: usize,
) -> Option<(usize, usize)> {
    let mut pos = start;
    while let Some(rel) = find_ascii_ci(&bytes[pos..], b"[[/module]]") {
        let cp = pos + rel;
        if cp > start && bytes[cp - 1] == b'\n' && !is_module_protected(flags[cp]) {
            return Some((cp, cp + 11));
        }
        pos = cp + 1;
    }
    None
}

fn has_nested_module_opener(
    bytes: &[u8],
    flags: &[u8],
    start: usize,
    end: usize,
) -> bool {
    let mut pos = start;
    while pos < end {
        let le = find_bytes(&bytes[pos..end], b"\n").map_or(end, |r| pos + r);
        if !is_module_protected(flags[pos])
            && module_opener_end(&bytes[..end], pos, b"[[module").is_some()
        {
            return true;
        }
        pos = le + usize::from(le < end);
    }
    false
}

fn rewrite_module(buf: &mut RewriteBuf, reemit_code_body: bool) -> (usize, bool) {
    if find_ascii_ci(buf.cur.as_bytes(), b"[[module").is_none() {
        return (0, false);
    }
    let mut total = 0usize;
    let mut any_changed = false;
    if find_ascii_ci(buf.cur.as_bytes(), b"[[module654").is_some() {
        let bytes = buf.cur.as_bytes();
        let mut out = buf.empty_like(0);
        let mut last = 0usize;
        let mut pos = 0usize;
        let mut changed = false;
        while pos < bytes.len() {
            let le = find_bytes(&bytes[pos..], b"\n").map_or(bytes.len(), |r| pos + r);
            if !is_module_protected(buf.flags[pos])
                && module_opener_end(bytes, pos, b"[[module654").is_some()
            {
                out.push_slice(buf, last, pos);
                out.cur.push_str("[[module");
                out.orig.extend_from_slice(&buf.orig[pos..pos + 8]);
                out.flags.extend_from_slice(&buf.flags[pos..pos + 8]);
                last = pos + 11;
                changed = true;
            }
            pos = le + usize::from(le < bytes.len());
        }
        if changed {
            out.push_slice(buf, last, bytes.len());
            *buf = out;
            any_changed = true;
        }
    }
    loop {
        let bytes = buf.cur.as_bytes();
        let mut out = buf.empty_like(16);
        let mut last = 0usize;
        let mut pos = 0usize;
        let mut changed = false;
        while pos < bytes.len() {
            let le = find_bytes(&bytes[pos..], b"\n").map_or(bytes.len(), |r| pos + r);
            if !is_module_protected(buf.flags[pos])
                && let Some(body_start) = module_opener_line_end(bytes, pos, b"[[module")
            {
                if let Some((close_start, close_end)) =
                    find_module_line_closer(bytes, &buf.flags, body_start)
                {
                    let raw_body = &bytes[body_start..close_start];
                    let has_code = buf.flags[body_start..close_start]
                        .iter()
                        .any(|&f| (f & FLAG_CODE) != 0);
                    let ws_only = raw_body.iter().all(|&b| is_php_ws(b));
                    if !ws_only
                        && has_nested_module_opener(
                            bytes, &buf.flags, body_start, close_end,
                        )
                    {
                        out.push_slice(buf, last, pos);
                        out.cur.push_str("[[module654");
                        for _ in 0..11 {
                            out.orig.push(ORIG_OPAQUE);
                            out.flags.push(0);
                        }
                        out.push_slice(buf, pos + 8, close_end);
                        last = close_end;
                        pos = close_end;
                        changed = true;
                        continue;
                    }
                    out.push_slice(buf, last, pos);
                    out.push_newlines(2);
                    out.push_boundary();
                    out.push_newlines(2);
                    if ws_only || (has_code && reemit_code_body) {
                        out.push_slice(buf, body_start, close_end);
                    }
                    total += 1;
                    last = close_end;
                    pos = close_end;
                    changed = true;
                    continue;
                }
                out.push_slice(buf, last, pos);
                out.push_newlines(2);
                out.push_boundary();
                out.push_newlines(2);
                total += 1;
                last = body_start;
                pos = body_start;
                changed = true;
                continue;
            }
            pos = le + usize::from(le < bytes.len());
        }
        if !changed {
            break;
        }
        out.push_slice(buf, last, bytes.len());
        *buf = out;
        any_changed = true;
    }
    if find_ascii_ci(buf.cur.as_bytes(), b"[[module654").is_some() {
        let bytes = buf.cur.as_bytes();
        let mut out = buf.empty_like(16);
        let mut last = 0usize;
        let mut pos = 0usize;
        let mut changed = false;
        while pos < bytes.len() {
            let le = find_bytes(&bytes[pos..], b"\n").map_or(bytes.len(), |r| pos + r);
            if !is_module_protected(buf.flags[pos])
                && let Some(body_start) = module654_opener_line_end(bytes, pos)
            {
                let end = find_ascii_ci(&bytes[body_start..], b"[[/module]]")
                    .map_or(body_start, |r| body_start + r + 11);
                out.push_slice(buf, last, pos);
                out.push_newlines(2);
                out.push_boundary();
                out.push_newlines(2);
                total += 1;
                last = end;
                pos = end;
                changed = true;
                continue;
            }
            pos = le + usize::from(le < bytes.len());
        }
        if changed {
            out.push_slice(buf, last, bytes.len());
            *buf = out;
            any_changed = true;
        }
    }
    (total, any_changed)
}

fn is_footnoteblock_ws_nl(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .all(|&b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
}

fn starts_with_scored_list_after_blank_lines(bytes: &[u8]) -> bool {
    let Some(&b'\n') = bytes.first() else {
        return false;
    };
    let mut i = 1usize;
    while i < bytes.len() {
        let mut j = i;
        while j < bytes.len() && matches!(bytes[j], b' ' | b'\t') {
            j += 1;
        }
        if bytes.get(j) == Some(&b'\n') {
            i = j + 1;
            continue;
        }
        break;
    }
    let rest = &bytes[i..];
    if rest.len() < 7 || !rest.starts_with(b"[[") {
        return false;
    }
    let tag = &rest[2..5];
    if !tag.eq_ignore_ascii_case(b"ul_") && !tag.eq_ignore_ascii_case(b"ol_") {
        return false;
    }
    if rest[5..].starts_with(b"]]") {
        return true;
    }
    if !is_php_ws(rest[5]) {
        return false;
    }
    let mut k = 6usize;
    while k + 1 < rest.len() {
        if rest[k] == b']' {
            return rest[k + 1] == b']';
        }
        k += 1;
    }
    false
}

fn find_footnoteblock(buf: &RewriteBuf) -> Option<(usize, usize, usize)> {
    let bytes = buf.cur.as_bytes();
    let mut pos = 0usize;
    while let Some(rel) = find_bytes(&bytes[pos..], b"[[footnoteblock") {
        let cand = pos + rel;
        let after_name = cand + "[[footnoteblock".len();
        if (buf.flags[cand] & FLAG_PROT) == 0 && after_name + 2 <= bytes.len() {
            let fb_end = if &bytes[after_name..after_name + 2] == b"]]" {
                Some(after_name + 2)
            } else if is_php_ws(bytes[after_name]) {
                let mut i = after_name + 1;
                let mut found = None;
                while i + 1 < bytes.len() {
                    if bytes[i] == b']' {
                        found = (bytes[i + 1] == b']').then_some(i + 2);
                        break;
                    }
                    i += 1;
                }
                found
            } else {
                None
            };
            if let Some(fb_end) = fb_end {
                let mut trail_end = fb_end;
                while trail_end < bytes.len() && matches!(bytes[trail_end], b' ' | b'\t')
                {
                    trail_end += 1;
                }
                if trail_end < bytes.len() && bytes[trail_end] != b'\n' {
                    trail_end = fb_end;
                }
                return Some((cand, fb_end, trail_end));
            }
        }
        pos = cand + 1;
    }
    None
}

fn rewrite_footnotes(buf: &mut RewriteBuf) -> (usize, bool) {
    if find_bytes(buf.cur.as_bytes(), b"[[footnote").is_none() {
        return (0, false);
    }
    let bytes = buf.cur.as_bytes();
    let mut body_slices: Vec<(usize, usize)> = Vec::new();
    let mut out = buf.empty_like(16);
    let mut last = 0usize;
    let mut pos = 0usize;
    while let Some(rel) = find_bytes(&bytes[pos..], b"[[footnote]]") {
        let cand = pos + rel;
        if (buf.flags[cand] & FLAG_PROT) != 0 {
            pos = cand + 1;
            continue;
        }
        let body_start = cand + "[[footnote]]".len();
        let mut close_scan = body_start;
        let mut close_pos = None;
        while let Some(crel) = find_bytes(&bytes[close_scan..], b"[[/footnote]]") {
            let cp = close_scan + crel;
            if (buf.flags[cp] & FLAG_PROT) == 0 {
                close_pos = Some(cp);
                break;
            }
            close_scan = cp + 1;
        }
        let Some(close_pos) = close_pos else {
            break;
        };
        let mut match_start = cand;
        while match_start > last && is_php_ws(bytes[match_start - 1]) {
            match_start -= 1;
        }
        let (blo, bhi) = trim_php_ws(bytes, body_start, close_pos);
        body_slices.push((blo, bhi));
        out.push_slice(buf, last, match_start);
        out.push_synthetic('\x01', ORIG_OPAQUE, true);
        last = close_pos + "[[/footnote]]".len();
        pos = last;
    }
    let src_after: &RewriteBuf = if body_slices.is_empty() {
        buf
    } else {
        out.push_slice(buf, last, bytes.len());
        &out
    };
    let after_bytes = src_after.cur.as_bytes();
    let fb = find_footnoteblock(src_after);
    if body_slices.is_empty() {
        let Some((fb_start, fb_end, trail_end)) = fb else {
            return (0, false);
        };
        let at_eof = is_footnoteblock_ws_nl(&after_bytes[trail_end..]);
        let before_scored =
            starts_with_scored_list_after_blank_lines(&after_bytes[trail_end..]);
        let bof_before_scored =
            before_scored && is_footnoteblock_ws_nl(&after_bytes[..fb_start]);
        let mut final_out = src_after.empty_like(0);
        final_out.push_slice(src_after, 0, fb_start);
        if trail_end > fb_end && !at_eof && !bof_before_scored {
            final_out.push_slice(src_after, fb_end, trail_end);
        }
        final_out.push_slice(src_after, trail_end, after_bytes.len());
        *buf = final_out;
        return (0, true);
    }
    let (splice_start, splice_end, keep_trail) = match fb {
        Some((fb_start, fb_end, trail_end)) => {
            let at_eof = is_footnoteblock_ws_nl(&after_bytes[trail_end..]);
            let before_scored =
                starts_with_scored_list_after_blank_lines(&after_bytes[trail_end..]);
            let keep = (trail_end > fb_end && !at_eof && !before_scored)
                .then_some((fb_end, trail_end));
            (fb_start, trail_end, keep)
        }
        None => (after_bytes.len(), after_bytes.len(), None),
    };
    let mut final_out = src_after.empty_like(16 + body_slices.len() * 8);
    final_out.push_slice(src_after, 0, splice_start);
    final_out.push_newlines(1);
    final_out.push_boundary();
    for (blo, bhi) in &body_slices {
        final_out.push_boundary();
        final_out.push_slice(buf, *blo, *bhi);
        final_out.push_newlines(2);
        final_out.push_boundary();
    }
    final_out.push_boundary();
    final_out.push_newlines(1);
    if let Some((tlo, thi)) = keep_trail {
        final_out.push_slice(src_after, tlo, thi);
    }
    final_out.push_slice(src_after, splice_end, after_bytes.len());
    *buf = final_out;
    (2 + 3 * body_slices.len(), true)
}

fn rewrite_bibliography(buf: &mut RewriteBuf) -> usize {
    if find_ascii_ci(buf.cur.as_bytes(), b"[[bibliography").is_none() {
        return 0;
    }
    let bytes = buf.cur.as_bytes();
    let mut pos = 0usize;
    let mut matched = None;
    while pos < bytes.len() {
        let line_end = find_bytes(&bytes[pos..], b"\n").map_or(bytes.len(), |r| pos + r);
        if (buf.flags[pos] & FLAG_PROT) == 0
            && bytes[pos..line_end].starts_with(b"[[bibliography")
        {
            let rest = &bytes[pos + "[[bibliography".len()..line_end];
            let ok_head = rest.starts_with(b"]]")
                || rest
                    .first()
                    .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\r'));
            if ok_head
                && let Some(attr_rel) =
                    find_bytes(&bytes[pos + "[[bibliography".len()..], b"]]")
                && let Some(close_rel) = find_bytes(
                    &bytes[pos + "[[bibliography".len() + attr_rel + 2..],
                    b"[[/bibliography]]",
                )
            {
                let inner_start = pos + "[[bibliography".len() + attr_rel + 2;
                let inner_end = inner_start + close_rel;
                let after_close = inner_end + "[[/bibliography]]".len();
                let mut end = after_close;
                while end < bytes.len() && bytes[end] == b' ' {
                    end += 1;
                }
                if end == bytes.len() || bytes[end] == b'\n' {
                    matched = Some((pos, inner_start, inner_end, end));
                    break;
                }
            }
        }
        pos = line_end + usize::from(line_end < bytes.len());
    }
    let Some((start, inner_start, inner_end, end)) = matched else {
        return 0;
    };
    let mut out = buf.empty_like(16);
    out.push_slice(buf, 0, start);
    out.push_newlines(1);
    out.push_boundary();
    let mut total = 2usize;
    let mut prev: u8 = 0;
    let mut lp = inner_start;
    while lp < inner_end {
        let le = find_bytes(&bytes[lp..inner_end], b"\n").map_or(inner_end, |r| lp + r);
        let next = le + usize::from(le < inner_end);
        let line = &bytes[lp..le];
        if let Some((val_start, val_end)) = bib_def_value_range(line, lp, next) {
            if prev == 2 {
                total += 1;
            }
            total += 2;
            prev = 1;
            out.push_slice_with_flag(buf, val_start, val_end, FLAG_BIB | FLAG_PROT);
            lp = val_end;
            continue;
        }
        if !line.iter().all(|b| b.is_ascii_whitespace()) {
            if prev != 2 {
                total += 1;
            }
            prev = 2;
            out.push_slice_with_flag(buf, lp, le, FLAG_BIB | FLAG_PROT);
        }
        lp = next;
    }
    out.push_boundary();
    out.push_newlines(1);
    out.push_slice(buf, end, buf.cur.len());
    *buf = out;
    total
}

fn has_anchor_pair(bytes: &[u8]) -> bool {
    find_ascii_ci(bytes, b"[[a").is_some() && find_ascii_ci(bytes, b"[[/a]]").is_some()
}

fn anchor_opener_at(bytes: &[u8], flags: &[u8], pos: usize) -> Option<(usize, bool)> {
    let n = bytes.len();
    if pos + 5 > n
        || (flags[pos] & FLAG_PROT) != 0
        || !bytes[pos..pos + 3].eq_ignore_ascii_case(b"[[a")
    {
        return None;
    }
    let scored = bytes[pos + 3] == b'_';
    let after = pos + 3 + usize::from(scored);
    if after + 2 <= n && bytes[after] == b']' && bytes[after + 1] == b']' {
        return Some((after + 2, scored));
    }
    if after + 3 > n || !is_pcre_ws(bytes[after]) {
        return None;
    }
    let mut scan = after + 1;
    if bytes[scan] == b']' {
        return None;
    }
    scan += 1;
    while scan + 1 < n {
        if bytes[scan] == b']' {
            if bytes[scan + 1] == b']' {
                return Some((scan + 2, scored));
            }
            return None;
        }
        scan += 1;
    }
    None
}

fn anchor_find_opener(
    bytes: &[u8],
    flags: &[u8],
    from: usize,
    end: usize,
) -> Option<(usize, usize, bool)> {
    let mut pos = from;
    while pos < end {
        crate::work::record_work(1);
        let rel = find_ascii_ci(&bytes[pos..end], b"[[a")?;
        let cand = pos + rel;
        if let Some((op_end, scored)) = anchor_opener_at(&bytes[..end], flags, cand) {
            return Some((cand, op_end, scored));
        }
        pos = cand + 3;
    }
    None
}

fn anchor_find_close(
    bytes: &[u8],
    flags: &[u8],
    from: usize,
    end: usize,
) -> Option<usize> {
    let mut pos = from;
    while pos < end {
        crate::work::record_work(1);
        let rel = find_ascii_ci(&bytes[pos..end], b"[[/a]]")?;
        let cand = pos + rel;
        if (flags[cand] & FLAG_PROT) == 0 {
            return Some(cand);
        }
        pos = cand + 6;
    }
    None
}

fn anchor_find_tag(
    bytes: &[u8],
    flags: &[u8],
    from: usize,
    end: usize,
) -> Option<(usize, usize, bool)> {
    let op = anchor_find_opener(bytes, flags, from, end);
    let cl = anchor_find_close(bytes, flags, from, end);
    match (op, cl) {
        (Some((op_s, _op_e, _)), Some(cl_s)) if cl_s < op_s => {
            Some((cl_s, cl_s + 6, true))
        }
        (Some((op_s, op_e, _)), _) => Some((op_s, op_e, false)),
        (None, Some(cl_s)) => Some((cl_s, cl_s + 6, true)),
        (None, None) => None,
    }
}

fn anchor_strip_comment_only_lines_tail(out: &mut RewriteBuf) {
    loop {
        let bytes = out.cur.as_bytes();
        let Some(before_nl) = bytes.strip_suffix(b"\n") else {
            break;
        };
        let line_end = before_nl.len();
        let line_start = find_bytes_rev(before_nl, b"\n").map_or(0, |p| p + 1);
        if (line_start..line_end).any(|i| (out.flags[i] & FLAG_COMMENT) != 0)
            && is_comment_or_space_only(bytes, &out.flags, line_start, line_end)
        {
            out.truncate_to(line_start);
            continue;
        }
        break;
    }
}

fn anchor_strip_preceding_indentation(out: &mut RewriteBuf) -> bool {
    let bytes = out.cur.as_bytes();
    let mut start = bytes.len();
    let mut saw_horiz = false;
    while start > 0 {
        if (out.flags[start - 1] & FLAG_COMMENT) != 0 {
            start -= 1;
            continue;
        }
        match bytes[start - 1] {
            b' ' | b'\t' => {
                saw_horiz = true;
                start -= 1;
            }
            b'\n' => start -= 1,
            _ => break,
        }
    }
    if saw_horiz && start < bytes.len() && bytes[start] == b'\n' {
        out.truncate_to(start);
        return true;
    }
    false
}

fn anchor_trailing_nl_after_non_nl(bytes: &[u8], max_count: Option<usize>) -> usize {
    let mut p = bytes.len();
    while p > 0 && bytes[p - 1] == b'\n' {
        p -= 1;
    }
    let count = bytes.len() - p;
    if count == 0 || p == 0 {
        return 0;
    }
    if max_count.is_some_and(|m| count > m) {
        return 0;
    }
    count
}

fn anchor_line_starts_heading(bytes: &[u8]) -> bool {
    let mut i = 0usize;
    while i < bytes.len() && i < 6 && bytes[i] == b'+' {
        i += 1;
    }
    if i == 0 {
        return false;
    }
    if bytes.get(i) == Some(&b'*') {
        i += 1;
    }
    bytes.get(i).is_some_and(|&b| matches!(b, b' ' | b'\t'))
}

fn anchor_is_html_open(rest: &[u8]) -> bool {
    rest.len() >= 8 && rest[..8].eq_ignore_ascii_case(b"[[html]]")
}

fn anchor_is_math_open(rest: &[u8]) -> bool {
    rest.len() >= 7
        && rest[..6].eq_ignore_ascii_case(b"[[math")
        && (is_pcre_ws(rest[6]) || rest[6] == b']')
}

fn anchor_line_starts_pre_block(
    bytes: &[u8],
    orig: &[usize],
    flags: &[u8],
    pos: usize,
    early: bool,
) -> bool {
    if pos >= bytes.len() {
        return false;
    }
    if orig[pos] == ORIG_BOUNDARY || (flags[pos] & FLAG_BIB) != 0 {
        return true;
    }
    let rest = &bytes[pos..];
    if early && (anchor_is_math_open(rest) || anchor_is_html_open(rest)) {
        return true;
    }
    if (rest.len() >= 7 && rest[..7].eq_ignore_ascii_case(b"[[toc]]"))
        || (rest.len() >= 9
            && (rest[..9].eq_ignore_ascii_case(b"[[f<toc]]")
                || rest[..9].eq_ignore_ascii_case(b"[[f>toc]]")))
    {
        return true;
    }
    if anchor_line_starts_heading(rest) {
        return true;
    }
    let gt = rest.iter().take_while(|&&b| b == b'>').count();
    if gt > 0 && rest.get(gt) == Some(&b' ') {
        return true;
    }
    let line_end = find_bytes(rest, b"\n").unwrap_or(rest.len());
    let line = &rest[..line_end];
    let trimmed_end = line
        .iter()
        .rposition(|&b| !matches!(b, b' ' | b'\t'))
        .map_or(0, |p| p + 1);
    let trimmed = &line[..trimmed_end];
    if trimmed.len() >= 4 && trimmed.iter().all(|&b| b == b'-') {
        return true;
    }
    if trimmed.len() >= 4 {
        let mut t = trimmed.len();
        if matches!(trimmed[t - 1], b'>' | b'<') {
            t -= 1;
        }
        if t >= 4 && trimmed[..t].iter().all(|&b| b == b'~') {
            return true;
        }
    }
    false
}

fn anchor_slice_starts_pre_block(
    buf: &RewriteBuf,
    start: usize,
    end: usize,
    require_nl: bool,
    early: bool,
) -> bool {
    let bytes = &buf.cur.as_bytes()[..end];
    let mut p = start;
    while p < end && bytes[p] == b'\n' {
        p += 1;
    }
    if require_nl && p == start {
        return false;
    }
    anchor_line_starts_pre_block(bytes, &buf.orig[..end], &buf.flags[..end], p, early)
}

fn anchor_slice_starts_early_only(buf: &RewriteBuf, start: usize, end: usize) -> bool {
    let bytes = &buf.cur.as_bytes()[..end];
    let mut p = start;
    while p < end && bytes[p] == b'\n' {
        p += 1;
    }
    if p == start || p >= end {
        return false;
    }
    let rest = &bytes[p..];
    (buf.flags[p] & FLAG_CODE) != 0
        || anchor_is_math_open(rest)
        || anchor_is_html_open(rest)
}

fn anchor_slice_ends_pre_block(buf: &RewriteBuf, start: usize, end: usize) -> bool {
    let bytes = &buf.cur.as_bytes()[..end];
    let mut p = end;
    while p > start && bytes[p - 1] == b'\n' {
        p -= 1;
    }
    if p == end {
        return false;
    }
    let ls = find_bytes_rev(&bytes[start..p], b"\n").map_or(start, |rel| start + rel + 1);
    anchor_line_starts_pre_block(bytes, &buf.orig[..end], &buf.flags[..end], ls, false)
}

fn anchor_prev_pre_block_nl(buf: &RewriteBuf) -> Option<usize> {
    let bytes = buf.cur.as_bytes();
    let mut p = bytes.len();
    while p > 0 && bytes[p - 1] == b'\n' {
        p -= 1;
    }
    let nl_count = bytes.len() - p;
    if nl_count == 0 || nl_count > 4 || p == 0 {
        return None;
    }
    if buf.orig[p - 1] == ORIG_BOUNDARY || (buf.flags[p - 1] & FLAG_BIB) != 0 {
        return Some(nl_count);
    }
    let ls = find_bytes_rev(&bytes[..p], b"\n").map_or(0, |rel| rel + 1);
    if anchor_line_starts_pre_block(bytes, &buf.orig, &buf.flags, ls, false) {
        return Some(nl_count);
    }
    None
}

fn anchor_match_div_body(body: &[u8]) -> bool {
    if body.len() < 3 || !body[..3].eq_ignore_ascii_case(b"div") {
        return false;
    }
    let mut i = 3;
    if body.get(i) == Some(&b'_') {
        i += 1;
    }
    if body.get(i).is_some_and(|&b| matches!(b, b' ' | b'\t')) {
        i += 1;
        while i < body.len() && !matches!(body[i], b'\n' | b']') {
            i += 1;
        }
    }
    if !body[i..].starts_with(b"]]") {
        return false;
    }
    i += 2;
    while i < body.len() && matches!(body[i], b' ' | b'\t') {
        i += 1;
    }
    i == body.len() || body[i] == b'\n'
}

fn anchor_skip_nl_ws(bytes: &[u8], pos: usize, max_nl: usize) -> Option<&[u8]> {
    let rest = &bytes[pos..];
    let nl = rest.iter().take_while(|&&b| b == b'\n').count();
    if nl == 0 || nl > max_nl {
        return None;
    }
    let mut p = nl;
    while p < rest.len() && matches!(rest[p], b' ' | b'\t') {
        p += 1;
    }
    Some(&rest[p..])
}

fn anchor_starts_tag_name(body: &[u8], name: &[u8]) -> bool {
    body.len() >= name.len() && body[..name.len()].eq_ignore_ascii_case(name)
}

fn anchor_has_block_opener(bytes: &[u8]) -> bool {
    const OPENERS: &[&[u8]] = &[
        b"table",
        b"div",
        b"ul",
        b"ol",
        b"collapsible",
        b"note",
        b"tabview",
    ];
    let mut pos = 0usize;
    while let Some(rel) = find_bytes(&bytes[pos..], b"[[") {
        let after = &bytes[pos + rel + 2..];
        if OPENERS
            .iter()
            .any(|name| anchor_starts_tag_name(after, name))
        {
            return true;
        }
        pos += rel + 1;
    }
    false
}

fn anchor_body_is_coll_or_note(body: &[u8], allow_close_note: bool) -> bool {
    anchor_starts_tag_name(body, b"collapsible")
        || (allow_close_note && anchor_starts_tag_name(body, b"note"))
}

fn anchor_is_block_tail(bytes: &[u8], pos: usize, allow_two_nl: bool) -> bool {
    let Some(tail) = anchor_skip_nl_ws(bytes, pos, if allow_two_nl { 2 } else { 1 })
    else {
        return false;
    };
    let (body, _is_close) = if let Some(b) = tail.strip_prefix(b"[[/") {
        (b, true)
    } else if let Some(b) = tail.strip_prefix(b"[[") {
        (b, false)
    } else {
        return false;
    };
    if anchor_match_div_body(body) {
        return true;
    }
    body.len() >= 2
        && (body[..2].eq_ignore_ascii_case(b"ul")
            || body[..2].eq_ignore_ascii_case(b"ol")
            || body.starts_with(b"=="))
        || anchor_body_is_coll_or_note(body, true)
        || body
            .first()
            .is_some_and(|&b| matches!(b, b'=' | b'>' | b'<'))
}

fn anchor_is_next_block_after_scored(
    bytes: &[u8],
    pos: usize,
    single_mode: bool,
) -> bool {
    let Some(tail) = anchor_skip_nl_ws(bytes, pos, 2) else {
        return false;
    };
    let (body, is_close) = if let Some(b) = tail.strip_prefix(b"[[/") {
        (b, true)
    } else if let Some(b) = tail.strip_prefix(b"[[") {
        (b, false)
    } else {
        return false;
    };
    let mut is_block = if !single_mode {
        anchor_match_div_body(body)
            || body.len() >= 2
                && (body[..2].eq_ignore_ascii_case(b"ul")
                    || body[..2].eq_ignore_ascii_case(b"ol"))
            || anchor_body_is_coll_or_note(body, !is_close)
    } else if is_close {
        false
    } else {
        anchor_match_div_body(body)
            || body.len() >= 3
                && (body[..3].eq_ignore_ascii_case(b"ul_")
                    || body[..3].eq_ignore_ascii_case(b"ol_"))
            || anchor_body_is_coll_or_note(body, true)
    };
    if !single_mode || !is_block {
        return is_block;
    }
    if tail.len() >= 8 && tail[..8].eq_ignore_ascii_case(b"[[note]]") {
        let after = &tail[8..];
        is_block = after.starts_with(b"\n")
            && !anchor_starts_scored_inline(&after[1..])
            && find_ascii_ci(after, b"[[/note]]").is_some();
    } else if anchor_match_div_body(body) {
        let rb = find_bytes(tail, b"]]").unwrap_or(0) + 2;
        let mut after = &tail[rb..];
        while after.first().is_some_and(|&b| matches!(b, b' ' | b'\t')) {
            after = &after[1..];
        }
        is_block = after.starts_with(b"\n")
            && !anchor_starts_scored_inline(&after[1..])
            && find_ascii_ci(after, b"[[/div]]").is_some();
    }
    is_block
}

fn anchor_starts_scored_inline(bytes: &[u8]) -> bool {
    let Some(body) = bytes.strip_prefix(b"[[") else {
        return false;
    };
    let name_len = if anchor_starts_tag_name(body, b"a_") {
        2
    } else if anchor_starts_tag_name(body, b"span_") {
        5
    } else {
        return false;
    };
    if !body.get(name_len).is_some_and(|&b| is_pcre_ws(b)) {
        return false;
    }
    let Some(next) = body.get(name_len + 1) else {
        return false;
    };
    *next != b']' && find_bytes(&body[name_len + 2..], b"]]").is_some()
}

fn anchor_ends_block_marker(bytes: &[u8]) -> bool {
    let ls = find_bytes_rev(bytes, b"\n").map_or(0, |rel| rel + 1);
    let mut p = ls;
    while p < bytes.len() && matches!(bytes[p], b' ' | b'\t') {
        p += 1;
    }
    let line = &bytes[p..];
    if line.len() >= 2 && matches!(line[0], b'*' | b'#') && line[1] == b' ' {
        return true;
    }
    if line.starts_with(b":")
        && let Some(colon) = find_bytes(&line[1..], b":")
        && colon > 0
        && line.len() > colon + 2
        && matches!(line[colon + 2], b' ' | b'\t')
        && line[colon + 2..].iter().all(|&b| matches!(b, b' ' | b'\t'))
    {
        return true;
    }
    false
}

fn anchor_buf_ends_list_line(bytes: &[u8]) -> bool {
    let ls = find_bytes_rev(bytes, b"\n").map_or(0, |rel| rel + 1);
    let mut p = ls;
    while p < bytes.len() && matches!(bytes[p], b' ' | b'\t') {
        p += 1;
    }
    let line = &bytes[p..];
    line.len() >= 2 && matches!(line[0], b'*' | b'#') && matches!(line[1], b' ' | b'\t')
        || line.starts_with(b":")
            && find_bytes(&line[1..], b":")
                .is_some_and(|colon| line.get(colon + 2) == Some(&b' '))
}

fn rewrite_anchorlink(buf: &mut RewriteBuf) -> (usize, bool) {
    if !has_anchor_pair(buf.cur.as_bytes()) {
        return (0, false);
    }
    let mut total = 0usize;
    let mut changed = false;
    for pass in 0..16usize {
        let bytes = buf.cur.as_bytes();
        let src_len = bytes.len();
        let mut out = buf.empty_like(16);
        let mut cursor = 0usize;
        let mut has_nested_siblings = false;
        let mut pass_changed = false;

        while cursor < src_len {
            let Some((full_start, op_end, scored)) =
                anchor_find_opener(bytes, &buf.flags, cursor, src_len)
            else {
                break;
            };
            let Some(body_end) = anchor_find_close(bytes, &buf.flags, op_end, src_len)
            else {
                break;
            };
            let full_end = body_end + 6;
            out.push_slice(buf, cursor, full_start);
            let body_start = op_end;

            let mut inner_ms: Vec<(usize, usize, bool)> = Vec::new();
            let mut scan = body_start;
            while let Some((in_s, in_e, in_scored)) =
                anchor_find_opener(bytes, &buf.flags, scan, body_end)
            {
                inner_ms.push((in_s, in_e, in_scored));
                scan = in_e;
            }

            if !inner_ms.is_empty() {
                let num_inner = inner_ms.len();
                let mut consumed_parts: Vec<(usize, usize)> = Vec::new();
                let mut consumed_len = 0usize;
                let mut close_count = 0usize;
                let mut scan_off = 0usize;

                while close_count < num_inner {
                    let mut found_close = false;
                    let modes: &[bool] = if close_count == 0 {
                        &[true, false]
                    } else {
                        &[true]
                    };
                    for &balanced_mode in modes {
                        let mut rel_depth = 0usize;
                        let mut saw_sibling = false;
                        let mut tag_off = scan_off;
                        while let Some((tok_pos, tok_end, is_close)) = anchor_find_tag(
                            bytes,
                            &buf.flags,
                            full_end + tag_off,
                            src_len,
                        ) {
                            let _rel_pos = tok_pos - full_end;
                            let rel_end = tok_end - full_end;
                            if is_close {
                                if rel_depth > 0 {
                                    rel_depth -= 1;
                                } else {
                                    consumed_parts.push((full_end + scan_off, tok_pos));
                                    scan_off = rel_end;
                                    consumed_len = scan_off;
                                    close_count += 1;
                                    if saw_sibling {
                                        has_nested_siblings = true;
                                    }
                                    found_close = true;
                                    break;
                                }
                            } else {
                                if balanced_mode || rel_depth == 0 {
                                    rel_depth += 1;
                                }
                                saw_sibling = true;
                            }
                            tag_off = rel_end;
                        }
                        if found_close {
                            break;
                        }
                    }
                    if !found_close {
                        break;
                    }
                }

                let split_count = close_count;
                if split_count > 0 {
                    pass_changed = true;
                    if scored {
                        anchor_strip_comment_only_lines_tail(&mut out);
                        let strip = if !anchor_strip_preceding_indentation(&mut out) {
                            anchor_trailing_nl_after_non_nl(out.cur.as_bytes(), None)
                        } else {
                            0
                        };
                        if strip > 0 {
                            let new_len = out.cur.len() - strip;
                            out.truncate_to(new_len);
                        }
                    }
                    let mut segments: Vec<(usize, usize)> =
                        Vec::with_capacity(split_count + 1);
                    let mut seg_scored: Vec<bool> = Vec::with_capacity(split_count + 1);
                    seg_scored.push(scored);
                    let mut seg_start = body_start;
                    for &(in_pos, in_end, in_sc) in &inner_ms[..split_count] {
                        segments.push((seg_start, in_pos));
                        seg_scored.push(in_sc);
                        seg_start = in_end;
                    }
                    segments.push((seg_start, body_end));

                    let mut defer_outer_close = false;
                    let mut defer_outer_block_line = false;
                    let mut last_seg_end_orig_pos: Option<usize> = None;
                    for (idx, &(mut sb, mut se)) in segments.iter().enumerate() {
                        let seg_is_scored = seg_scored[idx];
                        if seg_is_scored {
                            let mut p = sb;
                            while p < se && matches!(bytes[p], b' ' | b'\t') {
                                p += 1;
                            }
                            if p < se && bytes[p] == b'\n' {
                                while p < se && bytes[p] == b'\n' {
                                    p += 1;
                                }
                                sb = p;
                            }
                        }
                        if idx < split_count
                            && seg_scored[idx + 1]
                            && !anchor_slice_ends_pre_block(buf, sb, se)
                        {
                            let strip =
                                anchor_trailing_nl_after_non_nl(&bytes[sb..se], Some(2));
                            if strip > 0 {
                                se -= strip;
                            } else if se > sb
                                && se - sb <= 2
                                && bytes[sb..se].iter().all(|&b| b == b'\n')
                            {
                                se = sb;
                            }
                        }
                        if idx == split_count
                            && scored
                            && se > sb
                            && bytes[se - 1] == b'\n'
                        {
                            se -= 1;
                        }
                        let mut seg_defer_close =
                            scored && idx == 0 && !seg_scored[split_count];
                        if !scored && idx == 0 && anchor_ends_block_marker(&bytes[sb..se])
                        {
                            seg_defer_close = true;
                            defer_outer_block_line = true;
                        }
                        let mut seg_lead_space = false;
                        let mut seg_trail_range = (se, se);
                        if seg_defer_close {
                            if scored
                                && bytes[sb..se]
                                    .iter()
                                    .all(|&b| matches!(b, b' ' | b'\t'))
                            {
                                se = sb;
                            }
                        } else if idx < split_count
                            && bytes[sb..se]
                                .last()
                                .is_some_and(|&b| matches!(b, b' ' | b'\t'))
                        {
                            let mut ts = se;
                            while ts > sb && matches!(bytes[ts - 1], b' ' | b'\t') {
                                ts -= 1;
                            }
                            seg_trail_range = (ts, se);
                            se = ts;
                            if sb == se {
                                if !seg_is_scored && idx == 0 {
                                    let prev = out.cur.as_bytes().last().copied();
                                    if prev.is_some_and(|b| {
                                        !matches!(b, b'\n' | b' ' | b'\t')
                                    }) {
                                        seg_lead_space = true;
                                    }
                                }
                                seg_trail_range = (se, se);
                            }
                        }
                        if seg_lead_space {
                            out.push_synthetic(' ', ORIG_OPAQUE, false);
                        }
                        out.push_anchor_tok(false);
                        total += 1;
                        out.push_slice(buf, sb, se);
                        if seg_defer_close {
                            defer_outer_close = true;
                        } else {
                            last_seg_end_orig_pos = Some(out.orig.len());
                            if seg_is_scored {
                                out.push_scored_anchor_end();
                            } else {
                                out.push_anchor_tok(false);
                            }
                            total += 1;
                        }
                        out.push_slice(buf, seg_trail_range.0, seg_trail_range.1);
                    }

                    let last_seg_scored = seg_scored[split_count];
                    let mut owned_parts: Vec<RewriteBuf> = consumed_parts
                        .iter()
                        .map(|&(ps, pe)| {
                            let mut pb = RewriteBuf {
                                cur: String::with_capacity(pe - ps),
                                orig: Vec::with_capacity(pe - ps),
                                flags: Vec::with_capacity(pe - ps),
                            };
                            pb.push_slice(buf, ps, pe);
                            pb
                        })
                        .collect();
                    let num_parts = owned_parts.len();
                    let mut emit_consumed = RewriteBuf {
                        cur: String::with_capacity(consumed_len),
                        orig: Vec::with_capacity(consumed_len),
                        flags: Vec::with_capacity(consumed_len),
                    };
                    let mut has_unscored_inter_break = false;
                    for ci in 0..num_parts {
                        let mut pstart = 0usize;
                        if ci > 0
                            && seg_scored[split_count - ci]
                            && owned_parts[ci].cur.starts_with('\n')
                            && !owned_parts[ci].cur.starts_with("\n\n")
                        {
                            pstart = 1;
                        }
                        let mut pend = owned_parts[ci].cur.len();
                        let mut add_nl = false;
                        if ci + 1 < num_parts {
                            let inter_scored = seg_scored[split_count - 1 - ci];
                            let part_ends_pre = anchor_slice_ends_pre_block(
                                &owned_parts[ci],
                                pstart,
                                pend,
                            );
                            let next_starts_pre = anchor_slice_starts_pre_block(
                                &owned_parts[ci + 1],
                                0,
                                owned_parts[ci + 1].cur.len(),
                                true,
                                false,
                            );
                            let pbytes = owned_parts[ci].cur.as_bytes();
                            let ends_single_nl = pend > pstart
                                && pbytes[pend - 1] == b'\n'
                                && (pend == pstart + 1 || pbytes[pend - 2] != b'\n');
                            if inter_scored && ends_single_nl && !part_ends_pre {
                                pend -= 1;
                            } else if !inter_scored
                                && pend > pstart
                                && pbytes[pend - 1] == b'\n'
                                && (part_ends_pre || ends_single_nl)
                                && owned_parts[ci + 1].cur.starts_with('\n')
                            {
                                if part_ends_pre {
                                    if !next_starts_pre
                                        && !anchor_is_block_tail(
                                            owned_parts[ci + 1].cur.as_bytes(),
                                            0,
                                            false,
                                        )
                                    {
                                        add_nl = true;
                                        let mut trimmed_next = RewriteBuf {
                                            cur: String::with_capacity(
                                                owned_parts[ci + 1].cur.len() - 1,
                                            ),
                                            orig: Vec::with_capacity(
                                                owned_parts[ci + 1].cur.len() - 1,
                                            ),
                                            flags: Vec::with_capacity(
                                                owned_parts[ci + 1].cur.len() - 1,
                                            ),
                                        };
                                        trimmed_next.push_slice(
                                            &owned_parts[ci + 1],
                                            1,
                                            owned_parts[ci + 1].cur.len(),
                                        );
                                        owned_parts[ci + 1] = trimmed_next;
                                        has_unscored_inter_break = true;
                                    }
                                } else {
                                    pend -= 1;
                                    add_nl = true;
                                    has_unscored_inter_break = true;
                                }
                            }
                        }
                        emit_consumed.push_slice(&owned_parts[ci], pstart, pend);
                        if add_nl {
                            emit_consumed.push_anchor_nl();
                            total += 1;
                        }
                    }

                    let mut ec_start = 0usize;
                    let mut ec_end = emit_consumed.cur.len();
                    let mut consumed_ends_with_block = false;
                    let mut consumed_starts_block = false;
                    let mut next_pos = full_end + consumed_len;

                    if last_seg_scored {
                        let consumed_starts_early = anchor_slice_starts_pre_block(
                            &emit_consumed,
                            ec_start,
                            ec_end,
                            false,
                            true,
                        );
                        consumed_starts_block = consumed_starts_early
                            || anchor_is_block_tail(
                                &emit_consumed.cur.as_bytes()[..ec_end],
                                ec_start,
                                true,
                            );
                        let has_unsplit_inner = num_inner > split_count;
                        if scored && !consumed_starts_block && !has_unsplit_inner {
                            let ecb = &emit_consumed.cur.as_bytes()[ec_start..ec_end];
                            let nl = ecb.iter().take_while(|&&b| b == b'\n').count();
                            if matches!(nl, 1 | 2) && nl < ecb.len() {
                                ec_start += nl;
                            }
                        }
                        if anchor_slice_ends_pre_block(&emit_consumed, ec_start, ec_end) {
                            consumed_ends_with_block = true;
                        } else {
                            let ecb = emit_consumed.cur.as_bytes();
                            while ec_end > ec_start
                                && matches!(ecb[ec_end - 1], b' ' | b'\t' | b'\n')
                            {
                                ec_end -= 1;
                            }
                            if ec_end >= ec_start + 2
                                && ecb[ec_end - 2..ec_end] == *b" _"
                                && (emit_consumed.flags[ec_end - 2] & FLAG_PROT) == 0
                            {
                                total += 1;
                            }
                        }
                    } else if scored {
                        let consumed_starts_early = anchor_slice_starts_early_only(
                            &emit_consumed,
                            ec_start,
                            ec_end,
                        );
                        if consumed_starts_early {
                            let ecb = emit_consumed.cur.as_bytes();
                            while ec_start < ec_end && ecb[ec_start] == b'\n' {
                                ec_start += 1;
                            }
                        }
                        let consumed_starts_pre = !consumed_starts_early
                            && anchor_slice_starts_pre_block(
                                &emit_consumed,
                                ec_start,
                                ec_end,
                                true,
                                false,
                            );
                        consumed_starts_block = consumed_starts_pre
                            || (!consumed_starts_early
                                && anchor_is_block_tail(
                                    &emit_consumed.cur.as_bytes()[..ec_end],
                                    ec_start,
                                    true,
                                ));
                        if (consumed_starts_early || consumed_starts_block)
                            && let Some(pos) = last_seg_end_orig_pos
                        {
                            out.orig[pos] = ORIG_SCORED_ANCHOR_END;
                        }
                        if emit_consumed.cur.as_bytes()[ec_start..ec_end]
                            .ends_with(b" _\n")
                            && (emit_consumed.flags[ec_end - 2] & FLAG_PROT) == 0
                        {
                            emit_consumed.truncate_to(ec_end - 1);
                            emit_consumed.push_anchor_nl();
                            ec_end = emit_consumed.cur.len();
                            total += 1;
                        }
                        if !consumed_starts_early {
                            let ecb = &emit_consumed.cur.as_bytes()[ec_start..ec_end];
                            let nl = ecb.iter().take_while(|&&b| b == b'\n').count();
                            if matches!(nl, 1 | 2) && nl < ecb.len() {
                                ec_start += nl;
                            }
                        }
                        if ec_end > ec_start
                            && emit_consumed.cur.as_bytes()[ec_end - 1] == b'\n'
                        {
                            let only_nl = emit_consumed.cur.as_bytes()[ec_start..ec_end]
                                .iter()
                                .all(|&b| b == b'\n');
                            if only_nl {
                                ec_end = ec_start;
                            } else if anchor_slice_ends_pre_block(
                                &emit_consumed,
                                ec_start,
                                ec_end,
                            ) {
                                let after_starts_pre = anchor_slice_starts_pre_block(
                                    buf, next_pos, src_len, true, false,
                                );
                                if next_pos < src_len
                                    && bytes[next_pos] == b'\n'
                                    && (next_pos + 1 >= src_len
                                        || bytes[next_pos + 1] != b'\n')
                                    && !after_starts_pre
                                    && !anchor_is_block_tail(bytes, next_pos, false)
                                {
                                    emit_consumed.truncate_to(ec_end);
                                    emit_consumed.push_anchor_nl();
                                    ec_end = emit_consumed.cur.len();
                                    total += 1;
                                    next_pos += 1;
                                }
                            }
                        }
                    }

                    let mut emit_replace_last_nl = false;
                    let next_is_pre = anchor_slice_starts_pre_block(
                        buf, next_pos, src_len, true, false,
                    );
                    if !scored && !last_seg_scored && ec_end > ec_start {
                        let ecb = &emit_consumed.cur.as_bytes()[ec_start..ec_end];
                        let before_nl = ecb.strip_suffix(b"\n");
                        let ends_single_nl =
                            before_nl.is_some_and(|rest| !rest.ends_with(b"\n"));
                        if before_nl.is_some()
                            && next_pos < src_len
                            && bytes[next_pos] == b'\n'
                            && (next_pos + 1 >= src_len || bytes[next_pos + 1] != b'\n')
                            && anchor_slice_ends_pre_block(
                                &emit_consumed,
                                ec_start,
                                ec_end,
                            )
                            && !next_is_pre
                            && !anchor_is_block_tail(bytes, next_pos, false)
                        {
                            emit_consumed.truncate_to(ec_end);
                            emit_consumed.push_anchor_nl();
                            ec_end = emit_consumed.cur.len();
                            total += 1;
                            next_pos += 1;
                        } else if !defer_outer_block_line
                            && ends_single_nl
                            && ((next_pos < src_len
                                && bytes[next_pos] == b'\n'
                                && (next_pos + 1 >= src_len
                                    || bytes[next_pos + 1] != b'\n'
                                    || !anchor_buf_ends_list_line(out.cur.as_bytes())
                                    || before_nl.is_some_and(|r| r.contains(&b'\n'))))
                                || bytes[next_pos..].iter().all(|&b| b == b'\n'))
                        {
                            emit_replace_last_nl = true;
                        }
                    }

                    let emit_len = ec_end - ec_start;
                    if emit_replace_last_nl {
                        out.push_slice(&emit_consumed, ec_start, ec_end - 1);
                        out.push_anchor_nl();
                        total += 1;
                    } else {
                        out.push_slice(&emit_consumed, ec_start, ec_end);
                    }
                    if defer_outer_close {
                        let rest = &bytes[next_pos..];
                        let nl = rest.iter().take_while(|&&b| b == b'\n').count();
                        if scored
                            && (rest[nl..].starts_with(b"||")
                                || find_ascii_ci(
                                    &emit_consumed.cur.as_bytes()[ec_start..ec_end],
                                    b"[[div_",
                                )
                                .is_some())
                        {
                            out.push_scored_anchor_end();
                        } else {
                            out.push_anchor_tok(true);
                        }
                        total += 1;
                    }
                    if !defer_outer_close && scored && emit_len > 0 {
                        let body_bytes = &bytes[body_start..body_end];
                        let has_block_in_body =
                            last_seg_scored && anchor_has_block_opener(body_bytes);
                        if has_unscored_inter_break
                            || consumed_ends_with_block
                            || has_block_in_body
                        {
                            out.push_scored_anchor_end();
                            total += 1;
                        }
                    } else if !scored
                        && last_seg_scored
                        && emit_len > 0
                        && (consumed_ends_with_block || consumed_starts_block)
                    {
                        out.push_anchor_tok(false);
                        total += 1;
                    }

                    if last_seg_scored {
                        let mut next_is_block =
                            anchor_is_next_block_after_scored(bytes, next_pos, false);
                        if next_is_block {
                            let rest = &bytes[next_pos..];
                            let nl = rest.iter().take_while(|&&b| b == b'\n').count();
                            let mut p = nl;
                            while p < rest.len() && matches!(rest[p], b' ' | b'\t') {
                                p += 1;
                            }
                            if rest[p..].len() >= 8
                                && rest[p..p + 8].eq_ignore_ascii_case(b"[[/div]]")
                            {
                                let out_b = out.cur.as_bytes();
                                let ls =
                                    find_bytes_rev(out_b, b"\n").map_or(0, |r| r + 1);
                                if find_ascii_ci(&out_b[ls..], b"[[div").is_some() {
                                    next_is_block = false;
                                }
                            }
                        }
                        if !next_is_block {
                            let rest = &bytes[next_pos..];
                            let nl = rest.iter().take_while(|&&b| b == b'\n').count();
                            if (matches!(nl, 1 | 2)
                                && (nl == rest.len() || rest[nl] != b'\n'))
                                || (matches!(nl, 1..=4)
                                    && anchor_slice_starts_pre_block(
                                        buf, next_pos, src_len, true, true,
                                    ))
                            {
                                next_pos += nl;
                            }
                        }
                    } else if scored
                        && emit_len == 0
                        && bytes[next_pos..].starts_with(b"\n")
                        && anchor_starts_scored_inline(&bytes[next_pos + 1..])
                    {
                        next_pos += 1;
                    }
                    cursor = next_pos;
                    continue;
                }
            }

            pass_changed = true;
            let mut sb = body_start;
            let mut se = body_end;
            if scored {
                let mut prev_is_anchor = false;
                {
                    let ob = out.cur.as_bytes();
                    let mut p = ob.len();
                    while p > 0 && ob[p - 1] == b'\n' {
                        p -= 1;
                    }
                    if ob.len() - p >= 1
                        && ob.len() - p <= 2
                        && p > 0
                        && (out.flags[p - 1] & FLAG_ANCHOR) != 0
                        && (out.flags[p - 1] & FLAG_DEFER_ANCHOR) == 0
                    {
                        prev_is_anchor = true;
                    }
                }
                anchor_strip_comment_only_lines_tail(&mut out);
                if let Some(nl_count) = anchor_prev_pre_block_nl(&out) {
                    let new_len = out.cur.len() - nl_count;
                    out.truncate_to(new_len);
                } else if !prev_is_anchor && !anchor_strip_preceding_indentation(&mut out)
                {
                    let strip =
                        anchor_trailing_nl_after_non_nl(out.cur.as_bytes(), Some(2));
                    if strip > 0 {
                        let new_len = out.cur.len() - strip;
                        out.truncate_to(new_len);
                    }
                }
                let mut p = sb;
                let mut lead_saw_nl = false;
                while p < se {
                    if (buf.flags[p] & FLAG_COMMENT) != 0 {
                        p += 1;
                    } else if bytes[p] == b'\n' {
                        lead_saw_nl = true;
                        p += 1;
                    } else if matches!(bytes[p], b' ' | b'\t') {
                        p += 1;
                    } else {
                        break;
                    }
                }
                if lead_saw_nl {
                    let mut last_nl = p;
                    while last_nl > sb
                        && ((buf.flags[last_nl - 1] & FLAG_COMMENT) != 0
                            || bytes[last_nl - 1] != b'\n')
                    {
                        last_nl -= 1;
                    }
                    sb = last_nl;
                }
                let mut tp = se;
                let mut trail_saw_nl = false;
                while tp > sb {
                    if (buf.flags[tp - 1] & FLAG_COMMENT) != 0 {
                        tp -= 1;
                    } else if bytes[tp - 1] == b'\n' {
                        trail_saw_nl = true;
                        tp -= 1;
                    } else if matches!(bytes[tp - 1], b' ' | b'\t') {
                        tp -= 1;
                    } else {
                        break;
                    }
                }
                if trail_saw_nl {
                    se = tp;
                }
            }

            let mut next_pos = full_end;
            let mut next_is_coll_or_note = false;
            if scored {
                let next_is_block =
                    anchor_is_next_block_after_scored(bytes, full_end, true);
                if next_is_block {
                    let rest = &bytes[full_end..];
                    let nl = rest.iter().take_while(|&&b| b == b'\n').count();
                    let mut p = nl;
                    while p < rest.len() && matches!(rest[p], b' ' | b'\t') {
                        p += 1;
                    }
                    let tail = &rest[p + 2..];
                    next_is_coll_or_note = (anchor_starts_tag_name(tail, b"collapsible")
                        && matches!(
                            tail.get(11),
                            Some(b' ' | b'\t' | b'\n' | b']') | None
                        ))
                        || (anchor_starts_tag_name(tail, b"note")
                            && matches!(
                                tail.get(4),
                                Some(b' ' | b'\t' | b'\n' | b']') | None
                            ));
                }
                let in_list_line = anchor_buf_ends_list_line(out.cur.as_bytes());
                let sib_inside_deferred = pass > 0
                    && (full_end..src_len)
                        .any(|k| (buf.flags[k] & FLAG_DEFER_ANCHOR) != 0);
                if (pass == 0 || !in_list_line || sib_inside_deferred) && !next_is_block {
                    let rest = &bytes[full_end..];
                    let nl = rest.iter().take_while(|&&b| b == b'\n').count();
                    let take = if pass == 0 {
                        if nl > 0 && (nl == rest.len() || rest[nl] != b'\n') {
                            nl
                        } else {
                            0
                        }
                    } else if sib_inside_deferred {
                        if matches!(nl, 1 | 2) && nl < rest.len() {
                            nl
                        } else {
                            0
                        }
                    } else if nl == 1 && nl < rest.len() {
                        1
                    } else {
                        0
                    };
                    if take > 0 {
                        next_pos += take;
                    } else if (pass == 0 || !in_list_line)
                        && matches!(nl, 1..=4)
                        && anchor_slice_starts_pre_block(
                            buf, full_end, src_len, true, true,
                        )
                    {
                        next_pos += nl;
                    } else if pass == 0
                        && rest.iter().all(|&b| matches!(b, b' ' | b'\t' | b'\n'))
                        && rest.iter().any(|&b| matches!(b, b' ' | b'\t'))
                    {
                        next_pos = src_len;
                    }
                }
            }

            out.push_anchor_tok(false);
            total += 1;
            out.push_slice(buf, sb, se);
            if scored && (pass == 0 || next_is_coll_or_note) {
                out.push_scored_anchor_end();
            } else {
                out.push_anchor_tok(false);
            }
            total += 1;
            cursor = next_pos;
        }

        if pass_changed {
            out.push_slice(buf, cursor, src_len);
            *buf = out;
            changed = true;
        }
        if !has_nested_siblings {
            break;
        }
    }
    (total, changed)
}

fn div_opener_closes_inline_span_or_size(
    bytes: &[u8],
    flags: &[u8],
    attr_start: usize,
    attr_end: usize,
) -> bool {
    let Some(lb_rel) = find_bytes_rev(&bytes[attr_start..attr_end], b"[[") else {
        return false;
    };
    let lb = attr_start + lb_rel;
    if (flags[lb] & FLAG_PROT) != 0 {
        return false;
    }
    let body = &bytes[lb + 2..attr_end];
    if let Some(close_name) = body.strip_prefix(b"/") {
        if close_name.eq_ignore_ascii_case(b"span") {
            return find_ascii_ci(&bytes[..lb], b"[[span").is_some();
        }
        if close_name.eq_ignore_ascii_case(b"size") {
            return find_ascii_ci(&bytes[..lb], b"[[size").is_some();
        }
        return false;
    }
    if anchor_starts_tag_name(body, b"span")
        && (body.len() == 4
            || body.get(4) == Some(&b'_') && (body.len() == 5 || is_pcre_ws(body[5]))
            || is_pcre_ws(body[4]))
    {
        return find_ascii_ci(&bytes[attr_end + 2..], b"[[/span]]").is_some();
    }
    if anchor_starts_tag_name(body, b"size")
        && (body.len() == 4
            || body.get(4) == Some(&b'_') && (body.len() == 5 || is_pcre_ws(body[5]))
            || is_pcre_ws(body[4]))
    {
        return find_ascii_ci(&bytes[attr_end + 2..], b"[[/size]]").is_some();
    }
    false
}

fn rewrite_math_for_anchor(buf: &mut RewriteBuf) -> usize {
    let bytes = buf.cur.as_bytes();
    if find_ascii_ci(bytes, b"[[math").is_none()
        || find_ascii_ci(bytes, b"[[/math]]").is_none()
    {
        return 0;
    }
    let mut out = buf.empty_like(16);
    let mut total = 0usize;
    let mut last = 0usize;
    let mut pos = 0usize;
    while pos < bytes.len() {
        let Some(rel) = find_ascii_ci(&bytes[pos..], b"[[math") else {
            break;
        };
        let op = pos + rel;
        if (buf.flags[op] & FLAG_PROT) != 0 {
            pos = op + 6;
            continue;
        }
        let after = op + 6;
        let head_end = if bytes[after..].starts_with(b"]]") {
            after + 2
        } else {
            pos = after;
            continue;
        };
        let Some(cl_rel) = find_ascii_ci(&bytes[head_end..], b"[[/math]]") else {
            break;
        };
        let close_end = head_end + cl_rel + 9;
        let match_start = op - usize::from(op > last && bytes[op - 1] == b'\n');
        out.push_slice(buf, last, match_start);
        out.push_newlines(2);
        out.push_boundary();
        out.push_newlines(2);
        total += 1;
        last = close_end;
        pos = close_end;
    }
    if total == 0 {
        return 0;
    }
    out.push_slice(buf, last, bytes.len());
    *buf = out;
    total
}

fn rewrite_heading_toc_for_anchor(buf: &mut RewriteBuf) -> usize {
    let bytes = buf.cur.as_bytes();
    let mut heading_count = 0usize;
    let mut has_target = false;
    let mut ls = 0usize;
    while ls < bytes.len() {
        let le = find_bytes(&bytes[ls..], b"\n").map_or(bytes.len(), |r| ls + r);
        if (buf.flags[ls] & FLAG_PROT) == 0 {
            let line = &bytes[ls..le];
            if anchor_line_starts_heading(line) {
                heading_count += 1;
                has_target = true;
            } else if line.len() >= 7 && line[..7].eq_ignore_ascii_case(b"[[toc]]")
                || line.len() >= 9
                    && (line[..9].eq_ignore_ascii_case(b"[[f<toc]]")
                        || line[..9].eq_ignore_ascii_case(b"[[f>toc]]"))
            {
                has_target = true;
            }
        }
        ls = le + usize::from(le < bytes.len());
    }
    if !has_target {
        return 0;
    }
    let mut out = buf.empty_like(32);
    let mut total = 0usize;
    let mut pos = 0usize;
    while pos < bytes.len() {
        let le = find_bytes(&bytes[pos..], b"\n").map_or(bytes.len(), |r| pos + r);
        let next = le + usize::from(le < bytes.len());
        if (buf.flags[pos] & FLAG_PROT) == 0 {
            let line = &bytes[pos..le];
            if anchor_line_starts_heading(line) {
                let mut i = 0usize;
                while i < line.len() && i < 6 && line[i] == b'+' {
                    i += 1;
                }
                if line.get(i) == Some(&b'*') {
                    i += 1;
                }
                while i < line.len() && matches!(line[i], b' ' | b'\t') {
                    i += 1;
                }
                let mut end = line.len();
                while end > i && matches!(line[end - 1], b' ' | b'\t') {
                    end -= 1;
                }
                if end > i {
                    out.push_newlines(2);
                    out.push_boundary();
                    out.push_slice(buf, pos + i, pos + end);
                    out.push_boundary();
                    out.push_newlines(2);
                    total += 2;
                    pos = next;
                    continue;
                }
            }
            let toc_len = if line.len() >= 7 && line[..7].eq_ignore_ascii_case(b"[[toc]]")
            {
                7
            } else if line.len() >= 9
                && (line[..9].eq_ignore_ascii_case(b"[[f<toc]]")
                    || line[..9].eq_ignore_ascii_case(b"[[f>toc]]"))
            {
                9
            } else {
                0
            };
            if toc_len > 0 && line[toc_len..].iter().all(|&b| matches!(b, b' ' | b'\t')) {
                out.push_newlines(2);
                out.push_boundary();
                out.push_newlines(2);
                total += 2 + 2 * heading_count;
                pos = next;
                continue;
            }
        }
        out.push_slice(buf, pos, next);
        pos = next;
    }
    if total > 0 {
        *buf = out;
    }
    total
}

fn apply_no_para_event(stack: &mut Vec<bool>, event: u8) {
    match event {
        1 => stack.push(true),
        3 => stack.push(false),
        2 => {
            stack.pop();
        }
        _ => {}
    }
}

fn rewrite_div(buf: &mut RewriteBuf) -> usize {
    if find_ascii_ci(buf.cur.as_bytes(), b"[[div").is_none()
        || find_ascii_ci(buf.cur.as_bytes(), b"[[/div]]").is_none()
    {
        return 0;
    }
    let mut total = 0usize;
    loop {
        let bytes = buf.cur.as_bytes();
        let n = bytes.len();
        let mut events: Vec<(bool, usize, usize, bool, bool)> = Vec::new();
        let mut open_depth = 0usize;
        let mut cursor = 0usize;
        let mut no_more_opener_end = false;
        while cursor < n {
            let op_pos = if no_more_opener_end {
                None
            } else {
                find_ascii_ci(&bytes[cursor..], b"[[div").map(|r| cursor + r)
            };
            let cl_pos = find_ascii_ci(&bytes[cursor..], b"[[/div]]").map(|r| cursor + r);
            if op_pos.is_none() && cl_pos.is_none() {
                break;
            }
            if let Some(cp) = cl_pos
                && op_pos.is_none_or(|op| cp < op)
            {
                if (buf.flags[cp] & FLAG_PROT) != 0 {
                    cursor = cp + 8;
                    continue;
                }
                let end = cp + 8;
                events.push((false, cp, end, false, false));
                open_depth = open_depth.saturating_sub(1);
                cursor = end;
                continue;
            }
            let op = op_pos.unwrap();
            if (buf.flags[op] & FLAG_PROT) != 0 {
                cursor = op + 5;
                continue;
            }
            let after_div = op + 5;
            let scored = bytes.get(after_div) == Some(&b'_');
            let after_name = after_div + usize::from(scored);
            let mut matched = None;
            let mut swallows_close = false;
            let has_attr = bytes.get(after_name).is_some_and(u8::is_ascii_whitespace);
            let head_ok = bytes[after_name..].starts_with(b"]]") || has_attr;
            let mut scan = after_name;
            while head_ok && let Some(rb_rel) = find_bytes(&bytes[scan..], b"]]") {
                let attr_end = scan + rb_rel;
                let mut ev_end = attr_end + 2;
                while ev_end < n && bytes[ev_end] == b' ' {
                    ev_end += 1;
                }
                if ev_end < n
                    && bytes[ev_end] == b'\n'
                    && !div_opener_closes_inline_span_or_size(
                        bytes, &buf.flags, after_name, attr_end,
                    )
                {
                    ev_end += 1;
                    swallows_close =
                        find_ascii_ci(&bytes[after_name..attr_end], b"[[/div]]")
                            .is_some()
                            || (attr_end - after_name >= 6
                                && bytes[attr_end - 6..attr_end]
                                    .eq_ignore_ascii_case(b"[[/div"));
                    matched = Some((ev_end, attr_end));
                    break;
                }
                if !has_attr {
                    break;
                }
                scan = attr_end + 2;
            }
            let accept = if let Some((ev_end, attr_end)) = matched {
                if swallows_close {
                    let trailing_div = attr_end - after_name >= 6
                        && bytes[attr_end - 6..attr_end].eq_ignore_ascii_case(b"[[/div");
                    if open_depth > 0 && trailing_div {
                        false
                    } else {
                        let needed = open_depth + 1;
                        let mut found = 0usize;
                        let mut scan = ev_end;
                        while found < needed {
                            let Some(rel) = find_ascii_ci(&bytes[scan..], b"[[/div]]")
                            else {
                                break;
                            };
                            found += 1;
                            scan = scan + rel + 8;
                        }
                        found >= needed
                    }
                } else {
                    true
                }
            } else {
                false
            };
            if accept {
                let (ev_end, _) = matched.unwrap();
                let lead_nl = op > cursor && bytes[op - 1] == b'\n';
                let ev_start = op - usize::from(lead_nl);
                events.push((true, ev_start, ev_end, lead_nl, scored));
                open_depth += 1;
                cursor = ev_end;
            } else {
                if !swallows_close
                    && bytes.get(after_name).is_some_and(u8::is_ascii_whitespace)
                {
                    no_more_opener_end = true;
                }
                cursor = op + 5;
            }
        }
        let mut stack: Vec<usize> = Vec::new();
        let mut pairs: Vec<(usize, usize)> = Vec::new();
        for (idx, &(is_open, _, _, _, _)) in events.iter().enumerate() {
            if is_open {
                stack.push(idx);
            } else if let Some(oi) = stack.pop()
                && stack.is_empty()
            {
                pairs.push((oi, idx));
            }
        }
        if pairs.is_empty() {
            break;
        }
        let mut out = buf.empty_like(16 * pairs.len());
        let mut last = 0usize;
        for (oi, ci) in pairs {
            let (_, open_start, open_end, lead_nl, scored) = events[oi];
            let (_, close_start, close_end, _, _) = events[ci];
            let gap_is_comment_only = last > 0
                && lead_nl
                && open_start > last
                && (last..open_start).any(|i| (buf.flags[i] & FLAG_COMMENT) != 0)
                && is_comment_or_space_only(bytes, &buf.flags, last, open_start);
            if !gap_is_comment_only {
                out.push_slice(buf, last, open_start);
            }
            let out_line_start =
                find_bytes_rev(out.cur.as_bytes(), b"\n").map_or(0, |p| p + 1);
            let line_prefix = &out.cur.as_bytes()[out_line_start..];
            let inline_owner = !lead_nl
                && (line_prefix.starts_with(b"||")
                    || line_prefix.starts_with(b": ")
                    || {
                        let stripped = line_prefix
                            .iter()
                            .position(|&b| b != b' ')
                            .unwrap_or(line_prefix.len());
                        matches!(line_prefix.get(stripped), Some(b'*' | b'#'))
                            && line_prefix.get(stripped + 1) == Some(&b' ')
                    });
            if lead_nl {
                out.push_newlines(2);
            }
            total += 2;
            if scored {
                let mut bs = open_end;
                let mut be = close_start;
                while bs < be && matches!(bytes[bs], b'\r' | b'\n') {
                    bs += 1;
                }
                while bs < be {
                    let le = find_bytes(&bytes[bs..be], b"\n").map_or(be, |r| bs + r);
                    let next = le + usize::from(le < be);
                    let has_comment =
                        (bs..le).any(|i| (buf.flags[i] & FLAG_COMMENT) != 0);
                    if (has_comment || next > le)
                        && is_comment_or_space_only(bytes, &buf.flags, bs, le)
                    {
                        bs = next;
                        continue;
                    }
                    break;
                }
                let had_trailing_nl = be > bs && matches!(bytes[be - 1], b'\r' | b'\n');
                while bs < be {
                    let mut trim_end = be;
                    while trim_end > bs && matches!(bytes[trim_end - 1], b'\r' | b'\n') {
                        trim_end -= 1;
                    }
                    let ls = find_bytes_rev(&bytes[bs..trim_end], b"\n")
                        .map_or(bs, |p| bs + p + 1);
                    if ls > bs
                        && (ls..trim_end).any(|i| (buf.flags[i] & FLAG_COMMENT) != 0)
                        && is_comment_or_space_only(bytes, &buf.flags, ls, trim_end)
                    {
                        be = ls - 1;
                        continue;
                    }
                    break;
                }
                let mut body_end = be;
                let mut add_nl = false;
                if had_trailing_nl {
                    while body_end > bs && matches!(bytes[body_end - 1], b'\r' | b'\n') {
                        body_end -= 1;
                    }
                    let last_ls = find_bytes_rev(&bytes[bs..body_end], b"\n")
                        .map_or(bs, |p| bs + p + 1);
                    let ends_with_pipe = bytes[last_ls..body_end].starts_with(b"||");
                    add_nl = !inline_owner && !ends_with_pipe;
                }
                out.push_synthetic('\x03', ORIG_SCORED_DIV_START, true);
                if bs < body_end && bytes[bs..body_end].starts_with(b"||") {
                    out.push_synthetic('\x01', ORIG_OPAQUE, false);
                }
                out.push_slice(buf, bs, body_end);
                if add_nl {
                    out.push_newlines(1);
                }
                out.push_synthetic('\x04', ORIG_SCORED_DIV_END, true);
            } else {
                out.push_scoped_open();
                out.push_newlines(2);
                out.push_slice(buf, open_end, close_start);
                out.push_newlines(2);
                out.push_scoped_close();
            }
            let after = &bytes[close_end..];
            if after.starts_with(b"\n") {
                let mut ap = 1usize;
                while ap < after.len() && matches!(after[ap], b' ' | b'\t') {
                    ap += 1;
                }
                if after[ap..].len() >= 6
                    && (after[ap..ap + 6].eq_ignore_ascii_case(b"[[ul_]")
                        || after[ap..ap + 6].eq_ignore_ascii_case(b"[[ol_]"))
                    && (find_ascii_ci(after, b"[[/ul]]").is_some()
                        || find_ascii_ci(after, b"[[/ol]]").is_some())
                {
                    out.push_newlines(1);
                }
            }
            last = close_end;
        }
        out.push_slice(buf, last, n);
        *buf = out;
    }
    total
}

fn rewrite_collapsible(buf: &mut RewriteBuf) -> usize {
    if find_ascii_ci(buf.cur.as_bytes(), b"[[collapsible").is_none()
        || find_ascii_ci(buf.cur.as_bytes(), b"[[/collapsible]]").is_none()
    {
        return 0;
    }
    let bytes = buf.cur.as_bytes();
    let mut out = buf.empty_like(16);
    let mut last = 0usize;
    let mut pos = 0usize;
    let mut total = 0usize;
    while pos < bytes.len() {
        let Some(rel) = find_ascii_ci(&bytes[pos..], b"[[collapsible") else {
            break;
        };
        let op = pos + rel;
        if (buf.flags[op] & FLAG_PROT) != 0 {
            pos = op + 13;
            continue;
        }
        let after_name = op + 13;
        let head_ok = bytes[after_name..].starts_with(b"]]")
            || bytes.get(after_name).is_some_and(u8::is_ascii_whitespace);
        if !head_ok {
            pos = after_name;
            continue;
        }
        let Some(rb_rel) = find_bytes(&bytes[after_name..], b"]]") else {
            break;
        };
        let inner_start = after_name + rb_rel + 2;
        let Some(cl_rel) = find_ascii_ci(&bytes[inner_start..], b"[[/collapsible]]")
        else {
            break;
        };
        let inner_end = inner_start + cl_rel;
        let mut end = inner_end + 16;
        while end < bytes.len() && bytes[end] == b' ' {
            end += 1;
        }
        let lead_nl = op > last && bytes[op - 1] == b'\n';
        let match_start = op - usize::from(lead_nl);
        out.push_slice(buf, last, match_start);
        if lead_nl {
            out.push_newlines(2);
        }
        out.push_scoped_open();
        out.push_newlines(2);
        out.push_slice(buf, inner_start, inner_end);
        out.push_newlines(2);
        out.push_scoped_close();
        total += 2;
        last = end;
        pos = end;
    }
    if total == 0 {
        return 0;
    }
    out.push_slice(buf, last, bytes.len());
    *buf = out;
    total
}

fn tabview_tag_end(bytes: &[u8], flags: &[u8], pos: usize, tag: &[u8]) -> Option<usize> {
    let after = pos + tag.len();
    if after + 2 > bytes.len()
        || (flags[pos] & FLAG_PROT) != 0
        || !bytes[pos..after].eq_ignore_ascii_case(tag)
    {
        return None;
    }
    if &bytes[after..after + 2] == b"]]" {
        return Some(after + 2);
    }
    if !is_pcre_ws(bytes[after]) {
        return None;
    }
    let rb = find_bytes(&bytes[after + 1..], b"]]")?;
    Some(after + 1 + rb + 2)
}

fn tabview_opener_end(bytes: &[u8], flags: &[u8], pos: usize) -> Option<usize> {
    tabview_tag_end(bytes, flags, pos, b"[[tabview")
        .or_else(|| tabview_tag_end(bytes, flags, pos, b"[[tabs"))
}

fn tabview_closer_end(bytes: &[u8], flags: &[u8], pos: usize) -> Option<usize> {
    if (flags.get(pos).copied().unwrap_or(FLAG_PROT) & FLAG_PROT) != 0 {
        return None;
    }
    let len = if pos + 12 <= bytes.len()
        && bytes[pos..pos + 12].eq_ignore_ascii_case(b"[[/tabview]]")
    {
        12
    } else if pos + 9 <= bytes.len()
        && bytes[pos..pos + 9].eq_ignore_ascii_case(b"[[/tabs]]")
    {
        9
    } else {
        return None;
    };
    let mut end = pos + len;
    while end < bytes.len() && bytes[end] == b' ' {
        end += 1;
    }
    Some(end)
}

fn tabview_match_at(
    bytes: &[u8],
    flags: &[u8],
    pos: usize,
) -> Option<(Vec<(usize, usize)>, usize)> {
    let open_end = tabview_opener_end(bytes, flags, pos)?;
    let mut tpos = open_end;
    while tpos < bytes.len() && is_pcre_ws(bytes[tpos]) {
        tpos += 1;
    }
    let mut tabs = Vec::new();
    loop {
        let tbody_start = tabview_tag_end(bytes, flags, tpos, b"[[tab")?;
        let mut cscan = tbody_start;
        let tbody_end = loop {
            let crel = find_ascii_ci(&bytes[cscan..], b"[[/tab]]")?;
            let cp = cscan + crel;
            if (flags[cp] & FLAG_PROT) == 0 {
                break cp;
            }
            cscan = cp + 1;
        };
        tabs.push((tbody_start, tbody_end));
        tpos = tbody_end + 8;
        while tpos < bytes.len() && is_pcre_ws(bytes[tpos]) {
            tpos += 1;
        }
        if let Some(close_end) = tabview_closer_end(bytes, flags, tpos) {
            return Some((tabs, close_end));
        }
    }
}

fn rewrite_tabview(buf: &mut RewriteBuf) -> usize {
    if find_ascii_ci(buf.cur.as_bytes(), b"[[tabview").is_none()
        && find_ascii_ci(buf.cur.as_bytes(), b"[[tabs").is_none()
    {
        return 0;
    }
    let mut total = 0usize;
    loop {
        let bytes = buf.cur.as_bytes();
        let mut out = buf.empty_like(16);
        let mut last = 0usize;
        let mut pos = 0usize;
        let mut changed = false;
        while pos < bytes.len() {
            let le = find_bytes(&bytes[pos..], b"\n").map_or(bytes.len(), |r| pos + r);
            if let Some((tabs, close_end)) = tabview_match_at(bytes, &buf.flags, pos) {
                out.push_slice(buf, last, pos);
                out.push_boundary();
                out.push_newlines(2);
                for (blo, bhi) in &tabs {
                    out.push_boundary();
                    out.push_newlines(2);
                    out.push_slice(buf, *blo, *bhi);
                    out.push_newlines(2);
                    out.push_boundary();
                }
                out.push_newlines(2);
                out.push_boundary();
                total += 4 + tabs.len();
                last = close_end;
                pos = close_end;
                changed = true;
                continue;
            }
            pos = le + usize::from(le < bytes.len());
        }
        if !changed {
            break;
        }
        out.push_slice(buf, last, bytes.len());
        *buf = out;
    }
    total
}

fn rewrite_note(buf: &mut RewriteBuf) -> usize {
    if find_ascii_ci(buf.cur.as_bytes(), b"[[note]]\n").is_none()
        || find_ascii_ci(buf.cur.as_bytes(), b"[[/note]]").is_none()
    {
        return 0;
    }
    let bytes = buf.cur.as_bytes();
    let mut out = buf.empty_like(16);
    let mut last = 0usize;
    let mut pos = 0usize;
    let mut total = 0usize;
    while pos < bytes.len() {
        let Some(rel) = find_ascii_ci(&bytes[pos..], b"[[note]]\n") else {
            break;
        };
        let op = pos + rel;
        if (buf.flags[op] & FLAG_PROT) != 0 {
            pos = op + 9;
            continue;
        }
        let inner_start = op + 9;
        let Some(cl_rel) = find_ascii_ci(&bytes[inner_start..], b"[[/note]]") else {
            break;
        };
        let inner_end = inner_start + cl_rel;
        let end = inner_end + 9;
        let lead_nl = op > last && bytes[op - 1] == b'\n';
        let match_start = op - usize::from(lead_nl);
        out.push_slice(buf, last, match_start);
        if lead_nl {
            out.push_newlines(2);
        }
        out.push_scoped_open();
        out.push_newlines(2);
        out.push_slice(buf, inner_start, inner_end);
        out.push_newlines(2);
        out.push_scoped_close();
        total += 2;
        last = end;
        pos = end;
    }
    if total == 0 {
        return 0;
    }
    out.push_slice(buf, last, bytes.len());
    *buf = out;
    total
}

fn is_php_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b'\x0b' | b'\x0c')
}

fn trim_php_ws(bytes: &[u8], mut lo: usize, mut hi: usize) -> (usize, usize) {
    while lo < hi && is_php_ws(bytes[lo]) {
        lo += 1;
    }
    while hi > lo && is_php_ws(bytes[hi - 1]) {
        hi -= 1;
    }
    (lo, hi)
}

fn skip_php_ws(bytes: &[u8], mut pos: usize, end: usize) -> usize {
    while pos < end && is_php_ws(bytes[pos]) {
        pos += 1;
    }
    pos
}

fn tableadv_tag_end(
    bytes: &[u8],
    flags: &[u8],
    pos: usize,
    end: usize,
    name: &[u8],
) -> Option<usize> {
    let tag_end = pos + 2 + name.len();
    if tag_end + 2 > end
        || (flags[pos] & FLAG_PROT) != 0
        || &bytes[pos..pos + 2] != b"[["
        || !bytes[pos + 2..tag_end].eq_ignore_ascii_case(name)
    {
        return None;
    }
    if &bytes[tag_end..tag_end + 2] == b"]]" {
        return Some(tag_end + 2);
    }
    if !is_php_ws(bytes[tag_end]) {
        return None;
    }
    let mut i = tag_end + 1;
    while i + 1 < end {
        if bytes[i] == b']' {
            return (bytes[i + 1] == b']').then_some(i + 2);
        }
        i += 1;
    }
    None
}

fn tableadv_cell_open_end(
    bytes: &[u8],
    flags: &[u8],
    pos: usize,
    end: usize,
) -> Option<usize> {
    tableadv_tag_end(bytes, flags, pos, end, b"hcell")
        .or_else(|| tableadv_tag_end(bytes, flags, pos, end, b"cell"))
}

fn tableadv_cell_close_end(
    bytes: &[u8],
    flags: &[u8],
    pos: usize,
    end: usize,
) -> Option<usize> {
    if (flags[pos] & FLAG_PROT) != 0 {
        return None;
    }
    if pos + 9 <= end && bytes[pos..pos + 9].eq_ignore_ascii_case(b"[[/cell]]") {
        Some(pos + 9)
    } else if pos + 10 <= end && bytes[pos..pos + 10].eq_ignore_ascii_case(b"[[/hcell]]")
    {
        Some(pos + 10)
    } else {
        None
    }
}

fn tableadv_open_match(
    bytes: &[u8],
    flags: &[u8],
    pos: usize,
    end: usize,
) -> Option<(usize, usize)> {
    if pos + 9 > end
        || (flags[pos] & FLAG_PROT) != 0
        || !bytes[pos..pos + 7].eq_ignore_ascii_case(b"[[table")
    {
        return None;
    }
    let after_name = pos + 7;
    let has_attr = is_php_ws(bytes[after_name]);
    if !has_attr && &bytes[after_name..after_name + 2] != b"]]" {
        return None;
    }
    let mut scan = after_name;
    while let Some(rb_rel) = find_bytes(&bytes[scan..end], b"]]") {
        let open_end = scan + rb_rel + 2;
        let row_pos = skip_php_ws(bytes, open_end, end);
        if let Some(row_end) = tableadv_tag_end(bytes, flags, row_pos, end, b"row")
            && let Some(cell_end) = tableadv_cell_open_end(
                bytes,
                flags,
                skip_php_ws(bytes, row_end, end),
                end,
            )
        {
            return Some((open_end, cell_end));
        }
        if !has_attr {
            break;
        }
        scan = open_end;
    }
    None
}

fn tableadv_close_match(
    bytes: &[u8],
    flags: &[u8],
    pos: usize,
    end: usize,
) -> Option<(usize, usize)> {
    let after_cell = tableadv_cell_close_end(bytes, flags, pos, end)?;
    let row_pos = skip_php_ws(bytes, after_cell, end);
    if row_pos + 8 > end
        || (flags[row_pos] & FLAG_PROT) != 0
        || !bytes[row_pos..row_pos + 8].eq_ignore_ascii_case(b"[[/row]]")
    {
        return None;
    }
    let tbl_pos = skip_php_ws(bytes, row_pos + 8, end);
    if tbl_pos + 10 > end
        || (flags[tbl_pos] & FLAG_PROT) != 0
        || !bytes[tbl_pos..tbl_pos + 10].eq_ignore_ascii_case(b"[[/table]]")
    {
        return None;
    }
    Some((tbl_pos, tbl_pos + 10))
}

type TableadvMemo =
    std::collections::HashMap<(usize, bool), Option<(usize, usize, usize)>>;

fn tableadv_scan_block(
    bytes: &[u8],
    flags: &[u8],
    pos: usize,
    end: usize,
    memo: &mut TableadvMemo,
) -> Option<(usize, usize, usize)> {
    if let Some(&cached) = memo.get(&(pos, true)) {
        return cached;
    }
    crate::work::record_work(1);
    let (open_end, body_start) = tableadv_open_match(bytes, flags, pos, end)?;
    if find_ascii_ci(&bytes[body_start..end], b"[[/table]]").is_none() {
        memo.insert((pos, true), None);
        return None;
    }
    let found = tableadv_scan_body(bytes, flags, body_start, end, memo)
        .map(|(_, close_start, close_end)| (open_end, close_start, close_end));
    memo.insert((pos, true), found);
    found
}

fn tableadv_scan_body(
    bytes: &[u8],
    flags: &[u8],
    start: usize,
    end: usize,
    memo: &mut TableadvMemo,
) -> Option<(usize, usize, usize)> {
    if start >= end {
        return None;
    }
    if let Some(&cached) = memo.get(&(start, false)) {
        return cached;
    }
    let mut pos = start;
    let mut visited = Vec::new();
    let found = loop {
        crate::work::record_work(1);
        if pos != start
            && let Some(&cached) = memo.get(&(pos, false))
        {
            break cached;
        }
        visited.push((pos, false));
        if let Some((tbl_pos, tbl_end)) = tableadv_close_match(bytes, flags, pos, end) {
            break Some((0, tbl_pos, tbl_end));
        }
        if pos + 7 <= end
            && bytes[pos..pos + 7].eq_ignore_ascii_case(b"[[table")
            && let Some((_, _, sub_end)) =
                tableadv_scan_block(bytes, flags, pos, end, memo)
            && let Some(rest) = tableadv_scan_body(bytes, flags, sub_end, end, memo)
        {
            break Some(rest);
        }
        match bytes
            .get(pos + 1..end)
            .and_then(|tail| find_bytes(tail, b"[["))
        {
            Some(rel) => pos = pos + 1 + rel,
            None => break None,
        }
    };
    for key in visited {
        memo.insert(key, found);
    }
    found
}

fn tableadv_cell_has_block_break(
    bytes: &[u8],
    flags: &[u8],
    start: usize,
    end: usize,
) -> bool {
    if find_bytes(&bytes[start..end], b"\n\n").is_some() {
        return true;
    }
    let mut pos = start;
    while let Some(rel) = find_bytes(&bytes[pos..end], b"\n") {
        let next = pos + rel + 1;
        if next < end && (flags[next] & FLAG_PROT) == 0 {
            let tail = &bytes[next..end];
            if tail.starts_with(b"* ") || tail.starts_with(b"# ") {
                return true;
            }
            let gt = tail.iter().take_while(|&&b| b == b'>').count();
            if gt > 0 && tail.get(gt) == Some(&b' ') {
                return true;
            }
        }
        pos = next;
    }
    false
}

fn tableadv_rewrite_cells(
    buf: &RewriteBuf,
    start: usize,
    end: usize,
) -> (RewriteBuf, usize) {
    let bytes = buf.cur.as_bytes();
    let mut out = RewriteBuf {
        cur: String::with_capacity(end - start + 16),
        orig: Vec::with_capacity(end - start + 16),
        flags: Vec::with_capacity(end - start + 16),
    };
    let mut total = 0usize;
    let mut last = start;
    let mut pos = start;
    while pos < end {
        let Some(rel) = find_bytes(&bytes[pos..end], b"[[") else {
            break;
        };
        let cand = pos + rel;
        let Some(open_end) = tableadv_cell_open_end(bytes, &buf.flags, cand, end) else {
            pos = cand + 1;
            continue;
        };
        let mut close_scan = open_end;
        let mut close = None;
        while let Some(crel) = find_bytes(&bytes[close_scan..end], b"[[/") {
            let cp = close_scan + crel;
            if let Some(ce) = tableadv_cell_close_end(bytes, &buf.flags, cp, end) {
                close = Some((cp, ce));
                break;
            }
            close_scan = cp + 1;
        }
        let Some((close_start, mut close_end)) = close else {
            pos = cand + 1;
            continue;
        };
        if close_end < end && bytes[close_end] == b'\n' {
            close_end += 1;
        }
        let mut match_start = cand;
        while match_start > last && is_php_ws(bytes[match_start - 1]) {
            match_start -= 1;
        }
        out.push_slice(buf, last, match_start);
        out.push_tableadv_boundary();
        if tableadv_cell_has_block_break(bytes, &buf.flags, open_end, close_start) {
            out.push_newlines(2);
            if bytes[open_end..close_start].starts_with(b"* ")
                || bytes[open_end..close_start].starts_with(b"# ")
            {
                out.push_synthetic('\x01', ORIG_LITERAL_LIST, false);
            }
            out.push_slice(buf, open_end, close_start);
            out.push_newlines(2);
        } else {
            let (lo, hi) = trim_php_ws(bytes, open_end, close_start);
            if lo < hi
                && bytes[lo..hi].starts_with(b"||")
                && !(lo > open_end && bytes[lo - 1] == b'\n')
            {
                out.push_synthetic('\x01', ORIG_OPAQUE, false);
            }
            let last_line_start = bytes[lo..hi]
                .iter()
                .rposition(|&b| b == b'\n')
                .map_or(lo, |rel| lo + rel + 1);
            if last_line_start > open_end
                && bytes[last_line_start - 1] == b'\n'
                && bytes[hi..close_start].contains(&b'\n')
                && bytes[last_line_start..hi].starts_with(b"||")
                && (buf.flags[last_line_start] & FLAG_PROT) == 0
            {
                let mut slice_start = open_end;
                while slice_start < lo && bytes[slice_start] == b'\n' {
                    slice_start += 1;
                }
                out.push_slice(buf, slice_start, hi);
                out.push_newlines(1);
            } else {
                out.push_slice(buf, lo, hi);
            }
        }
        out.push_tableadv_boundary();
        total += 2;
        last = close_end;
        pos = close_end;
    }
    out.push_slice(buf, last, end);
    (out, total)
}

fn tableadv_row_match(
    bytes: &[u8],
    flags: &[u8],
    cand: usize,
    end: usize,
) -> Option<(usize, usize, usize)> {
    let row_open_end = tableadv_tag_end(bytes, flags, cand, end, b"row")?;
    let cell_start = skip_php_ws(bytes, row_open_end, end);
    tableadv_cell_open_end(bytes, flags, cell_start, end)?;
    let mut close_scan = cell_start;
    loop {
        let crel = find_bytes(&bytes[close_scan..end], b"[[/")?;
        let cp = close_scan + crel;
        if let Some(after_cell) = tableadv_cell_close_end(bytes, flags, cp, end) {
            let rp = skip_php_ws(bytes, after_cell, end);
            if rp + 8 <= end
                && (flags[rp] & FLAG_PROT) == 0
                && bytes[rp..rp + 8].eq_ignore_ascii_case(b"[[/row]]")
            {
                return Some((cell_start, rp, rp + 8));
            }
        }
        close_scan = cp + 1;
    }
}

fn tableadv_rewrite_rows(buf: &RewriteBuf) -> (RewriteBuf, usize) {
    let bytes = buf.cur.as_bytes();
    let end = bytes.len();
    let mut out = buf.empty_like(16);
    let mut total = 0usize;
    let mut last = 0usize;
    let mut pos = 0usize;
    while pos < end {
        let Some(rel) = find_ascii_ci(&bytes[pos..end], b"[[row") else {
            break;
        };
        let cand = pos + rel;
        let Some((cell_start, row_close_start, mut row_close_end)) =
            tableadv_row_match(bytes, &buf.flags, cand, end)
        else {
            pos = cand + 1;
            continue;
        };
        if row_close_end < end && bytes[row_close_end] == b'\n' {
            row_close_end += 1;
        }
        let mut match_start = cand;
        while match_start > last && is_php_ws(bytes[match_start - 1]) {
            match_start -= 1;
        }
        let (cells_lo, cells_hi) = trim_php_ws(bytes, cell_start, row_close_start);
        let (cells_buf, cells_total) = tableadv_rewrite_cells(buf, cells_lo, cells_hi);
        out.push_slice(buf, last, match_start);
        out.push_tableadv_boundary();
        out.push_slice(&cells_buf, 0, cells_buf.cur.len());
        out.push_tableadv_boundary();
        total += 2 + cells_total;
        last = row_close_end;
        pos = row_close_end;
    }
    out.push_slice(buf, last, end);
    (out, total)
}

fn tableadv_rewrite_tables(
    buf: &RewriteBuf,
    start: usize,
    end: usize,
    inside: bool,
) -> (RewriteBuf, usize) {
    let bytes = buf.cur.as_bytes();
    let mut memo = TableadvMemo::new();
    let mut out = RewriteBuf {
        cur: String::with_capacity(end - start + 16),
        orig: Vec::with_capacity(end - start + 16),
        flags: Vec::with_capacity(end - start + 16),
    };
    let mut total = 0usize;
    let mut last = start;
    let mut pos = start;
    while pos < end {
        let Some(rel) = find_ascii_ci(&bytes[pos..end], b"[[table") else {
            break;
        };
        let cand = pos + rel;
        let Some((open_end, close_start, close_end)) =
            tableadv_scan_block(bytes, &buf.flags, cand, end, &mut memo)
        else {
            pos = cand + 1;
            continue;
        };
        let (inner_lo, inner_hi) = trim_php_ws(bytes, open_end, close_start);
        let (nested, nested_total) =
            tableadv_rewrite_tables(buf, inner_lo, inner_hi, true);
        let (rows, rows_total) = tableadv_rewrite_rows(&nested);
        out.push_slice(buf, last, cand);
        if inside {
            out.push_newlines(2);
        } else if cand > start && bytes[cand - 1] == b'\n' {
            out.push_newlines(1);
        } else if cand > start {
            out.push_newlines(2);
        }
        out.push_tableadv_boundary();
        out.push_slice(&rows, 0, rows.cur.len());
        out.push_tableadv_boundary();
        if inside {
            out.push_newlines(2);
        } else if close_end < end && bytes[close_end] == b'\n' {
            out.push_newlines(1);
        } else if close_end < end {
            out.push_newlines(2);
        }
        total += 2 + nested_total + rows_total;
        last = close_end;
        pos = close_end;
    }
    out.push_slice(buf, last, end);
    (out, total)
}

fn tableadv_protect_deflist_breaks(buf: &mut RewriteBuf) {
    let bytes = buf.cur.as_bytes();
    let end = bytes.len();
    let mut protect = Vec::new();
    let mut pos = 0usize;
    while pos < end {
        let Some(rel) = find_bytes(&bytes[pos..end], b"\n") else {
            break;
        };
        let line_start = pos + rel + 1;
        let line_end =
            find_bytes(&bytes[line_start..end], b"\n").map_or(end, |r| line_start + r);
        pos = line_end;
        if (buf.flags[line_start - 1] & FLAG_PROT) != 0 {
            continue;
        }
        let mut p = line_start;
        while p < line_end && bytes[p] == b' ' {
            p += 1;
        }
        let q = p;
        while p < line_end && bytes[p] == b'>' {
            p += 1;
        }
        if p > q && p < line_end && bytes[p] == b' ' {
            p += 1;
        }
        if !bytes[p..line_end].starts_with(b": ") {
            continue;
        }
        let li_line = &bytes[line_start..line_end];
        if !li_line
            .last_chunk::<7>()
            .is_some_and(|tail| tail.eq_ignore_ascii_case(b"[[/li]]"))
        {
            continue;
        }
        let after_li = line_end + 1;
        if after_li >= end {
            continue;
        }
        let close_end =
            find_bytes(&bytes[after_li..end], b"\n").map_or(end, |r| after_li + r);
        let close_line = &bytes[after_li..close_end];
        if !close_line.eq_ignore_ascii_case(b"[[/ul]]")
            && !close_line.eq_ignore_ascii_case(b"[[/ol]]")
        {
            continue;
        }
        let tail_start = (close_end + 1).min(end);
        let tail_end =
            find_bytes(&bytes[tail_start..end], b"\n").map_or(end, |r| tail_start + r);
        if tail_end >= end {
            continue;
        }
        let tail = &bytes[tail_start..tail_end];
        if find_ascii_ci(tail, b"[[/cell]]").is_none()
            && find_ascii_ci(tail, b"[[/hcell]]").is_none()
        {
            continue;
        }
        let mut next = tail_end + 1;
        while next < end && is_php_ws(bytes[next]) {
            next += 1;
        }
        if next + 8 <= end && bytes[next..next + 8].eq_ignore_ascii_case(b"[[/row]]")
            || next + 10 <= end
                && bytes[next..next + 10].eq_ignore_ascii_case(b"[[/table]]")
        {
            protect.push(next);
        }
    }
    for idx in protect {
        buf.flags[idx] |= FLAG_PROT;
    }
}

fn rewrite_tableadv(buf: &mut RewriteBuf) -> usize {
    if find_ascii_ci(buf.cur.as_bytes(), b"[[table").is_none()
        || find_ascii_ci(buf.cur.as_bytes(), b"[[/table]]").is_none()
    {
        return 0;
    }
    tableadv_protect_deflist_breaks(buf);
    let (out, total) = tableadv_rewrite_tables(buf, 0, buf.cur.len(), false);
    if total == 0 {
        return 0;
    }
    *buf = out;
    total
}

fn divalign_opener_at(bytes: &[u8], flags: &[u8], pos: usize) -> Option<(u8, usize)> {
    if pos + 6 > bytes.len() || bytes[pos] != b'[' || bytes[pos + 1] != b'[' {
        return None;
    }
    let (marker, len) = if bytes[pos + 2..].starts_with(b"=]]\n") {
        (0u8, 6usize)
    } else if bytes[pos + 2..].starts_with(b"<]]\n") {
        (1u8, 6usize)
    } else if bytes[pos + 2..].starts_with(b">]]\n") {
        (2u8, 6usize)
    } else if bytes[pos + 2..].starts_with(b"==]]\n") {
        (3u8, 7usize)
    } else {
        return None;
    };
    if (pos..pos + len).any(|idx| (flags[idx] & FLAG_PROT) != 0) {
        return None;
    }
    Some((marker, len))
}

fn divalign_closer_bytes(marker: u8) -> &'static [u8] {
    match marker {
        0 => b"[[/=]]",
        1 => b"[[/<]]",
        2 => b"[[/>]]",
        _ => b"[[/==]]",
    }
}

fn divalign_find_block(
    bytes: &[u8],
    flags: &[u8],
    pos: usize,
    memo: &mut std::collections::HashMap<(usize, u8), Option<(usize, usize)>>,
) -> Option<(usize, usize, u8)> {
    let (marker, opener_len) = divalign_opener_at(bytes, flags, pos)?;
    let key = (pos, 4u8);
    if let Some(&cached) = memo.get(&key) {
        return cached.map(|(close_start, close_end)| (close_start, close_end, marker));
    }
    let body_start = pos + opener_len;
    let closer = divalign_closer_bytes(marker);
    if find_bytes(&bytes[body_start..], closer).is_none() {
        memo.insert(key, None);
        return None;
    }
    let result = divalign_find_body(bytes, flags, body_start, marker, memo);
    memo.insert(key, result);
    result.map(|(close_start, close_end)| (close_start, close_end, marker))
}

fn divalign_find_body(
    bytes: &[u8],
    flags: &[u8],
    start: usize,
    marker: u8,
    memo: &mut std::collections::HashMap<(usize, u8), Option<(usize, usize)>>,
) -> Option<(usize, usize)> {
    let key = (start, marker);
    if let Some(&cached) = memo.get(&key) {
        return cached;
    }
    let closer = divalign_closer_bytes(marker);
    let mut pos = start;
    let mut visited = Vec::new();
    let found = loop {
        crate::work::record_work(1);
        let cur_key = (pos, marker);
        if pos != start
            && let Some(&cached) = memo.get(&cur_key)
        {
            break cached;
        }
        visited.push(cur_key);
        if pos + closer.len() <= bytes.len()
            && (flags[pos] & FLAG_PROT) == 0
            && bytes[pos..pos + closer.len()] == *closer
            && !(pos..pos + closer.len()).any(|idx| (flags[idx] & FLAG_PROT) != 0)
        {
            let after = pos + closer.len();
            let before_scored_div_end = after + 1 < bytes.len()
                && bytes[after] == b'\n'
                && bytes[after + 1] == 0x04;
            if !before_scored_div_end && (after == bytes.len() || bytes[after] == b'\n') {
                break Some((pos, after));
            }
        }
        if (pos == 0 || bytes[pos - 1] == b'\n')
            && let Some((_, sub_end, _)) = divalign_find_block(bytes, flags, pos, memo)
            && let Some(rest) = divalign_find_body(bytes, flags, sub_end, marker, memo)
        {
            break Some(rest);
        }
        match bytes
            .get(pos + 1..)
            .and_then(|tail| find_bytes(tail, b"[["))
        {
            Some(rel) => pos = pos + 1 + rel,
            None => break None,
        }
    };
    for vkey in visited {
        memo.insert(vkey, found);
    }
    found
}

fn is_blockquote_pre_rule_line(rest: &[u8]) -> bool {
    matches!(rest, b"[[=]]" | b"[[<]]" | b"[[>]]" | b"[[==]]")
        || (rest.len() >= 7 && rest[..7].eq_ignore_ascii_case(b"[[table"))
        || (rest.len() >= 5 && rest[..5].eq_ignore_ascii_case(b"[[row"))
        || (rest.len() >= 6 && rest[..6].eq_ignore_ascii_case(b"[[cell"))
        || (rest.len() >= 7 && rest[..7].eq_ignore_ascii_case(b"[[hcell"))
        || rest.eq_ignore_ascii_case(b"[[/table]]")
        || rest.eq_ignore_ascii_case(b"[[/row]]")
}

fn rewrite_blockquotes_for_divalign(buf: &mut RewriteBuf, for_anchor: bool) -> usize {
    let bytes = buf.cur.as_bytes();
    let mut needs = false;
    let mut line_start = 0usize;
    while line_start < bytes.len() {
        let line_end = find_bytes(&bytes[line_start..], b"\n")
            .map_or(bytes.len(), |rel| line_start + rel);
        if (buf.flags[line_start] & FLAG_PROT) == 0 {
            let line = &bytes[line_start..line_end];
            let depth = line.iter().take_while(|&&b| b == b'>').count();
            if depth > 0
                && line.get(depth) == Some(&b' ')
                && (for_anchor || is_blockquote_pre_rule_line(&line[depth + 1..]))
            {
                needs = true;
                break;
            }
        }
        line_start = line_end + usize::from(line_end < bytes.len());
    }
    if !needs {
        return 0;
    }
    let mut out = buf.empty_like(32);
    let mut bq_opens = 0usize;
    let mut pos = 0usize;
    while pos < bytes.len() {
        if bytes[pos] != b'>' || (buf.flags[pos] & FLAG_PROT) != 0 {
            let line_end =
                find_bytes(&bytes[pos..], b"\n").map_or(bytes.len(), |rel| pos + rel + 1);
            out.push_slice(buf, pos, line_end);
            pos = line_end;
            continue;
        }
        let mut run_end = pos;
        let mut run_has_divalign = false;
        let mut run_lines: Vec<(usize, usize, usize)> = Vec::new();
        while run_end < bytes.len()
            && bytes[run_end] == b'>'
            && (buf.flags[run_end] & FLAG_PROT) == 0
        {
            let line_end = find_bytes(&bytes[run_end..], b"\n")
                .map_or(bytes.len(), |rel| run_end + rel);
            let line = &bytes[run_end..line_end];
            let depth = line.iter().take_while(|&&b| b == b'>').count();
            if line.get(depth) != Some(&b' ') {
                break;
            }
            if for_anchor || is_blockquote_pre_rule_line(&line[depth + 1..]) {
                run_has_divalign = true;
            }
            let next = line_end + usize::from(line_end < bytes.len());
            run_lines.push((depth, run_end + depth + 1, next));
            run_end = next;
        }
        if !run_has_divalign {
            let copy_end = if run_end == pos {
                find_bytes(&bytes[pos..], b"\n").map_or(bytes.len(), |rel| pos + rel + 1)
            } else {
                run_end
            };
            out.push_slice(buf, pos, copy_end);
            pos = copy_end;
            continue;
        }
        if out.cur.ends_with('\n') {
            out.pop_byte();
        }
        let mut depth = 0usize;
        for (level, text_start, text_end) in run_lines {
            while level > depth {
                depth += 1;
                bq_opens += 1;
                out.push_newlines(2);
                out.push_boundary();
                out.push_newlines(2);
            }
            while depth > level {
                depth -= 1;
                out.push_newlines(1);
                out.push_boundary();
                out.push_newlines(2);
            }
            out.push_slice(buf, text_start, text_end);
            if !out.cur.ends_with('\n') {
                out.push_newlines(1);
            }
        }
        while depth > 0 {
            depth -= 1;
            out.push_newlines(1);
            out.push_boundary();
            out.push_newlines(2);
        }
        pos = run_end;
    }
    *buf = out;
    bq_opens * 2
}

fn rewrite_divalign(buf: &mut RewriteBuf) -> usize {
    if !(buf.cur.contains("[[=]]")
        || buf.cur.contains("[[<]]")
        || buf.cur.contains("[[>]]")
        || buf.cur.contains("[[==]]"))
    {
        return 0;
    }
    let mut divalign_total = 0usize;
    loop {
        let bytes = buf.cur.as_bytes();
        let mut memo = std::collections::HashMap::new();
        let mut out = RewriteBuf {
            cur: String::new(),
            orig: Vec::new(),
            flags: Vec::new(),
        };
        let mut last = 0usize;
        let mut pos = 0usize;
        let mut changed = false;
        while pos < bytes.len() {
            let Some(rel) = find_bytes(&bytes[pos..], b"[[") else {
                break;
            };
            let cand = pos + rel;
            if cand > 0 && bytes[cand - 1] != b'\n' {
                pos = cand + 1;
                continue;
            }
            let Some((close_start, close_end, marker)) =
                divalign_find_block(bytes, &buf.flags, cand, &mut memo)
            else {
                pos = cand + 1;
                continue;
            };
            if !changed {
                out = buf.empty_like(16);
                changed = true;
            }
            let opener_len = if marker == 3 { 7 } else { 6 };
            out.push_slice(buf, last, cand);
            out.push_synthetic('\x01', ORIG_OPAQUE, false);
            out.push_newlines(2);
            out.push_slice(buf, cand + opener_len, close_start);
            out.push_newlines(2);
            out.push_synthetic('\x01', ORIG_DIVALIGN_END, false);
            divalign_total += 2;
            last = close_end;
            pos = close_end;
        }
        if !changed {
            break;
        }
        out.push_slice(buf, last, bytes.len());
        *buf = out;
    }
    divalign_total
}

struct NumberingLine {
    start: usize,
    end: usize,
    break_idx: Option<usize>,
    first_content: Option<usize>,
    item: Option<(usize, char)>,
    comment_space: bool,
}

fn numbering_line_item(text: &str) -> Option<(usize, char)> {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut depth = 0usize;
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        depth += if bytes[i] == b'\t' { 4 } else { 1 };
        i += 1;
    }
    if i >= bytes.len() {
        return None;
    }
    let marker = bytes[i];
    if marker != b'*' && marker != b'#' {
        return None;
    }
    match bytes.get(i + 1) {
        Some(b' ') | Some(b'\t') => Some((depth, marker as char)),
        _ => None,
    }
}

fn native_list_token_count(depths: &[usize]) -> usize {
    let mut count = 0usize;
    let mut stack: Vec<bool> = Vec::new();
    for &depth in depths {
        let first_new = stack.len();
        while depth >= stack.len() {
            let level = stack.len();
            let promoted = level > first_new;
            if let Some(last) = stack.last_mut() {
                *last |= promoted;
            }
            count += usize::from(promoted) + 1;
            stack.push(false);
        }
        let keep = (depth + 1).min(stack.len());
        let popped = stack.split_off(keep);
        count += popped.len() + popped.iter().filter(|&&tail| tail).count();
        count += 2;
    }
    while let Some(tail) = stack.pop() {
        count += usize::from(tail) + 1;
    }
    count
}

struct ListRegionItem {
    opener_start: usize,
    opener_end: usize,
    closer_start: usize,
    closer_end: usize,
}

struct ListRegion {
    start: usize,
    opener_end: usize,
    closer_start: usize,
    end: usize,
    upper: bool,
    scored: bool,
    in_block: bool,
    modeled: bool,
    parent: Option<usize>,
    items: Vec<ListRegionItem>,
    pseudo_items: Vec<ListRegionItem>,
    children: Vec<usize>,
}

#[derive(Clone, Copy)]
enum ListFrame {
    List(usize),
    Item {
        opener_start: usize,
        opener_end: usize,
        region: usize,
    },
    Pseudo {
        opener_start: usize,
        opener_end: usize,
        region: usize,
    },
}

fn wikidot_delimiter_is_upper(
    source: &str,
    tokens: &[ExtractedToken],
    index: usize,
) -> bool {
    let mut pos = index + 1;
    let mut upper = false;
    while let Some(tok) = tokens.get(pos) {
        if matches!(tok.token, Token::Identifier | Token::Underscore) {
            upper |= tok.slice_in(source).bytes().any(|b| b.is_ascii_uppercase());
            pos += 1;
        } else {
            break;
        }
    }
    upper
}

struct WikidotTokenNumbering<'t> {
    tokens: &'t [ExtractedToken],
    source: &'t str,
    deleted: Vec<bool>,
    demoted_break: Vec<bool>,
    block_interior: Vec<bool>,
    block_boundary: Vec<bool>,
    skip_para_boundary: Vec<bool>,
    skip_tableadv_boundary: Vec<bool>,
    block_newline: Vec<bool>,
    block_para: Vec<bool>,
    scored_anchor_end: Vec<bool>,
    divalign_end: Vec<bool>,
    literal_list_start: Vec<bool>,
    quote_interior: Vec<bool>,
    standalone_pairs: Vec<(usize, usize)>,
    raw_total: usize,
    raw_spans: Vec<(usize, usize)>,
    substituted_offsets: Vec<usize>,
    math_total: usize,
    eref_total: usize,
    horiz_total: usize,
    span_size_total: usize,
    anchor_total: usize,
    list_total: usize,
    deflist_total: usize,
    blockquote_total: usize,
    pre_list_block_total: usize,
    no_para_event: Vec<u8>,
    list_eof_trail: bool,
    list_eof_bare: bool,
    native_interior: Vec<bool>,
    native_entry: Vec<bool>,
    explicit_delim: Vec<bool>,
    in_explicit: Vec<bool>,
    list_event: Vec<u8>,
    break_dead: Vec<bool>,
    break_boundary: Vec<bool>,
    break_trail_single: Vec<bool>,
    unscored_list_end: Vec<bool>,
    table_suppressed: Vec<bool>,
    table_merge_prev: Vec<bool>,
    row_tail_header: Vec<bool>,
    row_tail_follower: Vec<bool>,
    item_content: Vec<bool>,
    trail_block: Vec<bool>,
    invalid_math_starts: Vec<usize>,
    modeled_regions: Vec<(usize, usize)>,
}

impl<'t> WikidotTokenNumbering<'t> {
    fn new(tokens: &'t [ExtractedToken], source: &'t str) -> Self {
        WikidotTokenNumbering {
            tokens,
            source,
            deleted: vec![false; tokens.len()],
            demoted_break: vec![false; tokens.len()],
            block_interior: vec![false; tokens.len()],
            block_boundary: vec![false; tokens.len()],
            skip_para_boundary: vec![false; tokens.len()],
            skip_tableadv_boundary: vec![false; tokens.len()],
            block_newline: vec![false; tokens.len()],
            block_para: vec![false; tokens.len()],
            scored_anchor_end: vec![false; tokens.len()],
            divalign_end: vec![false; tokens.len()],
            literal_list_start: vec![false; tokens.len()],
            quote_interior: vec![false; tokens.len()],
            standalone_pairs: Vec::new(),
            raw_total: 0,
            raw_spans: Vec::new(),
            substituted_offsets: Vec::new(),
            math_total: 0,
            eref_total: 0,
            horiz_total: 0,
            span_size_total: 0,
            anchor_total: 0,
            list_total: 0,
            deflist_total: 0,
            blockquote_total: 0,
            pre_list_block_total: 0,
            no_para_event: vec![0; tokens.len()],
            list_eof_trail: false,
            list_eof_bare: false,
            native_interior: vec![false; tokens.len()],
            native_entry: vec![false; tokens.len()],
            explicit_delim: vec![false; tokens.len()],
            in_explicit: vec![false; tokens.len()],
            list_event: vec![0; tokens.len()],
            break_dead: vec![false; tokens.len()],
            break_boundary: vec![false; tokens.len()],
            break_trail_single: vec![false; tokens.len()],
            unscored_list_end: vec![false; tokens.len()],
            table_suppressed: vec![false; tokens.len()],
            table_merge_prev: vec![false; tokens.len()],
            row_tail_header: vec![false; tokens.len()],
            row_tail_follower: vec![false; tokens.len()],
            item_content: vec![false; tokens.len()],
            trail_block: vec![false; tokens.len()],
            invalid_math_starts: Vec::new(),
            modeled_regions: Vec::new(),
        }
    }

    fn pass_raw(&mut self) {
        let (_, spans, offsets, allocated) = php_raw_substituted(self.source);
        self.raw_spans = spans
            .iter()
            .map(|&(start, end)| (offsets[start], offsets[end]))
            .collect();
        self.substituted_offsets = offsets;
        self.raw_total = allocated;
    }

    fn raw_span_contains(&self, at: usize) -> bool {
        let idx = self.raw_spans.partition_point(|&(_, end)| end <= at);
        self.raw_spans
            .get(idx)
            .is_some_and(|&(start, _)| at >= start)
    }

    fn pass_comment(&mut self) {
        let tokens = self.tokens;
        let source = self.source;
        let mut raw_state = 0u8;
        let mut skip_until = 0usize;
        let mut i = 0usize;
        while i < tokens.len() {
            let token = &tokens[i];
            i += 1;
            if token.span_start() < skip_until {
                continue;
            }
            match raw_state {
                1 => {
                    if token.token == Token::Raw {
                        raw_state = 0;
                    }
                }
                2 => {
                    if token.token == Token::RightRaw {
                        raw_state = 0;
                    }
                }
                _ => match token.token {
                    Token::Raw => raw_state = 1,
                    Token::LeftRaw => raw_state = 2,
                    Token::LeftComment => {
                        if let Some(rel) = source[token.span_end()..].find("--]") {
                            let close_end = token.span_end() + rel + "--]".len();
                            skip_until = close_end;
                            let mut j = i - 1;
                            while j < tokens.len() && tokens[j].span_start() < close_end {
                                self.deleted[j] = true;
                                j += 1;
                            }
                            if token.span_start() > 0
                                && source.as_bytes()[token.span_start() - 1] == b'\n'
                                && i >= 2
                            {
                                let prev = i - 2;
                                if tokens[prev].token == Token::LineBreak {
                                    self.deleted[prev] = true;
                                } else {
                                    self.demoted_break[prev] = true;
                                }
                            }
                        }
                    }
                    _ => {}
                },
            }
        }
    }

    fn pass_math_block(&mut self) {
        if !contains_ascii_case_insensitive(self.source, "[[math") {
            return;
        }
        let tokens = self.tokens;
        let source = self.source;
        let mut raw_state = 0u8;
        let mut depth = 0usize;
        let mut open = None;
        let mut spans = Vec::new();
        let mut i = 0usize;
        while i < tokens.len() {
            let token = &tokens[i];
            i += 1;
            if self.deleted[i - 1] {
                continue;
            }
            match raw_state {
                1 => {
                    if token.token == Token::Raw {
                        raw_state = 0;
                    }
                }
                2 => {
                    if token.token == Token::RightRaw {
                        raw_state = 0;
                    }
                }
                _ => match token.token {
                    Token::Raw => raw_state = 1,
                    Token::LeftRaw => raw_state = 2,
                    Token::LeftBlock => {
                        if let Some(delim) =
                            wikidot_block_delimiter_parts(tokens, i - 1, source)
                        {
                            if delim.name == "math" && open.is_none() && depth == 0 {
                                open = Some(i - 1);
                            } else if delim.name != "footnote" {
                                depth += 1;
                            }
                        }
                    }
                    Token::LeftBlockEnd => {
                        if let Some(delim) =
                            wikidot_block_delimiter_parts(tokens, i - 1, source)
                        {
                            if delim.name == "math"
                                && let Some(start) = open.take()
                            {
                                spans.push((start, delim.end));
                            } else {
                                depth = depth.saturating_sub(1);
                            }
                        }
                    }
                    _ => {}
                },
            }
        }
        let eligible: Vec<bool> = spans
            .iter()
            .map(|&(start, close_end)| {
                let tail_ok = source
                    .as_bytes()
                    .get(tokens[close_end].span_end())
                    .is_none_or(u8::is_ascii_whitespace);
                let not_ignored = self
                    .invalid_math_starts
                    .binary_search(&tokens[start].span_start())
                    .is_err();
                self.math_block_at_line_start(start) && tail_ok && not_ignored
            })
            .collect();
        for (index, &(start, close_end)) in spans.iter().enumerate() {
            if !eligible[index] {
                if source
                    .as_bytes()
                    .get(tokens[close_end].span_end())
                    .is_some_and(|b| !b.is_ascii_whitespace())
                {
                    self.invalid_math_starts.push(tokens[start].span_start());
                }
                continue;
            }
            self.math_total += 1;
            self.block_interior[start..=close_end].fill(true);
            self.block_boundary[start] = true;
            let mut j = start;
            while j > 0 {
                j -= 1;
                if self.deleted[j] || tokens[j].token == Token::Whitespace {
                    continue;
                }
                if tokens[j].token == Token::LineBreak {
                    self.deleted[j] = true;
                }
                break;
            }
            let mut j = close_end + 1;
            while j < tokens.len() {
                if self.deleted[j] || tokens[j].token == Token::Whitespace {
                    j += 1;
                    continue;
                }
                if tokens[j].token == Token::LineBreak {
                    self.deleted[j] = true;
                }
                break;
            }
        }
    }

    fn math_block_at_line_start(&self, start: usize) -> bool {
        let tokens = self.tokens;
        let mut j = start;
        while j > 0 {
            j -= 1;
            if self.deleted[j] || tokens[j].token == Token::InputStart {
                continue;
            }
            return matches!(tokens[j].token, Token::LineBreak | Token::ParagraphBreak);
        }
        true
    }

    fn pass_equation_reference(&mut self) {
        let has_eref = contains_ascii_case_insensitive(self.source, "[[eref");
        let has_anchor = self.source.contains("[[# ");
        if !has_eref && !has_anchor {
            return;
        }
        let tokens = self.tokens;
        let source = self.source;
        let mut raw_state = 0u8;
        let mut i = 0usize;
        while i < tokens.len() {
            let token = &tokens[i];
            i += 1;
            if self.deleted[i - 1] || self.block_interior[i - 1] {
                continue;
            }
            match raw_state {
                1 => {
                    if token.token == Token::Raw {
                        raw_state = 0;
                    }
                }
                2 => {
                    if token.token == Token::RightRaw {
                        raw_state = 0;
                    }
                }
                _ => match token.token {
                    Token::Raw => raw_state = 1,
                    Token::LeftRaw => raw_state = 2,
                    Token::LeftBlock if has_eref => {
                        if let Some(delim) =
                            wikidot_block_delimiter_parts(tokens, i - 1, source)
                            && delim.name == "eref"
                            && !delim.scored
                            && delim.attr.starts_with(' ')
                        {
                            self.eref_total += 1;
                        }
                    }
                    Token::LeftBlockAnchor
                        if has_anchor
                            && !self.raw_span_contains(token.span_start())
                            && source.as_bytes().get(token.span_end()) == Some(&b' ') =>
                    {
                        let name_start = token.span_end() + 1;
                        let mut j = i;
                        while j < tokens.len()
                            && !matches!(
                                tokens[j].token,
                                Token::RightBlock
                                    | Token::LineBreak
                                    | Token::ParagraphBreak
                                    | Token::InputEnd
                            )
                        {
                            j += 1;
                        }
                        if j < tokens.len()
                            && tokens[j].token == Token::RightBlock
                            && let Some(name) =
                                source.as_bytes().get(name_start..tokens[j].span_start())
                            && !name.is_empty()
                            && name.iter().all(|b| {
                                b.is_ascii_alphanumeric()
                                    || matches!(b, b'-' | b'_' | b'.' | b'%')
                            })
                        {
                            self.eref_total += 1;
                            i = j + 1;
                        }
                    }
                    _ => {}
                },
            }
        }
    }

    fn pass_horiz(&mut self) {
        if contains_ascii_case_insensitive(self.source, "[[image ") {
            let tokens = self.tokens;
            let source = self.source;
            let mut idx = 0usize;
            while idx < tokens.len() {
                if !self.deleted[idx]
                    && !self.block_interior[idx]
                    && !self.raw_span_contains(tokens[idx].span_start())
                    && tokens[idx].token == Token::LeftBlock
                    && source
                        .as_bytes()
                        .get(tokens[idx].span_start()..)
                        .and_then(|rest| rest.first_chunk::<8>())
                        .is_some_and(|head| head.eq_ignore_ascii_case(b"[[image "))
                {
                    let mut j = idx + 1;
                    let mut saw_para = false;
                    let mut closed = false;
                    while j < tokens.len() {
                        match tokens[j].token {
                            Token::RightBlock => {
                                closed = true;
                                break;
                            }
                            Token::ParagraphBreak => {
                                saw_para = true;
                            }
                            Token::InputEnd => break,
                            _ => {}
                        }
                        j += 1;
                    }
                    if closed && saw_para {
                        self.horiz_total += 1;
                        self.block_interior[idx..=j].fill(true);
                        self.block_boundary[idx] = true;
                        idx = j + 1;
                        continue;
                    }
                }
                idx += 1;
            }
        }
        let tokens = self.tokens;
        let mut raw_state = 0u8;
        let mut line: Vec<usize> = Vec::new();
        let mut line_blocked = false;
        let mut in_opaque = false;
        let mut runs: Vec<Vec<usize>> = Vec::new();
        let mut i = 0usize;
        while i < tokens.len() {
            let token = &tokens[i];
            if self.block_boundary[i]
                || (!self.deleted[i]
                    && !self.block_interior[i]
                    && matches!(token.token, Token::LineBreak | Token::ParagraphBreak))
            {
                if !line_blocked
                    && raw_state == 0
                    && line.iter().map(|&k| tokens[k].len()).sum::<usize>() >= 4
                {
                    runs.push(std::mem::take(&mut line));
                }
                line.clear();
                line_blocked = false;
                in_opaque = false;
                i += 1;
                continue;
            }
            if self.deleted[i] {
                i += 1;
                continue;
            }
            if self.block_interior[i] {
                line_blocked = true;
                in_opaque = true;
                i += 1;
                continue;
            }
            if in_opaque {
                line.clear();
                line_blocked = false;
                in_opaque = false;
            }
            match raw_state {
                1 => {
                    line_blocked = true;
                    if token.token == Token::Raw {
                        raw_state = 0;
                    }
                }
                2 => {
                    line_blocked = true;
                    if token.token == Token::RightRaw {
                        raw_state = 0;
                    }
                }
                _ => match token.token {
                    Token::Raw => {
                        raw_state = 1;
                        line_blocked = true;
                    }
                    Token::LeftRaw => {
                        raw_state = 2;
                        line_blocked = true;
                    }
                    _ => {
                        if !token.is_empty()
                            && token.slice_in(self.source).bytes().all(|b| b == b'-')
                        {
                            line.push(i);
                        } else if !token.is_empty() {
                            line_blocked = true;
                        }
                    }
                },
            }
            i += 1;
        }
        if !line_blocked
            && raw_state == 0
            && line.iter().map(|&k| tokens[k].len()).sum::<usize>() >= 4
        {
            runs.push(line);
        }
        for run in runs {
            let start = run[0];
            self.horiz_total += 1;
            self.block_boundary[start] = true;
            for k in run {
                self.block_interior[k] = true;
            }
            let mut j = start;
            while j > 0 {
                j -= 1;
                if self.deleted[j] || tokens[j].token == Token::Whitespace {
                    continue;
                }
                if tokens[j].token == Token::LineBreak {
                    self.deleted[j] = true;
                }
                break;
            }
        }
    }
    fn mark_rewritten_tokens(&mut self, rewritten: &BlockRewrite) {
        for (idx, token) in self.tokens.iter().enumerate() {
            let start = token.span_start();
            if token.token == Token::DiscardedControl {
                if rewritten.boundary_offsets.binary_search(&start).is_ok() {
                    self.skip_para_boundary[idx] = true;
                    self.block_interior[idx] = true;
                } else if rewritten
                    .tableadv_boundary_offsets
                    .binary_search(&start)
                    .is_ok()
                {
                    self.skip_para_boundary[idx] = true;
                    self.skip_tableadv_boundary[idx] = true;
                    self.block_interior[idx] = true;
                } else if rewritten.scoped_block_starts.binary_search(&start).is_ok() {
                    self.skip_para_boundary[idx] = true;
                    self.block_interior[idx] = true;
                    self.no_para_event[idx] = 3;
                } else if rewritten.scoped_block_ends.binary_search(&start).is_ok() {
                    self.skip_para_boundary[idx] = true;
                    self.block_interior[idx] = true;
                    self.no_para_event[idx] = 2;
                } else if rewritten.anchor_nl_offsets.binary_search(&start).is_ok() {
                    self.deleted[idx] = true;
                } else if rewritten.scored_anchor_ends.binary_search(&start).is_ok() {
                    self.scored_anchor_end[idx] = true;
                } else if rewritten.divalign_ends.binary_search(&start).is_ok() {
                    self.divalign_end[idx] = true;
                } else if rewritten.literal_list_markers.binary_search(&start).is_ok() {
                    self.deleted[idx] = true;
                    self.literal_list_start[idx] = true;
                } else if rewritten.scored_div_starts.binary_search(&start).is_ok() {
                    self.block_boundary[idx] = true;
                    self.block_interior[idx] = true;
                    self.no_para_event[idx] = 1;
                } else if rewritten.scored_div_ends.binary_search(&start).is_ok() {
                    self.block_boundary[idx] = true;
                    self.block_interior[idx] = true;
                    self.no_para_event[idx] = 2;
                    if let Some(prev) = (0..idx).rev().find(|&k| {
                        !self.deleted[k] && self.tokens[k].token != Token::Whitespace
                    }) && self.tokens[prev].token == Token::LineBreak
                    {
                        self.break_dead[prev] = true;
                    }
                }
            }
            if rewritten.bib_offsets.binary_search(&start).is_ok() {
                self.block_interior[idx] = true;
                self.quote_interior[idx] = true;
            }
        }
    }

    fn block_rewrite_flags(&self) -> Vec<u8> {
        let mut flags = vec![0u8; self.source.len()];
        for &(start, end) in &self.raw_spans {
            let lo = start.min(flags.len());
            let hi = end.min(flags.len());
            flags[lo..hi].fill(FLAG_PROT);
        }
        let mut raw_state = 0u8;
        let mut skip_until = 0usize;
        for (idx, token) in self.tokens.iter().enumerate() {
            if self.block_interior[idx]
                && token.span_start() < token.span_end()
                && token.span_end() <= flags.len()
            {
                for flag in &mut flags[token.span_start()..token.span_end()] {
                    *flag |= FLAG_PROT;
                }
            }
            if token.span_start() < skip_until {
                continue;
            }
            match raw_state {
                1 => {
                    if token.token == Token::Raw {
                        raw_state = 0;
                    }
                }
                2 => {
                    if token.token == Token::RightRaw {
                        raw_state = 0;
                    }
                }
                _ => match token.token {
                    Token::Raw => raw_state = 1,
                    Token::LeftRaw => raw_state = 2,
                    Token::LeftComment
                        if let Some(rel) =
                            self.source[token.span_end()..].find("--]") =>
                    {
                        let close_end = token.span_end() + rel + "--]".len();
                        skip_until = close_end;
                        let lo = token.span_start().min(flags.len());
                        let hi = close_end.min(flags.len());
                        for flag in &mut flags[lo..hi] {
                            *flag |= FLAG_PROT | FLAG_COMMENT;
                        }
                    }
                    _ => {}
                },
            }
        }
        flags
    }

    fn block_rewrite(&self) -> Option<BlockRewrite> {
        let src_bytes = self.source.as_bytes();
        if !(find_ascii_ci(src_bytes, b"[[code").is_some()
            || find_ascii_ci(src_bytes, b"[[form]]").is_some()
            || find_ascii_ci(src_bytes, b"[[module").is_some()
            || find_bytes(src_bytes, b"[[footnote").is_some()
            || find_ascii_ci(src_bytes, b"[[bibliography").is_some()
            || find_ascii_ci(src_bytes, b"[[div").is_some()
            || find_ascii_ci(src_bytes, b"[[collapsible").is_some()
            || find_ascii_ci(src_bytes, b"[[tab").is_some()
            || find_ascii_ci(src_bytes, b"[[note]]\n").is_some()
            || find_ascii_ci(src_bytes, b"[[table").is_some()
            || has_anchor_pair(src_bytes)
            || self.source.contains("[[=]]")
            || self.source.contains("[[<]]")
            || self.source.contains("[[>]]")
            || self.source.contains("[[==]]"))
        {
            return None;
        }
        let mut buf = RewriteBuf::new(self.source, self.block_rewrite_flags());
        let code_total = rewrite_code(&mut buf);
        let form_changed = rewrite_form(&mut buf);
        let (module_total, _) = rewrite_module(&mut buf, true);
        let (footnote_total, footnote_changed) = rewrite_footnotes(&mut buf);
        let mut pre_list_block_total = code_total + module_total + footnote_total;
        pre_list_block_total += rewrite_bibliography(&mut buf);
        let has_anchor = has_anchor_pair(buf.cur.as_bytes());
        if has_anchor {
            pre_list_block_total += rewrite_math_for_anchor(&mut buf);
        }
        let blockquote_total = rewrite_blockquotes_for_divalign(&mut buf, has_anchor);
        if has_anchor {
            pre_list_block_total += rewrite_heading_toc_for_anchor(&mut buf);
        }
        let (anchor_total, anchor_changed) = rewrite_anchorlink(&mut buf);
        let inline_pair_totals = (code_total > 0
            || form_changed
            || module_total > 0
            || footnote_changed
            || anchor_changed)
            .then(|| {
                let pre_inline_tokens = crate::tokenize(&buf.cur);
                let pt = pre_inline_tokens.tokens();
                (
                    wikidot_span_size_token_total(pt, &buf.cur),
                    if anchor_changed {
                        anchor_total
                    } else {
                        wikidot_anchor_token_total(pt, &buf.cur)
                    },
                )
            });
        pre_list_block_total += rewrite_div(&mut buf);
        pre_list_block_total += rewrite_divalign(&mut buf);
        pre_list_block_total += rewrite_collapsible(&mut buf);
        pre_list_block_total += rewrite_tabview(&mut buf);
        pre_list_block_total += rewrite_note(&mut buf);
        pre_list_block_total += rewrite_tableadv(&mut buf);
        if pre_list_block_total == 0
            && blockquote_total == 0
            && !footnote_changed
            && !form_changed
            && !anchor_changed
        {
            return None;
        }
        let mut orig_to_new = vec![usize::MAX; self.source.len() + 1];
        let mut boundary_offsets = Vec::new();
        let mut tableadv_boundary_offsets = Vec::new();
        let mut scored_div_starts = Vec::new();
        let mut scored_div_ends = Vec::new();
        let mut scoped_block_starts = Vec::new();
        let mut scoped_block_ends = Vec::new();
        let mut anchor_nl_offsets = Vec::new();
        let mut scored_anchor_ends = Vec::new();
        let mut divalign_ends = Vec::new();
        let mut literal_list_markers = Vec::new();
        let mut bib_offsets = Vec::new();
        for (new_idx, (&orig_idx, &flag)) in
            buf.orig.iter().zip(buf.flags.iter()).enumerate()
        {
            match orig_idx {
                ORIG_BOUNDARY => boundary_offsets.push(new_idx),
                ORIG_TABLEADV_BOUNDARY => tableadv_boundary_offsets.push(new_idx),
                ORIG_SCORED_DIV_START => scored_div_starts.push(new_idx),
                ORIG_SCORED_DIV_END => scored_div_ends.push(new_idx),
                ORIG_SCOPED_OPEN => scoped_block_starts.push(new_idx),
                ORIG_SCOPED_CLOSE => scoped_block_ends.push(new_idx),
                ORIG_ANCHOR_NL => anchor_nl_offsets.push(new_idx),
                ORIG_SCORED_ANCHOR_END => scored_anchor_ends.push(new_idx),
                ORIG_DIVALIGN_END => divalign_ends.push(new_idx),
                ORIG_LITERAL_LIST => literal_list_markers.push(new_idx),
                ORIG_FORM_LINE => pre_list_block_total += 1,
                ORIG_OPAQUE => {}
                orig_idx => {
                    debug_assert!(orig_idx < orig_to_new.len());
                    orig_to_new[orig_idx] = new_idx;
                }
            }
            if (flag & FLAG_BIB) != 0 {
                bib_offsets.push(new_idx);
            }
        }
        Some(BlockRewrite {
            source: buf.cur,
            orig_to_new,
            boundary_offsets,
            tableadv_boundary_offsets,
            scored_div_starts,
            scored_div_ends,
            scoped_block_starts,
            scoped_block_ends,
            anchor_nl_offsets,
            scored_anchor_ends,
            divalign_ends,
            literal_list_markers,
            bib_offsets,
            pre_list_block_total,
            blockquote_total,
            inline_pair_totals,
        })
    }

    fn pass_list(&mut self) {
        if !self.source.contains(['*', '#'])
            && !contains_ascii_case_insensitive(self.source, "[[")
        {
            return;
        }
        let lines = self.numbering_lines();
        let (regions, _block_ranges) = self.list_explicit_regions();
        for r in 1..lines.len() {
            let row_start = self.tokens[lines[r].start].span_start();
            if WikidotListRowTail::at_row(self.source, row_start).is_some() {
                self.row_tail_header[lines[r - 1].start..lines[r - 1].end].fill(true);
                if r + 1 < lines.len() && matches!(lines[r + 1].item, Some((0, _))) {
                    self.row_tail_follower[lines[r + 1].start..lines[r + 1].end]
                        .fill(true);
                }
            }
        }
        self.list_native_runs(&lines);
        let closed_spans: Vec<(usize, usize)> = regions
            .iter()
            .filter(|r| r.end != usize::MAX)
            .map(|r| (r.start, r.end))
            .collect();
        let scored_spans: Vec<(usize, usize)> = regions
            .iter()
            .filter(|r| r.scored && r.end != usize::MAX)
            .map(|r| (r.start, r.end))
            .collect();
        let unscored_spans: Vec<(usize, usize)> = regions
            .iter()
            .filter(|r| !r.scored && r.end != usize::MAX)
            .map(|r| (r.start, r.end))
            .collect();
        if !regions.is_empty() {
            let mut regions = regions;
            for region in &mut regions {
                region.modeled = !region.in_block && region.end != usize::MAX;
            }
            for a in 0..regions.len() {
                if regions[a].modeled || regions[a].end == usize::MAX {
                    continue;
                }
                for b in 0..regions.len() {
                    if a != b
                        && regions[b].start >= regions[a].start
                        && regions[b].end <= regions[a].end
                    {
                        regions[b].modeled = false;
                    }
                }
            }
            self.modeled_regions = regions
                .iter()
                .filter(|r| r.modeled)
                .map(|r| (r.start, r.end))
                .collect();
            for region in &regions {
                if region.modeled {
                    self.list_finalize_region(region, &regions);
                }
            }
            self.list_table_lines(&lines, &regions);
            self.apply_table_list_joins(&lines, &regions);
            self.list_quote_deflist_charges(&lines, &regions);
        }
        self.list_top_level_quote_charges(
            &lines,
            &closed_spans,
            &scored_spans,
            &unscored_spans,
        );
    }

    fn list_top_level_quote_charges(
        &mut self,
        lines: &[NumberingLine],
        closed_spans: &[(usize, usize)],
        scored_spans: &[(usize, usize)],
        unscored_spans: &[(usize, usize)],
    ) {
        let native_marks: Vec<bool> = self
            .native_interior
            .iter()
            .zip(self.native_entry.iter())
            .map(|(interior, entry)| *interior || *entry)
            .collect();
        let is_covered = |line: &NumberingLine| {
            closed_spans
                .iter()
                .any(|&(s, e)| line.start >= s && line.start <= e)
                || line.item.is_some()
                || (line.start..line.end).any(|t| native_marks[t])
        };
        let quoted_deflist =
            self.list_top_level_deflist_charges(lines, &is_covered, scored_spans);
        self.list_top_level_unscored_quote_boundaries(lines, &is_covered, unscored_spans);
        let zone_lines: Vec<usize> = (0..lines.len()).collect();
        self.charge_zone_quote_runs(
            lines,
            &zone_lines,
            &is_covered,
            true,
            true,
            Some(&quoted_deflist),
        );
    }

    fn list_top_level_unscored_quote_boundaries(
        &mut self,
        lines: &[NumberingLine],
        is_covered: &dyn Fn(&NumberingLine) -> bool,
        unscored_spans: &[(usize, usize)],
    ) {
        for index in 1..lines.len() {
            let line = &lines[index];
            if is_covered(line) || !self.numbering_line_is_quote(line) {
                continue;
            }
            let prev = &lines[index - 1];
            if !unscored_spans
                .iter()
                .any(|&(_, end)| prev.start <= end && end < prev.end)
            {
                continue;
            }
            let b = prev.break_idx.expect("previous line has a break");
            if self.tokens[b].token == Token::LineBreak {
                self.block_newline[b] = true;
            } else {
                self.block_para[b] = true;
            }
        }
    }

    fn list_top_level_deflist_charges(
        &mut self,
        lines: &[NumberingLine],
        is_covered: &dyn Fn(&NumberingLine) -> bool,
        scored_spans: &[(usize, usize)],
    ) -> Vec<bool> {
        let mut quoted_marks = vec![false; lines.len()];
        let mut i = 0usize;
        while i < lines.len() {
            let line = &lines[i];
            if is_covered(line) {
                i += 1;
                continue;
            }
            let text = self.numbering_line_text_masked_expanded(line);
            let quote = self.numbering_line_is_quote(line);
            if quote {
                let content = quoted_deflist_content(&text)
                    .map(|(content, _)| content)
                    .unwrap_or("");
                if !content.starts_with(": ") {
                    i += 1;
                    continue;
                }
                let mut group = vec![i];
                let mut contents = vec![content.to_owned()];
                let mut last_deflist = 0usize;
                let group_depth = quote_line_depth(text.trim_start()).unwrap_or(0);
                let mut j = i + 1;
                while j < lines.len() {
                    if lines[j - 1]
                        .break_idx
                        .is_some_and(|b| self.tokens[b].token == Token::ParagraphBreak)
                    {
                        break;
                    }
                    let next = &lines[j];
                    if is_covered(next) || !self.numbering_line_is_quote(next) {
                        break;
                    }
                    let next_text = self.numbering_line_text_masked_expanded(next);
                    match quoted_deflist_content(&next_text) {
                        Some((next_content, false)) if next_content.starts_with(": ") => {
                            let next_depth = quote_line_depth(next_text.trim_start());
                            if next_depth != Some(group_depth) {
                                break;
                            }
                            group.push(j);
                            contents.push(next_content.to_owned());
                            last_deflist = group.len() - 1;
                            j += 1;
                        }
                        Some((_, true)) => {
                            group.push(j);
                            contents.push(String::new());
                            j += 1;
                        }
                        _ => break,
                    }
                }
                group.truncate(last_deflist + 1);
                contents.truncate(last_deflist + 1);
                j = i + group.len();
                let breaks: Vec<Option<usize>> =
                    group.iter().map(|&n| lines[n].break_idx).collect();
                let (tokens, term_breaks) =
                    deflist_block_tokens(&contents, &breaks, self.tokens);
                self.deflist_total += tokens;
                for b in term_breaks {
                    self.block_newline[b] = true;
                }
                for &n in &group {
                    quoted_marks[n] = true;
                }
                i = j;
            } else if text.starts_with(": ") && self.raw_deflist_can_start(lines, i) {
                let mut group = vec![i];
                let mut j = i + 1;
                while j < lines.len() {
                    let next = &lines[j];
                    if is_covered(next) {
                        break;
                    }
                    let next_text = self.numbering_line_text_masked_expanded(next);
                    if next_text.starts_with(": ") {
                        group.push(j);
                        j += 1;
                    } else {
                        break;
                    }
                }
                let contents: Vec<String> = group
                    .iter()
                    .map(|&n| self.numbering_line_text_masked_expanded(&lines[n]))
                    .collect();
                let breaks: Vec<Option<usize>> =
                    group.iter().map(|&n| lines[n].break_idx).collect();
                let (tokens, term_breaks) =
                    deflist_block_tokens(&contents, &breaks, self.tokens);
                self.deflist_total += tokens;
                for b in term_breaks {
                    self.block_newline[b] = true;
                }
                let suppress_trail = self.deflist_preceding_trail(lines, i, is_covered);
                for (pos, &n) in group.iter().enumerate() {
                    let defline = &lines[n];
                    let content_end = self.deflist_content_end(defline);
                    self.block_interior[defline.start..content_end].fill(true);
                    self.quote_interior[defline.start..content_end].fill(true);
                    if pos == 0 {
                        self.block_boundary[defline.start] = true;
                        self.trail_block[defline.start] = suppress_trail;
                    }
                }
                self.mark_scored_list_swallow(lines, j, scored_spans);
                i = j;
            } else {
                i += 1;
            }
        }
        quoted_marks
    }

    fn numbering_line_is_quote(&self, line: &NumberingLine) -> bool {
        self.numbering_line_text(line)
            .trim_start_matches(['\u{2}', ' ', '\t'])
            .starts_with('>')
    }

    fn mark_scored_list_swallow(
        &mut self,
        lines: &[NumberingLine],
        index: usize,
        scored_spans: &[(usize, usize)],
    ) {
        let Some(opener) = lines.get(index) else {
            return;
        };
        let Some(&(start, end)) = scored_spans
            .iter()
            .find(|&&(s, _)| opener.start <= s && s < opener.end)
        else {
            return;
        };
        self.block_interior[start..=end].fill(true);
        self.quote_interior[start..=end].fill(true);
        let end_line = lines
            .iter()
            .position(|line| line.start <= end && end < line.end)
            .expect("scored region closer line");
        for next in lines.iter().skip(end_line + 1).take(1) {
            let content_end = self.deflist_content_end(next);
            self.block_interior[next.start..content_end].fill(true);
            self.quote_interior[next.start..content_end].fill(true);
        }
    }

    fn numbering_line_text_masked_expanded(&self, line: &NumberingLine) -> String {
        self.numbering_line_text_masked(line).replace('\t', "    ")
    }

    fn deflist_content_end(&self, line: &NumberingLine) -> usize {
        let input_tail = usize::from(
            self.tokens
                .last()
                .is_some_and(|token| token.token == Token::InputEnd),
        );
        line.break_idx
            .unwrap_or_else(|| line.end.saturating_sub(input_tail))
    }

    fn raw_deflist_can_start(&self, lines: &[NumberingLine], index: usize) -> bool {
        if index == 0 {
            return true;
        }
        let prev = &lines[index - 1];
        prev.break_idx.is_none_or(|b| {
            !self.break_dead[b] || !(prev.start..prev.end).any(|k| self.explicit_delim[k])
        })
    }

    fn deflist_preceding_trail(
        &self,
        lines: &[NumberingLine],
        index: usize,
        is_covered: &dyn Fn(&NumberingLine) -> bool,
    ) -> bool {
        if index == 0 {
            return false;
        }
        let prev = &lines[index - 1];
        if is_covered(prev)
            || self.numbering_line_is_quote(prev)
            || self
                .numbering_line_text_masked_expanded(prev)
                .starts_with(": ")
        {
            return false;
        }
        prev.break_idx.is_some_and(|b| {
            self.tokens[b].token == Token::LineBreak
                && !self.break_dead[b]
                && !self.break_boundary[b]
                && !self.break_trail_single[b]
        })
    }

    fn numbering_lines(&self) -> Vec<NumberingLine> {
        let tokens = self.tokens;
        let mut lines: Vec<NumberingLine> = Vec::new();
        let mut start = 0usize;
        let mut text = String::new();
        let mut first_content: Option<usize> = None;
        let mut has_comment = false;
        let mut raw_state = 0u8;
        let mut i = 0usize;
        while i < tokens.len() {
            let token = &tokens[i];
            let idx = i;
            i += 1;
            if token.token == Token::InputEnd {
                break;
            }
            if self.deleted[idx] {
                if token.token == Token::LeftComment {
                    has_comment = true;
                }
                continue;
            }
            let is_break =
                matches!(token.token, Token::LineBreak | Token::ParagraphBreak);
            match raw_state {
                1 => {
                    if is_break && !self.raw_span_contains(token.span_start()) {
                        raw_state = 0;
                    } else {
                        text.push_str(token.slice_in(self.source));
                        first_content =
                            first_content.or_else(|| (!is_break).then_some(idx));
                        if token.token == Token::Raw {
                            raw_state = 0;
                        }
                        continue;
                    }
                }
                2 => {
                    if token.token == Token::RightRaw {
                        raw_state = 0;
                        text.push_str(token.slice_in(self.source));
                        first_content = first_content.or(Some(idx));
                        continue;
                    }
                    if is_break {
                        raw_state = 0;
                    } else {
                        text.push_str(token.slice_in(self.source));
                        first_content = first_content.or(Some(idx));
                        continue;
                    }
                }
                _ => match token.token {
                    Token::Raw => {
                        raw_state = 1;
                        text.push_str(token.slice_in(self.source));
                        if first_content.is_none() {
                            first_content = Some(idx);
                        }
                        continue;
                    }
                    Token::LeftRaw => {
                        raw_state = 2;
                        text.push_str(token.slice_in(self.source));
                        if first_content.is_none() {
                            first_content = Some(idx);
                        }
                        continue;
                    }
                    _ => {}
                },
            }
            if is_break {
                lines.push(NumberingLine {
                    start,
                    end: idx + 1,
                    break_idx: Some(idx),
                    first_content,
                    item: if self.literal_list_start[start] {
                        None
                    } else {
                        numbering_line_item(&text)
                    },
                    comment_space: text.trim().is_empty() && has_comment,
                });
                start = idx + 1;
                text.clear();
                first_content = None;
                has_comment = false;
                continue;
            }
            if self.block_interior[idx] {
                text.push('\u{1}');
            } else {
                text.push_str(token.slice_in(self.source));
            }
            if first_content.is_none() {
                first_content = Some(idx);
            }
        }
        lines.push(NumberingLine {
            start,
            end: tokens.len(),
            break_idx: None,
            first_content,
            item: numbering_line_item(&text),
            comment_space: text.trim().is_empty() && has_comment,
        });
        lines
    }

    fn list_native_runs(&mut self, lines: &[NumberingLine]) {
        let tokens = self.tokens;
        let mut li = 0usize;
        while li < lines.len() {
            let Some((0, marker)) = lines[li].item else {
                li += 1;
                continue;
            };
            let mut depths: Vec<usize> = vec![0];
            let mut last = li;
            let mut j = li + 1;
            while j < lines.len() {
                if lines[j - 1]
                    .break_idx
                    .is_some_and(|b| tokens[b].token == Token::ParagraphBreak)
                {
                    break;
                }
                let line = &lines[j];
                if line.comment_space {
                    last = j;
                    j += 1;
                    continue;
                }
                match line.item {
                    Some((0, m)) if m == marker => {
                        depths.push(0);
                        last = j;
                        j += 1;
                    }
                    Some((d, _)) if d > 0 => {
                        depths.push(d);
                        last = j;
                        j += 1;
                    }
                    _ => break,
                }
            }
            self.list_total += usize::from(!self.row_tail_follower[lines[li].start])
                * native_list_token_count(&depths);
            if let Some(first) = lines[li].first_content {
                self.native_entry[first] = true;
            }
            if li > 0
                && let Some(prev_break) = lines[li - 1].break_idx
                && tokens[prev_break].token == Token::LineBreak
            {
                self.break_dead[prev_break] = true;
            }
            for line in &lines[li..=last] {
                for k in line.start..line.end {
                    if Some(k) == line.break_idx
                        && tokens[k].token == Token::ParagraphBreak
                    {
                        continue;
                    }
                    self.native_interior[k] = true;
                    if Some(k) == line.break_idx {
                        self.break_dead[k] = true;
                    }
                }
            }
            li = j.max(li + 1);
        }
    }

    fn list_explicit_regions(&self) -> (Vec<ListRegion>, Vec<(String, usize, usize)>) {
        let tokens = self.tokens;
        let source = self.source;
        let mut list_closers: Vec<usize> = Vec::new();
        for (idx, token) in tokens.iter().enumerate() {
            if token.token != Token::LeftBlockEnd
                || self.deleted[idx]
                || self.block_interior[idx]
                || self.raw_span_contains(token.span_start())
            {
                continue;
            }
            if let Some(delim) = wikidot_block_delimiter_parts(tokens, idx, source)
                && (delim.name == "ul" || delim.name == "ol")
                && !delim.scored
            {
                list_closers.push(idx);
            }
        }
        let mut regions: Vec<ListRegion> = Vec::new();
        let mut stack: Vec<ListFrame> = Vec::new();
        let mut blocks: Vec<(String, bool, usize)> = Vec::new();
        let mut block_ranges: Vec<(String, usize, usize)> = Vec::new();
        let mut i = 0usize;
        while i < tokens.len() {
            let token = &tokens[i];
            let idx = i;
            i += 1;
            if self.deleted[idx] || self.block_interior[idx] {
                continue;
            }
            if self.raw_span_contains(token.span_start()) {
                continue;
            }
            match token.token {
                Token::LeftBlock => {
                    if let Some(delim) =
                        wikidot_block_delimiter_parts(tokens, idx, source)
                    {
                        if delim.name == "ul" || delim.name == "ol" {
                            let upper = wikidot_delimiter_is_upper(source, tokens, idx);
                            let open_lists = stack
                                .iter()
                                .filter(|frame| matches!(frame, ListFrame::List(_)))
                                .count();
                            let before = list_closers.partition_point(|&c| c < idx);
                            let remaining = list_closers.len() - before;
                            let has_later = list_closers
                                .partition_point(|&c| c <= delim.end)
                                < list_closers.len();
                            let admitted = has_later
                                && (upper || open_lists == 0 || remaining > open_lists);
                            if admitted {
                                let parent =
                                    stack.iter().rev().find_map(|frame| match frame {
                                        ListFrame::List(r) => Some(*r),
                                        _ => None,
                                    });
                                regions.push(ListRegion {
                                    start: idx,
                                    opener_end: delim.end,
                                    closer_start: usize::MAX,
                                    end: usize::MAX,
                                    upper,
                                    scored: delim.scored,
                                    in_block: blocks.iter().any(|(name, scored, _)| {
                                        !matches!(
                                            name.as_str(),
                                            "table" | "row" | "cell" | "hcell" | "hidden"
                                        ) && (*scored
                                            || !matches!(name.as_str(), "span" | "size"))
                                    }),
                                    modeled: false,
                                    parent,
                                    items: Vec::new(),
                                    pseudo_items: Vec::new(),
                                    children: Vec::new(),
                                });
                                stack.push(ListFrame::List(regions.len() - 1));
                                i = delim.end + 1;
                            }
                        } else if delim.name == "li" {
                            if delim.scored
                                && matches!(stack.last(), Some(ListFrame::Item { .. }))
                            {
                                continue;
                            }
                            let drop_item = usize::from(matches!(
                                stack.last(),
                                Some(ListFrame::Item { .. } | ListFrame::Pseudo { .. })
                            ));
                            stack.truncate(stack.len() - drop_item);
                            i = stack
                                .last()
                                .copied()
                                .map(|frame| {
                                    let region = match frame {
                                        ListFrame::List(region)
                                        | ListFrame::Item { region, .. }
                                        | ListFrame::Pseudo { region, .. } => region,
                                    };
                                    if delim.scored {
                                        stack.push(ListFrame::Pseudo {
                                            opener_start: idx,
                                            opener_end: delim.end,
                                            region,
                                        });
                                    } else {
                                        stack.push(ListFrame::Item {
                                            opener_start: idx,
                                            opener_end: delim.end,
                                            region,
                                        });
                                    }
                                    delim.end + 1
                                })
                                .unwrap_or(i);
                        } else {
                            blocks.push((delim.name.clone(), delim.scored, idx));
                        }
                    }
                }
                Token::LeftBlockEnd => {
                    if let Some(delim) =
                        wikidot_block_delimiter_parts(tokens, idx, source)
                    {
                        if delim.name == "li" {
                            if delim.scored
                                && !matches!(stack.last(), Some(ListFrame::Pseudo { .. }))
                            {
                                continue;
                            }
                            match stack.last().copied() {
                                Some(ListFrame::Item {
                                    opener_start,
                                    opener_end,
                                    region,
                                }) => {
                                    stack.pop();
                                    regions[region].items.push(ListRegionItem {
                                        opener_start,
                                        opener_end,
                                        closer_start: idx,
                                        closer_end: delim.end,
                                    });
                                    i = delim.end + 1;
                                }
                                Some(ListFrame::Pseudo {
                                    opener_start,
                                    opener_end,
                                    region,
                                }) => {
                                    stack.pop();
                                    regions[region].pseudo_items.push(ListRegionItem {
                                        opener_start,
                                        opener_end,
                                        closer_start: idx,
                                        closer_end: delim.end,
                                    });
                                    i = delim.end + 1;
                                }
                                _ => {
                                    if !delim.scored
                                        && let Some(pos) =
                                            stack.iter().rposition(|frame| {
                                                matches!(frame, ListFrame::Item { .. })
                                            })
                                        && let ListFrame::Item {
                                            opener_start,
                                            opener_end,
                                            region,
                                        } = stack.remove(pos)
                                    {
                                        regions[region].items.push(ListRegionItem {
                                            opener_start,
                                            opener_end,
                                            closer_start: idx,
                                            closer_end: delim.end,
                                        });
                                        i = delim.end + 1;
                                    }
                                }
                            }
                        } else if delim.name == "ul" || delim.name == "ol" {
                            if !delim.scored {
                                let mut target = None;
                                for (pos, frame) in stack.iter().enumerate().rev() {
                                    if let ListFrame::List(region) = frame {
                                        target = Some((pos, *region));
                                        break;
                                    }
                                }
                                i = target
                                    .map(|(pos, region)| {
                                        stack.truncate(pos);
                                        regions[region].closer_start = idx;
                                        regions[region].end = delim.end;
                                        if let Some(parent) =
                                            stack.iter().rev().find_map(|frame| {
                                                match frame {
                                                    ListFrame::List(r) => Some(*r),
                                                    _ => None,
                                                }
                                            })
                                        {
                                            regions[parent].children.push(region);
                                        }
                                        delim.end + 1
                                    })
                                    .unwrap_or(i);
                            }
                        } else if let Some(pos) =
                            blocks.iter().rposition(|(name, _, _)| name == &delim.name)
                        {
                            let (name, _, start) = blocks[pos].clone();
                            block_ranges.push((name, start, idx));
                            blocks.truncate(pos);
                        }
                    }
                }
                _ => {}
            }
        }
        for (name, _, start) in blocks {
            block_ranges.push((name, start, tokens.len().saturating_sub(1)));
        }
        (regions, block_ranges)
    }

    fn list_finalize_region(&mut self, region: &ListRegion, regions: &[ListRegion]) {
        if region.scored {
            let j = (0..region.start)
                .rev()
                .find(|&j| {
                    (!self.deleted[j] && !self.block_interior[j])
                        || self.skip_para_boundary[j]
                        || self.no_para_event[j] != 0
                })
                .unwrap_or(0);
            let skip_tableadv_para = self.tokens[j].token == Token::ParagraphBreak
                && (0..j)
                    .rev()
                    .find(|&k| {
                        !self.deleted[k] && self.tokens[k].token != Token::Whitespace
                    })
                    .is_some_and(|k| {
                        self.skip_tableadv_boundary[k] && self.no_para_event[k] == 0
                    });
            let mark = !skip_tableadv_para
                && !self.skip_para_boundary[j]
                && self.no_para_event[j] == 0
                && matches!(
                    self.tokens[j].token,
                    Token::LineBreak | Token::ParagraphBreak
                );
            self.break_dead[j] = self.break_dead[j] || mark;
        }
        self.in_explicit[region.start..=region.end].fill(true);
        self.unscored_list_end[region.end] |= !region.scored;
        self.explicit_delim[region.start..=region.opener_end].fill(true);
        self.explicit_delim[region.closer_start..=region.end].fill(true);
        let lower = !region.upper;
        let allowed = !lower || !self.row_tail_header[region.start];
        let base_tokens = 2 * region.items.len() + 2 * usize::from(lower);
        self.list_total += usize::from(allowed) * base_tokens;
        let event = u8::from(lower);
        self.list_event[region.start] = self.list_event[region.start].max(event);
        self.list_event[region.closer_start] =
            self.list_event[region.closer_start].max(event * 2);
        for item in &region.items {
            self.explicit_delim[item.opener_start..=item.opener_end].fill(true);
            self.explicit_delim[item.closer_start..=item.closer_end].fill(true);
            let mut k = item.opener_end + 1;
            while k < item.closer_start {
                let is_deleted = self.deleted[k];
                let is_break = matches!(
                    self.tokens[k].token,
                    Token::LineBreak | Token::ParagraphBreak
                );
                if !is_deleted && !is_break {
                    break;
                }
                self.break_dead[k] = self.break_dead[k] || !is_deleted;
                k += 1;
            }
        }
        let mut covered: Vec<(usize, usize)> = Vec::new();
        for item in &region.items {
            covered.push((item.opener_start, item.closer_end));
        }
        for item in &region.pseudo_items {
            covered.push((item.opener_start, item.closer_end));
        }
        for &child in &region.children {
            covered.push((regions[child].start, regions[child].end));
        }

        let has_children = !region.items.is_empty()
            || !region.pseudo_items.is_empty()
            || !region.children.is_empty();
        let mut k = region.opener_end + 1;
        while k < region.closer_start {
            if covered.iter().any(|&(s, e)| k >= s && k <= e) {
                k += 1;
                continue;
            }
            let after_scoped_close = k > 0
                && (self.no_para_event[k - 1] == 2 || self.skip_para_boundary[k - 1]);
            let trailing_para = self.tokens[k].token == Token::ParagraphBreak
                && (k + 1..region.closer_start).all(|m| {
                    self.deleted[m]
                        || matches!(
                            self.tokens[m].token,
                            Token::LineBreak | Token::ParagraphBreak | Token::Whitespace
                        )
                });
            if !after_scoped_close
                && (self.tokens[k].token == Token::LineBreak
                    || ((has_children || trailing_para)
                        && self.tokens[k].token == Token::ParagraphBreak))
            {
                self.break_dead[k] = true;
            }
            k += 1;
        }
        self.list_trail(region.end, region.scored);
    }

    fn list_trail(&mut self, end: usize, scored: bool) {
        let tokens = self.tokens;
        let mut j = (end + 1..tokens.len())
            .find(|&i| {
                !self.deleted[i]
                    && (!self.block_interior[i]
                        || self.skip_para_boundary[i]
                        || self.no_para_event[i] != 0)
            })
            .unwrap_or(tokens.len());
        let mut run: Vec<usize> = Vec::new();
        let mut newlines = 0usize;
        let mut block_stop_is_skip = false;
        let mut block_stop_is_tableadv = false;
        while j < tokens.len() {
            if self.skip_para_boundary[j] || self.no_para_event[j] != 0 {
                block_stop_is_skip = self.skip_para_boundary[j];
                block_stop_is_tableadv = self.skip_tableadv_boundary[j];
                break;
            }
            let token = tokens[j].token;
            let active = !self.deleted[j] && !self.block_interior[j];
            let is_line = active && token == Token::LineBreak;
            let is_para = active && token == Token::ParagraphBreak;
            let is_space = token == Token::Whitespace || !active;
            if !is_line && !is_para && !is_space {
                break;
            }
            let break_token = is_line || is_para;
            run.extend(break_token.then_some(j));
            newlines += usize::from(is_line)
                + tokens[j]
                    .slice_in(self.source)
                    .bytes()
                    .filter(|&b| b == b'\n')
                    .count()
                    * usize::from(is_para);
            j += 1;
        }
        let at_eof = j >= tokens.len() || tokens[j].token == Token::InputEnd;
        if at_eof {
            self.list_eof_bare = true;
            self.list_eof_trail |= !scored;
            run.iter().for_each(|&b| self.break_dead[b] = true);
        } else {
            let tableadv_stop = block_stop_is_tableadv && newlines >= 2;
            let dead_all = newlines == 1
                || (scored && !tableadv_stop && (newlines == 2 || block_stop_is_skip));
            let trail_single = newlines == 2 && !scored;
            let boundary = (newlines >= 3 && !dead_all) || tableadv_stop;
            if let Some(&first) = run.first() {
                self.break_trail_single[first] |= trail_single;
                self.break_boundary[first] |= boundary;
                if dead_all {
                    self.break_dead[first] = true;
                }
            }
            if dead_all || trail_single || boundary {
                run.iter().skip(1).for_each(|&b| self.break_dead[b] = true);
            }
        }
    }

    fn list_table_lines(&mut self, lines: &[NumberingLine], regions: &[ListRegion]) {
        let mut body_of: Vec<i64> = vec![-1; self.tokens.len()];
        let mut items: Vec<(&ListRegionItem, bool)> = regions
            .iter()
            .filter(|r| r.modeled)
            .flat_map(|r| {
                r.items
                    .iter()
                    .map(|item| (item, false))
                    .chain(r.pseudo_items.iter().map(|item| (item, true)))
            })
            .collect();
        items.sort_by_key(|(item, _)| {
            std::cmp::Reverse(item.closer_start - item.opener_start)
        });
        let mut first_body_line: Vec<bool> = vec![false; lines.len()];
        let mut line_of: Vec<i64> = vec![-1; self.tokens.len()];
        for (n, line) in lines.iter().enumerate() {
            line_of[line.start..line.end].fill(n as i64);
        }
        for (id, (item, is_pseudo)) in items.iter().enumerate() {
            body_of[item.opener_end + 1..item.closer_start].fill(id as i64);
            if *is_pseudo {
                continue;
            }
            let mut k = item.opener_end + 1;
            while k < item.closer_start {
                if !self.deleted[k]
                    && !matches!(
                        self.tokens[k].token,
                        Token::LineBreak | Token::ParagraphBreak
                    )
                    && line_of[k] >= 0
                {
                    first_body_line[line_of[k] as usize] = true;
                    break;
                }
                k += 1;
            }
        }
        for (n, line) in lines.iter().enumerate() {
            let Some(fc) = line.first_content else {
                continue;
            };
            if !self.in_explicit[fc] || self.explicit_delim[fc] {
                continue;
            }
            let prev_dead =
                n == 0 || lines[n - 1].break_idx.is_none_or(|b| self.break_dead[b]);
            let in_lead = body_of[fc] < 0
                && regions.iter().any(|region| {
                    region.modeled
                        && fc > region.opener_end
                        && fc < region.closer_start
                        && region
                            .items
                            .iter()
                            .chain(region.pseudo_items.iter())
                            .all(|item| fc < item.opener_start)
                        && region
                            .children
                            .iter()
                            .all(|&child| fc < regions[child].start)
                });
            let table_ok =
                (body_of[fc] >= 0 && !first_body_line[n] && !prev_dead) || in_lead;
            if !table_ok {
                self.table_suppressed[fc] = true;
            } else if in_lead
                && body_of[fc] < 0
                && is_table_column_token(self.tokens[fc].token)
                && n > 0
                && let Some(b) = lines[n - 1].break_idx
                && self.tokens[b].token == Token::LineBreak
            {
                self.break_dead[b] = false;
            }
        }
    }

    fn line_is_unsuppressed_table_row(
        &self,
        line: &NumberingLine,
        stop_at: Option<usize>,
    ) -> bool {
        let end = stop_at.map_or(line.end, |s| s.min(line.end));
        (line.start..end)
            .find(|&j| {
                !self.deleted[j]
                    && !matches!(
                        self.tokens[j].token,
                        Token::InputStart | Token::Whitespace
                    )
            })
            .is_some_and(|fc| {
                if !is_table_column_token(self.tokens[fc].token)
                    || self.table_suppressed[fc]
                {
                    return false;
                }
                let mut delim_count = 0usize;
                let mut last_non_ws_is_delim = false;
                for j in (fc..end).filter(|&j| !self.deleted[j]) {
                    match self.tokens[j].token {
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
                }
                delim_count >= 2 && last_non_ws_is_delim
            })
    }

    fn swallow_to_table_end(&mut self, from: usize) {
        let mut k = from;
        while k < self.tokens.len() {
            match self.tokens[k].token {
                Token::InputEnd => break,
                Token::ParagraphBreak => {
                    self.break_boundary[k] = true;
                    self.break_trail_single[k] = false;
                    break;
                }
                Token::LineBreak => {
                    let next = (k + 1..self.tokens.len()).find(|&n| {
                        !self.deleted[n] && self.tokens[n].token != Token::Whitespace
                    });
                    if let Some(n) = next {
                        if is_table_column_token(self.tokens[n].token) {
                            self.break_dead[k] = true;
                            break;
                        }
                        if self.tokens[n].token == Token::LeftBlockEnd
                            && let Some(d) =
                                wikidot_block_delimiter_parts(self.tokens, n, self.source)
                            && matches!(d.name.as_str(), "ul" | "ol")
                            && let Some(b) = (d.end + 1..self.tokens.len()).find(|&m| {
                                !self.deleted[m]
                                    && self.tokens[m].token != Token::Whitespace
                            })
                            && matches!(
                                self.tokens[b].token,
                                Token::LineBreak | Token::ParagraphBreak
                            )
                        {
                            self.break_trail_single[b] = false;
                        }
                    }
                    self.break_boundary[k] = true;
                    self.break_trail_single[k] = false;
                    break;
                }
                _ => {
                    self.block_interior[k] = true;
                }
            }
            k += 1;
        }
    }

    fn apply_table_list_joins(
        &mut self,
        lines: &[NumberingLine],
        regions: &[ListRegion],
    ) {
        for region in regions
            .iter()
            .filter(|r| !r.in_block && r.end != usize::MAX)
        {
            if region.modeled && region.scored && region.parent.is_none() {
                let prev = (0..region.start).rev().find(|&k| {
                    !self.deleted[k]
                        && !matches!(
                            self.tokens[k].token,
                            Token::LineBreak | Token::ParagraphBreak | Token::Whitespace
                        )
                });
                if let Some(p) = prev
                    && let Some(prev_line) =
                        lines.iter().find(|line| line.start <= p && p < line.end)
                    && self.line_is_unsuppressed_table_row(prev_line, None)
                {
                    self.swallow_to_table_end(region.start);
                }
            }
            if region.modeled && !region.scored {
                let mut k = region.end + 1;
                let mut nl_idx: Option<usize> = None;
                let mut nl_count = 0usize;
                while k < self.tokens.len() {
                    if self.deleted[k] || self.tokens[k].token == Token::Whitespace {
                        k += 1;
                        continue;
                    }
                    if self.tokens[k].token == Token::LineBreak {
                        nl_idx = Some(k);
                        nl_count += 1;
                        k += 1;
                        continue;
                    }
                    break;
                }
                if nl_count <= 1
                    && k < self.tokens.len()
                    && is_table_column_token(self.tokens[k].token)
                {
                    self.table_suppressed[k] = true;
                } else if nl_count == 1
                    && k < self.tokens.len()
                    && matches!(
                        self.tokens[k].token,
                        Token::BulletItem | Token::NumberedItem
                    )
                    && let Some(b) = nl_idx
                    && let Some(closer_line) = lines.iter().position(|line| {
                        line.start <= region.closer_start
                            && region.closer_start < line.end
                    })
                    && closer_line > 0
                    && self.line_is_unsuppressed_table_row(&lines[closer_line - 1], None)
                    && lines[closer_line]
                        .first_content
                        .is_some_and(|fc| self.explicit_delim[fc])
                {
                    self.break_dead[b] = false;
                    self.block_para[b] = true;
                }
            }
            for item in region.items.iter().chain(&region.pseudo_items) {
                for line in lines.iter().filter(|line| {
                    line.start > item.opener_end
                        && line.start < item.closer_start
                        && line.end > item.closer_start
                }) {
                    if self.line_is_unsuppressed_table_row(line, Some(item.closer_start))
                    {
                        self.block_interior[item.closer_start..=item.closer_end]
                            .fill(true);
                        let mut after = item.closer_end + 1;
                        let mut bridge_nls: Vec<usize> = Vec::new();
                        while after < self.tokens.len() {
                            if self.deleted[after]
                                || self.explicit_delim[after]
                                || self.tokens[after].token == Token::Whitespace
                            {
                                after += 1;
                            } else if self.tokens[after].token == Token::LineBreak
                                && (bridge_nls.is_empty()
                                    || (after + 1..self.tokens.len())
                                        .find(|&n| {
                                            !self.deleted[n]
                                                && self.tokens[n].token
                                                    != Token::Whitespace
                                        })
                                        .is_some_and(|n| self.explicit_delim[n]))
                            {
                                bridge_nls.push(after);
                                after += 1;
                            } else {
                                break;
                            }
                        }
                        if after < self.tokens.len()
                            && is_table_column_token(self.tokens[after].token)
                        {
                            self.table_suppressed[after] = false;
                            self.table_merge_prev[after] = true;
                            for b in bridge_nls {
                                self.break_dead[b] = true;
                            }
                        } else if after < self.tokens.len()
                            && !matches!(
                                self.tokens[after].token,
                                Token::LineBreak
                                    | Token::ParagraphBreak
                                    | Token::InputEnd
                            )
                        {
                            for b in bridge_nls {
                                self.break_dead[b] = true;
                            }
                            self.swallow_to_table_end(after);
                        }
                    }
                }
            }
        }
    }

    fn pass_heading(&mut self) {
        let tokens = self.tokens;
        let source = self.source;
        let mut i = 0usize;
        let mut raw_state = 0u8;
        while i < tokens.len() {
            let line_start = i;
            while i < tokens.len()
                && !matches!(
                    tokens[i].token,
                    Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                )
            {
                i += 1;
            }
            let line_end = i;
            let mut active_start = None;
            for k in line_start..line_end {
                if self.deleted[k] || self.block_interior[k] {
                    continue;
                }
                match raw_state {
                    1 => {
                        if tokens[k].token == Token::Raw {
                            raw_state = 0;
                        }
                    }
                    2 => {
                        if tokens[k].token == Token::RightRaw {
                            raw_state = 0;
                        }
                    }
                    _ => match tokens[k].token {
                        Token::Raw => raw_state = 1,
                        Token::LeftRaw => raw_state = 2,
                        Token::InputStart => {}
                        _ if active_start.is_none() => active_start = Some(k),
                        _ => {}
                    },
                }
            }
            if let Some(start) = active_start
                && line_end > start
                && !self.raw_span_contains(tokens[start].span_start())
                && !self.native_interior[start]
                && !self.quote_interior[start]
            {
                let start_off = tokens[start].span_start();
                let end_off = tokens[line_end - 1].span_end();
                let bytes = &source.as_bytes()[start_off..end_off];
                let pluses = bytes.iter().take_while(|&&b| b == b'+').count();
                let after_star = pluses + usize::from(bytes.get(pluses) == Some(&b'*'));
                if (1..=6).contains(&pluses)
                    && matches!(bytes.get(after_star), Some(b' ' | b'\t'))
                {
                    self.pre_list_block_total += 2;
                    self.block_boundary[start] = true;
                    self.block_interior[start..line_end].fill(true);
                    if start > 0 && tokens[start - 1].token == Token::LineBreak {
                        if self.in_explicit[start] {
                            self.break_dead[start - 1] = true;
                        } else if self.break_dead[start - 1]
                            && let Some(prev) = (0..start - 1).rev().find(|&k| {
                                !self.deleted[k] && tokens[k].token != Token::Whitespace
                            })
                            && self.unscored_list_end[prev]
                            && !self.break_trail_single[start - 1]
                        {
                            self.break_dead[start - 1] = false;
                            self.break_trail_single[start - 1] = true;
                        }
                    }
                }
            }
            if i < tokens.len() && tokens[i].token == Token::ParagraphBreak {
                if raw_state == 1 {
                    raw_state = 0;
                }
            } else if i < tokens.len()
                && tokens[i].token == Token::LineBreak
                && raw_state == 2
            {
                raw_state = 0;
            }
            i += 1;
        }
    }

    fn numbering_line_text(&self, line: &NumberingLine) -> &str {
        let start = self.tokens[line.start].span_start();
        let end = match line.break_idx {
            Some(b) => self.tokens[b].span_start(),
            None => self.tokens[line.end - 1].span_end(),
        };
        &self.source[start..end]
    }

    fn numbering_line_text_masked(&self, line: &NumberingLine) -> String {
        let text = self.numbering_line_text(line);
        let base = self.tokens[line.start].span_start();
        text.char_indices()
            .map(|(off, ch)| {
                if self.raw_span_contains(base + off) {
                    '\u{1}'
                } else {
                    ch
                }
            })
            .collect()
    }

    fn charge_zone_quote_runs(
        &mut self,
        lines: &[NumberingLine],
        zone_lines: &[usize],
        is_covered: &dyn Fn(&NumberingLine) -> bool,
        flush_pending: bool,
        flush_eof: bool,
        deflist_lines: Option<&[bool]>,
    ) -> bool {
        let mut run_start: Option<usize> = None;
        let mut run_end = 0usize;
        let mut prev_segment_break: Option<usize> = None;
        let mut trailing_real = false;
        for (pos, &n) in zone_lines.iter().enumerate() {
            let line = &lines[n];
            let is_quote = !is_covered(line) && self.numbering_line_is_quote(line);
            let split_before = is_quote
                && run_start.is_some()
                && lines[zone_lines[pos - 1]]
                    .break_idx
                    .is_some_and(|b| self.tokens[b].token == Token::ParagraphBreak);
            if is_quote && !split_before {
                if run_start.is_none() {
                    run_start = Some(pos);
                    if pos > 0 {
                        let prev = &lines[zone_lines[pos - 1]];
                        if !is_covered(prev)
                            && !self.numbering_line_is_quote(prev)
                            && let Some(b) = prev.break_idx
                        {
                            self.break_dead[b] = true;
                        }
                    }
                }
                run_end = pos;
                continue;
            }
            if let Some(start_pos) = run_start.take() {
                trailing_real = self.charge_quote_run(
                    lines,
                    zone_lines,
                    start_pos,
                    run_end,
                    &mut prev_segment_break,
                    deflist_lines,
                );
            }
            if is_quote {
                run_start = Some(pos);
                run_end = pos;
            }
        }
        let ends_with_quote = run_start.is_some();
        if let Some(start_pos) = run_start.take() {
            trailing_real = self.charge_quote_run(
                lines,
                zone_lines,
                start_pos,
                run_end,
                &mut prev_segment_break,
                deflist_lines,
            );
        }
        if flush_pending {
            if let Some(b) = prev_segment_break {
                self.block_para[b] = true;
            } else if flush_eof
                && ends_with_quote
                && trailing_real
                && lines[zone_lines[run_end]].end > lines[zone_lines[run_end]].start
            {
                let last_line = &lines[zone_lines[run_end]];
                self.block_para[last_line.end - 1] = true;
            }
        }
        ends_with_quote && trailing_real
    }

    fn mark_trail_block(
        &mut self,
        lines: &[NumberingLine],
        regions: &[ListRegion],
        region: &ListRegion,
        single_line: bool,
    ) {
        for line in lines {
            if line.end <= region.end {
                continue;
            }
            let mut blocked = false;
            for other in regions {
                if std::ptr::eq(other, region)
                    || (other.start <= region.start && region.end <= other.end)
                {
                    continue;
                }
                if line.start >= other.start
                    && line.start < other.end
                    && !(other.start > region.end && other.end != usize::MAX)
                {
                    blocked = true;
                }
            }
            if blocked {
                break;
            }
            let from = line.start.max(region.end);
            if from == line.start
                && self.numbering_line_text(line).trim_start().starts_with('>')
            {
                break;
            }
            if (from..line.end).any(|t| {
                self.no_para_event[t] != 0
                    || self.skip_para_boundary[t]
                    || wikidot_block_delimiter_parts(self.tokens, t, self.source)
                        .is_some_and(|d| d.name == "footnote")
            }) {
                break;
            }
            self.trail_block[from..line.end].fill(true);
            let content_end = line.break_idx.unwrap_or(line.end);
            match line.break_idx {
                Some(b)
                    if (self.tokens[b].token == Token::ParagraphBreak
                        || (single_line && self.tokens[b].token == Token::LineBreak))
                        && line.start >= region.end
                        && (from..content_end).any(|t| !self.explicit_delim[t]) =>
                {
                    break;
                }
                None => break,
                _ => {}
            }
        }
    }

    fn list_quote_deflist_charges(
        &mut self,
        lines: &[NumberingLine],
        regions: &[ListRegion],
    ) {
        for region in regions.iter().filter(|r| r.modeled) {
            for item in &region.items {
                let lo = item.opener_end + 1;
                self.item_content[lo..item.closer_start].fill(true);
            }
            for item in &region.pseudo_items {
                let first_body = lines
                    .iter()
                    .filter(|line| {
                        line.start > item.opener_end && line.start < item.closer_start
                    })
                    .find(|line| !self.numbering_line_text(line).trim().is_empty());
                if let Some(first) = first_body
                    && self
                        .numbering_line_text(first)
                        .trim_start()
                        .starts_with('>')
                    && let Some(line) = lines.iter().find(|line| {
                        line.start <= item.opener_end && item.opener_end < line.end
                    })
                    && let Some(b) = line.break_idx
                {
                    self.break_dead[b] = true;
                }
            }
            for (idx, item) in region.pseudo_items.iter().enumerate() {
                let followed = region.pseudo_items[idx + 1..]
                    .iter()
                    .any(|next| next.opener_start > item.closer_start)
                    || lines.iter().any(|line| {
                        line.start > item.closer_start
                            && line.start < region.closer_start
                            && !self.numbering_line_text(line).trim().is_empty()
                    });
                if followed
                    && let Some(line) = lines.iter().find(|line| {
                        line.start <= item.closer_start && item.closer_start < line.end
                    })
                    && let Some(b) = line.break_idx
                    && self.tokens[b].token == Token::LineBreak
                {
                    self.block_newline[b] = true;
                }
            }
            let mut covered: Vec<(usize, usize)> = Vec::new();
            for item in region.items.iter().chain(region.pseudo_items.iter()) {
                covered.push((item.opener_start, item.closer_end));
            }
            for &child in &region.children {
                covered.push((regions[child].start, regions[child].end));
            }
            let is_covered = |line: &NumberingLine| {
                covered
                    .iter()
                    .any(|&(s, e)| line.start >= s && line.start <= e)
            };
            let body_lines: Vec<usize> = lines
                .iter()
                .enumerate()
                .filter(|(_, line)| {
                    line.start > region.opener_end && line.start < region.closer_start
                })
                .map(|(n, _)| n)
                .collect();
            if self.charge_zone_quote_runs(
                lines,
                &body_lines,
                &is_covered,
                true,
                false,
                None,
            ) {
                self.mark_trail_block(lines, regions, region, false);
            }
            for item in &region.items {
                let item_lines: Vec<usize> = lines
                    .iter()
                    .enumerate()
                    .filter(|(_, line)| {
                        line.end > item.opener_end + 1 && line.start < item.closer_start
                    })
                    .map(|(n, _)| n)
                    .collect();
                match self.charge_explicit_item_quotes_and_deflists(
                    lines,
                    regions,
                    region,
                    item,
                    &item_lines,
                ) {
                    1 => self.mark_trail_block(lines, regions, region, false),
                    2 => {
                        let next_break = (region.end + 1..self.tokens.len()).find(|&k| {
                            !self.deleted[k] && self.tokens[k].token != Token::Whitespace
                        });
                        if !region.scored
                            && let Some(b) = next_break
                            && self.tokens[b].token == Token::ParagraphBreak
                        {
                            self.break_trail_single[b] = false;
                        } else if let Some(first_line) = lines.iter().find(|line| {
                            line.start > region.end
                                && !self.numbering_line_text(line).trim().is_empty()
                        }) && first_line
                            .break_idx
                            .is_some_and(|b| self.tokens[b].token == Token::LineBreak)
                        {
                        } else {
                            self.mark_trail_block(lines, regions, region, true);
                        }
                    }
                    _ => {}
                }
            }
            if let Some(last_item) = region.items.last()
                && region.end != usize::MAX
                && let Some(item_line) = lines.iter().find(|line| {
                    line.start <= last_item.closer_start
                        && last_item.closer_start < line.end
                })
                && {
                    let expanded = self.numbering_line_text_masked_expanded(item_line);
                    quoted_deflist_content(&expanded)
                        .is_some_and(|(c, blank)| !blank && c.starts_with(": "))
                        || expanded.trim_start().starts_with(": ")
                }
                && let Some(rp) = lines
                    .iter()
                    .position(|l| l.start <= region.end && region.end < l.end)
                && let Some(next_nl) = lines[rp + 1..]
                    .iter()
                    .find(|line| !self.numbering_line_text(line).trim().is_empty())
                && lines[rp + 1].start == next_nl.start
                && let Some(b) = next_nl.break_idx
                && self.tokens[b].token == Token::LineBreak
            {
                let tail = self.numbering_line_text(next_nl).to_ascii_lowercase();
                if tail.contains("[[/cell]]") || tail.contains("[[/hcell]]") {
                    self.break_dead[b] = true;
                }
            }
            for item in &region.pseudo_items {
                let item_lines: Vec<usize> = lines
                    .iter()
                    .enumerate()
                    .filter(|(_, line)| {
                        line.start > item.opener_end && line.start < item.closer_start
                    })
                    .map(|(n, _)| n)
                    .collect();
                let child_covered = |line: &NumberingLine| {
                    region.children.iter().any(|&child| {
                        line.start >= regions[child].start
                            && line.start <= regions[child].end
                    })
                };
                self.charge_zone_quote_runs(
                    lines,
                    &item_lines,
                    &child_covered,
                    true,
                    false,
                    None,
                );
            }
            let mut pos = 0usize;
            while pos < body_lines.len() {
                let line = &lines[body_lines[pos]];
                let masked = self.numbering_line_text_masked(line);
                let text = masked.trim_start();
                if is_covered(line) || !text.starts_with(": ") {
                    pos += 1;
                    continue;
                }
                let mut items = 0usize;
                let mut end = pos;
                while end < body_lines.len() {
                    let run_line = &lines[body_lines[end]];
                    let run_masked = self.numbering_line_text_masked(run_line);
                    let run_text = run_masked.trim_start();
                    if is_covered(run_line) || !run_text.starts_with(": ") {
                        break;
                    }
                    if end >= 1 && run_text[2..].contains(" : ") {
                        items += 1;
                    }
                    end += 1;
                }
                if pos >= 1 || end - pos > 1 {
                    self.deflist_total += 2 + 4 * items;
                    let mut back = pos;
                    while back > 0 {
                        let prev = &lines[body_lines[back - 1]];
                        if is_covered(prev) || self.numbering_line_is_quote(prev) {
                            break;
                        }
                        let Some(b) = prev
                            .break_idx
                            .filter(|&b| self.tokens[b].token == Token::LineBreak)
                        else {
                            break;
                        };
                        self.block_newline[b] = true;
                        self.trail_block[prev.start..b].fill(true);
                        back -= 1;
                    }
                    for (gpos, &n) in body_lines[pos..end].iter().enumerate() {
                        let defline = &lines[n];
                        let content_end =
                            self.deflist_content_end(defline).min(region.closer_start);
                        self.block_interior[defline.start..content_end].fill(true);
                        self.quote_interior[defline.start..content_end].fill(true);
                        if gpos == 0 {
                            self.block_boundary[defline.start] = true;
                        }
                    }
                    if body_lines[end..].iter().all(|&n| {
                        is_covered(&lines[n])
                            || self.numbering_line_text(&lines[n]).trim().is_empty()
                    }) {
                        let mut reaches_close = true;
                        for &n in &body_lines[end..] {
                            let tail = &lines[n];
                            let content_end =
                                self.deflist_content_end(tail).min(region.closer_start);
                            self.block_interior[tail.start..content_end].fill(true);
                            if tail.break_idx.is_some_and(|b| {
                                self.tokens[b].token == Token::ParagraphBreak
                            }) {
                                reaches_close = false;
                                break;
                            }
                        }
                        if reaches_close {
                            if region.scored {
                                self.mark_trail_block(lines, regions, region, false);
                            } else if let Some(b) = (region.end + 1..self.tokens.len())
                                .find(|&k| {
                                    !self.deleted[k]
                                        && self.tokens[k].token != Token::Whitespace
                                })
                                && self.tokens[b].token == Token::ParagraphBreak
                            {
                                self.break_trail_single[b] = false;
                            } else {
                                self.mark_trail_block(lines, regions, region, false);
                            }
                        }
                    }
                }
                pos = end.max(pos + 1);
            }
        }
    }

    fn list_is_outer_bare(&self, region: &ListRegion) -> bool {
        if region.in_block || region.parent.is_some() {
            return false;
        }
        let open_scoped = (0..region.start)
            .rev()
            .find(|&k| self.no_para_event[k] != 0)
            .is_some_and(|k| self.no_para_event[k] != 2);
        if open_scoped {
            return false;
        }
        !(0..region.start)
            .rev()
            .take_while(|&k| {
                self.tokens[k].token != Token::ParagraphBreak
                    || self.skip_para_boundary[k]
            })
            .any(|k| self.skip_para_boundary[k])
    }

    fn charge_explicit_item_quotes_and_deflists(
        &mut self,
        lines: &[NumberingLine],
        regions: &[ListRegion],
        region: &ListRegion,
        item: &ListRegionItem,
        item_lines: &[usize],
    ) -> u8 {
        let is_child_covered = |line: &NumberingLine| {
            region.children.iter().any(|&child| {
                line.start >= regions[child].start && line.start <= regions[child].end
            })
        };
        let can_quote = |line: &NumberingLine| {
            !is_child_covered(line)
                && line.start > item.opener_end
                && matches!(
                    self.tokens[line.start - 1].token,
                    Token::LineBreak | Token::ParagraphBreak
                )
        };
        let first_non_empty = item_lines.iter().position(|&n| {
            let line = &lines[n];
            let content_start = line.start.max(item.opener_end + 1);
            let content_end = line.break_idx.unwrap_or(line.end).min(item.closer_start);
            if content_start >= content_end {
                return false;
            }
            let s = self.tokens[content_start].span_start();
            let e = self.tokens[content_end - 1].span_end();
            !self.source[s..e].trim().is_empty()
        });
        let mut quoted_marks = vec![false; lines.len()];
        let mut saw_raw_deflist = false;
        let mut pos = 0usize;
        while pos < item_lines.len() {
            let n = item_lines[pos];
            let line = &lines[n];
            if is_child_covered(line) {
                pos += 1;
                continue;
            }
            let text = self.numbering_line_text_masked_expanded(line);
            let quote = can_quote(line) && self.numbering_line_is_quote(line);
            if quote {
                let content = quoted_deflist_content(&text)
                    .map(|(content, _)| content)
                    .unwrap_or("");
                if !content.starts_with(": ") {
                    pos += 1;
                    continue;
                }
                let mut group = vec![n];
                let mut contents = vec![content.to_owned()];
                let mut last_deflist = 0usize;
                let group_depth = quote_line_depth(text.trim_start()).unwrap_or(0);
                let mut j = pos + 1;
                while j < item_lines.len() {
                    if lines[item_lines[j - 1]]
                        .break_idx
                        .is_some_and(|b| self.tokens[b].token == Token::ParagraphBreak)
                    {
                        break;
                    }
                    let next_n = item_lines[j];
                    let next = &lines[next_n];
                    if !can_quote(next) || !self.numbering_line_is_quote(next) {
                        break;
                    }
                    let next_text = self.numbering_line_text_masked_expanded(next);
                    match quoted_deflist_content(&next_text) {
                        Some((next_content, false)) if next_content.starts_with(": ") => {
                            if quote_line_depth(next_text.trim_start())
                                != Some(group_depth)
                            {
                                break;
                            }
                            group.push(next_n);
                            contents.push(next_content.to_owned());
                            last_deflist = group.len() - 1;
                            j += 1;
                        }
                        Some((_, true)) => {
                            group.push(next_n);
                            contents.push(String::new());
                            j += 1;
                        }
                        _ => break,
                    }
                }
                group.truncate(last_deflist + 1);
                contents.truncate(last_deflist + 1);
                let breaks: Vec<Option<usize>> =
                    group.iter().map(|&idx| lines[idx].break_idx).collect();
                let (tokens, term_breaks) =
                    deflist_block_tokens(&contents, &breaks, self.tokens);
                self.deflist_total += tokens;
                for b in term_breaks {
                    self.block_newline[b] = true;
                }
                for &idx in &group {
                    quoted_marks[idx] = true;
                }
                pos += group.len();
            } else if text.starts_with(": ")
                && first_non_empty.is_some_and(|first| pos > first)
            {
                let mut group = vec![n];
                let mut j = pos + 1;
                while j < item_lines.len() {
                    let next_n = item_lines[j];
                    let next = &lines[next_n];
                    if is_child_covered(next) {
                        break;
                    }
                    let next_text = self.numbering_line_text_masked_expanded(next);
                    if next_text.starts_with(": ") {
                        group.push(next_n);
                        j += 1;
                    } else {
                        break;
                    }
                }
                let contents: Vec<String> = group
                    .iter()
                    .map(|&idx| self.numbering_line_text_masked_expanded(&lines[idx]))
                    .collect();
                let breaks: Vec<Option<usize>> =
                    group.iter().map(|&idx| lines[idx].break_idx).collect();
                let (tokens, term_breaks) =
                    deflist_block_tokens(&contents, &breaks, self.tokens);
                self.deflist_total += tokens;
                for b in term_breaks {
                    self.block_newline[b] = true;
                }
                for (gpos, &idx) in group.iter().enumerate() {
                    let defline = &lines[idx];
                    let content_end =
                        self.deflist_content_end(defline).min(item.closer_start);
                    self.block_interior[defline.start..content_end].fill(true);
                    self.quote_interior[defline.start..content_end].fill(true);
                    if gpos == 0 {
                        self.block_boundary[defline.start] = true;
                    }
                }
                saw_raw_deflist = true;
                pos = j;
            } else {
                pos += 1;
            }
        }
        let mut prev_depth: Option<usize> = None;
        let mut prev_break: Option<usize> = None;
        let mut prev_is_deflist = false;
        let mut prev_has_table = false;
        let mut quote_from_lead = false;
        let mut quote_block_depth = 0usize;
        let mut opens = 0usize;
        for (idx, &n) in item_lines.iter().enumerate() {
            let line = &lines[n];
            let Some(depth) = can_quote(line)
                .then(|| quote_line_depth(self.numbering_line_text(line).trim_start()))
                .flatten()
            else {
                prev_depth = None;
                prev_break = None;
                prev_is_deflist = false;
                prev_has_table = false;
                quote_from_lead = false;
                quote_block_depth = 0;
                continue;
            };
            let split_before = prev_depth.is_some()
                && lines[item_lines[idx - 1]]
                    .break_idx
                    .is_some_and(|b| self.tokens[b].token == Token::ParagraphBreak);
            if split_before {
                prev_depth = None;
                prev_break = None;
                prev_is_deflist = false;
                prev_has_table = false;
                quote_from_lead = false;
            }
            let is_deflist = quoted_marks[n];
            let content_end = line.end.min(item.closer_start);
            let mut line_opens_block = false;
            for &np in &self.no_para_event[line.start..content_end] {
                if np == 1 || np == 3 {
                    quote_block_depth += 1;
                    line_opens_block = true;
                }
                quote_block_depth =
                    quote_block_depth.saturating_sub(usize::from(np == 2));
            }
            let line_empty_quote = self
                .numbering_line_text(line)
                .trim_start()
                .trim_start_matches('>')
                .trim()
                .is_empty();
            let has_table = quote_block_depth == 0
                && !line_opens_block
                && self.tokens[line.start..content_end]
                    .iter()
                    .any(|t| is_table_column_token(t.token));
            if !has_table {
                self.block_interior[line.start..content_end].fill(true);
            }
            self.quote_interior[line.start..content_end].fill(true);
            let next_is_para_break = line
                .break_idx
                .is_some_and(|b| self.tokens[b].token == Token::ParagraphBreak);
            let outer_bare_list = self.list_is_outer_bare(region);
            let bare_for_quote = outer_bare_list
                || (!region.in_block
                    && region.parent.is_none()
                    && (0..region.start)
                        .rev()
                        .find(|&k| self.no_para_event[k] != 0)
                        .is_none_or(|k| self.no_para_event[k] == 2)
                    && (0..region.start)
                        .rev()
                        .take_while(|&k| self.tokens[k].token != Token::ParagraphBreak)
                        .all(|k| {
                            !self.skip_para_boundary[k] || self.skip_tableadv_boundary[k]
                        }));
            match prev_depth {
                None => {
                    opens += depth;
                    quote_from_lead = first_non_empty == Some(idx);
                    if !has_table
                        && ((is_deflist && outer_bare_list)
                            || (!is_deflist
                                && (next_is_para_break
                                    || (bare_for_quote && !quote_from_lead))))
                    {
                        self.block_boundary[line.start] = true;
                    }
                    self.break_dead[line.start - 1] = true;
                }
                Some(prev) => {
                    if is_deflist && !prev_is_deflist && !has_table && outer_bare_list {
                        self.block_boundary[line.start] = true;
                    }
                    if depth > prev {
                        opens += depth - prev;
                    }
                    if let Some(pb) = prev_break
                        && !prev_is_deflist
                        && !prev_has_table
                    {
                        if depth != prev {
                            self.block_para[pb] = true;
                        } else {
                            self.block_newline[pb] = true;
                        }
                    }
                }
            }
            if !is_deflist
                && !has_table
                && let Some(b) = line.break_idx
                && b < item.closer_start
                && (self.tokens[b].token == Token::ParagraphBreak
                    || (quote_from_lead
                        && self.tokens[b].token == Token::LineBreak
                        && item_lines.get(idx + 1).is_none_or(|&nn| {
                            lines[nn].start >= item.closer_start
                                || !can_quote(&lines[nn])
                                || !self.numbering_line_is_quote(&lines[nn])
                        })))
            {
                self.block_para[b] = true;
            }
            prev_depth = Some(depth);
            prev_break = line.break_idx;
            prev_is_deflist = is_deflist;
            prev_has_table = has_table || (prev_has_table && line_empty_quote);
        }
        self.blockquote_total += 2 * opens;
        let ends_with_quote = self.list_is_outer_bare(region)
            && prev_depth.is_some()
            && !prev_has_table
            && prev_break.is_none_or(|b| b >= item.closer_start)
            && region
                .items
                .last()
                .is_some_and(|last| last.opener_start == item.opener_start)
            && self.source[self.tokens[item.closer_end + 1].span_start()
                ..self.tokens[region.closer_start].span_start()]
                .trim()
                .is_empty();
        if ends_with_quote && prev_is_deflist {
            2
        } else if saw_raw_deflist || ends_with_quote {
            1
        } else {
            0
        }
    }

    fn charge_quote_run(
        &mut self,
        lines: &[NumberingLine],
        body_lines: &[usize],
        start_pos: usize,
        end_pos: usize,
        prev_segment_break: &mut Option<usize>,
        deflist_lines: Option<&[bool]>,
    ) -> bool {
        let first = &lines[body_lines[start_pos]];
        let last = &lines[body_lines[end_pos]];
        self.block_boundary[first.start] = true;
        self.block_interior[first.start..last.end].fill(true);
        self.quote_interior[first.start..last.end].fill(true);
        let mut opens = 0usize;
        if deflist_lines.is_none() {
            let mut segments = 0usize;
            let mut prev_depth: Option<usize> = None;
            let mut prev_match_break: Option<usize> = None;
            for &n in &body_lines[start_pos..=end_pos] {
                let line = &lines[n];
                let text = self.numbering_line_text(line).trim_start();
                let Some(depth) = quote_line_depth(text) else {
                    continue;
                };
                match prev_depth {
                    None => {
                        opens += depth;
                        segments += 1;
                    }
                    Some(prev) if depth != prev => {
                        if depth > prev {
                            opens += depth - prev;
                        }
                        segments += 1;
                        self.block_para[prev_match_break
                            .expect("previous matching quote line has a break")] = true;
                    }
                    Some(_) => {
                        self.block_newline[prev_match_break
                            .expect("previous matching quote line has a break")] = true;
                    }
                }
                prev_depth = Some(depth);
                prev_match_break = line.break_idx;
            }
            self.blockquote_total += 2 * opens;
            if segments > 0 {
                if let Some(b) = *prev_segment_break {
                    self.block_para[b] = true;
                }
                *prev_segment_break = last.break_idx;
            }
            return segments > 0;
        }
        let marks = deflist_lines.unwrap();
        let mut prev_depth: Option<usize> = None;
        let mut prev_break: Option<usize> = None;
        let mut prev_is_deflist = false;
        let mut last_is_normal = false;
        let mut last_normal_break: Option<usize> = None;
        let mut seg_has_content = false;
        let mut prev_line_has_content = false;
        for &n in &body_lines[start_pos..=end_pos] {
            let line = &lines[n];
            let text = self.numbering_line_text(line).trim_start();
            let Some(depth) = quote_line_depth(text) else {
                continue;
            };
            let is_deflist = marks.get(n).copied().unwrap_or(false);
            let line_has_content = !text
                .trim_start_matches('\x02')
                .trim_start_matches('>')
                .trim()
                .is_empty();
            match prev_depth {
                None => {
                    opens += depth;
                    seg_has_content = line_has_content;
                }
                Some(prev) => {
                    if depth > prev {
                        opens += depth - prev;
                    }
                    if let Some(pb) = prev_break
                        && !prev_is_deflist
                    {
                        if depth != prev {
                            if seg_has_content {
                                self.block_para[pb] = true;
                            }
                            seg_has_content = line_has_content;
                        } else {
                            seg_has_content |= line_has_content;
                            if prev_line_has_content && line_has_content {
                                self.block_newline[pb] = true;
                            }
                        }
                    } else {
                        seg_has_content = line_has_content;
                    }
                }
            }
            prev_depth = Some(depth);
            prev_break = line.break_idx;
            prev_is_deflist = is_deflist;
            last_is_normal = !is_deflist;
            last_normal_break = line.break_idx;
            prev_line_has_content = line_has_content;
        }
        self.blockquote_total += 2 * opens;
        if last_is_normal && seg_has_content {
            if let Some(b) = *prev_segment_break {
                self.block_para[b] = true;
            }
            *prev_segment_break = last_normal_break;
        }
        last_is_normal && seg_has_content
    }

    fn pass_span_structure(&mut self) {
        if !contains_ascii_case_insensitive(self.source, "[[span") {
            return;
        }
        let tokens = self.tokens;
        let source = self.source;
        let mut raw_state = 0u8;
        let mut stack: Vec<(usize, usize, bool)> = Vec::new();
        let mut pairs: Vec<(usize, usize, usize, usize)> = Vec::new();
        let mut i = 0usize;
        while i < tokens.len() {
            let token = &tokens[i];
            i += 1;
            if self.deleted[i - 1] {
                continue;
            }
            match raw_state {
                1 => {
                    if token.token == Token::Raw {
                        raw_state = 0;
                    }
                }
                2 => {
                    if token.token == Token::RightRaw {
                        raw_state = 0;
                    }
                }
                _ => match token.token {
                    Token::Raw => raw_state = 1,
                    Token::LeftRaw => raw_state = 2,
                    Token::LeftBlock => {
                        if let Some(delim) =
                            wikidot_block_delimiter_parts(tokens, i - 1, source)
                            && delim.name == "span"
                            && wikidot_span_opener_tokenized(delim.attr)
                        {
                            stack.push((i - 1, delim.end, delim.scored));
                        }
                    }
                    Token::LeftBlockEnd => {
                        if let Some(delim) =
                            wikidot_block_delimiter_parts(tokens, i - 1, source)
                            && delim.name == "span"
                            && let Some((open, open_end, scored)) = stack.pop()
                            && scored
                            && !self.body_has_foreign_delimiter(open_end + 1, i - 1)
                        {
                            pairs.push((open, open_end + 1, i - 1, delim.end));
                        }
                    }
                    _ => {}
                },
            }
        }
        pairs.sort_by_key(|&(_, body_start, close, _)| {
            tokens[close]
                .span_start()
                .saturating_sub(tokens[body_start].span_start())
        });
        for &(open, body_start, close, close_end) in &pairs {
            self.strip_body_edge(body_start, close, true);
            self.strip_body_edge(body_start, close, false);
            let has_skip_block = (body_start..close).any(|k| self.skip_para_boundary[k]);
            if matches!(
                tokens[open - 1].token,
                Token::InputStart | Token::LineBreak | Token::ParagraphBreak
            ) {
                if !has_skip_block {
                    self.strip_body_edge(0, open, false);
                }
                if tokens[close_end + 1].token != Token::Whitespace {
                    self.strip_body_edge(close_end + 1, tokens.len(), true);
                }
            }
            self.standalone_pairs.push((open, close_end));
        }
    }

    fn body_has_foreign_delimiter(&self, body_start: usize, close: usize) -> bool {
        let tokens = self.tokens;
        let mut raw_state = 0u8;
        let mut k = body_start;
        while k < close {
            if self.deleted[k] {
                k += 1;
                continue;
            }
            match raw_state {
                1 => {
                    if tokens[k].token == Token::Raw {
                        raw_state = 0;
                    }
                }
                2 => {
                    if tokens[k].token == Token::RightRaw {
                        raw_state = 0;
                    }
                }
                _ => match tokens[k].token {
                    Token::Raw => raw_state = 1,
                    Token::LeftRaw => raw_state = 2,
                    Token::LeftBlock | Token::LeftBlockEnd
                        if wikidot_block_delimiter_parts(tokens, k, self.source)
                            .is_some_and(|delim| {
                                !(matches!(delim.name.as_str(), "a" | "span" | "size")
                                    || (delim.name == "eref"
                                        && !delim.scored
                                        && delim.attr.starts_with(' ')))
                            }) =>
                    {
                        return true;
                    }
                    _ => {}
                },
            }
            k += 1;
        }
        false
    }

    fn strip_body_edge(&mut self, body_start: usize, close: usize, leading: bool) {
        let mut run: Vec<usize> = Vec::new();
        if leading {
            let mut k = body_start;
            while k < close {
                if self.deleted[k] {
                    k += 1;
                    continue;
                }
                match self.tokens[k].token {
                    Token::Whitespace | Token::LineBreak | Token::ParagraphBreak => {
                        run.push(k);
                        k += 1;
                    }
                    _ => break,
                }
            }
        } else {
            let mut k = close;
            while k > body_start {
                k -= 1;
                if self.deleted[k] {
                    continue;
                }
                match self.tokens[k].token {
                    Token::Whitespace | Token::LineBreak | Token::ParagraphBreak => {
                        run.push(k);
                    }
                    _ => break,
                }
            }
        }
        if run.iter().any(|&k| {
            matches!(
                self.tokens[k].token,
                Token::LineBreak | Token::ParagraphBreak
            )
        }) {
            for k in run {
                if matches!(
                    self.tokens[k].token,
                    Token::LineBreak | Token::ParagraphBreak
                ) {
                    self.deleted[k] = true;
                }
            }
        }
    }

    fn finish(self, placeholders: &[WikidotEmailPlaceholder]) -> Vec<usize> {
        #[derive(Clone, Copy)]
        enum PlaceholderRank {
            Newline(usize),
            MathInline(usize),
        }

        let tokens = self.tokens;
        let source = self.source;
        let raw_total = self.raw_total;
        let math_total = self.math_total;
        let eref_total = self.eref_total;
        let horiz_total = self.horiz_total;
        let span_size_total = self.span_size_total;
        let anchor_total = self.anchor_total;
        let list_total = self.list_total;
        let deflist_total = self.deflist_total;
        let blockquote_total = self.blockquote_total;
        let pre_list_block_total = self.pre_list_block_total;
        let mut no_para_stack: Vec<bool> = Vec::new();
        let mut skip_current_para = false;
        let standalone_ends: std::collections::HashMap<usize, usize> =
            self.standalone_pairs.iter().copied().collect();
        let mut block_first_content: Option<usize> = None;
        let mut block_last_content = 0usize;
        let mut block_outside_pair = false;
        let mut table_total = 0usize;
        let mut in_simple_table = false;
        let mut on_simple_table_line = false;
        let mut line_start = true;
        let mut raw_state = 0u8;
        let mut skip_until = 0usize;
        let mut had_content_on_line = false;
        let mut line_has_ws = false;
        let mut line_has_comment = false;
        let mut line_has_non_ws = false;
        let mut had_content_in_para = false;
        let mut paragraph_blocks = 0usize;
        let mut newline_count = 0usize;
        let mut math_count = 0usize;
        let mut run_list_events = 0usize;
        let mut last_list_event = 0u8;
        let mut ranks = Vec::with_capacity(placeholders.len());
        let mut target_idx = 0usize;
        let push_newline_ranks =
            |span_start: usize,
             count: usize,
             ranks: &mut Vec<PlaceholderRank>,
             target_idx: &mut usize| {
                while *target_idx < placeholders.len()
                    && placeholders[*target_idx]
                        == WikidotEmailPlaceholder::Newline(span_start)
                {
                    ranks.push(PlaceholderRank::Newline(count));
                    *target_idx += 1;
                }
            };

        macro_rules! close_block {
            ($cond:expr) => {{
                if $cond {
                    if had_content_in_para && !skip_current_para {
                        let loose_tail = run_list_events > 0
                            && block_first_content.is_some_and(|f| {
                                if !self.in_explicit[f] || self.item_content[f] {
                                    return false;
                                }
                                let mut depth = 0usize;
                                (0..f).rev().find_map(|k| {
                                    let d =
                                        wikidot_block_delimiter_parts(tokens, k, source)?;
                                    match self.tokens[k].token {
                                        Token::LeftBlockEnd
                                            if matches!(d.name.as_str(), "ul" | "ol") =>
                                        {
                                            depth += 1;
                                            None
                                        }
                                        Token::LeftBlock
                                            if depth > 0
                                                && matches!(
                                                    d.name.as_str(),
                                                    "ul" | "ol"
                                                ) =>
                                        {
                                            depth -= 1;
                                            None
                                        }
                                        Token::LeftBlockEnd
                                            if depth == 0
                                                && d.name == "li"
                                                && !d.scored =>
                                        {
                                            Some(true)
                                        }
                                        Token::LeftBlock
                                            if depth == 0
                                                && matches!(
                                                    d.name.as_str(),
                                                    "li" | "ul" | "ol"
                                                ) =>
                                        {
                                            Some(false)
                                        }
                                        _ => None,
                                    }
                                }) == Some(true)
                            });
                        let standalone_inline_close =
                            block_first_content.is_some_and(|f| {
                                !self.in_explicit[f]
                                    && tokens[f].token == Token::LeftBlockEnd
                                    && wikidot_block_delimiter_parts(tokens, f, source)
                                        .is_some_and(|d| {
                                            matches!(d.name.as_str(), "span" | "size")
                                                && d.end == block_last_content
                                        })
                                    && (0..f)
                                        .rev()
                                        .find(|&k| {
                                            !self.deleted[k]
                                                && tokens[k].token != Token::Whitespace
                                        })
                                        .is_some_and(|k| {
                                            tokens[k].token == Token::ParagraphBreak
                                                && (0..k)
                                                    .rev()
                                                    .find(|&m| {
                                                        !self.deleted[m]
                                                            && tokens[m].token
                                                                != Token::Whitespace
                                                    })
                                                    .is_some_and(|m| {
                                                        self.skip_para_boundary[m]
                                                    })
                                        })
                                    && (block_last_content + 1..tokens.len())
                                        .find(|&k| {
                                            !self.deleted[k]
                                                && tokens[k].token != Token::Whitespace
                                                && tokens[k].token != Token::LineBreak
                                        })
                                        .is_some_and(|k| {
                                            is_table_column_token(tokens[k].token)
                                        })
                            });
                        let counts = !loose_tail
                            && !standalone_inline_close
                            && !self.scored_anchor_end[block_last_content]
                            && (run_list_events > 0
                                || !wikidot_block_is_standalone(
                                    &standalone_ends,
                                    block_first_content,
                                    block_last_content,
                                    block_outside_pair,
                                ))
                            && !block_first_content.is_some_and(|f| self.trail_block[f]);
                        paragraph_blocks += usize::from(counts);
                    }
                    had_content_in_para = false;
                    skip_current_para = false;
                    block_first_content = None;
                    block_outside_pair = false;
                    run_list_events = 0;
                }
            }};
        }

        let mut i = 0usize;
        while i < tokens.len() {
            let token = &tokens[i];
            if token.span_start() < skip_until {
                i += 1;
                continue;
            }
            if self.skip_para_boundary[i] {
                let in_scored_span_with_tail = had_content_in_para
                    && block_first_content.is_some_and(|f| {
                        standalone_ends.get(&f).is_some_and(|&close_end| {
                            close_end > i
                                && ((close_end + 1)..self.tokens.len())
                                    .find(|&k| !self.deleted[k])
                                    .and_then(|k| self.tokens.get(k))
                                    .is_some_and(|t| {
                                        !matches!(
                                            t.token,
                                            Token::LineBreak
                                                | Token::ParagraphBreak
                                                | Token::InputEnd
                                        )
                                    })
                        })
                    });
                let mut clear_dn_line = false;
                if !in_scored_span_with_tail {
                    if self.skip_tableadv_boundary[i]
                        && run_list_events > 0
                        && last_list_event == 1
                        && !had_content_in_para
                        && !skip_current_para
                    {
                        paragraph_blocks += 1;
                    }
                    clear_dn_line = self.no_para_event[i] == 2
                        && self.in_explicit[i]
                        && i > 0
                        && tokens[i - 1].token == Token::ParagraphBreak
                        && tokens
                            .get(i + 1)
                            .is_some_and(|t| t.token == Token::LineBreak)
                        && tokens.get(i + 2).is_some_and(|t| {
                            t.token == Token::LeftBlockEnd
                                && wikidot_block_delimiter_parts(tokens, i + 2, source)
                                    .is_some_and(|d| {
                                        matches!(d.name.as_str(), "span" | "size")
                                    })
                        });
                    skip_current_para = !clear_dn_line;
                    had_content_in_para = false;
                    block_first_content = None;
                    block_outside_pair = false;
                    run_list_events = 0;
                }
                apply_no_para_event(&mut no_para_stack, self.no_para_event[i]);
                let next_is_comment_nl = self.skip_tableadv_boundary[i]
                    && tokens.get(i + 1).is_some_and(|t| {
                        self.deleted[i + 1] && t.token == Token::LeftComment
                    });
                had_content_on_line = !clear_dn_line && !next_is_comment_nl;
                line_has_ws = false;
                line_has_comment = false;
                line_has_non_ws = false;
                in_simple_table = false;
                on_simple_table_line = false;
                i += 1;
                continue;
            }
            if self.block_boundary[i] {
                if on_simple_table_line && self.no_para_event[i] != 0 {
                    apply_no_para_event(&mut no_para_stack, self.no_para_event[i]);
                    i += 1;
                    continue;
                }
                if had_content_in_para && !skip_current_para {
                    let block_standalone = wikidot_block_is_standalone(
                        &standalone_ends,
                        block_first_content,
                        block_last_content,
                        block_outside_pair,
                    );
                    let contains_region = block_first_content.is_some_and(|f| {
                        self.modeled_regions.iter().any(|&(s, e)| s > f && e < i)
                    });
                    let inline_scored_div_open = self.no_para_event[i] == 1
                        && (0..i).rev().find(|&k| !self.deleted[k]).is_some_and(|k| {
                            !matches!(
                                tokens[k].token,
                                Token::LineBreak
                                    | Token::ParagraphBreak
                                    | Token::InputStart
                            ) && self.no_para_event[k] == 0
                        });
                    let counts = !block_standalone
                        && !inline_scored_div_open
                        && !self.scored_anchor_end[block_last_content]
                        && !block_first_content.is_some_and(|f| self.trail_block[f])
                        && !self.trail_block[i]
                        && !(block_first_content.is_some_and(|f| self.item_content[f])
                            && self.item_content[block_last_content]
                            && !(self.item_content[i]
                                && ((self.quote_interior[i]
                                    && token.token == Token::Quote)
                                    || token.token == Token::Heading)))
                        && !(token.token == Token::Colon
                            && self.in_explicit[i]
                            && self.item_content[i]
                            && self.item_content[block_last_content]
                            && (i..tokens.len())
                                .take_while(|&k| !self.explicit_delim[k])
                                .any(|k| tokens[k].token == Token::ParagraphBreak))
                        && !contains_region;
                    paragraph_blocks += usize::from(counts);
                }
                had_content_in_para = false;
                skip_current_para = self.no_para_event[i] == 2;
                block_first_content = None;
                block_outside_pair = false;
                apply_no_para_event(&mut no_para_stack, self.no_para_event[i]);
                had_content_on_line = self.no_para_event[i] == 2;
                line_has_ws = false;
                line_has_comment = false;
                line_has_non_ws = self.no_para_event[i] == 2;
                in_simple_table = false;
                on_simple_table_line = false;
                line_start = true;
                i += 1;
                continue;
            }
            if self.block_para[i] {
                paragraph_blocks += 1;
                had_content_in_para = false;
                had_content_on_line = false;
                line_has_ws = false;
                line_has_comment = false;
                line_has_non_ws = false;
                in_simple_table = false;
                on_simple_table_line = false;
                line_start = true;
                i += 1;
                continue;
            }
            if self.block_newline[i] {
                newline_count += 1;
                push_newline_ranks(
                    token.span_start(),
                    newline_count,
                    &mut ranks,
                    &mut target_idx,
                );
                i += 1;
                continue;
            }
            if self.deleted[i] || self.block_interior[i] {
                if self.deleted[i] && token.token == Token::LeftComment {
                    line_has_comment = true;
                }
                if !self.deleted[i]
                    && raw_state == 0
                    && self.quote_interior[i]
                    && token.token == Token::LeftMath
                {
                    let mut close_idx = None;
                    let mut j = i + 1;
                    while j < tokens.len() {
                        match tokens[j].token {
                            Token::RightMath
                                if self
                                    .substituted_offsets
                                    .binary_search(&tokens[j].span_start())
                                    .is_ok() =>
                            {
                                close_idx = Some(j);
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
                    if let Some(end_idx) = close_idx {
                        math_count += 1;
                        while target_idx < placeholders.len()
                            && placeholders[target_idx]
                                == WikidotEmailPlaceholder::MathInline(token.span_start())
                        {
                            ranks.push(PlaceholderRank::MathInline(math_count));
                            target_idx += 1;
                        }
                        i = end_idx;
                    }
                }
                i += 1;
                continue;
            }
            let kind = if token.token == Token::ParagraphBreak && self.demoted_break[i] {
                Token::LineBreak
            } else {
                token.token
            };
            if raw_state == 0
                && matches!(kind, Token::LineBreak | Token::ParagraphBreak)
                && (self.break_dead[i]
                    || self.break_boundary[i]
                    || self.break_trail_single[i])
            {
                let boundary = self.break_boundary[i];
                close_block!(boundary);
                in_simple_table &= !boundary;
                if !boundary
                    && (self.break_trail_single[i]
                        || (target_idx < placeholders.len()
                            && placeholders[target_idx]
                                == WikidotEmailPlaceholder::Newline(token.span_start())))
                {
                    newline_count += 1;
                    let count = placeholders[target_idx..]
                        .iter()
                        .take_while(|&&p| {
                            p == WikidotEmailPlaceholder::Newline(token.span_start())
                        })
                        .count();
                    target_idx += count;
                    ranks.extend(std::iter::repeat_n(
                        PlaceholderRank::Newline(newline_count),
                        count,
                    ));
                }
                had_content_on_line = false;
                line_has_ws = false;
                line_has_comment = false;
                line_has_non_ws = false;
                on_simple_table_line = false;
                line_start = true;
                i += 1;
                continue;
            }
            let native = raw_state == 0 && self.native_interior[i];
            line_start = line_start && !native;
            if native && kind != Token::LeftMath {
                if self.native_entry[i] {
                    if self.in_explicit[i] {
                        had_content_in_para = false;
                        skip_current_para = false;
                        block_first_content = None;
                        block_outside_pair = false;
                        run_list_events = 0;
                    } else {
                        close_block!(true);
                    }
                    in_simple_table = false;
                    on_simple_table_line = false;
                }
                i += 1;
                continue;
            }
            if raw_state == 0 && line_start {
                if self.quote_interior[i]
                    && (kind == Token::Whitespace
                        || (!token.is_empty()
                            && token.slice_in(self.source).bytes().all(|b| b == b'>')))
                {
                    i += 1;
                    continue;
                }
                line_start = false;
                if is_table_column_token(kind)
                    && let Some(tail) =
                        WikidotListRowTail::at_row(source, token.span_start())
                {
                    table_total += tail.list_and_table_tokens;
                    had_content_in_para = false;
                    block_first_content = None;
                    block_outside_pair = false;
                    in_simple_table = false;
                    on_simple_table_line = false;
                    line_start = true;
                    skip_until = tail.paragraph_start;
                    i += 1;
                    continue;
                }
                if is_table_column_token(kind) && !self.table_suppressed[i] {
                    if let Some(after_ws) = (i + 1..tokens.len()).find(|&k| {
                        !self.deleted[k] && tokens[k].token != Token::Whitespace
                    }) && self.no_para_event[after_ws] == 1
                        && !self.in_explicit[after_ws]
                        && (after_ws + 1..tokens.len())
                            .take_while(|&k| self.no_para_event[k] != 2)
                            .any(|k| {
                                matches!(
                                    tokens[k].token,
                                    Token::LineBreak | Token::ParagraphBreak
                                )
                            })
                    {
                        table_total += 4;
                        had_content_in_para = false;
                        skip_current_para = false;
                        block_first_content = None;
                        block_outside_pair = false;
                        had_content_on_line = false;
                        in_simple_table = false;
                        on_simple_table_line = false;
                        line_start = true;
                        let mut k = after_ws;
                        let mut div_depth = 0usize;
                        while k < tokens.len()
                            && tokens[k].token != Token::InputEnd
                            && !(div_depth == 0
                                && tokens[k].token == Token::ParagraphBreak)
                        {
                            if self.no_para_event[k] == 1 {
                                div_depth += 1;
                            } else if self.no_para_event[k] == 2 {
                                div_depth = div_depth.saturating_sub(1);
                            }
                            k += 1;
                        }
                        i = k;
                        continue;
                    }
                    if let Some(lb) = (i + 1..tokens.len()).find(|&k| {
                        !self.deleted[k]
                            && (is_table_column_token(tokens[k].token)
                                || matches!(
                                    tokens[k].token,
                                    Token::LineBreak
                                        | Token::ParagraphBreak
                                        | Token::InputEnd
                                ))
                    }) && tokens[lb].token == Token::LineBreak
                        && (lb + 1..tokens.len())
                            .find(|&k| {
                                !self.deleted[k] && tokens[k].token != Token::Whitespace
                            })
                            .is_some_and(|k| {
                                matches!(
                                    tokens[k].token,
                                    Token::BulletItem
                                        | Token::NumberedItem
                                        | Token::Quote
                                        | Token::Heading
                                )
                            })
                    {
                        table_total += 4;
                        had_content_in_para = false;
                        skip_current_para = false;
                        block_first_content = None;
                        block_outside_pair = false;
                        had_content_on_line = false;
                        in_simple_table = false;
                        on_simple_table_line = false;
                        line_start = true;
                        i = lb + 1;
                        continue;
                    }
                    let mut delim_count = 0usize;
                    let mut last_delim_end: Option<usize> = None;
                    let mut j = i;
                    while j < tokens.len() {
                        if self.deleted[j]
                            || self.explicit_delim[j]
                            || (self.block_interior[j] && self.in_explicit[j])
                        {
                            j += 1;
                            continue;
                        }
                        match tokens[j].token {
                            Token::LineBreak
                                if self.raw_span_contains(tokens[j].span_start()) => {}
                            Token::LineBreak
                            | Token::ParagraphBreak
                            | Token::InputEnd => {
                                break;
                            }
                            Token::Whitespace => {
                                last_delim_end = None;
                            }
                            tok if is_table_column_token(tok)
                                && !self.raw_span_contains(tokens[j].span_start()) =>
                            {
                                if last_delim_end != Some(tokens[j].span_start()) {
                                    delim_count += 1;
                                }
                                last_delim_end = Some(tokens[j].span_end());
                            }
                            _ => {
                                last_delim_end = None;
                            }
                        }
                        j += 1;
                    }
                    if delim_count >= 1 {
                        if self.table_merge_prev[i] {
                            on_simple_table_line = true;
                            table_total += 2 * delim_count;
                        } else {
                            if !in_simple_table {
                                let in_container = self.in_explicit[i]
                                    && (0..i)
                                        .rev()
                                        .find(|&k| {
                                            self.skip_para_boundary[k]
                                                || self.no_para_event[k] != 0
                                        })
                                        .is_some_and(|k| self.skip_para_boundary[k]);
                                if had_content_in_para && !in_container {
                                    had_content_in_para = false;
                                    block_first_content = None;
                                    block_outside_pair = false;
                                    run_list_events = 0;
                                } else {
                                    close_block!(true);
                                }
                                in_simple_table = true;
                                table_total += 2;
                            }
                            on_simple_table_line = true;
                            table_total += 2 + 2 * (delim_count - 1);
                        }
                    } else {
                        in_simple_table = false;
                        on_simple_table_line = false;
                    }
                } else if !matches!(
                    kind,
                    Token::InputStart
                        | Token::InputEnd
                        | Token::LineBreak
                        | Token::ParagraphBreak
                ) {
                    in_simple_table = false;
                    on_simple_table_line = false;
                }
            }

            if raw_state == 0 && self.explicit_delim[i] {
                if self.list_event[i] != 0 {
                    run_list_events += 1;
                    last_list_event = self.list_event[i];
                    if self.list_event[i] == 1
                        && skip_current_para
                        && (0..i)
                            .rev()
                            .find(|&k| {
                                self.skip_para_boundary[k] || self.no_para_event[k] != 0
                            })
                            .is_some_and(|k| self.skip_tableadv_boundary[k])
                        && (i + 1..tokens.len())
                            .take_while(|&k| !self.skip_para_boundary[k])
                            .any(|k| {
                                self.quote_interior[k] && tokens[k].token == Token::Quote
                            })
                    {
                        skip_current_para = false;
                    }
                    if self.list_event[i] == 2
                        && !had_content_in_para
                        && (0..i)
                            .rev()
                            .find(|&k| {
                                !self.deleted[k]
                                    && !self.explicit_delim[k]
                                    && !matches!(
                                        self.tokens[k].token,
                                        Token::LineBreak
                                            | Token::ParagraphBreak
                                            | Token::Whitespace
                                    )
                            })
                            .is_some_and(|k| self.native_interior[k])
                        && (i + 1..tokens.len())
                            .find(|&k| {
                                !self.deleted[k]
                                    && !self.explicit_delim[k]
                                    && tokens[k].token != Token::Whitespace
                            })
                            .is_some_and(|k| {
                                tokens[k].token == Token::ParagraphBreak
                                    && (k + 1..tokens.len())
                                        .find(|&m| {
                                            !self.deleted[m]
                                                && tokens[m].token != Token::Whitespace
                                        })
                                        .is_some_and(|m| self.no_para_event[m] == 2)
                            })
                    {
                        had_content_in_para = true;
                        block_first_content.get_or_insert(i);
                        block_last_content = i;
                    }
                }
                i += 1;
                continue;
            }
            if raw_state == 2 && matches!(kind, Token::LineBreak | Token::ParagraphBreak)
            {
                raw_state = 0;
            }
            if raw_state == 0
                && !matches!(
                    kind,
                    Token::Whitespace
                        | Token::LineBreak
                        | Token::ParagraphBreak
                        | Token::InputStart
                        | Token::InputEnd
                )
            {
                line_has_non_ws = true;
                if block_first_content.is_none() {
                    block_first_content = Some(i);
                }
                block_last_content = i;
                if let Some(first) = block_first_content
                    && standalone_ends.get(&first).is_none_or(|&end| i > end)
                {
                    block_outside_pair = true;
                }
            }
            match raw_state {
                1 => match kind {
                    Token::Raw => {
                        raw_state = 0;
                        had_content_on_line = true;
                        if !on_simple_table_line
                            && !no_para_stack.last().copied().unwrap_or(false)
                        {
                            had_content_in_para = true;
                        }
                    }
                    Token::LineBreak if self.raw_span_contains(token.span_start()) => {}
                    Token::LineBreak => {
                        raw_state = 0;
                        if !on_simple_table_line && had_content_on_line {
                            newline_count += 1;
                            push_newline_ranks(
                                token.span_start(),
                                newline_count,
                                &mut ranks,
                                &mut target_idx,
                            );
                        }
                        had_content_on_line = false;
                        on_simple_table_line = false;
                        line_start = true;
                    }
                    Token::ParagraphBreak => {
                        raw_state = 0;
                        close_block!(true);
                        had_content_on_line = false;
                        in_simple_table = false;
                        on_simple_table_line = false;
                        line_start = true;
                    }
                    _ => {}
                },
                2 => {
                    if kind == Token::RightRaw {
                        raw_state = 0;
                        had_content_on_line = true;
                        if !on_simple_table_line
                            && !no_para_stack.last().copied().unwrap_or(false)
                        {
                            had_content_in_para = true;
                        }
                    }
                }
                _ => match kind {
                    Token::Raw => {
                        if self.raw_span_contains(token.span_start()) {
                            raw_state = 1;
                        }
                        had_content_on_line = true;
                        if !on_simple_table_line
                            && !no_para_stack.last().copied().unwrap_or(false)
                        {
                            had_content_in_para = true;
                        }
                    }
                    Token::LeftRaw => {
                        raw_state = 2;
                        had_content_on_line = true;
                        if !on_simple_table_line
                            && !no_para_stack.last().copied().unwrap_or(false)
                        {
                            had_content_in_para = true;
                        }
                    }
                    Token::LeftMath => {
                        let mut close_idx = None;
                        let mut j = i + 1;
                        while j < tokens.len() {
                            match tokens[j].token {
                                Token::RightMath
                                    if self
                                        .substituted_offsets
                                        .binary_search(&tokens[j].span_start())
                                        .is_ok() =>
                                {
                                    close_idx = Some(j);
                                    break;
                                }
                                tok if on_simple_table_line
                                    && is_table_column_token(tok) =>
                                {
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
                        if !on_simple_table_line
                            && !no_para_stack.last().copied().unwrap_or(false)
                        {
                            had_content_in_para = true;
                        }
                        if let Some(end_idx) = close_idx {
                            math_count += 1;
                            while target_idx < placeholders.len()
                                && placeholders[target_idx]
                                    == WikidotEmailPlaceholder::MathInline(
                                        token.span_start(),
                                    )
                            {
                                ranks.push(PlaceholderRank::MathInline(math_count));
                                target_idx += 1;
                            }
                            i = end_idx;
                        }
                    }
                    Token::LineBreak => {
                        let before_scored_span = i > 0
                            && tokens[i - 1].token == Token::RightBlock
                            && (0..i - 1)
                                .rev()
                                .find(|&k| tokens[k].token == Token::LeftBlockEnd)
                                .is_some_and(|k| {
                                    wikidot_block_delimiter_parts(tokens, k, source)
                                        .is_some_and(|d| d.name == "size")
                                })
                            && (i + 1..tokens.len())
                                .find(|&k| {
                                    !self.deleted[k]
                                        && tokens[k].token != Token::Whitespace
                                })
                                .is_some_and(|k| {
                                    tokens[k].token == Token::LeftBlock
                                        && wikidot_block_delimiter_parts(
                                            tokens, k, source,
                                        )
                                        .is_some_and(|d| d.name == "span" && d.scored)
                                });
                        let prev_is_para = i >= 2
                            && tokens[i - 1].token == Token::Whitespace
                            && tokens[i - 2].token == Token::ParagraphBreak;
                        let next_non_ws = (i + 1..tokens.len()).find(|&k| {
                            !self.deleted[k] && tokens[k].token != Token::Whitespace
                        });
                        let plain_ws_line = line_has_ws
                            && !line_has_non_ws
                            && !line_has_comment
                            && !prev_is_para
                            && !had_content_in_para
                            && next_non_ws.is_some_and(|k| {
                                tokens[k].token == Token::LineBreak && self.break_dead[k]
                            });
                        if !on_simple_table_line
                            && had_content_on_line
                            && !plain_ws_line
                            && !before_scored_span
                            && !self.raw_span_contains(token.span_start())
                        {
                            if !had_content_in_para
                                && !skip_current_para
                                && !no_para_stack.last().copied().unwrap_or(false)
                                && ((prev_is_para
                                    && next_non_ws.is_some_and(|k| {
                                        tokens[k].token == Token::ParagraphBreak
                                    }))
                                    || (line_has_comment
                                        && !line_has_non_ws
                                        && next_non_ws.is_some_and(|k| {
                                            tokens[k].token == Token::ParagraphBreak
                                                || (tokens[k].token == Token::LineBreak
                                                    && self.break_dead[k])
                                        })))
                            {
                                paragraph_blocks += 1;
                            }
                            newline_count += 1;
                            push_newline_ranks(
                                token.span_start(),
                                newline_count,
                                &mut ranks,
                                &mut target_idx,
                            );
                        }
                        had_content_on_line = false;
                        line_has_ws = false;
                        line_has_comment = false;
                        line_has_non_ws = false;
                        on_simple_table_line = false;
                        line_start = true;
                    }
                    Token::ParagraphBreak => {
                        close_block!(true);
                        had_content_on_line = false;
                        line_has_ws = false;
                        line_has_comment = false;
                        line_has_non_ws = false;
                        in_simple_table = false;
                        on_simple_table_line = false;
                        line_start = true;
                    }
                    Token::InputStart => {
                        line_start = true;
                    }
                    Token::InputEnd => {
                        let after_scored_div_in_list = run_list_events > 0
                            && block_first_content.is_some_and(|f| {
                                (0..f)
                                    .rev()
                                    .find(|&k| {
                                        !self.deleted[k]
                                            && !self.explicit_delim[k]
                                            && !matches!(
                                                tokens[k].token,
                                                Token::LineBreak
                                                    | Token::ParagraphBreak
                                                    | Token::Whitespace
                                            )
                                    })
                                    .is_some_and(|k| {
                                        self.no_para_event[k] == 2
                                            && self.in_explicit[k]
                                            && self.block_boundary[k]
                                    })
                            });
                        if self.list_eof_trail
                            || self.list_eof_bare
                            || after_scored_div_in_list
                        {
                            had_content_in_para = false;
                            block_first_content = None;
                            block_outside_pair = false;
                            run_list_events = 0;
                        } else {
                            close_block!(true);
                        }
                    }
                    Token::Whitespace => {
                        had_content_on_line = true;
                        line_has_ws = true;
                    }
                    Token::DiscardedControl if self.divalign_end[i] => {
                        had_content_on_line = true;
                        line_has_non_ws = true;
                        let next_after_nl = tokens.get(i + 1).and_then(|t| {
                            (t.token == Token::LineBreak)
                                .then(|| tokens.get(i + 2).map(|n| (i + 2, n.token)))
                                .flatten()
                        });
                        if !next_after_nl.is_some_and(|(_, nt)| is_table_column_token(nt))
                        {
                            had_content_in_para |= !on_simple_table_line
                                && !no_para_stack.last().copied().unwrap_or(false);
                        }
                    }
                    _ => {
                        had_content_on_line = true;
                        if !on_simple_table_line
                            && !no_para_stack.last().copied().unwrap_or(false)
                        {
                            had_content_in_para = true;
                        }
                    }
                },
            }
            i += 1;
        }

        if self.list_eof_trail {
            newline_count += 1;
        }
        let math_base = raw_total
            + math_total
            + eref_total
            + horiz_total
            + table_total
            + span_size_total
            + anchor_total
            + list_total
            + deflist_total
            + blockquote_total
            + pre_list_block_total
            + newline_count
            + 2 * paragraph_blocks;
        ranks
            .into_iter()
            .map(|rank| match rank {
                PlaceholderRank::Newline(r) => {
                    raw_total
                        + math_total
                        + eref_total
                        + horiz_total
                        + table_total
                        + span_size_total
                        + anchor_total
                        + list_total
                        + deflist_total
                        + blockquote_total
                        + pre_list_block_total
                        + r
                }
                PlaceholderRank::MathInline(r) => math_base + r,
            })
            .collect()
    }
}

fn quote_line_depth(text: &str) -> Option<usize> {
    let text = text.trim_start_matches('\u{2}');
    let depth = text.bytes().take_while(|&b| b == b'>').count();
    if depth > 0 && text.as_bytes().get(depth) == Some(&b' ') {
        Some(depth)
    } else {
        None
    }
}

fn quoted_deflist_content(text: &str) -> Option<(&str, bool)> {
    let trimmed = text.trim_start_matches(['\u{2}', ' ', '\t']);
    if let Some(depth) = quote_line_depth(trimmed) {
        let content = &trimmed[depth + 1..];
        let blank = content.trim().is_empty();
        return (blank || content.starts_with(": ")).then_some((content, blank));
    }
    (!trimmed.is_empty() && trimmed.bytes().all(|b| b == b'>')).then_some(("", true))
}

fn deflist_block_tokens(
    contents: &[String],
    breaks: &[Option<usize>],
    tokens: &[ExtractedToken],
) -> (usize, Vec<usize>) {
    let mut items = 0usize;
    let mut term_breaks = Vec::new();
    let mut i = 0usize;
    while i < contents.len() {
        let text = &contents[i];
        if !text.starts_with(": ") {
            i += 1;
            continue;
        }
        let found = text[2..].find(" : ").map(|pos| (i, pos + 2)).or_else(|| {
            contents
                .iter()
                .enumerate()
                .skip(i + 1)
                .find_map(|(j, line)| line.find(" : ").map(|pos| (j, pos)))
        });
        let Some((end_line, _)) = found else {
            i += 1;
            continue;
        };
        items += 1;
        term_breaks.extend(breaks[i..end_line].iter().copied().flatten().filter(|&b| {
            tokens
                .get(b)
                .is_some_and(|token| token.token == Token::LineBreak)
        }));
        i = end_line + 1;
    }
    (2 + 4 * items, term_breaks)
}

fn wikidot_block_is_standalone(
    standalone_ends: &std::collections::HashMap<usize, usize>,
    first_content: Option<usize>,
    last_content: usize,
    outside_pair: bool,
) -> bool {
    first_content.is_some_and(|first| {
        standalone_ends
            .get(&first)
            .is_some_and(|&end| !outside_pair && last_content <= end)
    })
}

fn contains_ascii_case_insensitive(haystack: &str, needle: &str) -> bool {
    crate::text::contains_ascii_case_insensitive(haystack, needle)
}

struct WikidotRawLabelledEmail<'r, 't> {
    text: String,
    placeholders: Vec<usize>,
    residual_closer: &'t str,
    parser: Parser<'r, 't>,
}

/// One segment of the PHP raw-substituted source: either a literal run of
/// the original source or a raw token placeholder.
#[derive(Clone, Copy)]
enum PhpRawSegment {
    Literal { orig_start: usize, orig_end: usize },
    Placeholder { orig_start: usize, id: usize },
}

fn php_raw_placeholder(id: usize) -> String {
    format!("\u{fffd}{id}\u{fffd}")
}

/// Rebuild the source the way PHP's Raw parse leaves it (REFCORR354):
/// every angle raw `@< ... >@` allocates a token first, in source order,
/// then every double-at raw `@@ ... @@` allocates in source order over the
/// angle-substituted text. Returns the substituted text, the byte range of
/// each placeholder within it, for every byte offset in the substituted
/// text the corresponding offset in the original source, and the total
/// number of tokens the two passes allocate (an angle span swallowed by a
/// double-at span still allocates, so the total can exceed the number of
/// placeholders left in the text).
fn php_raw_substituted(source: &str) -> (String, Vec<(usize, usize)>, Vec<usize>, usize) {
    let bytes = source.as_bytes();

    // Angle pass over the original source. An opener scans to the first
    // `>@` or line feed; a line feed abandons that opener.
    let mut angle_spans: Vec<(usize, usize)> = Vec::new();
    let mut pos = 0usize;
    while pos + 1 < bytes.len() {
        let Some(rel) = find_bytes(&bytes[pos..], b"@<") else {
            break;
        };
        let open = pos + rel;
        let mut close = None;
        let mut i = open + 2;
        while i < bytes.len() {
            if bytes[i] == b'\n' {
                break;
            }
            if bytes[i] == b'>' && i + 1 < bytes.len() && bytes[i + 1] == b'@' {
                close = Some(i);
                break;
            }
            i += 1;
        }
        match close {
            Some(at) => {
                angle_spans.push((open, at + 2));
                pos = at + 2;
            }
            None => {
                // Advance past the line feed (or to the end) and keep going.
                pos = if i < bytes.len() { i + 1 } else { bytes.len() };
            }
        }
    }

    // Segments after the angle pass.
    let mut segments: Vec<PhpRawSegment> = Vec::new();
    let mut cursor = 0usize;
    for (idx, &(start, end)) in angle_spans.iter().enumerate() {
        segments.extend((cursor < start).then_some(PhpRawSegment::Literal {
            orig_start: cursor,
            orig_end: start,
        }));
        segments.push(PhpRawSegment::Placeholder {
            orig_start: start,
            id: idx + 1,
        });
        cursor = end;
    }
    if cursor < source.len() {
        segments.push(PhpRawSegment::Literal {
            orig_start: cursor,
            orig_end: source.len(),
        });
    }

    let (stage, stage_orig_of) = build_substituted(source, &segments);

    // Double-at pass over the angle-substituted text.
    let stage_bytes = stage.as_bytes();
    let mut double_spans: Vec<(usize, usize)> = Vec::new();
    let mut pos = 0usize;
    while pos + 1 < stage_bytes.len() {
        let Some(rel) = find_bytes(&stage_bytes[pos..], b"@@") else {
            break;
        };
        let open = pos + rel;
        if open > 0 && stage_bytes[open - 1] == b'@' {
            pos = open + 1;
            continue;
        }
        let mut consumed = None;
        let mut i = open + 2;
        while i < stage_bytes.len() {
            if stage_bytes[i] == b'\n' {
                if stage_bytes[i + 1..].starts_with(b"@@") {
                    consumed = Some(i + 3);
                }
                break;
            }
            if stage_bytes[i] == b'@'
                && i + 1 < stage_bytes.len()
                && stage_bytes[i + 1] == b'@'
            {
                consumed = Some(i + 2);
                break;
            }
            i += 1;
        }
        match consumed {
            Some(end) => {
                double_spans.push((open, end));
                pos = end;
            }
            None => {
                pos = if i < stage_bytes.len() {
                    i + 1
                } else {
                    stage_bytes.len()
                };
            }
        }
    }

    if double_spans.is_empty() {
        let segments = compact_module_owned_raw_placeholders(source, &segments);
        let spans = placeholder_ranges(source, &segments);
        let (text, orig_of) = build_substituted(source, &segments);
        return (text, spans, orig_of, angle_spans.len());
    }

    // Replace each double-at span with its own placeholder segment. A span
    // may cover whole angle placeholders and parts of literal runs, but it
    // never cuts through an angle placeholder (placeholder bytes contain
    // neither `@` nor a line feed, so span boundaries align with them).
    let angle_total = angle_spans.len();
    let mut stage_ranges: Vec<(usize, usize, PhpRawSegment)> = Vec::new();
    {
        let mut at = 0usize;
        for seg in &segments {
            let len = match seg {
                PhpRawSegment::Literal {
                    orig_start,
                    orig_end,
                } => orig_end - orig_start,
                PhpRawSegment::Placeholder { id, .. } => php_raw_placeholder(*id).len(),
            };
            stage_ranges.push((at, at + len, *seg));
            at += len;
        }
    }
    let mut final_segments: Vec<PhpRawSegment> = Vec::new();
    let mut double_idx = 0usize;
    let mut emitted_until = 0usize;
    for (seg_start, seg_end, seg) in stage_ranges {
        if seg_end <= emitted_until {
            // Already covered by a double-at placeholder emitted earlier.
            continue;
        }
        let mut cur = seg_start.max(emitted_until);
        while cur < seg_end {
            // The double-at spans are ordered and non-overlapping, and
            // `cur` never passes an unprocessed span's end (literal
            // emission stops at the next span's start), so the span under
            // `double_idx` always ends after `cur` here.
            if double_idx < double_spans.len() && double_spans[double_idx].0 <= cur {
                let (open, end) = double_spans[double_idx];
                final_segments.push(PhpRawSegment::Placeholder {
                    orig_start: stage_orig_of[open],
                    id: angle_total + double_idx + 1,
                });
                cur = end;
                double_idx += 1;
                continue;
            }
            let next = if double_idx < double_spans.len()
                && double_spans[double_idx].0 < seg_end
            {
                double_spans[double_idx].0
            } else {
                seg_end
            };
            match seg {
                PhpRawSegment::Literal { .. } => {
                    final_segments.push(PhpRawSegment::Literal {
                        orig_start: stage_orig_of[cur],
                        orig_end: stage_orig_of[next],
                    });
                }
                PhpRawSegment::Placeholder { .. } => final_segments.push(seg),
            }
            cur = next;
        }
        emitted_until = emitted_until.max(cur);
    }

    let final_segments = compact_module_owned_raw_placeholders(source, &final_segments);
    let spans = placeholder_ranges(source, &final_segments);
    let (text, orig_of) = build_substituted(source, &final_segments);
    (text, spans, orig_of, angle_total + double_spans.len())
}

fn compact_module_owned_raw_placeholders(
    source: &str,
    segments: &[PhpRawSegment],
) -> Vec<PhpRawSegment> {
    let (text, _) = build_substituted(source, segments);
    let ranges = wikidot_module_match_ranges(&text);
    if ranges.is_empty() {
        return segments.to_vec();
    }
    let spans = placeholder_ranges(source, segments);
    let mut span_iter = spans.iter();
    let mut owned_by_segment: Vec<bool> = Vec::with_capacity(segments.len());
    let mut surviving_ids: Vec<usize> = Vec::new();
    for seg in segments {
        match seg {
            PhpRawSegment::Placeholder { id, .. } => {
                let &(start, end) = span_iter.next().expect("placeholder span");
                let owned = ranges.iter().any(|&(range_start, range_end)| {
                    start >= range_start && end <= range_end
                });
                owned_by_segment.push(owned);
                if !owned {
                    surviving_ids.push(*id);
                }
            }
            PhpRawSegment::Literal { .. } => owned_by_segment.push(false),
        }
    }
    surviving_ids.sort_unstable();
    let module_count = ranges.len();
    segments
        .iter()
        .zip(owned_by_segment.iter())
        .filter_map(|(seg, owned)| match seg {
            PhpRawSegment::Placeholder { .. } if *owned => None,
            PhpRawSegment::Placeholder { orig_start, id } => {
                let rank = surviving_ids.iter().position(|other| other == id)? + 1;
                Some(PhpRawSegment::Placeholder {
                    orig_start: *orig_start,
                    id: module_count + rank,
                })
            }
            PhpRawSegment::Literal { .. } => Some(*seg),
        })
        .collect()
}

fn wikidot_module_match_ranges(text: &str) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut ranges = Vec::new();
    let mut pos = 0usize;
    while pos < bytes.len() {
        if let Some((head_end, end)) = wikidot_module_match_at(bytes, pos) {
            ranges.push((pos, end));
            pos = head_end;
            continue;
        }
        match bytes[pos..].iter().position(|&byte| byte == b'\n') {
            Some(rel) => pos += rel + 1,
            None => break,
        }
    }
    ranges
}

fn wikidot_module_match_at(bytes: &[u8], start: usize) -> Option<(usize, usize)> {
    let rest = &bytes[start..];
    if rest.len() < 8 || !rest[..8].eq_ignore_ascii_case(b"[[module") {
        return None;
    }
    let mut i = start + 8;
    let ws_start = i;
    while i < bytes.len()
        && matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
    {
        i += 1;
    }
    (i != ws_start).then_some(())?;
    let name_start = i;
    while i < bytes.len()
        && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'-' | b'/'))
    {
        i += 1;
    }
    (i != name_start).then_some(())?;
    let head_close = if bytes[i..].starts_with(b"]]") {
        i
    } else {
        (i < bytes.len()
            && matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c))
        .then_some(())?;
        find_bytes(&bytes[i..], b"]]")? + i
    };
    (bytes.get(head_close + 2) == Some(&b'\n')).then_some(())?;
    let head_end = head_close + 3;
    let mut line_start = head_end;
    let end = loop {
        if line_start > head_end
            && bytes[line_start..].len() >= 11
            && bytes[line_start..line_start + 11].eq_ignore_ascii_case(b"[[/module]]")
        {
            break line_start + 11;
        }
        match bytes[line_start..].iter().position(|&byte| byte == b'\n') {
            Some(rel) => line_start += rel + 1,
            None => break head_end,
        }
    };
    Some((head_end, end))
}

fn placeholder_ranges(source: &str, segments: &[PhpRawSegment]) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut at = 0usize;
    for seg in segments {
        let len = match seg {
            PhpRawSegment::Literal {
                orig_start,
                orig_end,
            } => {
                let _ = source;
                orig_end - orig_start
            }
            PhpRawSegment::Placeholder { id, .. } => php_raw_placeholder(*id).len(),
        };
        if matches!(seg, PhpRawSegment::Placeholder { .. }) {
            ranges.push((at, at + len));
        }
        at += len;
    }
    ranges
}

fn build_substituted(source: &str, segments: &[PhpRawSegment]) -> (String, Vec<usize>) {
    let mut text = String::new();
    let mut orig_of = Vec::new();
    for seg in segments {
        match seg {
            PhpRawSegment::Literal {
                orig_start,
                orig_end,
            } => {
                text.push_str(&source[*orig_start..*orig_end]);
                for offset in *orig_start..*orig_end {
                    orig_of.push(offset);
                }
            }
            PhpRawSegment::Placeholder { orig_start, id, .. } => {
                let placeholder = php_raw_placeholder(*id);
                text.push_str(&placeholder);
                for _ in 0..placeholder.len() {
                    orig_of.push(*orig_start);
                }
            }
        }
    }
    orig_of.push(source.len());
    (text, orig_of)
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// Described-email labels whose text holds raw spans. In PHP the Raw rule
/// has already replaced those spans with token placeholders when the Email
/// rule captures its label, so the label is read from the raw-substituted
/// source: placeholders stand in for the spans, and the closing bracket is
/// the first `]` outside a placeholder. Returns None when the label holds
/// no raw span, leaving the ordinary label collection in charge.
fn wikidot_described_email_raw_label<'r, 't>(
    parser: &Parser<'r, 't>,
    attempt: &Parser<'r, 't>,
) -> Option<WikidotRawLabelledEmail<'r, 't>> {
    // No complete-owner gate here: a complete raw span inside the label is
    // exactly what this path exists for (PHP tokenizes it away before the
    // Email rule runs), and the ordinary collector's owner scan reports a
    // closed angle raw as an owner.
    let source = parser.full_text().inner();
    let (substituted, spans, orig_of, _) = php_raw_substituted(source);
    if spans.is_empty() {
        return None;
    }

    // Convert the label start (original offsets) into substituted offsets.
    // The label starts at the first substituted offset whose original
    // offset is the label start and which is not inside a placeholder.
    let label_orig_start = attempt.current().span_start();
    let label_sub_start = (0..substituted.len()).find(|&i| {
        orig_of[i] == label_orig_start && !spans.iter().any(|&(s, e)| s < i && i < e)
    })?;

    let sub_bytes = substituted.as_bytes();
    let mut i = label_sub_start;
    let mut found_raw = false;
    let label_sub_end = loop {
        if i >= sub_bytes.len() {
            return None;
        }
        if let Some(&(_, e)) = spans.iter().find(|&&(s, _)| s == i) {
            found_raw = true;
            i = e;
            continue;
        }
        match sub_bytes[i] {
            b']' => break i,
            // The PHP described-email pattern cannot cross a line feed
            // outside a raw span.
            b'\n' => return None,
            _ => i += 1,
        }
    };
    if !found_raw {
        return None;
    }
    // Represent each placeholder as a line feed in the label text and
    // record its token id in order; the email renderer substitutes the
    // placeholder back at each such boundary, exactly as it does for the
    // math and line-break placeholders of the ordinary label collection.
    let mut label = String::with_capacity(label_sub_end - label_sub_start);
    let mut placeholders = Vec::new();
    {
        let mut i = label_sub_start;
        while i < label_sub_end {
            if let Some(&(s, e)) = spans.iter().find(|&&(s, _)| s == i) {
                let text = &substituted[s..e];
                let digits: String =
                    text.chars().filter(|ch| ch.is_ascii_digit()).collect();
                placeholders.push(digits.parse::<usize>().ok()?);
                label.push('\n');
                i = e;
            } else {
                let ch_len = substituted[i..].chars().next()?.len_utf8();
                label.push_str(&substituted[i..i + ch_len]);
                i += ch_len;
            }
        }
    }
    let closer_orig = orig_of[label_sub_end];

    let mut advanced = attempt.clone();
    while advanced.current().span_start() < closer_orig {
        advanced.step().ok()?;
    }
    if advanced.current().span_start() != closer_orig
        || !matches!(
            advanced.current().token,
            Token::RightBracket | Token::RightBlock | Token::RightLink
        )
    {
        return None;
    }
    let residual_closer = &advanced.current_slice()[1..];
    advanced.step().ok()?;
    Some(WikidotRawLabelledEmail {
        text: label,
        placeholders,
        residual_closer,
        parser: advanced,
    })
}
/// Live's Text_Wiki rule order runs the Span and Size passes over the whole
/// document before the Newline, Paragraph, Mathinline, Url, and Email passes
/// allocate their tokens, so every span/size pair those passes tokenize
/// contributes its start and end tokens to the global counter that a
/// described email's label placeholders report (refcorr351 n05 and o11:
/// FTML said 5 where live says 11, the difference being one span pair and
/// two size pairs). A pair counts only when the rule would tokenize it: a
/// size pair needs a live-valid size argument, and the Span rule skips an
/// opener whose whole attribute text is a single whitespace character.
/// Delimiters inside raw blocks or comments are shielded by earlier passes
/// and allocate nothing.
fn wikidot_span_size_token_total(tokens: &[ExtractedToken], source: &str) -> usize {
    let mut total = 0usize;
    let mut span_pending = 0usize;
    let mut size_pending = 0usize;
    let mut raw_state = 0u8;
    let mut skip_until = 0usize;

    let mut i = 0usize;
    while i < tokens.len() {
        let token = &tokens[i];
        i += 1;
        if token.span_start() < skip_until {
            continue;
        }
        match raw_state {
            1 => {
                if token.token == Token::Raw {
                    raw_state = 0;
                }
            }
            2 => {
                if token.token == Token::RightRaw {
                    raw_state = 0;
                }
            }
            _ => match token.token {
                Token::Raw => raw_state = 1,
                Token::LeftRaw => raw_state = 2,
                Token::LeftComment => {
                    skip_until = source[token.span_end()..]
                        .find("--]")
                        .map_or(skip_until, |rel| token.span_end() + rel + "--]".len());
                }
                Token::LeftBlock => {
                    if let Some((name, attr)) =
                        wikidot_block_delimiter(tokens, i - 1, source)
                    {
                        if name == "span" {
                            if wikidot_span_opener_tokenized(attr) {
                                span_pending += 1;
                            }
                        } else if name == "size" && wikidot_size_argument_valid(attr) {
                            size_pending += 1;
                        }
                    }
                }
                Token::LeftBlockEnd => {
                    if let Some((name, _)) =
                        wikidot_block_delimiter(tokens, i - 1, source)
                    {
                        if name == "span" && span_pending > 0 {
                            span_pending -= 1;
                            total += 2;
                        } else if name == "size" && size_pending > 0 {
                            size_pending -= 1;
                            total += 2;
                        }
                    }
                }
                _ => {}
            },
        }
    }
    total
}

/// Live's Anchorlink pass runs before the Span and Size passes and
/// tokenizes every closed `[[a ...]]...[[/a]]` / `[[a_ ...]]...[[/a]]`
/// pair into start and end Anchor tokens, so a pair the pass tokenizes
/// in its simple form contributes two tokens to the same global
/// counter (refcorr351 n01 and o05: FTML said 5 where live says 7, the
/// difference being one anchor pair). Scored pairs are not simple: the
/// pass rewrites the source around them, stripping line breaks beside
/// the pair and splitting pairs whose body bears line breaks, which
/// absorbs Newline and Paragraph tokens this counter's own newline and
/// paragraph terms count separately. A scored pair with a line break
/// in its body, or with a single line break immediately beside it,
/// therefore has no fixed +2 contribution (refcorr350 g10, refcorr357
/// cj14), and neither does a pair nested inside one (refcorr368 ee, ef
/// and cm families). A pair whose body holds another block's
/// delimiters wraps constructs owned by earlier passes whose
/// allocation the other terms already model (refcorr350 g06's
/// `[[code]]` body), so it is likewise left uncounted. Delimiters
/// inside raw blocks or comments are shielded by earlier passes and
/// allocate nothing.
fn wikidot_anchor_token_total(tokens: &[ExtractedToken], source: &str) -> usize {
    #[derive(Debug)]
    struct AnchorPair {
        open: usize,
        body_start: usize,
        close: usize,
        close_end: usize,
        scored: bool,
    }

    let mut pairs: Vec<AnchorPair> = Vec::new();
    let mut stack: Vec<(usize, usize, bool)> = Vec::new();
    let mut raw_state = 0u8;
    let mut skip_until = 0usize;

    let mut i = 0usize;
    while i < tokens.len() {
        crate::work::record_work(1);
        let token = &tokens[i];
        i += 1;
        if token.span_start() < skip_until {
            continue;
        }
        match raw_state {
            1 => {
                if token.token == Token::Raw {
                    raw_state = 0;
                }
            }
            2 => {
                if token.token == Token::RightRaw {
                    raw_state = 0;
                }
            }
            _ => match token.token {
                Token::Raw => raw_state = 1,
                Token::LeftRaw => raw_state = 2,
                Token::LeftComment => {
                    skip_until = source[token.span_end()..]
                        .find("--]")
                        .map_or(skip_until, |rel| token.span_end() + rel + "--]".len());
                }
                Token::LeftBlock => {
                    if let Some(delim) =
                        wikidot_block_delimiter_parts(tokens, i - 1, source)
                        && delim.name == "a"
                        && wikidot_span_opener_tokenized(delim.attr)
                    {
                        stack.push((i - 1, delim.end, delim.scored));
                    }
                }
                Token::LeftBlockEnd => {
                    if let Some(delim) =
                        wikidot_anchor_close_delimiter_parts(tokens, i - 1, source)
                        && delim.name == "a"
                        && !delim.scored
                        && let Some((open, open_end, scored)) = stack.pop()
                    {
                        pairs.push(AnchorPair {
                            open,
                            body_start: open_end + 1,
                            close: i - 1,
                            close_end: delim.end,
                            scored,
                        });
                    }
                }
                _ => {}
            },
        }
    }

    if pairs.is_empty() {
        return 0;
    }

    let mut break_prefix = vec![0usize; tokens.len() + 1];
    let mut foreign_prefix = vec![0usize; tokens.len() + 1];
    let mut previous_non_whitespace = vec![None::<usize>; tokens.len()];
    let mut previous = None::<usize>;
    for (index, token) in tokens.iter().enumerate() {
        crate::work::record_work(1);
        break_prefix[index + 1] = break_prefix[index]
            + usize::from(matches!(
                token.token,
                Token::LineBreak | Token::ParagraphBreak
            ));
        let foreign = matches!(token.token, Token::LeftBlock | Token::LeftBlockEnd)
            && wikidot_block_delimiter_parts(tokens, index, source).is_some_and(
                |delim| !matches!(delim.name.as_str(), "a" | "span" | "size"),
            );
        foreign_prefix[index + 1] = foreign_prefix[index] + usize::from(foreign);
        previous_non_whitespace[index] = previous;
        if token.token != Token::Whitespace {
            previous = Some(index);
        }
    }

    let mut next_non_whitespace = vec![None::<usize>; tokens.len()];
    let mut next = None::<usize>;
    for index in (0..tokens.len()).rev() {
        crate::work::record_work(1);
        next_non_whitespace[index] = next;
        if tokens[index].token != Token::Whitespace {
            next = Some(index);
        }
    }

    let body_has_break =
        |pair: &AnchorPair| break_prefix[pair.close] > break_prefix[pair.body_start];
    let body_has_foreign_delimiter =
        |pair: &AnchorPair| foreign_prefix[pair.close] > foreign_prefix[pair.body_start];

    let mut total = 0usize;
    for pair in &pairs {
        crate::work::record_work(1);
        if body_has_foreign_delimiter(pair) {
            continue;
        }
        let adjacent_line_break_before = previous_non_whitespace[pair.open]
            .is_some_and(|token_index| tokens[token_index].token == Token::LineBreak);
        let adjacent_line_break_after = next_non_whitespace[pair.close_end]
            .is_some_and(|token_index| tokens[token_index].token == Token::LineBreak);
        if pair.scored
            && (body_has_break(pair)
                || adjacent_line_break_before
                || adjacent_line_break_after)
        {
            continue;
        }
        total += 2;
    }
    total
}

/// Reads the block delimiter starting at `tokens[index]` (a `[[` or `[[/`
/// opener): the block name (lowercased, one trailing underscore stripped,
/// as in `block_name_at`) and the raw source text between the name and the
/// closing `]]`. Returns `None` when the delimiter is malformed.
#[derive(Debug)]
struct WikidotBlockDelimiter<'t> {
    name: String,
    attr: &'t str,
    scored: bool,
    end: usize,
}

fn wikidot_block_delimiter_parts_with_fused<'t>(
    tokens: &[ExtractedToken],
    index: usize,
    source: &'t str,
    allow_fused_right_link: bool,
) -> Option<WikidotBlockDelimiter<'t>> {
    let mut name = String::new();
    let mut name_end = None;
    let mut pos = index + 1;
    while let Some(tok) = tokens.get(pos) {
        if matches!(tok.token, Token::Identifier | Token::Underscore) {
            name.push_str(tok.slice_in(source));
            name_end = Some(tok.span_end());
            pos += 1;
        } else {
            break;
        }
    }
    let name_end = name_end?;
    let mut end = pos;
    let (right, right_index) = loop {
        let tok = tokens.get(end)?;
        match tok.token {
            Token::RightBlock => break (tok, end),
            Token::RightLink if allow_fused_right_link => break (tok, end),
            Token::LineBreak
            | Token::ParagraphBreak
            | Token::InputEnd
            | Token::LeftBlock
            | Token::LeftBlockEnd => return None,
            _ => end += 1,
        }
    };
    let attr = &source[name_end..right.span_start()];
    let scored = name.to_ascii_lowercase().ends_with('_');
    let name = name.strip_suffix('_').unwrap_or(&name).to_ascii_lowercase();
    Some(WikidotBlockDelimiter {
        name,
        attr,
        scored,
        end: right_index,
    })
}

fn wikidot_block_delimiter_parts<'t>(
    tokens: &[ExtractedToken],
    index: usize,
    source: &'t str,
) -> Option<WikidotBlockDelimiter<'t>> {
    wikidot_block_delimiter_parts_with_fused(tokens, index, source, false)
}

fn wikidot_anchor_close_delimiter_parts<'t>(
    tokens: &[ExtractedToken],
    index: usize,
    source: &'t str,
) -> Option<WikidotBlockDelimiter<'t>> {
    wikidot_block_delimiter_parts_with_fused(tokens, index, source, true)
}

fn wikidot_block_delimiter<'t>(
    tokens: &[ExtractedToken],
    index: usize,
    source: &'t str,
) -> Option<(String, &'t str)> {
    wikidot_block_delimiter_parts(tokens, index, source)
        .map(|delim| (delim.name, delim.attr))
}

fn wikidot_span_opener_tokenized(attr: &str) -> bool {
    // The Span rule's opener pattern requires the attribute text to be
    // absent or to start with whitespace, and it skips an opener whose
    // whole attribute text is one whitespace character, so `[[span ]]`
    // stays literal on live.
    if attr.len() == 1 && matches!(attr, " " | "\t" | "\r" | "\n") {
        return false;
    }
    attr.is_empty()
        || matches!(
            attr.as_bytes().first(),
            Some(b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c)
        )
}

fn wikidot_size_argument_valid(attr: &str) -> bool {
    // Mirrors `wikidot_size_value` in the size block: the Size rule returns
    // an invalid size construct unchanged, allocating no tokens for it.
    let size = attr.trim_matches(|c: char| {
        matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{000b}' | '\u{000c}')
    });
    if matches!(
        size,
        "xx-small"
            | "x-small"
            | "small"
            | "medium"
            | "large"
            | "x-large"
            | "xx-large"
            | "smaller"
            | "larger"
    ) {
        return true;
    }
    for suffix in ["%", "px", "em"] {
        if let Some(number) = size.strip_suffix(suffix)
            && !number.is_empty()
            && number.len() <= 5
            && number
                .bytes()
                .all(|byte| byte.is_ascii_digit() || byte == b'.')
        {
            return true;
        }
    }
    false
}

fn wikidot_described_email_claim<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<Elements<'t>> {
    use super::raw::RULE_RAW;

    if parser.current().token != Token::Email {
        return None;
    }
    let email = cow!(parser.current_slice());

    let mut attempt = parser.clone();
    attempt.step().ok()?;
    if attempt.current().token != Token::Whitespace {
        return None;
    }
    attempt.step().ok()?;

    let claim_start = attempt.current().span_start();
    let (label, claimed_raw, residual_closer) = match attempt.current().token {
        Token::Url => {
            let label = cow!(attempt.current_slice());
            attempt.step().ok()?;
            if !matches!(
                attempt.current().token,
                Token::RightBracket | Token::RightBlock | Token::RightLink
            ) {
                return None;
            }
            let residual_closer = &attempt.current_slice()[1..];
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
            let residual_closer = &raw_attempt.current_slice()[1..];
            raw_attempt.step().ok()?;
            attempt = raw_attempt;
            (label, true, residual_closer)
        }
        _ => return None,
    };

    let index = wikidot_claimed_placeholder_index(parser, claim_start, claimed_raw);
    parser.update(&attempt);
    let element = Element::EmailDescribed {
        email: Box::new(email),
        label: Box::new(label),
        details: crate::tree::EmailDescriptionDetails::new(
            Some(u32::try_from(index).expect("claimed placeholder index fits in u32")),
            Vec::new(),
        ),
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
                    raw_opener_before_claim = token.span_start() < claim_start;
                }
                Token::LeftRaw => {
                    raw_state = 2;
                    raw_opener_before_claim = token.span_start() < claim_start;
                }
                Token::Url => {
                    if token.span_start() < claim_start {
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
) -> Option<Elements<'t>> {
    if target.is_some() {
        return None;
    }

    let source = parser.full_text().inner();
    let rest = source.get(parser.current().span_start()..)?;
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
    if parser.link_target_reaches_input_end(parser.current().span_start(), false) {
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

    let url = normalize_wikidot_interwiki_url(field.into_cow())?;
    let expanded = attempt.settings().interwiki.build(&url)?;
    let label = wikidot_interwiki_path_label(&url);
    parser.update(&attempt);
    let link = Element::Link {
        ltype: LinkType::Interwiki,
        link: Box::new(LinkLocation::Url(Cow::Owned(expanded))),
        label: Box::new(LinkLabel::Text(label)),
        target: None,
    };
    if last.token == Token::RightBracket {
        Some(Elements::Single(link))
    } else {
        Some(Elements::Multiple(vec![
            link,
            text!(&parser.token_slice(last)[1..]),
        ]))
    }
}

fn try_consume_wikidot_divprefilter_join_link<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<Option<Elements<'t>>, ParseError> {
    if !parser.settings().layout.legacy()
        || parser.discarding_hidden_body()
        || parser.current().token != Token::LeftBlockEnd
    {
        return Ok(None);
    }
    let source = parser.full_text().inner();
    let start = parser.current().span_start();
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
    while attempt.current().span_start() < end {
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
    let consumed_end = attempt.current().span_start();
    let tokens = parser.remaining();
    let crossed = tokens
        .iter()
        .take_while(|token| token.span_start() < consumed_end)
        .enumerate()
        .any(|(index, token)| {
            token.token == Token::LeftBlockEnd
                && token.span_start() > start
                && end_block_name_at(parser.full_text().inner(), tokens, index)
                    .is_some_and(|name| end_block_scope_blocked(parser, &name))
        });
    if crossed {
        return Ok(None);
    }
    let (elements, _, _) = parsed.into();
    let mut elements = elements_into_vec_with_open_bracket(elements);
    if wide_separator {
        elements.insert(1, text!(" "));
    }
    parser.update(&attempt);
    Ok(Some(Elements::Multiple(elements)))
}

pub fn try_consume_wikidot_end_block_link<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<Option<Elements<'t>>, ParseError> {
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
    if end_block_name_at(parser.full_text().inner(), parser.remaining(), 0)
        .is_some_and(|name| end_block_scope_blocked(parser, &name))
    {
        return Ok(None);
    }
    let start = parser.current().span_start();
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
            .take_while(|token| token.span_start() < region_end)
            .enumerate()
        {
            if token.span_start() <= start {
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
                let consumed_len = probe
                    .current()
                    .span_start()
                    .saturating_sub(token.span_start());
                elements.into_iter().any(|element| match element {
                    crate::tree::Element::Text(text) => text == "]" && consumed_len > 1,
                    _ => true,
                })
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
                .take_while(|token| token.span_start() < region_end)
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
    let end = attempt.current().span_start();
    let crossed = tokens
        .iter()
        .take_while(|token| token.span_start() < end)
        .enumerate()
        .any(|(index, token)| {
            token.token == Token::LeftBlockEnd
                && token.span_start() > start
                && end_block_name_at(parser.full_text().inner(), tokens, index)
                    .is_some_and(|name| end_block_scope_blocked(parser, &name))
        });
    if crossed {
        return Ok(None);
    }
    parser.update(&attempt);
    Ok(Some(elements))
}

fn voided_wikidot_line_owned_close<'r, 't>(parser: &Parser<'r, 't>) -> bool {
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
    let tail = &source[probe.current().span_start()..];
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
    let start = parser.current().span_start();
    let tokens = parser.remaining();
    let name =
        end_block_name_at(parser.full_text().inner(), tokens, 0).unwrap_or_default();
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
            token.span_start() > start
                && token.token == Token::LeftBlockEnd
                && end_block_name_at(parser.full_text().inner(), tokens, index)
                    .is_some_and(|later| {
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
    while let Some(window) = prefix.get(cursor..) {
        let Some(rel) = window.find("[[") else {
            break;
        };
        let rest = window.get(rel + 2..).unwrap_or("");
        let Some(head_len) = rest.find("]]") else {
            break;
        };
        let head = &rest[..head_len];
        cursor += rel + 2 + head_len + 2;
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

fn end_block_name_at(
    source: &str,
    tokens: &[ExtractedToken],
    index: usize,
) -> Option<String> {
    let mut name = String::new();
    for token in &tokens[index + 1..] {
        match token.token {
            Token::RightBlock => {
                return if name.is_empty() { None } else { Some(name) };
            }
            Token::Whitespace | Token::LineBreak | Token::ParagraphBreak => {
                return None;
            }
            _ => name.push_str(token.slice_in(source)),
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

    let link_start = parser.current().span_start();
    let target_start = link_start + 2;
    let WikidotTarget {
        url,
        authored_prefix_has_link_authority,
        target_end,
    } = collect_wikidot_target_from(parser, target_start)?;
    let suffix = parser
        .full_text()
        .inner()
        .get(target_end..)
        .unwrap_or_default();
    let wide_separator = suffix.starts_with("  ");
    if parser.in_wikidot_bibliography_body()
        && !parser.in_wikidot_div_body()
        && wikidot_bibliography_local_close_target(&url)
        && wikidot_bibliography_code_follower(suffix)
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
            let mut elements = elements_into_vec_with_open_bracket(elements);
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

fn wikidot_bibliography_code_follower(rest: &str) -> bool {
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
        || source.as_bytes().get(parser.current().span_start()) == Some(&b']');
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
) -> ParseResult<'r, 't, Elements<'t>> {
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

    let script_scheme = crate::url::is_script_url(&url);
    let interwiki_url = if script_scheme {
        None
    } else if disposition == WikidotLinkDisposition::LabelOnly {
        wikidot_interwiki_url(parser, &url)
    } else {
        None
    };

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
    let element = if disposition == WikidotLinkDisposition::LabelOnly {
        if label.is_empty() && !allow_empty_label {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        match interwiki_url {
            Some(expanded) => Element::Link {
                ltype: LinkType::Interwiki,
                link: Box::new(LinkLocation::Url(Cow::Owned(expanded))),
                label: Box::new(LinkLabel::Text(label)),
                target,
            },
            None if script_scheme => Element::Link {
                ltype: LinkType::Inert,
                link: Box::new(LinkLocation::Url(url)),
                label: Box::new(LinkLabel::Text(label)),
                target,
            },
            None => Element::Text(label),
        }
    } else {
        if label.is_empty() && !allow_empty_label {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        Element::Link {
            ltype: LinkType::Direct,
            link: Box::new(LinkLocation::Url(url)),
            label: Box::new(LinkLabel::Text(label)),
            target,
        }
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

fn wikidot_label_has_autolink<'r, 't>(parser: &Parser<'r, 't>) -> bool {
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
) -> Result<WikidotTarget<'t>, ParseError> {
    collect_wikidot_target_inner(parser, None, false, false)
}

fn collect_wikidot_target_from<'r, 't>(
    parser: &mut Parser<'r, 't>,
    start: usize,
) -> Result<WikidotTarget<'t>, ParseError> {
    let line_break_separator = parser.in_wikidot_bibliography_body();
    collect_wikidot_target_inner(parser, Some(start), line_break_separator, true)
}

fn collect_wikidot_target_inner<'r, 't>(
    parser: &mut Parser<'r, 't>,
    start: Option<usize>,
    line_break_separator: bool,
    link_memo: bool,
) -> Result<WikidotTarget<'t>, ParseError> {
    if !link_memo
        && parser.link_target_reaches_input_end(parser.current().span_start(), false)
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
) -> Result<WikidotLabel<'t>, ParseError> {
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
) -> Result<WikidotLabel<'t>, ParseError> {
    if wikidot_label_has_complete_owner(parser) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let source = parser.full_text().inner();
    let start = label_start.unwrap_or_else(|| parser.current().span_start());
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
                let end = parser.current().span_start();
                if let Some(output) = without_comments.as_mut() {
                    output.push_str(&source[copied_until..end]);
                }
                let residual_closer = &parser.current_slice()[1..];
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
                let end = parser.current().span_start() + 1;
                if let Some(output) = without_comments.as_mut() {
                    output.push_str(&source[copied_until..end]);
                }
                let residual_closer = &parser.current_slice()[2..];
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
                let comment_start = parser.current().span_start();
                let output = without_comments
                    .get_or_insert_with(|| String::with_capacity(comment_start - start));
                output.push_str(&source[copied_until..comment_start]);

                let mut comment = parser.clone();
                consume_valid_comment(&mut comment)?;
                parser.update(&comment);
                copied_until = parser.current().span_start();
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
) -> (bool, bool) {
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
                Token::RightLink if opener.current_slice() == "]]]" => {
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

fn wikidot_target_triple_link_closes<'r, 't>(parser: &Parser<'r, 't>) -> bool {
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

fn wikidot_target_has_complete_owner<'r, 't>(parser: &Parser<'r, 't>) -> bool {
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
                            let size_scan = scan
                                .wikidot_size_opener_scan(scan.current().span_start());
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

pub(super) fn wikidot_label_has_complete_owner<'r, 't>(parser: &Parser<'r, 't>) -> bool {
    wikidot_label_has_complete_owner_with_math(parser, true)
}

fn wikidot_label_has_complete_owner_with_math<'r, 't>(
    parser: &Parser<'r, 't>,
    check_math: bool,
) -> bool {
    let start = parser.current().span_start();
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
        traversed.push(scan.current().span_start());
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
                    && scan.current_slice().ends_with('>')
                    && scan.look_ahead(0).is_some_and(|trailing| {
                        ((trailing.token == Token::Other
                            && scan.token_slice(trailing) == "@")
                            || (trailing.token == Token::Raw
                                && scan.token_slice(trailing) == "@@"))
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
                let head_start = scan.current().span_start();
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
                            && opener.current_slice() == "]]]"
                            && !opener.full_text().inner()
                                [head_start..opener.current().span_start()]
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
                                let size_scan = scan.wikidot_size_opener_scan(
                                    scan.current().span_start(),
                                );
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

fn wikidot_label_has_complete_named_anchor_owner<'r, 't>(
    parser: &Parser<'r, 't>,
) -> bool {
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
        if anchor.advance(scan.current(), scan.full_text().inner()) {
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

fn wikidot_label_has_math_opener<'r, 't>(parser: &Parser<'r, 't>) -> bool {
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

fn wikidot_label_has_complete_bibcite_owner<'r, 't>(parser: &Parser<'r, 't>) -> bool {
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
        if bibcite.advance(scan.current(), scan.full_text().inner()) {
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
    fn advance(&mut self, token: &ExtractedToken, source: &str) -> bool {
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
                    && token.slice_in(source).eq_ignore_ascii_case("bibcite") =>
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
                if token.slice_in(source).chars().all(|character| {
                    character.is_ascii_alphanumeric() || character == '_'
                }) =>
            {
                Self::Label {
                    nonempty: nonempty || !token.is_empty(),
                }
            }
            _ => restart(),
        };
        false
    }
}

impl WikidotNamedAnchorOwnerScan {
    fn advance(&mut self, token: &ExtractedToken, source: &str) -> bool {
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
                    nonempty: nonempty || !token.is_empty(),
                    valid: valid
                        && token.slice_in(source).chars().all(|character| {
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
) -> Result<bool, ParseError> {
    use super::raw::RULE_RAW;

    if parser.raw_forbids_link_reaches_input_end(parser.current().span_start()) {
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
                if contains_wikidot_code_token(probe.current_slice()) =>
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

            _ if probe.current_slice().starts_with('`')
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
    let mut found = false;
    for ch in raw.chars() {
        if is_discarded_control(ch) {
            found = true;
            break;
        }
        clean_len += ch.len_utf8();
        if clean_len >= prefix_len {
            break;
        }
    }
    found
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
    let mut found = false;
    for ch in raw.chars() {
        if is_discarded_control(ch) {
            if clean_len > 0 {
                found = true;
                break;
            }
        } else {
            clean_len += ch.len_utf8();
            if clean_len >= prefix_len {
                break;
            }
        }
    }
    found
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

#[cfg(all(test, feature = "html"))]
mod tests {
    #[test]
    fn php_raw_substitution_allocates_angle_raws_first() {
        use super::php_raw_substituted;

        // The double-at span appears first in the source, but the angle
        // raw still takes token id 1 (REFCORR354 be02 shape).
        let (sub, spans, _, _) = php_raw_substituted("@@x@@@@<z>@");
        assert_eq!(sub, "\u{fffd}2\u{fffd}@\u{fffd}1\u{fffd}");
        assert_eq!(spans.len(), 2);
    }

    #[test]
    fn php_raw_substitution_suppresses_angle_body_in_double_at() {
        use super::php_raw_substituted;

        // The double-at span swallows the angle placeholder; both tokens
        // still allocate (REFCORR354 be08 shape).
        let (sub, spans, _, _) = php_raw_substituted("@@@<a>@@@ @@ok@@ @<b>@");
        assert_eq!(sub, "\u{fffd}3\u{fffd} \u{fffd}4\u{fffd} \u{fffd}2\u{fffd}");
        assert_eq!(spans.len(), 3);
    }

    #[test]
    fn php_raw_substitution_abandoned_angle_opener_allocates_nothing() {
        use super::php_raw_substituted;

        // A line feed abandons the angle opener; the rest is plain text.
        let (sub, spans, _, _) = php_raw_substituted("a@<\n>@b");
        assert_eq!(sub, "a@<\n>@b");
        assert!(spans.is_empty());

        // An unclosed double-at opener likewise allocates nothing.
        let (sub, spans, _, _) = php_raw_substituted("@@abc");
        assert_eq!(sub, "@@abc");
        assert!(spans.is_empty());
    }

    #[test]
    fn php_raw_substitution_at_run_after_closer_is_not_an_opener() {
        use super::php_raw_substituted;

        // The `@@` immediately after a closer is preceded by `@`, so the
        // double-at pass skips it instead of opening a new span.
        let (sub, spans, _, _) = php_raw_substituted("@@a@@@@b");
        assert_eq!(sub, "\u{fffd}1\u{fffd}@@b");
        assert_eq!(spans.len(), 1);
    }

    #[test]
    fn raw_label_none_when_label_never_closes_or_closer_is_inside_a_token() {
        use super::wikidot_described_email_raw_label;
        use crate::data::PageInfo;
        use crate::layout::Layout;
        use crate::settings::{WikitextMode, WikitextSettings};

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for source in [
            // No closing bracket anywhere after the raw span in the label.
            "[a@b.co @@x@@",
            // The first `]` in the substituted source sits inside the
            // fused `$]]` token, so token stepping lands past it.
            "[a@b.co @@x@@ $]][!--]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser =
                crate::parsing::Parser::new(&tokenization, &page_info, &settings);
            while parser.current().span_start() < 8 {
                parser.step().expect("step to label start");
            }
            assert_eq!(parser.current().span_start(), 8);
            let attempt = parser.clone();
            assert!(
                wikidot_described_email_raw_label(&parser, &attempt).is_none(),
                "source: {source}",
            );
        }
    }

    #[test]
    fn php_raw_substitution_double_at_body_may_hold_one_line_feed() {
        use super::php_raw_substituted;

        let (sub, spans, _, _) = php_raw_substituted("@@a\n@@ @<x>@");
        assert_eq!(sub, "\u{fffd}2\u{fffd} \u{fffd}1\u{fffd}");
        assert_eq!(spans.len(), 2);

        // A line feed not followed by the closer abandons the opener.
        let (sub, spans, _, _) = php_raw_substituted("@@a\nx@@");
        assert_eq!(sub, "@@a\nx@@");
        assert!(spans.is_empty());
    }

    #[test]
    fn php_raw_substitution_module_body_raws_are_compacted() {
        use super::php_raw_substituted;

        // Live allocates the module token ahead of the surviving raw
        // tokens and drops the raw tokens the module body owns, so the
        // label after the module reads post = 2 and pre = 3 even though
        // the raw passes allocated one = 1, post = 2, body = 3, pre = 4
        // (refcorr354 bf14).
        let (sub, spans, _, _) = php_raw_substituted(
            "[[module EchoBox]]\n\n@@a @<one>@ b@@\n\n[[/module]]\n\n@@pre@@ @<post>@",
        );
        assert_eq!(
            sub,
            "[[module EchoBox]]\n\n\n\n[[/module]]\n\n\u{fffd}3\u{fffd} \u{fffd}2\u{fffd}",
        );
        assert_eq!(spans.len(), 2);

        // A module whose body holds no raw still claims its token ahead
        // of the raw family.
        let (sub, spans, _, _) = php_raw_substituted(
            "[[module EchoBox]]\nbody\n[[/module]]\n\n@@pre@@ @<post>@",
        );
        assert_eq!(
            sub,
            "[[module EchoBox]]\nbody\n[[/module]]\n\n\u{fffd}3\u{fffd} \u{fffd}2\u{fffd}",
        );
        assert_eq!(spans.len(), 2);

        // An unclosed module owns only the raw tokens inside its head.
        let (sub, spans, _, _) =
            php_raw_substituted("[[module EchoBox]]\n@@pre@@ @<post>@");
        assert_eq!(
            sub,
            "[[module EchoBox]]\n\u{fffd}3\u{fffd} \u{fffd}2\u{fffd}",
        );
        assert_eq!(spans.len(), 2);
        // A raw inside the module head is owned just like a raw in its body
        // (refcorr354 bf11), leaving no surviving placeholder outside the
        // module.
        let (_, spans, _, _) = php_raw_substituted(
            "[[module EchoBox arg=\"@@@<key>@@@\"]]\n@@a @<one>@ b@@\n[[/module]]\n\n[reader@example.org [[$m$]]]",
        );
        assert!(spans.is_empty());
    }

    use super::{WikidotLinkDisposition, valid_bounded_scheme, wikidot_link_disposition};
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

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
    fn wikidot_email_placeholder_counter_counts_span_size_tokens() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        // refcorr351 n05 (live capture): one span pair and two size pairs
        // precede the claim, so the math placeholder is token 11, not 5.
        assert_eq!(
            render(
                "a[[span]][[size 107%]][[/size]] [[size 107%]][[/size]][[/span]]b\n\n[reader@example.org [[$w$]]]"
            ),
            "<p>a<span></span>b</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}11\u{fffd}</span></p>",
        );
        // refcorr351 o11 (live capture): three nested size pairs.
        assert_eq!(
            render(
                "A[[size 107%]][[size 107%]] [[/size]][[size 107%]] [[/size]][[/size]]B\n\n[reader@example.org [[$p$]]]"
            ),
            "<p>A <span style=\"font-size:107%;\"></span>B</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}11\u{fffd}</span></p>",
        );
        // No span/size pairs: the counter keeps its previous value.
        assert_eq!(
            render("x\n\n[reader@example.org [[$w$]]]"),
            "<p>x</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}5\u{fffd}</span></p>",
        );
        // A scored span pair allocates its start and end tokens too.
        assert_eq!(
            render("x[[span_]]y[[/span]]\n\n[reader@example.org [[$w$]]]"),
            "<p>x<span>y</span><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}7\u{fffd}</span></p>",
        );
        // An invalid size argument tokenizes nothing on live.
        assert_eq!(
            render("x[[size 999zz]][[/size]]\n\n[reader@example.org [[$w$]]]"),
            "<p>x[[size 999zz]][[/size]]</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}5\u{fffd}</span></p>",
        );
        // Span delimiters shielded inside a raw block allocate nothing;
        // the raw block itself is the only extra token.
        assert_eq!(
            render("@@[[span]][[/span]]@@ x\n\n[reader@example.org [[$w$]]]"),
            "<p><span style=\"white-space: pre-wrap;\">[[span]][[/span]]</span> x</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}6\u{fffd}</span></p>",
        );
        // A span pair with attributes counts, as does a keyword size pair.
        assert_eq!(
            render("x[[span class=\"c\"]]y[[/span]]\n\n[reader@example.org [[$w$]]]"),
            "<p>x<span class=\"c\">y</span></p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}7\u{fffd}</span></p>",
        );
        assert_eq!(
            render("x[[size large]]y[[/size]]\n\n[reader@example.org [[$w$]]]"),
            "<p>x<span style=\"font-size:large;\">y</span></p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}7\u{fffd}</span></p>",
        );
        // An opener whose whole attribute text is one space is skipped by
        // the Span rule and stays literal, allocating nothing.
        assert_eq!(
            render("x[[span ]]y[[/span]]\n\n[reader@example.org [[$w$]]]"),
            "<p>x[[span ]]y[[/span]]</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}5\u{fffd}</span></p>",
        );
        // Delimiters inside an angle raw or a comment allocate nothing;
        // both sources render the same counter as their pair-free twins.
        assert_eq!(
            render("@<[[span]][[/span]]>@ x\n\n[reader@example.org [[$w$]]]"),
            "<p><span style=\"white-space: pre-wrap;\">[[span]][[/span]]</span> x</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}6\u{fffd}</span></p>",
        );
        assert_eq!(
            render("[!-- [[span]][[/span]] --] x\n\n[reader@example.org [[$w$]]]"),
            "<p>x</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}5\u{fffd}</span></p>",
        );
        // Other blocks' delimiters and malformed delimiters allocate
        // nothing.
        assert_eq!(
            render("[[div]]x[[/div]]\n\n[reader@example.org [[$w$]]]"),
            "<p>[[div]]x[[/div]]</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}5\u{fffd}</span></p>",
        );
        assert_eq!(
            render("a[[span [[/span]] b\n\n[reader@example.org [[$w$]]]"),
            "<p>a[[span [[/span]] b</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}5\u{fffd}</span></p>",
        );
        assert_eq!(
            render("a[[/span\n\n[reader@example.org [[$w$]]]"),
            "<p>a[[/span</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}5\u{fffd}</span></p>",
        );
    }
    #[test]
    fn wikidot_email_placeholder_counter_numbering_families() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        // refcorr354-bc11 pins the email counter for double-at raw inside a table cell.
        assert_eq!(
            render("|| @@left @<inside>@ tail@@ || @@bar@@ ||\n\n[reader@example.org [[$r$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("41"),
        );

        // refcorr354 bc04 (live capture): the angle raw nested in the
        // double-at span allocates its own token, so the claim is 7.
        assert_eq!(
            render("@@@<one>@@@\n\n[reader@example.org [[$r$]]]"),
            "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}7\u{fffd}</span></p>",
        );
        // refcorr354 bh12 (live capture): the double-at span may end with
        // one line feed before its closer; that feed allocates nothing.
        assert_eq!(
            render("L@@ @<x>@ \n@@R\n\n[reader@example.org [[$i$]]]"),
            "<p>LR</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}7\u{fffd}</span></p>",
        );
        // refcorr354 br02 (live capture): cross-line double-at spans.
        assert_eq!(
            render("left\n\n@@\n@@ @@\n@@\n\nright\n\n[reader@example.org [[$p$]]]"),
            "<p>left</p><p></p><p>right</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}11\u{fffd}</span></p>",
        );
        // refcorr354 bg21 (live capture): an angle opener abandoned at a
        // line feed is literal text and the feed counts as a newline.
        assert_eq!(
            render("a@<q\ntext>@b\n\n[reader@example.org [[$c$]]]"),
            "<p>a@&lt;q<br />\ntext&gt;@b</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}6\u{fffd}</span></p>",
        );
        // refcorr354 bg22 (live capture): a line feed inside a double-at
        // span that is not its trailing feed leaves the span.
        assert_eq!(
            render("a@@x\ny@@b\n\n[reader@example.org [[$c$]]]"),
            "<p>a@@x<br />\ny@@b</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}6\u{fffd}</span></p>",
        );
        // refcorr357 cg24 (live capture): the comment allocates nothing
        // and absorbs the line feed before it.
        assert_eq!(
            render("a\n[!--gap--]   \nb\n\n[reader@example.org [[$c$]]]"),
            "<p>a<br />\nb</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}6\u{fffd}</span></p>",
        );
        // refcorr357 ci01 (live capture): a run holding only a scored
        // span pair takes no paragraph tokens.
        assert_eq!(
            render(
                "[[span_]]\n   [!-- in s --]\ns\n   [!-- end s --]\n[[/span]]\n\n[reader@example.org [[$c1$]]]"
            ),
            "<p><span>s</span><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}5\u{fffd}</span></p>",
        );
        // refcorr357 cj29 (live capture): the comment line splits the
        // table into two tables without adding paragraph content.
        assert_eq!(
            render("||A||B||\n [!-- gap --]\n||C||D||\n\n[reader@example.org [[$cm$]]]"),
            "<table class=\"wiki-content-table\">\n<tr>\n<td>A</td>\n<td>B</td>\n</tr>\n</table><br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>C</td>\n<td>D</td>\n</tr>\n</table><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}02\u{fffd}</span></p>",
        );
        // refcorr354 bd16 (live capture): a top-level math block is one
        // token with an opaque interior, eref included.
        assert_eq!(
            render(
                "[[math eq]]\n@@aa @<x>@ bb@@\n[[/math]]\n[[eref eq]]\n\n[reader@example.org [[$q$]]]"
            ),
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\"></div><p><a class=\"eref\" href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('equation-1')\">1</a></p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}9\u{fffd}</span></p>",
        );
        // refcorr368 ee09 (live capture): a math block nested inside an
        // anchor pair is not a numbering math block.
        assert_eq!(
            render(
                "[[a_ href=\"#outer\"]]\n+ H\n[[a href=\"#inner\"]]\nIn\n[[/a]]\n[[math]]\nx = 1\n[[/math]]\n[[/a]]\nAfter\n\n[reader@example.org [[$at$]]]"
            ),
            "<h1 id=\"toc0\"><a href=\"#outer\"><span>H</span></a></h1><a href=\"#outer\"></a><a href=\"#inner\"><br />\nIn</a><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x = 1 \\end{equation}</div><p><br />\nAfter</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}41\u{fffd}</span></p>",
        );
        // refcorr354 bc17 (live capture): a raw span inside an unscored
        // span body shields nothing outside the span pair count.
        assert_eq!(
            render("[[span]]@@@<a>@@@[[/span]]\n\n[reader@example.org [[$r$]]]"),
            "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}9\u{fffd}</span></p>",
        );
        // refcorr366 ec12 (live capture): a scored span pair holding a
        // foreign block delimiter keeps the baseline count.
        assert_eq!(
            render(
                "[[span]]\n[[=]]\nX\n[[/=]]\n[[/span]]\n[[span_]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/span]]\n\n[reader@example.org [[$asm$]]]"
            ),
            "<p><span><br /></span></p><div style=\"text-align: center;\"><span><br />\n<br /></span><p><span>X</span></p></div><span><br /></span><br />\n<div class=\"bibitems\"><div class=\"title\"><span>Bibliography</span></div><div class=\"bibitem\" id=\"bibitem-1\"><span>1. Ref</span></div></div><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}81\u{fffd}</span>",
        );
        // wpr-cap3203-01 (live capture, 2026-12-20): a comment at a
        // paragraph break demotes the break, so the claim is 6. Only the
        // counter is asserted: the main render keeps the two paragraphs
        // apart where live joins them with a break, a separate
        // paragraph-stack difference from the numbering count.
        assert_eq!(
            render("alpha\n\n[!-- c --] beta\n\n[reader@example.org [[$c$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("6"),
        );
        // wpr-cap3203-02 (live capture, 2026-12-20): two unscored span
        // paragraphs each allocate their pair tokens, so the claim is 11.
        assert_eq!(
            render(
                "[[span]]a[[/span]]\n\n[[span]]b[[/span]]\n\n[reader@example.org [[$c$]]]"
            ),
            "<p><span>a</span></p><p><span>b</span></p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}11\u{fffd}</span></p>",
        );
        // wpr-cap3203-03 (live capture, 2026-12-20): a raw span inside an
        // unscored span allocates its own token, so the claim is 8.
        assert_eq!(
            render("[[span]]@@raw@@[[/span]]\n\n[reader@example.org [[$c$]]]"),
            "<p><span><span style=\"white-space: pre-wrap;\">raw</span></span></p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}8\u{fffd}</span></p>",
        );
        // wpr-cap3203-04 (live capture, 2026-12-20): a comment inside a
        // table row is deleted without disturbing the row count, so the
        // claim is 11.
        assert_eq!(
            render("|| a[!-- c --] || b ||\n\n[reader@example.org [[$c$]]]"),
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}11\u{fffd}</span></p>",
        );
        // wpr-cap3203-05 (live capture, 2026-12-20): a comment right
        // after a math block; the block replaces its line's break, so
        // the claim is token 4.
        assert_eq!(
            render("[[math]]\nx\n[[/math]]\n[!-- c --]\n[reader@example.org [[$c$]]]"),
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x \\end{equation}</div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}4\u{fffd}</span></p>",
        );
        // wpr-cap3203-06 (live capture, 2026-12-20): a raw span right
        // after a math block takes the surviving break as its newline,
        // so the claim is token 6.
        assert_eq!(
            render("[[math]]\nx\n[[/math]]\n@@r@@\n[reader@example.org [[$c$]]]"),
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x \\end{equation}</div><p><span style=\"white-space: pre-wrap;\">r</span><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}6\u{fffd}</span></p>",
        );
        // wpr-cap3203-07 (live capture, 2026-12-20): the table scan
        // counts the cell's own mathinline before the claim's, so the
        // claim is token 10, rendered with its digits reversed as 01.
        assert_eq!(
            render("|| [[$ a $]] ||\n\n[reader@example.org [[$c$]]]"),
            "<table class=\"wiki-content-table\">\n<tr>\n<td><span class=\"math-inline\">$a$</span></td>\n</tr>\n</table><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}01\u{fffd}</span></p>",
        );
        // wpr-cap3203-08 (live capture, 2026-12-20): an unterminated
        // mathinline opener after the claim allocates nothing more, so
        // the claim is 5.
        assert_eq!(
            render("[reader@example.org [[$c$]]]\n\n[[$ a"),
            "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}5\u{fffd}</span></p><p>[[$ a</p>",
        );
        // wpr-cap3203r2-01 (live capture, 2026-12-20, page ID
        // 1470366209): two scored span pairs of different body lengths;
        // both pairs are recorded and sorted, so the claim is token 7.
        assert_eq!(
            render(
                "[[span_]]a[[/span]]\n\n[[span_]]bb[[/span]]\n\n[reader@example.org [[$c$]]]"
            ),
            "<p><span>a</span><span>bb</span><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}7\u{fffd}</span></p>",
        );
        // wpr-cap3203r2-02 (live capture, 2026-12-20, page ID
        // 1470366210): a double-at raw inside a scored span body is
        // shielded by the foreign-delimiter scan, so the claim is
        // token 6.
        assert_eq!(
            render("[[span_]]@@raw@@[[/span]]\n\n[reader@example.org [[$c$]]]"),
            "<p><span><span style=\"white-space: pre-wrap;\">raw</span></span><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}6\u{fffd}</span></p>",
        );
        // wpr-cap3203r2-03 (live capture, 2026-12-20, page ID
        // 1470366211): an angle raw inside a scored span body takes
        // the scan's LeftRaw state instead, so the claim is token 6.
        assert_eq!(
            render("[[span_]]@<raw>@[[/span]]\n\n[reader@example.org [[$c$]]]"),
            "<p><span><span style=\"white-space: pre-wrap;\">raw</span></span><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}6\u{fffd}</span></p>",
        );
        // wpr-cap3203r2-04 (live capture, 2026-12-20, page ID
        // 1470366213): an unterminated mathinline on a simple table
        // line breaks the label scan at the trailing delimiter, so
        // the claim is token 9.
        assert_eq!(
            render("|| [[$ a ||\n\n[reader@example.org [[$c$]]]"),
            "<table class=\"wiki-content-table\">\n<tr>\n<td>[[$ a</td>\n</tr>\n</table><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}9\u{fffd}</span></p>",
        );
        let captures: Vec<(u64, String, &str)> = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/email-census-live-20261220.json"
        ))
        .unwrap();
        for (page_id, source, counter) in captures {
            assert_eq!(
                render(&source).split('\u{fffd}').nth(1),
                Some(counter),
                "saved page {page_id}",
            );
        }
        // wpr-t15-01 (live capture, 2026-12-20, page ID 1470365968): a math block alone before the claim; the block is paragraph-neutral and its trailing break is consumed, so the claim is token 4.
        assert_eq!(
            render("[[math]]\nx\n[[/math]]\n[reader@example.org [[$a$]]]"),
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x \\end{equation}</div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}4\u{fffd}</span></p>",
        );
        // wpr-t15-02 (live capture, 2026-12-20, page ID 1470365970): a math block and a blank line before the claim; the claim is token 4.
        assert_eq!(
            render("[[math]]\nx\n[[/math]]\n\n[reader@example.org [[$a$]]]"),
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x \\end{equation}</div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}4\u{fffd}</span></p>",
        );
        // wpr-t15-03 (live capture, 2026-12-20, page ID 1470365971): a text line right after a math block joins the block's segment; the claim is token 5.
        assert_eq!(
            render("[[math]]\nx\n[[/math]]\ntext\n[reader@example.org [[$a$]]]"),
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x \\end{equation}</div><p>text<br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}5\u{fffd}</span></p>",
        );
        // wpr-t15-04 (live capture, 2026-12-20, page ID 1470365972): two text lines after a math block; the claim is token 6.
        assert_eq!(
            render("[[math]]\nx\n[[/math]]\ntext\nmore\n[reader@example.org [[$a$]]]"),
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x \\end{equation}</div><p>text<br />\nmore<br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}6\u{fffd}</span></p>",
        );
        // wpr-t15-05 (live capture, 2026-12-20, page ID 1470365973): an equation reference after a math block counts one Equationreference token; the claim is token 7.
        assert_eq!(
            render(
                "[[math]]\nx\n[[/math]]\n\n[[eref 1]]\n\n[reader@example.org [[$a$]]]"
            ),
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x \\end{equation}</div><p><a class=\"eref\" href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('equation-')\"></a></p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}7\u{fffd}</span></p>",
        );
        // wpr-t15-06 (live capture, 2026-12-20, page ID 1470365974): an equation reference on the line right after a math block; the claim is token 7.
        assert_eq!(
            render("[[math]]\nx\n[[/math]]\n[[eref 1]]\n\n[reader@example.org [[$a$]]]"),
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x \\end{equation}</div><p><a class=\"eref\" href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('equation-')\"></a></p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}7\u{fffd}</span></p>",
        );
        // wpr-t15-07 (live capture, 2026-12-20, page ID 1470365975): an equation reference alone before the claim counts one token the old numbering missed; the claim is token 6.
        assert_eq!(
            render("[[eref 1]]\n\n[reader@example.org [[$a$]]]"),
            "<p><a class=\"eref\" href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('equation-')\"></a></p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}6\u{fffd}</span></p>",
        );
        // wpr-t15-08 (live capture, 2026-12-20, page ID 1470365976): an equation reference on the line right before the claim; the claim is token 5.
        assert_eq!(
            render("[[eref 1]]\n[reader@example.org [[$a$]]]"),
            "<p><a class=\"eref\" href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('equation-')\"></a><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}5\u{fffd}</span></p>",
        );
        // wpr-t15-09 (live capture, 2026-12-20, page ID 1470365977): a math block after the claim allocates nothing before it; the claim is token 4.
        assert_eq!(
            render("[reader@example.org [[$a$]]]\n[[math]]\nx\n[[/math]]"),
            "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}4\u{fffd}</span></p><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x \\end{equation}</div>",
        );
        // wpr-t15-10 (live capture, 2026-12-20, page ID 1470365978): two math blocks before the claim; the claim is token 5.
        assert_eq!(
            render(
                "[[math]]\nx\n[[/math]]\n[[math]]\ny\n[[/math]]\n[reader@example.org [[$a$]]]"
            ),
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x \\end{equation}</div>\n<span class=\"equation-number\">(2)</span>\n<div class=\"math-equation\" id=\"equation-2\">\\begin{equation} y \\end{equation}</div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}5\u{fffd}</span></p>",
        );
        // wpr-t15-11 (live capture, 2026-12-20, page ID 1470365979): a math block after a text line still ends that paragraph segment; the claim is token 6.
        assert_eq!(
            render("before\n[[math]]\nx\n[[/math]]\n[reader@example.org [[$a$]]]"),
            "<p>before</p><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x \\end{equation}</div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}6\u{fffd}</span></p>",
        );
        // wpr-t15-12 (live capture, 2026-12-20, page ID 1470365980): a trailing space after the math closer still lets the rule consume the break; the claim is token 4.
        assert_eq!(
            render("[[math]]\nx\n[[/math]] \n[reader@example.org [[$a$]]]"),
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x \\end{equation}</div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}4\u{fffd}</span></p>",
        );
        // wpr-t15-13 (live capture, 2026-12-20, page ID 1470365981): a math block whose closer is not on its own line never forms, so the lines count as plain text; the claim is token 4.
        assert_eq!(
            render("[[math]] x [[/math]]\n[reader@example.org [[$a$]]]"),
            "<p>[[math]] x [[/math]]<br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}4\u{fffd}</span></p>",
        );
        // wpr-t15-14 (live capture, 2026-12-20, page ID 1470365982): a comment line before a math block; the deleted comment tokens do not disturb the block boundary; the claim is token 4.
        assert_eq!(
            render("[!-- c --]\n[[math]]\nx\n[[/math]]\n[reader@example.org [[$a$]]]"),
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x \\end{equation}</div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}4\u{fffd}</span></p>",
        );
        // wpr-t15-16 (live capture, 2026-12-20, page ID 1470365985): an equation reference inside a raw span allocates nothing; the claim is token 6.
        assert_eq!(
            render("@@[[eref 1]]@@\n\n[reader@example.org [[$a$]]]"),
            "<p><span style=\"white-space: pre-wrap;\">[[eref&#32;1]]</span></p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}6\u{fffd}</span></p>",
        );
        // wpr-t15b-02 (live capture, 2026-12-20, page ID 1470366048): a comment glued to a math opener; the deleted comment tokens before the opener leave the block at line start; the claim is token 4.
        assert_eq!(
            render("[!-- c --][[math]]\nx\n[[/math]]\n[reader@example.org [[$a$]]]"),
            "<p>[[math]]<br />\nx<br />\n[[/math]]<br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}4\u{fffd}</span></p>",
        );
        // wpr-t15b-03 (live capture, 2026-12-20, page ID 1470366049): an equation reference inside a raw block allocates nothing; the claim is token 6.
        assert_eq!(
            render("@@ [[eref 1]] @@\n\n[reader@example.org [[$a$]]]"),
            "<p><span style=\"white-space: pre-wrap;\">&#32;[[eref&#32;1]]&#32;</span></p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}6\u{fffd}</span></p>",
        );
        // wpr-t15-15 (live capture, 2026-12-20, page ID 1470365983): a math opener preceded by text on its line never forms a block, so the lines count as one plain paragraph; the claim is token 6.
        assert_eq!(
            render("pre [[math]]\nx\n[[/math]]\n[reader@example.org [[$a$]]]"),
            "<p>pre [[math]]<br />\nx<br />\n[[/math]]<br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}6\u{fffd}</span></p>",
        );
        // wpr-t15c-01 (live capture, 2026-12-20, page ID 1470366056): a comment and a space before the opener; the deleted comment leaves the space, which defeats the block anchor, so the claim is token 6.
        assert_eq!(
            render("[!-- c --] [[math]]\nx\n[[/math]]\n[reader@example.org [[$a$]]]"),
            "<p>[[math]]<br />\nx<br />\n[[/math]]<br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}6\u{fffd}</span></p>",
        );
        // wpr-t15b-04 (live capture, 2026-12-20, page ID 1470366051): a horizontal rule before a math block takes its own token after the Math token and forms no paragraph of its own; the claim is token 5. Only the counter is asserted: the main render serializes the rule as <hr> where live has <hr /> and a following newline, a separate serialization difference from the numbering count.
        assert_eq!(
            render("----\n[[math]]\nx\n[[/math]]\n[reader@example.org [[$a$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("5"),
        );
        // wpr-t3301 (live capture, 2026-12-20, page ID 1470366353): a horizontal rule after a text line still takes its own token and ends the text paragraph without a newline token; the claim is token 7. Only the counter is asserted, for the rule serialization difference above.
        assert_eq!(
            render("before\n----\n[[math]]\nx\n[[/math]]\n[reader@example.org [[$a$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("7"),
        );
        // wpr-t3302 (live capture, 2026-12-20, page ID 1470366354): a horizontal rule on the line after a math block takes the next token after the Math token; the claim is token 5. Only the counter is asserted, as above.
        assert_eq!(
            render("[[math]]\nx\n[[/math]]\n----\n[reader@example.org [[$a$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("5"),
        );
        // wpr-t3303 (live capture, 2026-12-20, page ID 1470366356): a horizontal rule after the claim still takes its token before the claim's in pass order, so the claim is token 4. Only the counter is asserted, as above.
        assert_eq!(
            render("[reader@example.org [[$a$]]]\n\n----")
                .split('\u{fffd}')
                .nth(1),
            Some("4"),
        );
    }

    #[test]
    fn wikidot_email_placeholder_counter_numbering_list() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        // refcorr352 u21 (live capture): a scored list closing the
        // document adds no trail newline, so the claim inside its item
        // is token 7.
        assert_eq!(
            render("[[ol_]]\n[[li]]line\n\n[reader@example.org [[$k$]]][[/li]]\n[[/ol]]"),
            "<ol>\n<li>line<span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}7\u{fffd}</span></li>\n</ol>",
        );
        // refcorr352 q03 (live capture): two list items, one holding
        // span and size pairs, put the claim at token 16.
        assert_eq!(
            render(
                "[[ol]]\n[[li]]@@@@ @@@@[[/li]]\n[[li]][[size 107%]][[/size]] [[span]][[/span]][[/li]]\n[[/ol]]\n\n[reader@example.org [[$g$]]]"
            ),
            "<ol>\n<li></li>\n<li></li>\n</ol><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}61\u{fffd}</span>",
        );
        // refcorr352 t01 (live capture): loose text inside an unscored
        // list still counts the list pair.
        assert_eq!(
            render("[[ol]]\nloose\n[[/ol]]\n\n[reader@example.org [[$k$]]]"),
            "<ol>\n<li style=\"list-style: none\">loose</li>\n</ol><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}6\u{fffd}</span>",
        );
        // refcorr352 t08 (live capture): loose text inside a scored
        // list counts the scored list pair as well.
        assert_eq!(
            render("[[ul_]]\nloose\n[[/ul]]\n\n[reader@example.org [[$k$]]]"),
            "<ul>\n<li style=\"list-style: none\">loose</li>\n</ul><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}5\u{fffd}</span>",
        );
        // refcorr354 bc19 (live capture): a native item whose raw
        // spans allocate their own tokens puts the claim at token 9.
        assert_eq!(
            render("* pre @@a @<raw>@ b@@ post\n\n[reader@example.org [[$r$]]]"),
            "<ul>\n<li>pre post</li>\n</ul><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}9\u{fffd}</span></p>",
        );
        // refcorr357 cg10 (live capture): a comment-only line joins
        // two native items into one run of six list tokens.
        assert_eq!(
            render("* a\n [!--gap--]\n* b\n\n[reader@example.org [[$c$]]]"),
            "<ul>\n<li>a</li>\n<li>b</li>\n</ul><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}9\u{fffd}</span></p>",
        );
        // refcorr365 dt01 (live capture): a table on an item body's
        // second line forms and counts its eight tokens.
        assert_eq!(
            render(
                "[[ul]][[li]]0[[/li]][[li]]lead\n|| a || b ||\nafter\n[[/li]][[/ul]]\n\n[reader@example.org [[$tli$]]]"
            ),
            "<ul>\n<li>0</li>\n<li>lead<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n<p>after<br /></p>\n</li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}02\u{fffd}</span>",
        );
        // refcorr368 ee11 (live capture): anchor content after a
        // native item joins the item's run before the claim.
        assert_eq!(
            render(
                "* **bold**\n\n[[a_ href=\"https://example.com\"]]\n [[a href=\"https://example.com\"]]lk[[/a]]\n[[/a]]\n\n[reader@example.org [[$at$]]]"
            ),
            "<ul>\n<li><strong>bold</strong><a href=\"https://example.com\"></a><a href=\"https://example.com\">lk</a></li>\n</ul><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}11\u{fffd}</span></p>",
        );
        // refcorr365 du09 (live capture): a scored list nested in an
        // unscored list item is not List-modeled, and the claim after
        // the lists is token 21.
        assert_eq!(
            render(
                "[[ul]]\n[[li]]outer1\n[[ul_]]\n[[li]]inner\n|| z ||\n[[/li]]\n[[/ul]]\n[[/li]]\n[[li]]outer2[[/li]]\n[[/ul]]\n\n[reader@example.org [[$tlq$]]]"
            ),
            "<ul>\n<li>outer1\n<ul>\n<li>inner<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>z</td>\n</tr>\n</table></li>\n</ul>\n</li>\n<li>outer2</li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}12\u{fffd}</span>",
        );
        // refcorr357-cj23 (live capture, page ID 1470337759): an indented
        // native item joins the comment-split run at depth one.
        assert_eq!(
            render("* ab\n  [!--x--]\n * cd\n\n[reader@example.org [[$cm$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("11"),
        );
        // refcorr365-dt15 (live capture, page ID 1470340733): the row-tail
        // native follower yields the line to the row-tail counter.
        assert_eq!(
            render("[[ul]][[li]]0[[/li]][[li]]text\n|| h ||[[/li]][[/ul]]\n* y\n\n[reader@example.org [[$tli$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("02"),
        );
        // refcorr352-u03 (live capture): an unscored list ending the document
        // keeps its trailing newline token before the claim.
        assert_eq!(
            render("[[ul]]\n[reader@example.org [[$k$]]]\n[[li]]fin[[/li]]\n[[/ul]]")
                .split('\u{fffd}')
                .nth(1),
            Some("6"),
        );
        // refcorr365-dw18 (live capture, page ID 1470342125): a simple
        // table in the lead of a scored list is counted by the numbering,
        // and the break before it stays a newline token, so the claim
        // is token 12. Only the counter is asserted; the shape's list
        // render carries a separate divergence pinned on PR #3208.
        assert_eq!(
            render("[[ul_]]x\n|| x ||\n[[li_]]y[[/li]][[/ul]]\n\n[reader@example.org [[$st$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("21"),
        );
        // Reference probe token table: a lead table before an unscored
        // child list still counts the table and the child pair, so the
        // claim is token 16.
        assert_eq!(
            render("[[ol_]]x\n|| x ||\n[[ul]]\n[[li]]z[[/li]]\n[[/ul]]\n[[/ol]]\n\n[reader@example.org [[$st$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("61"),
        );
        // Reference probe token table: a blockquote run closing a
        // scored list's body takes its pair after the deflist charges,
        // so the claim is token 9.
        assert_eq!(
            render("[[ol_]]\n: K : V\n> q\n[[/ol]]\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("9"),
        );
        // Reference probe token table: a lone blockquote line closing
        // a scored list's body after loose text is token 9 as well.
        assert_eq!(
            render("[[ol_]]\nlead\n> q\n[[/ol]]\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("9"),
        );
        // Reference probe token table: a two-line blockquote run at a
        // scored list's body start counts one newline token for its
        // interior break, so the claim is token 8.
        assert_eq!(
            render("[[ol_]]\n> q1\n> q2\n[[/ol]]\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("8"),
        );
        // Reference probe token table: a three-line blockquote run
        // after loose text counts two interior newline tokens, so
        // the claim is token 11.
        assert_eq!(
            render(
                "[[ol_]]\nlead\n> q1\n> q2\n> q3\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("11"),
        );
        // Reference probe token table: a two-line blockquote run
        // before a deflist counts its interior newline as well, so
        // the claim is token 16.
        assert_eq!(
            render("[[ol_]]\nlead\n> q1\n> q2\n: K : V\n[[/ol]]\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("61"),
        );
        // Reference probe token table: a deflist line carrying the
        // list closer on the document's last line still charges its
        // item, so the earlier claim is token 3.
        assert_eq!(
            render("[reader@example.org [[$k$]]]\n[[ol_]]\n: K : V[[/ol]]")
                .split('\u{fffd}')
                .nth(1),
            Some("3"),
        );
        // Reference probe token table: inline math inside a lead
        // blockquote run still takes its Mathinline token before the
        // claim, so the claim is token 8.
        assert_eq!(
            render("[[ol_]]\n> [[$q$]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("8"),
        );
        // Reference probe token table: quoted math after a deflist
        // line counts the same way, so the claim is token 10.
        assert_eq!(
            render(
                "[[ol_]]\n: K : V\n> [[$q$]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("01"),
        );
        // Reference probe token table: two blank-separated blockquote
        // runs in a lead are two blocks with two paragraphs, so the
        // claim is token 11.
        assert_eq!(
            render("[[ol_]]\n> one\n\n> two\n[[/ol]]\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("11"),
        );
        // Reference probe token table: a depth increase mid-run opens
        // a second blockquote level and a new paragraph, so the claim
        // is token 11 as well.
        assert_eq!(
            render("[[ol_]]\n> one\n>> two\n[[/ol]]\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("11"),
        );
        // Reference probe token table: a lone depth-two quote line
        // opens two blockquote levels, so the claim is token 9.
        assert_eq!(
            render("[[ol_]]\n>> deep\n[[/ol]]\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("9"),
        );
        // Reference probe token table: depth changes back and forth
        // make three paragraph segments under two opens, so the claim
        // is token 13.
        assert_eq!(
            render("[[ol_]]\n> a\n>> b\n> c\n[[/ol]]\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("31"),
        );
        // Reference probe token table: three opens across three
        // depth segments put the claim at token 15.
        assert_eq!(
            render("[[ol_]]\n>> a\n> b\n>> c\n[[/ol]]\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("51"),
        );
        // Reference probe token table: a lone depth-three quote line
        // opens three blockquote levels, so the claim is token 11.
        assert_eq!(
            render("[[ol_]]\n>>> deep\n[[/ol]]\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("11"),
        );
        // Reference probe token table: three blank-separated quote
        // lines are three blocks, so the claim is token 15.
        assert_eq!(
            render("[[ol_]]\n> a\n\n> b\n\n> c\n[[/ol]]\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("51"),
        );
        // Reference probe token table: two depth-two lines at the
        // same depth share one paragraph with one interior newline,
        // so the claim is token 10.
        assert_eq!(
            render("[[ol_]]\n>> a\n>> b\n[[/ol]]\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("01"),
        );
        // Reference probe token table: two same-depth segments count
        // one interior newline each, so the claim is token 13.
        assert_eq!(
            render(
                "[[ol_]]\n> a\n> b\n>> c\n>> d\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("31"),
        );
        // Reference probe token table: quote lines without a space
        // after the markers allocate no blockquote tokens at all, so
        // the claim is token 5.
        assert_eq!(
            render("[[ol_]]\n>one\n>two\n[[/ol]]\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("5"),
        );
        assert_eq!(
            render(
                "[[ol_]]\n> q\n: @@x : y@@\ntail\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("21"),
        );
        assert_eq!(
            render(
                "[[ol_]]\n> q\n: @@x y@@\ntail\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("21"),
        );
        assert_eq!(
            render(
                "[[ol_]]\n> q\n: @@x : y\ntail\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("51"),
        );
        assert_eq!(
            render(
                "[[ol_]]\n> q\n: @@x@@ : y\ntail\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("61"),
        );
        assert_eq!(
            render(
                "[[ol_]]\n> q\n: @@x : y\n@@\ntail\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("21"),
        );
        assert_eq!(
            render(
                "[[ol_]]\n> q\n: @@term\nordinary : prose\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("11"),
        );
        assert_eq!(
            render(
                "[[ol_]]\n> q\n: @@term\nordinary - prose\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("11"),
        );
        // Reference probe token table: block markup inside a raw
        // span after an abandoned raw opener does not disable list
        // counting, so the claim is token 18.
        assert_eq!(
            render(
                "[[ol_]]\n> q\n: K : V\n[[/ol]]\n\n@@literal\n\n@@[[div]]example[[/div]]@@\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("81"),
        );
        // Reference probe token table: a second unclosed raw marker
        // after a blank line stays literal, so the list closer after
        // it still counts and the label newline of an earlier claim
        // is token 5, exactly as in the control without raw markers.
        assert_eq!(
            render(
                "[reader@example.org first\nsecond]\n[[ol_]]\n[[li]]one[[/li]]\n@@unclosed\n\n@@literal [[/ol]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("5"),
        );
        assert_eq!(
            render(
                "[reader@example.org first\nsecond]\n[[ol_]]\n[[li]]one[[/li]]\n[[/ol]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("5"),
        );
        // Reference probe token table: block markup inside an
        // angle raw span nested in double markers is literal, so it
        // does not disable list counting and the label newline of an
        // earlier claim is token 6, exactly as with plain text in
        // the same span.
        assert_eq!(
            render(
                "[reader@example.org first\nsecond]\n[[ol_]]\n[[li]]one[[/li]]\n[[/ol]]\n@@<x [[div]]example[[/div]] y>@@"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("6"),
        );
        assert_eq!(
            render(
                "[reader@example.org first\nsecond]\n[[ol_]]\n[[li]]one[[/li]]\n[[/ol]]\n@@<x plain y>@@"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("6"),
        );
        // Reference probe token table: an unclosed math opener in
        // a quote run on the region's final line is not a math
        // token, and the earlier claim's label newline is token 7.
        assert_eq!(
            render("[reader@example.org [[$k$]]]\n[[ol_]]\nplain\n> [[$q [[/ol]]")
                .split('\u{fffd}')
                .nth(1),
            Some("7"),
        );
        // Reference probe token table: the placeholder inside a
        // quote run is token 8 there, because the reference numbers
        // the run's paragraph pair before it; the numbering counts the
        // segment's pair when the segment opens, so the interior
        // placeholder renders 8 as well.
        assert_eq!(
            render("[[ol_]]\n> quote\n> [reader@example.org [[$k$]]]\n[[/ol]]")
                .split('\u{fffd}')
                .nth(1),
            Some("8"),
        );
        // Reference probe token table: a plain lead and the quote
        // segment each take a paragraph pair before an interior
        // placeholder, so the claim is token 9.
        assert_eq!(
            render("[[ol_]]\nplain\n> [reader@example.org [[$k$]]]\n[[/ol]]")
                .split('\u{fffd}')
                .nth(1),
            Some("9"),
        );
        // Reference probe token table: an item after the quote run
        // does not change the run's pair, so the claim is token 9.
        assert_eq!(
            render("[[ol_]]\n> [reader@example.org [[$k$]]]\n[[li]]x[[/li]]\n[[/ol]]")
                .split('\u{fffd}')
                .nth(1),
            Some("9"),
        );
        // Reference probe token table: a lone quote line carrying
        // the claim still takes its segment pair first, so the
        // claim is token 7.
        assert_eq!(
            render("[[ol_]]\n> [reader@example.org [[$k$]]]\n[[/ol]]")
                .split('\u{fffd}')
                .nth(1),
            Some("7"),
        );
        // Reference probe token table: an unscored list whose quote
        // run precedes an item charges the same pair, so the claim
        // is token 10.
        assert_eq!(
            render(
                "[[ol_]]\n> quote\n> [reader@example.org [[$k$]]]\n[[li]]x[[/li]]\n[[/ol]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("01"),
        );
        // Reference probe token table: a placeholder in a deeper
        // second segment is preceded by both segments' pairs, so
        // the claim is token 11.
        assert_eq!(
            render("[[ol_]]\n> a\n>> [reader@example.org [[$k$]]]\n[[/ol]]")
                .split('\u{fffd}')
                .nth(1),
            Some("11"),
        );
        // Reference probe token table: a placeholder in the first
        // segment is still preceded by the second segment's pair,
        // because every paragraph pair precedes every math token,
        // so the claim is token 11.
        assert_eq!(
            render("[[ol_]]\n> [reader@example.org [[$k$]]]\n>> b\n[[/ol]]")
                .split('\u{fffd}')
                .nth(1),
            Some("11"),
        );
        // Reference probe token table: a placeholder in a second,
        // blank-separated quote run is preceded by both runs'
        // pairs, so the claim is token 11.
        assert_eq!(
            render("[[ol_]]\n> one\n\n> [reader@example.org [[$k$]]]\n[[/ol]]")
                .split('\u{fffd}')
                .nth(1),
            Some("11"),
        );
        // Reference probe token table: a claim inside the first of
        // two blank-separated runs in one list is preceded by both
        // runs' blockquote pairs and paragraph pairs, so the
        // claim is token 12.
        assert_eq!(
            render("[[ol_]]\n> one\n> [reader@example.org [[$k$]]]\n\n> two\n[[/ol]]")
                .split('\u{fffd}')
                .nth(1),
            Some("21"),
        );
        // Reference probe token table: a quote run inside a scored
        // item body charges its blockquote pair and segment pair,
        // so the claim after the list is token 12.
        assert_eq!(
            render(
                "[[ol_]]\n[[li_]]\n> q1\n> q2\n[[/li_]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("21"),
        );
        // Reference probe token table: a single quote line inside
        // an item body charges the same way with no interior
        // newline, so the claim is token 11.
        assert_eq!(
            render(
                "[[ol_]]\n[[li_]]\n> q\n[[/li_]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("11"),
        );
        // Reference probe token table: quote runs in two item
        // bodies charge two blockquote pairs and five paragraph
        // pairs, and the break between the items is a newline
        // token, so the claim is token 18.
        assert_eq!(
            render(
                "[[ol_]]\n[[li_]]\n> q\n[[/li_]]\n[[li_]]\n> r\n[[/li_]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("81"),
        );
        assert_eq!(
            render(
                "[[ol_]]\n[[li]]\n> q\n[[/li]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("11"),
        );
        // Reference probe token table: text before and after a
        // list whose scored pseudo item holds a quote run stays
        // in one outer paragraph pair, so the claim is token 14.
        assert_eq!(
            render(
                "Top\n[[ul]]\n[[li_]]\n> i\n[[/li_]]\n[[/ul]]\nEnd\n\n[reader@example.org [[$nk$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("41"),
        );
        // Reference probe token table: the same list with only a
        // lead line counts both list-adjacent breaks as newline
        // tokens, so the claim is token 13.
        assert_eq!(
            render(
                "Top\n[[ul]]\n[[li_]]\n> i\n[[/li_]]\n[[/ul]]\n\n[reader@example.org [[$nk$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("31"),
        );
        // Reference probe token table: a claim inside an item
        // body's quote run takes the item's segment pair first, so
        // the claim is token 9.
        assert_eq!(
            render("[[ol_]]\n[[li_]]\n> [reader@example.org [[$k$]]]\n[[/li_]]\n[[/ol]]")
                .split('\u{fffd}')
                .nth(1),
            Some("9"),
        );
        // Reference probe token table: a text tail after an item
        // body's quote run forms its own segment, and the break
        // after it is a newline token, so the claim is token 12.
        assert_eq!(
            render(
                "[[ol_]]\n[[li_]]\n> q\ntail\n[[/li_]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("21"),
        );
        // Reference probe token table: lead text on the item line
        // joins the item's segment before the quote run, so the
        // claim is token 11.
        assert_eq!(
            render(
                "[[ol_]]\n[[li_]]lead\n> q\n[[/li_]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("11"),
        );
        // Reference probe token table: lead text on its own line
        // inside the item body keeps the opener break as a newline
        // token, so the claim is token 12.
        assert_eq!(
            render(
                "[[ol_]]\n[[li_]]\nlead\n> q\n[[/li_]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("21"),
        );
        // Reference probe token table: a math placeholder as the
        // whole item body keeps both surrounding breaks as newline
        // tokens, so the trailing claim is token 8.
        assert_eq!(
            render(
                "[[ol_]]\n[[li_]]\n[[$a$]]\n[[/li_]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("8"),
        );
        // Reference probe token table: a math placeholder on the
        // second quote line of an item body ranks after the first
        // line's segment accounting, so the trailing claim is
        // token 13.
        assert_eq!(
            render(
                "[[ol_]]\n[[li_]]\n> q\n> [[$a$]]\n[[/li_]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("31"),
        );
        // Reference probe token table: two math-only quote lines in
        // an item body still tokenize the list pair, so the
        // trailing claim is token 14.
        assert_eq!(
            render(
                "[[ol_]]\n[[li_]]\n> [[$a$]]\n> [[$b$]]\n[[/li_]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("41"),
        );
        // Reference probe token table: a math-only quote line in an
        // item body of a list whose closer matches the opener's
        // scoring tokenizes the list pair, so the trailing claim
        // is token 12.
        assert_eq!(
            render(
                "[[ol_]]\n[[li_]]\n> [[$a$]]\n[[/li_]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("21"),
        );
        // Reference probe token table: a scored closer is not a
        // list delimiter in the reference, so an opener with no
        // unscored closer after it tokenizes no list at all; the
        // body is plain text and its quote run charges as a
        // top-level run, so the trailing claim is token 17.
        assert_eq!(
            render(
                "[[ol_]]\n[[li_]]x[[/li_]]\n[[li_]]\n> [[$a$]]\n> [[$b$]]\n[[/li_]]\n[[/ol_]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("71"),
        );
        // Reference probe token table: the single-item variant of
        // the same decline is token 14 in the reference.
        assert_eq!(
            render(
                "[[ol_]]\n[[li_]]\n> [[$a$]]\n[[/li_]]\n[[/ol_]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("41"),
        );
        // Reference probe token table: a plain block between a
        // quote-terminated list and the claim is left unwrapped,
        // and the claim's block takes the pair instead, so the
        // claim is token 10.
        assert_eq!(
            render(
                "[[ol_]]\n> q1\n> q2\n[[/ol]]\n\nplain\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("01"),
        );
        // Reference probe token table: an empty unscored item
        // still charges its item pair, so the claim is token 10.
        assert_eq!(
            render(
                "[[ol]]\n[[li]][[/li]]\n[[li]]x[[/li]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("01"),
        );
        // Reference probe token table: an empty scored pseudo item
        // is skipped by the item-body accounting and the next
        // item's quote run charges normally, so the claim is
        // token 12.
        assert_eq!(
            render(
                "[[ol_]]\n[[li_]][[/li_]]\n[[li_]]\n> q\n[[/li_]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("21"),
        );
        // Reference probe token table: a sibling list whose
        // only closer pairs with an inner list stays unclosed and
        // blocks the trail run; both lists tokenize, so the
        // claim is token 10.
        assert_eq!(
            render(
                "[[ol_]]\n> q\n[[/ol]]\n[[ul]]\n[[ol]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("01"),
        );
        // Reference probe token table: a sibling list left
        // unclosed (its inner uppercase list takes the only
        // closer) blocks the trail run and the reference counts
        // all three list pairs, so the claim is token 12; this
        // numbering renders 11 until the unclosed-region
        // accounting learns the missing token.
        assert_eq!(
            render(
                "[[ol_]]\n> q\n[[/ol]]\n[[ul]]\n[[OL]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("11"),
        );
        // Reference probe token table: a quote run in a child list
        // inside an item leaves the claim's block unwrapped,
        // because the trail run continues through the enclosing
        // closers, so the claim is token 12.
        assert_eq!(
            render(
                "[[ol]]\n[[li]]\n[[ul]]\n> q\n[[/ul]]\n[[/li]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("21"),
        );
        // Reference probe token table: a single quote line after
        // an unscored item takes the segment pair before the
        // claim, so the claim is token 9.
        assert_eq!(
            render(
                "[[ol_]]\n[[li]]x[[/li]]\n> q\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("9"),
        );
        // Reference probe token table: when a second list follows
        // a quote-terminated list, the reference's trail run
        // continues through it and the claim stays unwrapped, so
        // the claim is token 12.
        assert_eq!(
            render(
                "[[ol_]]\n> q\n[[/ol]]\n[[ol]]\n[[li]]x[[/li]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("21"),
        );
        // Reference probe token table: a quote line after a
        // quote-terminated list is a top-level quote run and the
        // reference charges its blockquote pair, so the claim is
        // token 13.
        assert_eq!(
            render("[[ol_]]\n> q\n[[/ol]]\n> after\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("31"),
        );
        // Reference probe token table: a child list inside a
        // scored item body followed by a quote run is token 14 in
        // the reference; the child block takes no pair at the
        // quote run's boundary.
        assert_eq!(
            render(
                "[[ol_]]\n[[li_]]\n[[ul]]\n[[li]]y[[/li]]\n[[/ul]]\n> q\n[[/li_]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("41"),
        );
        // Reference probe token table: a scored closer does not
        // close the list, so the pair is the later unscored
        // closer's, and the break after the item closer is a
        // newline token, so the trailing claim is token 6.
        assert_eq!(
            render(
                "[[ol_]]\n[[li_]]x[[/li_]]\n[[/ol_]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("6"),
        );
        // Reference probe token table: a closer whose name
        // mismatches the opener still closes the list, so both
        // the item pair and the list pair count and the trailing
        // claim is token 8.
        assert_eq!(
            render("[[ul]]\n[[li]]x[[/li]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("8"),
        );
        // Reference probe token table: a nested opener with no
        // closer to spare stays literal text inside the outer
        // list, so only the outer pair counts and the trailing
        // claim is token 7.
        assert_eq!(
            render("[[ol]]\n[[ol_]]\n[[/ol]]\n[[/ol_]]\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("7"),
        );
        // Reference probe token table: a scored item inside an
        // unscored list allocates no item tokens, so the
        // trailing claim is token 6.
        assert_eq!(
            render("[[ol]]\n[[li_]]x\n[[/ol]]\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("6"),
        );
        // Reference probe token table: a top-level quote run
        // charges its blockquote pair and its segment pair before
        // the claim's pair, so the claim is token 7.
        assert_eq!(
            render("> quote\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("7"),
        );
        // Reference probe token table: a claim on a top-level
        // quote run's second line sits inside the run's single
        // segment pair, so the claim is token 6.
        assert_eq!(
            render("> quote\n> [reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("6"),
        );
        // Reference probe token table: two top-level quote lines
        // at one depth add a newline token between them, so the
        // trailing claim is token 8.
        assert_eq!(
            render("> quote\n> more\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("8"),
        );
        // Reference probe token table: a depth-two top-level
        // quote line opens two blockquote pairs, so the trailing
        // claim is token 9.
        assert_eq!(
            render(">> deep\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("9"),
        );
        // Reference probe token table: a top-level quote run
        // that deepens and returns charges two blockquote pairs
        // and three segment pairs, so the trailing claim is
        // token 13.
        assert_eq!(
            render("> a\n>> b\n> c\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("31"),
        );
        // Reference probe token table: a top-level quote run
        // after a text block charges its blockquote pair and
        // segment pair after the text pair, so the trailing
        // claim is token 9.
        assert_eq!(
            render("intro\n\n> q\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("9"),
        );
        // Reference probe token table: a text block before a
        // top-level quote run keeps its pair and the run charges
        // its own, so the trailing claim is token 9.
        assert_eq!(
            render("text\n> q\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("9"),
        );
        // Reference probe token table: a claim before a top-level
        // quote run takes its own pair and the run's segment pair
        // lands at the end of the input, so the claim is token 7.
        assert_eq!(
            render("[reader@example.org [[$k$]]]\n> quote")
                .split('\u{fffd}')
                .nth(1),
            Some("7"),
        );
        // Reference probe token table: a two-line top-level quote
        // run after the claim charges its blockquote pair, one
        // newline, and the end-of-input segment pair, so the
        // claim is token 8.
        assert_eq!(
            render("[reader@example.org [[$k$]]]\n> q1\n> q2")
                .split('\u{fffd}')
                .nth(1),
            Some("8"),
        );
        // Reference probe token table: a top-level definition
        // list charges its list and item tokens and leaves the
        // adjacent claim in its own paragraph, so the claim is
        // token 9 with or without a blank line.
        assert_eq!(
            render(": K : V\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("9"),
        );
        assert_eq!(
            render(": K : V\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("9"),
        );
        // Reference probe token table: a top-level definition
        // list before a claim adds a newline token without a blank
        // line and a paragraph pair with one, so the claim is
        // token 8 and token 9 respectively.
        assert_eq!(
            render("[reader@example.org [[$k$]]]\n: K : V")
                .split('\u{fffd}')
                .nth(1),
            Some("8"),
        );
        assert_eq!(
            render("[reader@example.org [[$k$]]]\n\n: K : V")
                .split('\u{fffd}')
                .nth(1),
            Some("9"),
        );
        // Reference probe token table: a text line before a
        // definition list is unwrapped with a newline token when
        // adjacent, and wraps with a paragraph pair after a blank
        // line, so the claim is token 10 and token 11.
        assert_eq!(
            render("plain\n: K : V\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("01"),
        );
        assert_eq!(
            render("plain\n\n: K : V\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("11"),
        );
        // Reference probe token table: two text lines before a
        // definition list take two newline tokens without a
        // paragraph pair, so the claim is token 11.
        assert_eq!(
            render("plain1\nplain2\n: K : V\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("11"),
        );
        // Reference probe token table: a text line after a
        // definition list takes its own paragraph pair and the
        // claim's pair follows, so the claim is token 11.
        assert_eq!(
            render(": K : V\nplain\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("11"),
        );
        // Reference probe token table: consecutive definition
        // lines share one list with two item pairs; blank lines
        // between them stay inside the same list, so the claim is
        // token 13.
        assert_eq!(
            render(": K : V\n: A : B\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("31"),
        );
        assert_eq!(
            render(": K : V\n\n: A : B\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("31"),
        );
        // Reference probe token table: two definition lists split
        // by a paragraph charge two six-token lists plus the
        // paragraph pair, so the claim is token 17; split only by
        // an adjacent text line the text takes a newline token and
        // the claim is token 16.
        assert_eq!(
            render(": K : V\n\nplain\n\n: A : B\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("71"),
        );
        assert_eq!(
            render(": K : V\nplain\n: A : B\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("61"),
        );
        // Reference probe token table: a missing separator line is
        // swallowed into the following item's term, adding one
        // newline token inside the term, so the claim is token 10.
        assert_eq!(
            render(": bad\n: K : V\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("01"),
        );
        // Reference probe token table: a missing separator line
        // between two items joins the second item's term and adds
        // the same newline token, so the claim is token 14.
        assert_eq!(
            render(": K : V\n: bad\n: A : B\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("41"),
        );
        // Reference probe token table: a declaration line with no
        // separator allocates the empty list pair, so the claim is
        // token 5.
        assert_eq!(
            render(": K\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("5"),
        );
        // Reference probe token table: a definition list before an
        // unscored explicit list keeps its list, deflist and
        // newline tokens, so the claim is token 14 with or without
        // a blank line.
        assert_eq!(
            render(
                ": K : V\n[[ul]]\n[[li]]x[[/li]]\n[[/ul]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("41"),
        );
        assert_eq!(
            render(
                ": K : V\n\n[[ul]]\n[[li]]x[[/li]]\n[[/ul]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("41"),
        );
        // Reference probe token table: an unscored explicit list
        // followed by a blank line and a definition list charges
        // both list pairs and a newline token, so the claim is
        // token 14; without the blank line the closer consumes the
        // break and the line stays literal, so the claim is token
        // 9.
        assert_eq!(
            render(
                "[[ul]]\n[[li]]x[[/li]]\n[[/ul]]\n\n: K : V\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("41"),
        );
        assert_eq!(
            render(
                "[[ul]]\n[[li]]x[[/li]]\n[[/ul]]\n: K : V\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("9"),
        );
        // Reference probe token table: a definition list before a
        // scored explicit list is glued to its tokens by the list
        // pass, so the claim is token 11 with no paragraph pair,
        // and an intervening text line keeps the claim's pair, so
        // the claim is token 13.
        assert_eq!(
            render(
                ": K : V\n[[ul_]]\n[[li]]x[[/li]]\n[[/ul]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("11"),
        );
        assert_eq!(
            render(
                ": K : V\n[[ul_]]\n[[li]]x[[/li]]\n[[/ul]]\n\ntext\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("31"),
        );
        // Reference probe token table: a definition list adjacent
        // to a native list keeps both pairs and the claim's
        // paragraph pair, so the claim is token 13 in either order.
        assert_eq!(
            render(": K : V\n* x\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("31"),
        );
        assert_eq!(
            render("* x\n: K : V\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("31"),
        );
        // Reference probe token table: an unscored explicit list
        // before a quoted definition list charges the list pairs,
        // blockquote pair and deflist tokens; the blank-line form
        // adds the list's paragraph pair instead of a newline, so
        // the claim is token 16 and token 17.
        assert_eq!(
            render(
                "[[ul]]\n[[li]]x[[/li]]\n[[/ul]]\n> : K : V\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("61"),
        );
        assert_eq!(
            render(
                "[[ul]]\n[[li]]x[[/li]]\n[[/ul]]\n\n> : K : V\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("71"),
        );
        // Reference probe token table: an unscored explicit list
        // before a top-level quote run adds a newline token when
        // adjacent and a list paragraph pair across a blank line,
        // so the claim is token 12 and token 13.
        assert_eq!(
            render(
                "[[ul]]\n[[li]]x[[/li]]\n[[/ul]]\n> q\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("21"),
        );
        assert_eq!(
            render(
                "[[ul]]\n[[li]]x[[/li]]\n[[/ul]]\n\n> q\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("31"),
        );
        // Reference probe token table: a top-level definition
        // list beside a top-level quote run charges Deflist 6 and
        // both paragraph pairs, so the claim is token 13 in either
        // order.
        assert_eq!(
            render("> q\n: K : V\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("31"),
        );
        assert_eq!(
            render(": K : V\n> q\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("31"),
        );
        // Reference probe token table: a quoted definition line is
        // tokenized by the deflist pass inside the blockquote pair,
        // so the claim is token 11; a preceding quote line adds a
        // newline token, making the claim token 12, and a following
        // quote line takes its own paragraph pair, making the claim
        // token 13.
        assert_eq!(
            render("> : K : V\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("11"),
        );
        assert_eq!(
            render("> q\n> : K : V\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("21"),
        );
        assert_eq!(
            render("> : K : V\n> q\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("31"),
        );
        // Reference probe token table: quote lines on both sides of
        // a quoted definition line keep the newline token before it
        // and the paragraph pair after it, so the claim is token 14.
        assert_eq!(
            render("> q1\n> : K : V\n> q2\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("41"),
        );
        // Reference probe token table: a raw definition list
        // before a quoted definition line charges two deflist
        // lists and the blockquote pair, so the claim is token 17.
        assert_eq!(
            render(": K : V\n> : A : B\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("71"),
        );
        // Reference probe token table: a quoted definition line at
        // depth two opens two blockquote pairs; a shallow quote
        // line after it or a deep quote line after a shallow quote
        // line each add a paragraph pair, so the claim is token 15.
        assert_eq!(
            render(">> : K : V\n> q\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("51"),
        );
        assert_eq!(
            render("> q\n>> : K : V\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("51"),
        );
        // Reference probe token table: consecutive quoted
        // definition lines at one depth form one two-item list,
        // whether adjacent or separated by an empty quote line, so
        // the claim is token 15.
        assert_eq!(
            render("> : K : V\n> : A : B\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("51"),
        );
        assert_eq!(
            render("> : K : V\n>\n> : A : B\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("51"),
        );
        // Reference probe token table: blank lines split quote runs
        // and depth changes split quoted definitions, so each form
        // charges two blockquote pairs and two deflist lists, with
        // the claim at token 19.
        assert_eq!(
            render("> : K : V\n\n> : A : B\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("91"),
        );
        assert_eq!(
            render("> : K : V\n>> : A : B\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("91"),
        );
        // Reference probe token table: a claim inside a quoted
        // definition line's narrative follows the deflist tokens,
        // so the claim is token 12.
        assert_eq!(
            render("> : K : V [[$q$]]\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("21"),
        );
        // Reference probe token table: span, anchor and size pairs
        // inside a top-level definition term precede its list
        // tokens, so the claim is token 11 in each shape.
        assert_eq!(
            render(": [[span]]K[[/span]] : V\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("11"),
        );
        assert_eq!(
            render(": [[a href=\"/x\"]]K[[/a]] : V\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("11"),
        );
        assert_eq!(
            render(": [[size 120%]]K[[/size]] : V\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("11"),
        );
        // Reference probe token table: a raw span in the definition
        // term allocates its raw token before the list tokens, so
        // the claim is token 10; a span containing the separator
        // still forms one item, so the claim is token 11.
        assert_eq!(
            render(": @@**K**@@ : V\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("01"),
        );
        assert_eq!(
            render(": [[span]]K : X[[/span]] : V\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("11"),
        );
        // Reference probe token table: strong emphasis is allocated
        // after the claim's math token, so the claim is token 9.
        assert_eq!(
            render(": **K** : V\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("9"),
        );
        // Reference probe token table: inline math in a definition
        // term or narrative is counted before the claim's math
        // token, so the single-math shapes put the claim at token
        // 10 and the two-math shape at token 11.
        assert_eq!(
            render(": [[$q$]] : V\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("01"),
        );
        assert_eq!(
            render(": K : [[$q$]]\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("01"),
        );
        assert_eq!(
            render(": [[$q$]] : [[$r$]]\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("11"),
        );
        // Reference probe token table: a claim inside a definition
        // term or narrative follows the list tokens, so the claim
        // is token 7 in both positions.
        assert_eq!(
            render(": [reader@example.org [[$k$]]] : V")
                .split('\u{fffd}')
                .nth(1),
            Some("7"),
        );
        assert_eq!(
            render(": K : [reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("7"),
        );
        // Reference probe token table: a separator hidden inside a
        // raw span forms no deflist item, leaving the empty list
        // pair after the raw token, so the claim is token 6.
        assert_eq!(
            render(": K @@ : @@ V\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("6"),
        );
        // Reference probe token table: a paragraph before an
        // adjacent definition list leaves two newline tokens and
        // the claim's paragraph pair, so the claim is token 12.
        assert_eq!(
            render("plain\n\nword\n: K : V\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("21"),
        );
        // Reference probe token table: a quote line, a text line and
        // an adjacent definition list leave one newline token and
        // two paragraph pairs, so the claim is token 14.
        assert_eq!(
            render("> q\nplain\n: K : V\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("41"),
        );
        // Reference probe token table: an unscored explicit list, a
        // blank line and a text line before an adjacent definition
        // list leave two newline tokens and the claim's paragraph
        // pair, so the claim is token 15.
        assert_eq!(
            render(
                "[[ul]]\n[[li]]x[[/li]]\n[[/ul]]\n\nplain\n: K : V\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("51"),
        );
        // Reference probe token table: a missing separator line
        // followed by two more term lines allocates one newline
        // token per swallowed line, so the claim is token 11.
        assert_eq!(
            render(": bad\n: bad2\n: K : V\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("11"),
        );
        // Reference probe token table: a quoted missing separator
        // line swallowed into the next quoted item adds one newline
        // token inside the blockquote, so the claim is token 12.
        assert_eq!(
            render("> : bad\n> : K : V\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("21"),
        );
        // Reference probe token table: an empty quoted line with a
        // space between quoted definition lines stays inside the
        // same two-item list, so the claim is token 15.
        assert_eq!(
            render("> : K : V\n> \n> : A : B\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("51"),
        );
        // Reference probe token table: a top-level quote run
        // before a text block charges its blockquote pair and
        // segment pair first, so the trailing claim is token 9.
        assert_eq!(
            render("> q\ntext\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("9"),
        );
        // Reference probe token table: two blank-separated
        // top-level quote runs charge a blockquote pair and a
        // segment pair each, so the trailing claim is token 11.
        assert_eq!(
            render("> a\n\n> b\n\n[reader@example.org [[$k$]]]")
                .split('\u{fffd}')
                .nth(1),
            Some("11"),
        );
        // Reference probe token table: a list after a top-level
        // quote run counts its own pairs after the run's, so the
        // trailing claim is token 12.
        assert_eq!(
            render(
                "> q\n\n[[ol]]\n[[li]]x[[/li]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]"
            )
            .split('\u{fffd}')
            .nth(1),
            Some("21"),
        );
    }

    #[test]
    fn wikidot_email_placeholder_counter_counts_anchor_tokens() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };
        let counter = |source: &str| {
            let html = render(source);
            let marker = html.find("#\u{fffd}").expect("placeholder marker");
            let rest = &html[marker + "#\u{fffd}".len()..];
            let end = rest.find('\u{fffd}').expect("placeholder end");
            rest[..end]
                .chars()
                .rev()
                .collect::<String>()
                .parse::<usize>()
                .expect("placeholder counter")
        };

        // refcorr351 n01 (live capture): one anchor pair precedes the
        // claim, so the math placeholder is token 7, not 5.
        assert_eq!(
            render("x[[a href=\"#one\"]][[/a]]\n\n[reader@example.org [[$w$]]]"),
            "<p>x<a href=\"#one\"></a></p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}7\u{fffd}</span></p>",
        );
        // refcorr351 o05 (live capture): the same pair inside a heading.
        assert_eq!(
            counter("+ title [[a href=\"#one\"]][[/a]]\n\n[reader@example.org [[$p$]]]"),
            7,
        );
        // refcorr350 g01: an unscored pair spanning a paragraph break
        // still allocates its two tokens.
        assert_eq!(
            counter("[[a href=\"/z\"]]L\n\nR[[/a]]\n\n[reader@example.org [[$x$]]]"),
            9,
        );
        // refcorr350 g04: two anchor pairs allocate four tokens.
        assert_eq!(
            render(
                "[[a href=\"/z\"]]L[[/a]]\n\n[[a href=\"/z\"]]R[[/a]]\n\n[reader@example.org [[$x$]]]"
            ),
            "<p><a href=\"/z\">L</a></p><p><a href=\"/z\">R</a></p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}11\u{fffd}</span></p>",
        );
        // refcorr357 ck25: an unscored pair whose body is one paragraph
        // break allocates its two tokens.
        assert_eq!(
            counter("x[[a href=\"#d\"]]\n\n[[/a]]\n\n[reader@example.org [[$blank$]]]"),
            9,
        );
        // A scored pair with an inline body and no adjacent line break
        // allocates its two tokens, as does a scored pair wrapping an
        // unscored pair and a size pair (refcorr368 ei12).
        assert_eq!(
            counter("x[[a_ href=\"#c\"]]L[[/a]]\n\n[reader@example.org [[$w$]]]"),
            5
        );
        // The same scored pair at the very start of the source counts
        // exactly as it does behind a text token, which contributes
        // nothing to the placeholder index.
        assert_eq!(
            counter("[[a_ href=\"#c\"]]L[[/a]]\n\n[reader@example.org [[$w$]]]"),
            5
        );
        // A scored pair after the email joins onto the email line.
        assert_eq!(
            counter("[reader@example.org [[$w$]]]\n\n[[a_ href=\"#c\"]]L[[/a]]  "),
            3
        );
        assert_eq!(
            counter(
                "[[a_ href=\"#out\"]]x [[a href=\"#in\"]]y[[/a]] [[size 90%]]value[[/size]][[/a]]\n\n[reader@example.org [[$ae$]]]"
            ),
            11,
        );
        assert_eq!(
            counter(
                "foo[[a_ href=\"https://example.com\"]] [[a href=\"https://example.com\"]]lk[[/a]][[/a]]\n\n[reader@example.org [[$at$]]]"
            ),
            9,
        );
        // refcorr350 g10: a scored pair whose body bears a paragraph
        // break is rewritten by the Anchorlink pass and allocates no
        // fixed +2 here.
        assert_eq!(
            counter("[[a_ href=\"/z\"]]L\n\nR[[/a]]\n\n[reader@example.org [[$x$]]]"),
            7,
        );
        // refcorr357 cj14: a scored pair with single line breaks
        // immediately beside it is likewise rewritten.
        assert_eq!(
            counter(
                "alpha\n  [[a_ href=\"#c\"]]L[[/a]]\nomega\n\n[reader@example.org [[$cm$]]]"
            ),
            7,
        );
        assert_eq!(
            counter(
                "x[[a_ href=\"#o\"]]a\n[[a href=\"#i\"]]y[[/a]] b[[/a]]\n\n[reader@example.org [[$w$]]]"
            ),
            10,
        );
        // refcorr350 g06: a pair wrapping another block's delimiters
        // belongs to that block's allocation family.
        assert_eq!(
            counter(
                "[[a href=\"/z\"]]\n[[code]]\nT\n[[/code]]\n[[/a]]\n\n[reader@example.org [[$x$]]]"
            ),
            9,
        );
        // Anchor delimiters shielded inside a raw block or a comment
        // allocate nothing; the raw block itself is the only extra
        // token.
        assert_eq!(
            counter("@@[[a href=\"#one\"]][[/a]]@@ x\n\n[reader@example.org [[$w$]]]"),
            6,
        );
        assert_eq!(
            counter("@<[[a href=\"#one\"]][[/a]]>@ x\n\n[reader@example.org [[$w$]]]"),
            6,
        );
        assert_eq!(
            counter(
                "[!-- [[a href=\"#one\"]][[/a]] --] x\n\n[reader@example.org [[$w$]]]"
            ),
            5,
        );
        // An opener whose whole attribute text is one space stays
        // literal, `[[anchor]]` is not an Anchorlink pair, and an
        // unclosed opener allocates nothing.
        assert_eq!(counter("x[[a ]]y[[/a]]\n\n[reader@example.org [[$w$]]]"), 5);
        assert_eq!(
            counter(
                "x[[anchor href=\"#one\"]]y[[/anchor]]\n\n[reader@example.org [[$w$]]]"
            ),
            5,
        );
        assert_eq!(
            counter("x[[a href=\"#one\"]]y\n\n[reader@example.org [[$w$]]]"),
            5
        );
        assert_eq!(
            counter("x [[a href=\"/z\"]]txt[[/a]]] y\n\n[reader@example.org [[$w$]]]"),
            7,
        );
        assert_eq!(
            counter("x[[a href=\"/z\"]]y[[/a_]]\n\n[reader@example.org [[$w$]]]"),
            5,
        );
        assert_eq!(
            counter(
                "[[a href=\"https://example.com\"]]x[[/a_]]y[[/a]]z\n\n[reader@example.org [[$w$]]]"
            ),
            7,
        );
    }

    #[test]
    fn wikidot_email_pair_token_totals_are_shared_across_described_emails() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[a href=\"#one\"]]x[[/a]]\n\n[reader@example.org [[$w$]]]\n\n[reader@example.org [[$x$]]]\n\n[reader@example.org [[$y$]]]";
        let tokenization = crate::tokenize(source);
        super::WIKIDOT_EMAIL_PAIR_TOKEN_TOTAL_COMPUTATIONS
            .with(|computations| computations.set(0));
        let _ = crate::parsing::parse_for_test(&tokenization, &page_info, &settings);
        assert_eq!(
            super::WIKIDOT_EMAIL_PAIR_TOKEN_TOTAL_COMPUTATIONS.with(std::cell::Cell::get),
            1,
        );
    }

    #[test]
    fn anchor_rewrite_helper_edges() {
        assert_eq!(super::anchor_opener_at(b"[[a x]y]]", &[0; 9], 0), None);
        assert_eq!(super::anchor_opener_at(b"[[a xyz", &[0; 7], 0), None);
        assert_eq!(
            super::anchor_find_close(b"[[/a]]", &[super::FLAG_PROT; 6], 0, 6),
            None,
        );
        assert_eq!(
            super::anchor_trailing_nl_after_non_nl(b"o\n\n\n", Some(2)),
            0
        );
        for line in [
            b"[[math]]".as_slice(),
            b"[[math x]]".as_slice(),
            b"[[html]]".as_slice(),
            b"[[toc]]".as_slice(),
            b"[[f<toc]]".as_slice(),
            b"[[f>toc]]".as_slice(),
            b"+ H".as_slice(),
            b"> q".as_slice(),
            b"----".as_slice(),
            b"~~~~<".as_slice(),
        ] {
            let orig: Vec<usize> = (0..line.len()).collect();
            let flags = vec![0; line.len()];
            assert!(
                super::anchor_line_starts_pre_block(line, &orig, &flags, 0, true),
                "{line:?}",
            );
        }
        let pre = super::RewriteBuf::new("+ H\n", vec![0; 4]);
        assert_eq!(super::anchor_prev_pre_block_nl(&pre), Some(1));
        assert!(!super::anchor_starts_scored_inline(b"[[a_ "));
        assert!(super::anchor_buf_ends_list_line(b"  * "));
        assert!(super::anchor_has_block_opener(b"x[[ul]]"));
        assert!(!super::anchor_has_block_opener(b"x[[b]]"));
        assert!(!super::div_opener_closes_inline_span_or_size(
            b"[[span]]",
            &[super::FLAG_PROT; 8],
            0,
            8,
        ));
        for src in [
            "[[a href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]]\n[[/a]]",
            "[[a href=\"#1\"]] [[a href=\"#2\"]]i[[/a]][[/a]]",
            "[[a href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]] [[a href=\"#3\"]]x [[a href=\"#4\"]]y[[/a]][[/a]]",
            "[[a href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]] [[a href=\"#3\"]]s[[/a]]\n----\n[[/a]]\n\n[[/a]]",
            "[[a_ href=\"#1\"]]o [[a_ href=\"#2\"]]i[[/a]][[/a]]\n\n\n[[html]]y[[/html]]",
            "\n  [[a_ href=\"#1\"]]o [[a_ href=\"#2\"]]i[[/a]][[/a]]",
            "[[a href=\"#1\"]]o [[a href=\"#2\"]]i [[a href=\"#3\"]]j[[/a]]\n----\n[[/a]]\n[[div]]\nz\n[[/div]][[/a]]",
        ] {
            let mut buf = super::RewriteBuf::new(src, vec![0; src.len()]);
            let (_, changed) = super::rewrite_anchorlink(&mut buf);
            assert!(changed, "{src}");
        }
        let p1_src = "[[a href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]] [[a href=\"#3\"]]s[[/a]] [[a href=\"#4\"]]u[[/a]][[/a]]";
        let mut p1 = super::RewriteBuf::new(p1_src, vec![0; p1_src.len()]);
        let (_, changed) = super::rewrite_anchorlink(&mut p1);
        assert!(changed);
    }

    #[test]
    fn tableadv_protect_deflist_breaks_edges() {
        for src in [
            "no-newline",
            "x\n: k : v\n[[/ul]]",
            "x\n: k : v[[/li]]",
            "x\n: k : v[[/li]]\n[[/div]]\n[[/cell]]\n[[/table]]",
            "x\n: k : v[[/li]]\n[[/ul]]\n",
            "x\n: k : v[[/li]]\n[[/ol]]\n[[/cell]]\nplain",
            "x\n: k : v[[/li]]\n[[/ul]]\nplain\n[[/table]]",
            "x\n: k : v[[/li]]\n[[/ol]]\n[[/hcell]]\n  \n[[/table]]",
        ] {
            let mut buf = super::RewriteBuf::new(src, vec![0; src.len()]);
            super::tableadv_protect_deflist_breaks(&mut buf);
            if src.contains("[[/hcell]]") {
                let tbl = buf.cur.find("[[/table]]").expect("closing table");
                assert_ne!(buf.flags[tbl] & super::FLAG_PROT, 0);
            }
        }
    }

    #[test]
    fn wikidot_email_counter_counts_pre_iftags_discarded_tokens() {
        let render = |source: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let tokens = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };
        for (source, expected) in [
            (
                "[[iftags +none]]\n[[module M_Hold arg=\"@@x@@\"]]\n@@other@@\n[[/module]]\n[[/iftags]]\n\n[reader@example.org [[$h$]]]",
                "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}4\u{fffd}</span></p>",
            ),
            (
                "[[iftags +absent]]\n[[module F_Probe]]\n[[form]]\nx: y\n[[/form]]\n[[/module]]\n[[/iftags]]\n\n[reader@example.org [[$f$]]]",
                "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}4\u{fffd}</span></p>",
            ),
            (
                "[[iftags +missing]]@@left @<z>@ right@@[[/iftags]]\nkept\n\n[reader@example.org [[$q$]]]",
                "<p>kept</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}7\u{fffd}</span></p>",
            ),
            (
                "[[iftags +none]]\n[[form]]\nx: y\n[[/form]]\n[[/iftags]]\n\n[reader@example.org [[$q$]]]",
                "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}6\u{fffd}</span></p>",
            ),
            (
                "[[iftags +none]]\n[[code]]\nhi\n[[/code]]\n[[/iftags]]\n\n[reader@example.org [[$q$]]]",
                "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}4\u{fffd}</span></p>",
            ),
            (
                "[[iftags +none]]\n[[module A]]\n@@inner@@\n[[/module]]\n@@outer@@\n[[/iftags]]\n\n[reader@example.org [[$q$]]]",
                "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}5\u{fffd}</span></p>",
            ),
            (
                "[[iftags +none]]\n[[module A]]\n[[module B]]\nx\n[[/module]]\n[[/module]]\n[[/iftags]]\n\n[reader@example.org [[$q$]]]",
                "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}5\u{fffd}</span></p>",
            ),
            (
                "[[iftags -none]]@@x@@[[/iftags]]\n\n[reader@example.org [[$q$]]]",
                "<p><span style=\"white-space: pre-wrap;\">x</span></p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}6\u{fffd}</span></p>",
            ),
            (
                "[[iftags +none]]\n[[module A]]\n@@x@@\n[[/module]]\n[[/iftags]]\n[[module B]]\n@@y@@\n[[/module]]\n\n[reader@example.org [[$q$]]]",
                "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}5\u{fffd}</span></p>",
            ),
            (
                "[[iftags +none]]@@x@@[[/iftags]]\n\n[reader@example.org [[$q$]]]",
                "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}4\u{fffd}</span></p>",
            ),
        ] {
            let body = render(source);
            assert!(
                body.contains(expected),
                "source={source:?}\nbody={body:?}\nexpected={expected:?}"
            );
        }
        let no_email = render("[[iftags +none]]@@x@@[[/iftags]]");
        assert!(!no_email.contains("wiki-email"), "{no_email:?}");
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokens = crate::tokenize("plain");
        assert!(
            crate::parsing::parse_internal(&page_info, &settings, &tokens)
                .result
                .is_ok()
        );
    }

    #[test]
    fn wikidot_email_counter_round3_edge_variants() {
        let render = |source: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let tokens = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };
        for (source, expected) in [
            (
                "[[span class=\"outer\"]]A[[div_]]\n[[/div]]\nB[[/span]]\n\n[reader@example.org [[$DV$]]]",
                "8",
            ),
            (
                "[[span class=\"outer\"]]A[[div_]]\n[[/div]]\n\nB[[/span]]\n\n[reader@example.org [[$DV$]]]",
                "9",
            ),
            (
                "[[span class=\"outer\"]]A[[div_]]\n[[/div]]\nB[[div_]]\n[[/div]]\nC[[/span]]\n\n[reader@example.org [[$DV$]]]",
                "11",
            ),
            (
                "[[div_]]\nbody\n[[/div]]\nafter\n\n[reader@example.org [[$DV$]]]",
                "6",
            ),
            (
                "> \n  [!--x--]\n  [!--y--]\n> z\n\n[reader@example.org [[$DV$]]]",
                "21",
            ),
            ("> \n  \n  \n> z\n\n[reader@example.org [[$DV$]]]", "9"),
            (
                "> \n  [!--x--]\n  [!--y--]\n  [!--w--]\n> z\n\n[reader@example.org [[$DV$]]]",
                "31",
            ),
            (
                "> a\n  [!--x--]\n  [!--y--]\n> z\n\n[reader@example.org [[$DV$]]]",
                "41",
            ),
            ("> \n  [!--x--]\n> z\n\n[reader@example.org [[$DV$]]]", "9"),
            (
                "> \n  [!--x--]\n  [!--y--]\ntext\n\n[reader@example.org [[$DV$]]]",
                "9",
            ),
            (
                "  [!--x--]\n  [!--y--]\n> z\n\n[reader@example.org [[$DV$]]]",
                "01",
            ),
            (
                "[[ol_]]\n> q\n: a : b\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
                "31",
            ),
            (
                "[[ol]]\n> q\n: a : b\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
                "51",
            ),
            (
                "[[ol_]]\n> q\n: a : b\n[[li]]x[[/li]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
                "51",
            ),
            (
                "[[ol_]]\n> q\n: a : b\n[[li]]x\n\ny[[/li]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
                "71",
            ),
            (
                "[[ol_]]\n> q\n: a : b\n[[li]]x[[/li]]\n[[li]]y[[/li]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
                "71",
            ),
            (
                "[[iftags +missing]]\n[[module M]]\n[[code]]\n@@x@@\n[[/code]]\n[[/module]]\n[[/iftags]]\n\n[reader@example.org [[$k$]]]",
                "5",
            ),
            (
                "[[iftags +missing]]\n[[module M]]\n[[code]]\ny\n[[/code]]\n@@x@@\n[[/module]]\n[[/iftags]]\n\n[reader@example.org [[$k$]]]",
                "5",
            ),
            (
                "[[iftags +missing]]\n[[module M]]\n[[code]]\ny\n[[/code]]\n[[form]]\nfields:\n  a:\n    type: text\n[[/form]]\n[[/module]]\n[[/iftags]]\n\n[reader@example.org [[$k$]]]",
                "5",
            ),
            (
                "[[iftags +missing]]\n@@[[module M]]\n@@\n[[/module]]\n[[/iftags]]\n\n[reader@example.org [[$k$]]]",
                "4",
            ),
            (
                "[[iftags +missing]]\n[[module M]]\nx\n@@[[/module]]\n@@\n[[/iftags]]\n\n[reader@example.org [[$k$]]]",
                "5",
            ),
            (
                "[[iftags +missing]]\n[[module M]]\n@@[[module N]]\n@@\n[[/module]]\n[[/iftags]]\n\n[reader@example.org [[$k$]]]",
                "4",
            ),
            (
                "[[iftags +missing]]\n[[module654 M]]\nx\n[[/module]]\n[[/iftags]]\n\n[reader@example.org [[$k$]]]",
                "4",
            ),
            (
                "[[iftags +missing]]\n[!--\n[[module M]]\n--]\n[[/iftags]]\n\n[reader@example.org [[$k$]]]",
                "4",
            ),
            (
                "[!--\n[[module M]]\n--]\n\n[reader@example.org [[$k$]]]",
                "4",
            ),
            (
                "[[ol_]]\n> q\n: a : b\n: c : d\ntail\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
                "91",
            ),
            (
                "[[ol]]\n> q\n: a : b\n[[/ol]]\n[reader@example.org [[$k$]]]",
                "31",
            ),
            (
                "[[span class=\"outer\"]]あ[[div_]]\nい\n[[/div]]\nう[[/span]]\n\n[reader@example.org [[$DV$]]]",
                "8",
            ),
            (
                "> あ\n  [!--い--]\n  [!--う--]\n> え\n\n[reader@example.org [[$DV$]]]",
                "41",
            ),
            (
                "> \n  [!--a--]\n  [!--b--]\n> mid\n  [!--c--]\n  [!--d--]\n> z\n\n[reader@example.org [[$DV$]]]",
                "91",
            ),
            (
                "[[ol_]]\n> 質問\n: @@あ : い@@\n末尾\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
                "21",
            ),
            (
                "[[iftags +missing]]\n[[module A]]\n[[code]]\ny\n[[/code]]\n@@x@@\n[[/module]]\n[[module B]]\n[[code]]\nz\n[[/code]]\n@@w@@\n[[/module]]\n[[/iftags]]\n\n[reader@example.org [[$k$]]]",
                "7",
            ),
            (
                "[[iftags +missing]]\n[[module M]]\n[[code]]\nあ\n[[/code]]\n@@い@@\n[[/module]]\n[[/iftags]]\n\n[reader@example.org [[$k$]]]",
                "5",
            ),
            (
                "[[iftags +missing]]\n@@[[module 日本語]]\n@@\n[[/module]]\n[[/iftags]]\n\n[reader@example.org [[$k$]]]",
                "4",
            ),
            (
                "@@[[module M]]\n@@\n[[/module]]\n\n[reader@example.org [[$k$]]]",
                "7",
            ),
            (
                "[[ol_]]\nloose\n: a : b\ntail\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
                "21",
            ),
            (
                "[[ol_]]\nloose\n: a : b\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
                "01",
            ),
            (
                "[[ol]]\nloose\n: a : b\ntail\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
                "31",
            ),
            (
                "[[ol]]\nloose\n: a : b\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
                "21",
            ),
            (
                "[[ol_]]\nloose\n: @@x : y@@\ntail\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
                "9",
            ),
            (
                "[[ol_]]\nloose\n: a : b\n[[li]]x[[/li]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
                "21",
            ),
            (
                "[[ol_]]\nloose\n: a : b\n[[li]]x\n\ny[[/li]]\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
                "41",
            ),
            (
                "[[ol]]\nloose\n: a : b\n[[/ol]]\n[reader@example.org [[$k$]]]",
                "01",
            ),
            (
                "[[ol_]]\nloose\n: a : b\n: c : d\ntail\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
                "61",
            ),
            (
                "[[ol_]]\n前文\n: あ : い\n後文\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
                "21",
            ),
            (
                "[[ol_]]\nl1\nl2\n: a : b\ntail\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
                "31",
            ),
            (
                "[[ol_]]\nloose\n\n: a : b\ntail\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
                "31",
            ),
            (
                "[[ul_]]\nloose\n: a : b\ntail\n[[/ul]]\n\n[reader@example.org [[$k$]]]",
                "21",
            ),
            (
                "[[ol_]]\n> q\nloose\n: a : b\ntail\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
                "61",
            ),
            (
                "[[ol_]]\n[[li]]a[[/li]]\nloose\n: x : y\ntail\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
                "41",
            ),
            (
                "[[ol_]]\nloose\n: a : b\n\n: c : d\ntail\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
                "61",
            ),
            (
                "[[=]]\na\n[[/=]]\n> z\n\n[reader@example.org [[$k$]]]",
                "51",
            ),
            (
                "[[=]]\na\n[[/=]]  \n> z\n\n[reader@example.org [[$k$]]]",
                "11",
            ),
            (
                "[[=]]\na\n[[/=]]\n|| c || d ||\n\n[reader@example.org [[$k$]]]",
                "81",
            ),
            (
                "[[ul_]]\n[[=]]\na\n[[/=]]\n[[/ul]]\n\n[reader@example.org [[$k$]]]",
                "11",
            ),
            (
                "[[=]]\na\n[[/=]]\n[[div]]\nb\n[[/div]]\n\n[reader@example.org [[$k$]]]",
                "51",
            ),
            ("hello\n|| c || d ||\n\n[reader@example.org [[$k$]]]", "21"),
            (
                "hello\nworld\n|| c || d ||\n\n[reader@example.org [[$k$]]]",
                "31",
            ),
            (
                "hello\n\n|| c || d ||\n\n[reader@example.org [[$k$]]]",
                "31",
            ),
            (
                "あいう\n|| え || お ||\n\n[reader@example.org [[$k$]]]",
                "21",
            ),
            (
                "hello\n|| c || d ||\n|| e || f ||\n\n[reader@example.org [[$k$]]]",
                "81",
            ),
            (
                "[[div]]\nhello\n|| c || d ||\n[[/div]]\n\n[reader@example.org [[$k$]]]",
                "41",
            ),
            (
                "[[table]][[row]][[cell]]\n[[div]]\nhello\n|| c || d ||\n[[/div]]\n[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$k$]]]",
                "02",
            ),
            (
                "[[=]]\na\n[[==]]\n|| c || d ||\n\n[reader@example.org [[$k$]]]",
                "41",
            ),
            (
                "[[=]]\nhello\n|| c || d ||\n[[/=]]\n\n[reader@example.org [[$k$]]]",
                "81",
            ),
            (
                "[[span]]a[[/span]]\n|| c || d ||\n\n[reader@example.org [[$k$]]]",
                "41",
            ),
            (
                "[[ol_]]\nloose\n: a : b\n\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
                "01",
            ),
            (
                "[[ol]]\nloose\n: a : b\n\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
                "21",
            ),
            (
                "[[ol_]]\n> q\n: a : b\n\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
                "31",
            ),
            (
                "[[ol_]]\n前文\n: あ : い\n\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
                "01",
            ),
            (
                "[[ol_]]\nloose\n: a : b\n\ntail\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
                "21",
            ),
            (
                "[[table]][[row]][[cell]]\nhello\n|| c || d ||\n[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$k$]]]",
                "81",
            ),
            (
                "[[table]][[row]][[cell]]\n|| c || d ||\n[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$k$]]]",
                "71",
            ),
            (
                "[[table]][[row]][[cell]]|| c || d ||[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$k$]]]",
                "9",
            ),
            (
                "[[table]][[row]][[cell]]hello\n|| c || d ||\n[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$k$]]]",
                "81",
            ),
            (
                "[[table]][[row]][[cell]]|| c || d ||\n[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$k$]]]",
                "9",
            ),
            (
                "[[table]][[row]][[cell]] \n|| c || d || \n[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$k$]]]",
                "81",
            ),
            (
                "[[table]][[row]][[cell]] \n|| c || d ||\n[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$k$]]]",
                "81",
            ),
            (
                "[[table]][[row]][[cell]]\n|| c || d || \n[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$k$]]]",
                "71",
            ),
            (
                "[[table]][[row]][[cell]] \nhello\n[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$k$]]]",
                "9",
            ),
            (
                "[[table]][[row]][[cell]]\n || c || d ||\n[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$k$]]]",
                "9",
            ),
            (
                "[[table]][[row]][[cell]]|| c || d ||\nhello\n[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$k$]]]",
                "01",
            ),
            (
                "[[table]][[row]][[cell]]|| c || d ||\n|| e || f ||\n[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$k$]]]",
                "81",
            ),
            (
                "[[table]][[row]][[cell]]\nhello\n|| c || d\n[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$k$]]]",
                "61",
            ),
            (
                "[[table]][[row]][[cell]]\nhello\n|| c || d ||\n|| e || f ||\n[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$k$]]]",
                "42",
            ),
            (
                "[[table]][[row]][[cell]]\n|| c || d ||\n|| e || f ||\n[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$k$]]]",
                "32",
            ),
            (
                "[[table]][[row]][[cell]]\n|| c || d ||\n[[/cell]][[cell]]\n|| e || f ||\n[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$k$]]]",
                "72",
            ),
            (
                "[[table]][[row]][[cell]]\n|| c || d ||\n[[/cell]][[/row]][[row]][[cell]]\nx\n[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$k$]]]",
                "12",
            ),
            (
                "[[table]][[row]][[cell]]\n|| c || d ||  \n[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$k$]]]",
                "71",
            ),
            (
                "[[table]][[row]][[cell]]\n|| c || d |\n[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$k$]]]",
                "51",
            ),
            (
                "[[table]][[row]][[cell]]\n[!-- x --]\n|| c || d ||\n[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$k$]]]",
                "71",
            ),
            (
                "[[table]][[row]][[cell]]\nhello\n|| c || d ||\n\n[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$k$]]]",
                "81",
            ),
            (
                "[[table]][[row]][[cell]]\n[[div]]\nhello\n|| c || d\n[[/div]]\n[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$k$]]]",
                "81",
            ),
            ("hello\n|| c || d\n\n[reader@example.org [[$k$]]]", "01"),
            ("|| c || d\n\n[reader@example.org [[$k$]]]", "9"),
            ("|| c\n\n[reader@example.org [[$k$]]]", "7"),
            ("|| c || d || e\n\n[reader@example.org [[$k$]]]", "11"),
            ("|| c || d || \n\n[reader@example.org [[$k$]]]", "11"),
            ("|| c || d\n|| e || f\n\n[reader@example.org [[$k$]]]", "31"),
            (
                "|| c || d\n|| e || f ||\n\n[reader@example.org [[$k$]]]",
                "51",
            ),
            ("前\n|| あ || い\n\n[reader@example.org [[$k$]]]", "01"),
            ("hello\n||~ h || d\n\n[reader@example.org [[$k$]]]", "01"),
            (
                "hello\n|| c || d\nworld\n\n[reader@example.org [[$k$]]]",
                "21",
            ),
            ("hello\n|| c || d |\n\n[reader@example.org [[$k$]]]", "01"),
            (
                "hello\n|| c || d\n* a\n\n[reader@example.org [[$k$]]]",
                "41",
            ),
            ("||\n\n[reader@example.org [[$k$]]]", "7"),
            ("||||\n\n[reader@example.org [[$k$]]]", "7"),
            ("|| ||\n\n[reader@example.org [[$k$]]]", "9"),
            ("|| a |||| b ||\n\n[reader@example.org [[$k$]]]", "11"),
            ("|| c\n* a\n\n[reader@example.org [[$k$]]]", "11"),
            ("hello\n|| a ||||\n\n[reader@example.org [[$k$]]]", "01"),
            ("|| [[$ a ||\n\n[reader@example.org [[$k$]]]", "9"),
            ("|| @@a || b@@ ||\n\n[reader@example.org [[$k$]]]", "01"),
            (
                "[[div_]]\n|| a || b\n[[/div]]\n\n[reader@example.org [[$k$]]]",
                "5",
            ),
            (
                "[[div_]]\nhello\n|| a ||\n[[/div]]\n\n[reader@example.org [[$k$]]]",
                "21",
            ),
            (
                "[[div_]]\n|| a ||\nhello\n[[/div]]\n\n[reader@example.org [[$k$]]]",
                "6",
            ),
            (
                "[[div_]]\n|| a ||\n|| b ||\n[[/div]]\n\n[reader@example.org [[$k$]]]",
                "21",
            ),
            (
                "[[div_]]\n[!-- x --]\n|| a ||\n[[/div]]\n\n[reader@example.org [[$k$]]]",
                "5",
            ),
        ] {
            let body = render(source);
            assert_eq!(
                body.split('\u{fffd}').nth(1),
                Some(expected),
                "source={source:?}\nbody={body:?}"
            );
        }
    }
}

#[cfg(test)]
mod targeted_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::delayed::{GeneratedInput, GeneratedKind, InputSegment, SlotId};
    use crate::layout::Layout;
    use crate::parsing::{ExtractedToken, Parser, Token};
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tokenizer::tokenize_delayed_segments;

    fn token(kind: Token, slice: &str, span: std::ops::Range<usize>) -> ExtractedToken {
        let end = if span.end == span.start + slice.len() {
            span.end
        } else {
            span.start + slice.len()
        };
        ExtractedToken::new(kind, slice, span.start..end)
    }

    #[test]
    fn interwiki_helpers_cover_missing_colons_and_label_paths() {
        assert!(!wikidot_interwiki_source_valid("abc"));
        assert!(wikidot_interwiki_source_valid("wikipedia:x"));
        assert!(!wikidot_interwiki_source_valid("wikipedia::x"));
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("x");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert_eq!(wikidot_interwiki_url(&parser, "wikipedia:"), None);
        assert_eq!(
            wikidot_interwiki_path_label(&Cow::Borrowed("a:b")).as_ref(),
            "b",
        );
        assert_eq!(
            wikidot_interwiki_path_label(&Cow::Borrowed("ab")).as_ref(),
            "",
        );
        assert_eq!(
            wikidot_interwiki_path_label(&Cow::Owned("a:b".to_owned())).as_ref(),
            "b",
        );
        assert_eq!(
            wikidot_interwiki_path_label(&Cow::Owned("ab".to_owned())).as_ref(),
            "",
        );
        assert!(wikidot_interwiki_path_starts_with_colon("a::b"));
        assert!(!wikidot_interwiki_path_starts_with_colon("a:b"));
    }

    #[test]
    fn link_disposition_and_generated_tag_label_paths() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "]";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::RightBracket, "]", 0..1),
            token(Token::InputEnd, "", 1..1),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let result = wikidot_link_from_target(
            &mut parser,
            None,
            Cow::Borrowed("http://x"),
            5,
            WikidotLinkTargetOptions {
                link_start: 0,
                authored_prefix_has_link_authority: true,
                link_memo: false,
                preserve_leading_space: false,
            },
        );
        assert!(result.is_err());
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let promoted = wikidot_link_from_target(
            &mut parser,
            None,
            Cow::Borrowed("http://x"),
            0,
            WikidotLinkTargetOptions {
                link_start: 0,
                authored_prefix_has_link_authority: false,
                link_memo: false,
                preserve_leading_space: false,
            },
        );
        assert!(promoted.is_err());

        let source = "x";
        let inputs = [InputSegment::generated(GeneratedInput {
            source_range: 0..0,
            id: SlotId::new(1),
            kind: GeneratedKind::TagLinks,
            occurrence: 0,
        })];
        let tokenization = tokenize_delayed_segments(source, &inputs);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        let missing_close = wikidot_link_from_target(
            &mut parser,
            None,
            Cow::Borrowed("http://x"),
            0,
            WikidotLinkTargetOptions {
                link_start: 0,
                authored_prefix_has_link_authority: true,
                link_memo: false,
                preserve_leading_space: false,
            },
        );
        assert!(missing_close.is_err());

        let source = "]";
        let inputs = [
            InputSegment::generated(GeneratedInput {
                source_range: 0..0,
                id: SlotId::new(1),
                kind: GeneratedKind::TagLinks,
                occurrence: 0,
            }),
            InputSegment::text(0..1, crate::delayed::TextOrigin::Authored),
        ];
        let tokenization = tokenize_delayed_segments(source, &inputs);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        let generated_label = wikidot_link_from_target(
            &mut parser,
            None,
            Cow::Borrowed("http://x"),
            0,
            WikidotLinkTargetOptions {
                link_start: 0,
                authored_prefix_has_link_authority: true,
                link_memo: false,
                preserve_leading_space: false,
            },
        );
        assert!(generated_label.is_ok());
    }

    #[test]
    fn described_email_label_guards_and_iftags_labels() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "x";
        for token_list in [
            vec![
                token(Token::TableColumn, "||", 0..2),
                token(Token::InputEnd, "", 1..1),
            ],
            vec![
                token(Token::LeftMath, "[[$", 0..3),
                token(Token::TableColumn, "||", 3..5),
                token(Token::RightBracket, "]", 5..6),
                token(Token::InputEnd, "", 6..6),
            ],
        ] {
            let tokenization = crate::tokenize(source);
            let custom = tokenization.with_tokens(token_list);
            let mut parser = Parser::new(&custom, &page_info, &settings);
            parser.set_in_wikidot_simple_table_cell(true);
            assert!(collect_wikidot_described_email_label(&mut parser).is_err());
        }

        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::GeneratedPageLink, "x", 0..1),
            token(Token::InputEnd, "", 1..1),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert!(collect_wikidot_described_email_label(&mut parser).is_err());

        for tags in [Vec::new(), vec![cow!("x")]] {
            for source in [
                "[a@example.org [[iftags +x]]body[[/iftags]] ]",
                "[a@example.org [[iftags +x]]body[[/iftags]]]",
            ] {
                let mut page_info = PageInfo::dummy();
                page_info.tags = tags.clone();
                let tokenization = crate::tokenize(source);
                let (_, _) = crate::parse(&tokenization, &page_info, &settings).into();
            }
        }
    }

    #[test]
    fn label_helpers_cover_comment_math_scan_and_head_guards() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[!-- c --]http://x";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        assert!(wikidot_label_has_autolink(&parser));
        let source = "[!-- unclosed";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        assert!(!wikidot_label_has_autolink(&parser));
        assert!(!wikidot_target_has_complete_owner(&parser));

        let source = "x";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![token(Token::Other, "x", 0..1)]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!wikidot_label_has_autolink(&parser));
        assert!(!wikidot_target_has_complete_owner(&parser));
        assert!(!wikidot_label_has_complete_named_anchor_owner(&parser));
        assert!(!wikidot_label_has_math_opener(&parser));
        assert!(!wikidot_label_has_complete_bibcite_owner(&parser));
        assert!(!wikidot_label_has_complete_owner_with_math(&parser, true));

        let source = "x";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![token(Token::Whitespace, " ", 0..1)]);
        let mut whitespace = Parser::new(&custom, &page_info, &settings);
        assert!(!scan_wikidot_block_head(&mut whitespace, true).0);
        let custom = tokenization.with_tokens(vec![token(Token::Other, "x", 0..1)]);
        let mut other = Parser::new(&custom, &page_info, &settings);
        let (_, has_content) = scan_wikidot_block_head(&mut other, true);
        assert!(has_content);

        let source = "[!--c--]$]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        let label = collect_wikidot_label(&mut parser, false, None);
        assert!(label.is_ok());
    }

    #[test]
    fn owner_scan_states_and_named_anchor_restart() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in ["[[footnote]]x[[/footnote]]", "[[span]]x[[/span]]"] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            parser.step().unwrap();
            let _ = wikidot_label_has_complete_owner_with_math(&parser, true);
        }
        let anchor_tok = token(Token::LeftBlockAnchor, "[[#", 0..3);
        let mut state = WikidotNamedAnchorOwnerScan::Separator;
        assert!(!state.advance(&anchor_tok, "[[#abc"));
        assert!(matches!(state, WikidotNamedAnchorOwnerScan::Separator));
        let mut state = WikidotNamedAnchorOwnerScan::Search;
        assert!(!state.advance(&anchor_tok, "[[#abc"));
        let name_tok = token(Token::Identifier, "abc", 3..6);
        assert!(!state.advance(&name_tok, "[[#abc"));
    }

    #[test]
    fn single_link_raw_and_grid_helpers_cover_guards() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "@<@<";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::LeftRaw, &source[0..2], 0..2),
            token(Token::LeftRaw, &source[2..4], 2..4),
            token(Token::InputEnd, "", 4..4),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!single_link_raw_forbids_link(&parser).unwrap());

        assert!(!wikidot_bibliography_local_close_target("http://x"));
        assert!(!wikidot_bibliography_local_close_target("/#x"));
        assert!(wikidot_bibliography_local_close_target("/page"));
        assert!(!wikidot_bibliography_local_close_target("/http://x"));

        assert!(!wikidot_bibliography_code_follower("x"));
        assert!(!wikidot_bibliography_code_follower(
            "\n[[code]]x[[/code]]tail"
        ));
        assert!(!wikidot_bibliography_code_follower(
            "\n[[code]]x[[/code]]\n   "
        ));
        assert!(!wikidot_bibliography_code_follower(
            "\n[[code]]x[[/code]]\n[[/bibliography]]"
        ));
        assert!(wikidot_bibliography_code_follower(
            "\n[[code]]x[[/code]]\nfollow"
        ));

        let source = "x";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![token(Token::Other, "x", 0..1)]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert!(link_end_block(&mut parser).is_err());

        let source = "x";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![token(Token::Other, "x", 0..1)]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!legacy_anchor_body_has_literalized_opener(
            &parser, 5, "div"
        ));
    }

    #[test]
    fn divprefilter_and_end_block_link_paths() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[/div]][[div]]x",
            "[[/div]][[div]] x",
            "[[/div]][[div]]  label]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            parser.step().unwrap();
            let _ = try_consume_wikidot_divprefilter_join_link(&mut parser);
            let _ = try_consume_wikidot_end_block_link(&mut parser);
        }
        let source = "[wikipedia::X]";
        let tokenization = crate::tokenize(source);
        let (_, _) = crate::parse(&tokenization, &page_info, &settings).into();
    }

    #[test]
    fn single_link_match_and_synthetic_discard_control_paths() {
        let page_info = PageInfo::dummy();
        let legacy = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let native = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let source = "[*#x Label]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &legacy);
        parser.step().unwrap();
        assert!(wikidot_single_link_class(&mut parser).is_some());

        let source = "x";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![token(Token::Other, "x", 0..1)]);
        let mut parser = Parser::new(&custom, &page_info, &legacy);
        assert!(wikidot_single_link_class(&mut parser).is_none());

        let source = "[h\u{1b}ttp://x] extra";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Other, &source[1..2], 1..2),
            token(Token::InputEnd, "", 2..2),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &native);
        let native_result = try_consume_link(&mut parser, RULE_LINK_SINGLE, None);
        assert!(native_result.is_err());
        let mut parser = Parser::new(&custom, &page_info, &legacy);
        let legacy_result = try_consume_wikidot_link(&mut parser, None);
        assert!(legacy_result.is_err());
    }
}

#[cfg(test)]
mod targeted_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::delayed::{
        GeneratedInput, GeneratedKind, InputSegment, SlotId, TextOrigin,
    };
    use crate::layout::Layout;
    use crate::parsing::{ExtractedToken, Parser, Token};
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tokenizer::tokenize_delayed_segments;

    fn token(kind: Token, slice: &str, span: std::ops::Range<usize>) -> ExtractedToken {
        let end = if span.end == span.start + slice.len() {
            span.end
        } else {
            span.start + slice.len()
        };
        ExtractedToken::new(kind, slice, span.start..end)
    }

    #[test]
    fn link_single_control_frames_and_scheme_helpers() {
        let page_info = PageInfo::dummy();
        let legacy = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let native = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let source = "[h\u{0001}ttp://x] extra";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Other, &source[1..2], 1..2),
            token(Token::InputEnd, "", 2..2),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &native);
        assert!(try_consume_link(&mut parser, RULE_LINK_SINGLE, None).is_err());
        let mut parser = Parser::new(&custom, &page_info, &legacy);
        assert!(try_consume_wikidot_link(&mut parser, None).is_err());

        assert!(wikidot_target_has_discarded_control_in_scheme_prefix(
            "\u{0001}http://x"
        ));
        assert!(!wikidot_target_has_discarded_control_inside_scheme_prefix(
            "http://x"
        ));
    }

    #[test]
    fn link_single_delayed_tag_label_and_described_email_labels() {
        let page_info = PageInfo::dummy();
        let legacy = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let native = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let source = "http://x]";
        let segments = [
            InputSegment::text(0..8, TextOrigin::Authored),
            InputSegment::generated(GeneratedInput {
                source_range: 8..8,
                id: SlotId::new(1),
                kind: GeneratedKind::TagLinks,
                occurrence: 0,
            }),
            InputSegment::text(8..9, TextOrigin::Authored),
        ];
        let delayed = tokenize_delayed_segments(source, &segments);
        let custom = delayed.with_tokens(vec![
            token(Token::Url, &source[..8], 0..8),
            token(Token::GeneratedTagLinks, "", 8..8),
            token(Token::RightBracket, "]", 8..9),
            token(Token::InputEnd, "", 9..9),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &native);
        let _ = try_consume_link(&mut parser, RULE_LINK_SINGLE, None);

        let custom = delayed.with_tokens(vec![
            token(Token::Url, &source[..8], 0..8),
            token(Token::GeneratedTagLinks, "", 8..8),
            token(Token::Other, "x", 8..9),
            token(Token::InputEnd, "", 9..9),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &native);
        let _ = try_consume_link(&mut parser, RULE_LINK_SINGLE, None);

        let mut tagged = PageInfo::dummy();
        tagged.tags = vec![cow!("x")];
        for source in [
            "[a@example.org [[iftags +x]]body[[/iftags]] ]",
            "[a@example.org [[iftags +x]]body[[/iftags]]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &tagged, &legacy);
            while parser.current().span_start() < 1 {
                parser.step().unwrap();
            }
            let _ = collect_wikidot_described_email_label(&mut parser);
        }
        for source in [
            "[[iftags +x]]body[[/iftags]]]",
            "[[iftags +x]]body[[/iftags]]]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &tagged, &legacy);
            let _ = collect_wikidot_described_email_label(&mut parser);
        }
    }

    #[test]
    fn link_single_claim_index_and_scan_helpers() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "@@x@@ @@y@@";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let _ = wikidot_claimed_placeholder_index(&parser, 12, false);
        let source = "@<x>@ @<y>@";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let _ = wikidot_claimed_placeholder_index(&parser, 8, true);

        let source = "[!--";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::LeftComment, "[!--", 0..4),
            token(Token::InputEnd, "", 4..4),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!wikidot_label_has_autolink(&parser));
        assert!(!wikidot_target_has_complete_owner(&parser));

        let tokenization = crate::tokenize("x");
        let custom = tokenization.with_tokens(vec![
            token(Token::LeftLink, "[[", 0..2),
            token(Token::InputEnd, "", 2..2),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!wikidot_target_triple_link_closes(&parser));
        let custom = tokenization.with_tokens(vec![
            token(Token::LeftLink, "[[", 0..2),
            token(Token::Other, "x", 2..3),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!wikidot_target_triple_link_closes(&parser));

        for source in [
            "wikipedia::x]",
            "wiki\u{0001}pedia:x]",
            "wikipedia:x ]",
            "wikipedia:x]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().span_start() == 0
                && parser.current().token == Token::InputStart
            {
                parser.step().unwrap();
            }
            let _ = wikidot_unlabeled_interwiki(&mut parser, None);
        }
        let source = "a".repeat(MAX_WIKIDOT_SINGLE_LINK_TARGET_BYTES + 1);
        let tokenization = crate::tokenize(&source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() == 0
            && parser.current().token == Token::InputStart
        {
            parser.step().unwrap();
        }
        assert!(collect_wikidot_target(&mut parser).is_err());
    }
}

#[cfg(test)]
mod targeted_batch5_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::delayed::{
        GeneratedInput, GeneratedKind, InputSegment, SlotId, TextOrigin,
    };
    use crate::layout::Layout;
    use crate::parsing::{ExtractedToken, Parser, Token};
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tokenizer::tokenize_delayed_segments;

    fn token(kind: Token, slice: &str, span: std::ops::Range<usize>) -> ExtractedToken {
        let end = if span.end == span.start + slice.len() {
            span.end
        } else {
            span.start + slice.len()
        };
        ExtractedToken::new(kind, slice, span.start..end)
    }

    #[test]
    fn link_single_tag_external_label_branches() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let source = "http://x ]";
        let segments = [
            InputSegment::text(0..9, TextOrigin::Authored),
            InputSegment::generated(GeneratedInput {
                source_range: 9..9,
                id: SlotId::new(1),
                kind: GeneratedKind::TagLinks,
                occurrence: 0,
            }),
            InputSegment::text(9..10, TextOrigin::Authored),
        ];
        let delayed = tokenize_delayed_segments(source, &segments);
        let custom = delayed.with_tokens(vec![
            token(Token::Url, &source[..8], 0..8),
            token(Token::Whitespace, &source[8..9], 8..9),
            token(Token::GeneratedTagLinks, "", 9..9),
            token(Token::RightBracket, &source[9..10], 9..10),
            token(Token::InputEnd, "", 10..10),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let result = try_consume_link(&mut parser, RULE_LINK_SINGLE, None);
        assert!(result.is_ok());

        let custom = delayed.with_tokens(vec![
            token(Token::Url, &source[..8], 0..8),
            token(Token::Whitespace, &source[8..9], 8..9),
            token(Token::GeneratedTagLinks, "", 9..9),
            token(Token::Other, "x", 9..10),
            token(Token::InputEnd, "", 10..10),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert!(try_consume_link(&mut parser, RULE_LINK_SINGLE, None).is_err());
    }

    #[test]
    fn link_single_described_email_iftags_false_body() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\u{5b}\u{5b}iftags +x]]body\u{5b}\u{5b}/iftags]]]",
            "\u{5b}\u{5b}iftags +x]]body\u{5b}\u{5b}/iftags]]]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            let _ = collect_wikidot_described_email_label(&mut parser);
        }
    }

    #[test]
    fn link_single_numbering_direct_edges() {
        let source = "[!-- c --]x";
        let tokens = crate::tokenize(source).tokens().to_vec();
        let mut numbering = WikidotTokenNumbering::new(&tokens, source);
        numbering.pass_comment();

        let source = "[!--";
        let custom = crate::tokenize(source).with_tokens(vec![token(
            Token::LeftComment,
            "[!--",
            0..4,
        )]);
        let tokens = custom.tokens().to_vec();
        let mut numbering = WikidotTokenNumbering::new(&tokens, source);
        numbering.pass_comment();

        let source = "x\n";
        let tokens = crate::tokenize(source).tokens().to_vec();
        let mut numbering = WikidotTokenNumbering::new(&tokens, source);
        numbering.swallow_to_table_end(0);

        let source = "\n";
        let custom = crate::tokenize(source).with_tokens(vec![token(
            Token::LineBreak,
            "\n",
            0..1,
        )]);
        let tokens = custom.tokens().to_vec();
        let mut numbering = WikidotTokenNumbering::new(&tokens, source);
        numbering.swallow_to_table_end(0);

        let tokens = crate::tokenize("").tokens().to_vec();
        let mut numbering = WikidotTokenNumbering::new(&tokens, "");
        assert!(!numbering.charge_zone_quote_runs(
            &[],
            &[],
            &|_| false,
            false,
            false,
            None,
        ));

        let source = "\n> x";
        let tokens = crate::tokenize(source).tokens().to_vec();
        let mut numbering = WikidotTokenNumbering::new(&tokens, source);
        numbering.skip_para_boundary[0] = true;
        let line = NumberingLine {
            start: 2,
            end: 5,
            break_idx: None,
            first_content: Some(2),
            item: None,
            comment_space: false,
        };
        let item = ListRegionItem {
            opener_start: 0,
            opener_end: 0,
            closer_start: 5,
            closer_end: 5,
        };
        let region = ListRegion {
            start: 2,
            opener_end: 0,
            closer_start: 5,
            end: 5,
            upper: false,
            scored: false,
            in_block: false,
            modeled: false,
            parent: None,
            items: vec![ListRegionItem {
                opener_start: 0,
                opener_end: 0,
                closer_start: 5,
                closer_end: 5,
            }],
            pseudo_items: Vec::new(),
            children: Vec::new(),
        };
        let _ = numbering.charge_explicit_item_quotes_and_deflists(
            &[line],
            &[],
            &region,
            &item,
            &[0],
        );

        let source = "||";
        let custom = crate::tokenize(source).with_tokens(vec![
            token(Token::InputStart, "", 0..0),
            token(Token::TableColumn, "||", 0..2),
            token(Token::InputEnd, "", 2..2),
        ]);
        let tokens = custom.tokens().to_vec();
        let mut numbering = WikidotTokenNumbering::new(&tokens, source);
        numbering.raw_spans = vec![(0, 2)];
        let _ = numbering.finish(&[]);

        let source = "a >";
        let tokens = crate::tokenize(source).tokens().to_vec();
        let mut numbering = WikidotTokenNumbering::new(&tokens, source);
        numbering.skip_para_boundary[0] = true;
        numbering.skip_tableadv_boundary[0] = true;
        numbering.explicit_delim[1] = true;
        numbering.list_event[1] = 1;
        numbering.quote_interior[3] = true;
        let _ = numbering.finish(&[]);

        let source = "||@@\n";
        let custom = crate::tokenize(source).with_tokens(vec![
            token(Token::InputStart, "", 0..0),
            token(Token::TableColumn, "||", 0..2),
            token(Token::Raw, "@@", 2..4),
            token(Token::LineBreak, "\n", 4..5),
            token(Token::InputEnd, "", 5..5),
        ]);
        let tokens = custom.tokens().to_vec();
        let mut numbering = WikidotTokenNumbering::new(&tokens, source);
        numbering.raw_spans = vec![(2, 4)];
        let _ = numbering.finish(&[]);
    }

    #[test]
    fn link_single_placeholder_and_unlabeled_interwiki_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "@<x>@";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let _ = wikidot_claimed_placeholder_index(&parser, 0, false);

        let source = "\u{5b}\u{5b}/div]]\u{5b}\u{5b}div]] label]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("advance to closer");
        }
        parser.enter_wikidot_div_body();
        let _ = try_consume_wikidot_divprefilter_join_link(&mut parser);

        let source = "\u{5b}\u{5b}/div]]\u{5b}\u{5b}div]] label \u{5b}\u{5b}/div]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("advance to closer");
        }
        parser.enter_wikidot_div_body();
        let _ = try_consume_wikidot_divprefilter_join_link(&mut parser);

        let source = "\u{5b}\u{5b}/div]]";
        let custom = crate::tokenize(source).with_tokens(vec![
            token(Token::InputStart, "", 0..0),
            token(Token::LeftBlockEnd, "\u{5b}\u{5b}/", 0..3),
            token(Token::Identifier, "div", 0..0),
            token(Token::RightBlock, "]]", 3..5),
            token(Token::InputEnd, "", 5..5),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("advance to closer");
        }
        let _ = try_consume_wikidot_end_block_link(&mut parser);
    }

    #[test]
    fn link_single_target_limits_and_triple_close_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = format!("{} ", "a".repeat(MAX_WIKIDOT_SINGLE_LINK_TARGET_BYTES + 1));
        let tokenization = crate::tokenize(&source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() == 0
            && parser.current().token == Token::InputStart
        {
            parser.step().expect("advance from input start");
        }
        assert!(collect_wikidot_target(&mut parser).is_err());

        let source = "\u{5b}\u{5b}";
        let custom = crate::tokenize(source).with_tokens(vec![token(
            Token::LeftLink,
            "\u{5b}\u{5b}",
            0..2,
        )]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!wikidot_target_triple_link_closes(&parser));

        let source = "[WIKIPEDIA:Albert_Einstein Upper]";
        let tokenization = crate::tokenize(source);
        let _ = crate::parse(&tokenization, &page_info, &settings);
    }

    #[test]
    fn link_single_owner_scan_branches() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}";
        let custom = crate::tokenize(source).with_tokens(vec![token(
            Token::LeftBlock,
            "\u{5b}\u{5b}",
            0..2,
        )]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!wikidot_target_has_complete_owner(&parser));

        let source = "\u{5b}\u{5b}*";
        let custom = crate::tokenize(source).with_tokens(vec![token(
            Token::LeftBlockStar,
            "\u{5b}\u{5b}*",
            0..3,
        )]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!wikidot_target_has_complete_owner(&parser));

        let source = "\u{5b}\u{5b}*user test]]";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(wikidot_target_has_complete_owner(&parser));

        let source = "\u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(wikidot_label_has_complete_owner_with_math(&parser, false));

        for source in [
            "\u{5b}\u{5b}nosuchblock]]x",
            "\u{5b}\u{5b}nosuch[!--x--]block]]x",
        ] {
            let tokenization = crate::tokenize(source);
            let parser = Parser::new(&tokenization, &page_info, &settings);
            let _ = wikidot_label_has_complete_owner_with_math(&parser, true);
        }

        let source = "\u{5b}\u{5b}footnote]]\u{5b}\u{5b}iftags +missing]]\u{5b}\u{5b}/footnote]]\u{5b}\u{5b}/iftags]]";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(wikidot_label_has_complete_owner_with_math(&parser, true));
        assert!(wikidot_label_has_complete_owner_with_math(&parser, false));

        let source = "x";
        let custom =
            crate::tokenize(source).with_tokens(vec![token(Token::Other, "x", 0..1)]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!wikidot_label_has_complete_owner_with_math(&parser, false));
    }

    #[test]
    fn link_single_raw_forbids_link_and_scheme_control_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "@<\u{001f}>@";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let _ = single_link_raw_forbids_link(&parser);

        assert!(!wikidot_target_has_discarded_control_in_scheme_prefix(
            "http://x"
        ));
        assert!(wikidot_target_has_discarded_control_in_scheme_prefix(
            "\u{0001}http://x"
        ));
        assert!(!wikidot_target_has_discarded_control_inside_scheme_prefix(
            "http://x"
        ));
    }

    #[test]
    fn link_single_interwiki_control_colon_and_case_mismatch() {
        let page_info = PageInfo::dummy();
        let mut settings =
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        settings.interwiki = crate::settings::DEFAULT_INTERWIKI.clone();
        for source in [
            "[\u{0001}wikipedia:Page]",
            "[wikipedia::Page]",
            "[wikipedia::Page label]",
            "[wikipedia:Page^x label]",
            "[Wikipedia:Page label]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let _ = tree;
        }
    }

    #[test]
    fn elements_into_vec_with_open_bracket_handles_all_variants() {
        assert_eq!(
            elements_into_vec_with_open_bracket(Elements::None),
            vec![text!("[")]
        );
        assert_eq!(
            elements_into_vec_with_open_bracket(Elements::Single(text!("a"))),
            vec![text!("["), text!("a")]
        );
        assert_eq!(
            elements_into_vec_with_open_bracket(Elements::Multiple(vec![
                text!("a"),
                text!("b"),
            ])),
            vec![text!("["), text!("a"), text!("b")]
        );
    }

    #[test]
    fn normalize_wikidot_interwiki_url_rejects_controls_and_leading_colon() {
        assert!(
            normalize_wikidot_interwiki_url(Cow::Borrowed("\u{0001}wikipedia:Page"))
                .is_none()
        );
        assert!(
            normalize_wikidot_interwiki_url(Cow::Borrowed("wikipedia::Page")).is_none()
        );
        assert_eq!(
            normalize_wikidot_interwiki_url(Cow::Borrowed("wikipedia:Page")),
            Some(Cow::Borrowed("wikipedia:Page"))
        );
    }

    #[test]
    fn link_single_native_entry_first_content_and_guard_rewrites() {
        let page_info = PageInfo::dummy();
        let mut settings =
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        settings.interwiki = crate::settings::DEFAULT_INTERWIKI.clone();

        let source = "* item";
        let tokens = crate::tokenize(source).tokens().to_vec();
        let mut numbering = WikidotTokenNumbering::new(&tokens, source);
        let lines = numbering.numbering_lines();
        assert!(lines.iter().any(|line| line.first_content.is_some()));
        numbering.list_native_runs(&lines);
        assert!(numbering.native_entry.iter().any(|&entry| entry));

        let mut numbering = WikidotTokenNumbering::new(&tokens, source);
        let none_line = NumberingLine {
            start: 0,
            end: tokens.len(),
            break_idx: None,
            first_content: None,
            item: Some((0, '*')),
            comment_space: false,
        };
        numbering.list_native_runs(&[none_line]);
        assert!(numbering.native_entry.iter().all(|&entry| !entry));
        assert!(numbering.list_total > 0);

        for (source, start, name, expected) in [
            ("[[a]][[div]]x", None, "div", true),
            ("あ[[a]][[div]]x", None, "div", true),
            ("[[anchor]][[span]]x", None, "span", true),
            ("[[a href]][[div]]x", None, "div", true),
            ("[[a]][[/a]][[div]]x", None, "div", false),
            ("[[a]][[/anchor]][[div]]x", None, "div", false),
            ("[[a", None, "div", false),
            ("hello", None, "div", false),
            ("x", Some(5), "div", false),
        ] {
            let tokenization = crate::tokenize(source);
            let parser = Parser::new(&tokenization, &page_info, &settings);
            let start = start.unwrap_or(source.len());
            assert_eq!(
                legacy_anchor_body_has_literalized_opener(&parser, start, name),
                expected,
                "{source} start={start} name={name}",
            );
        }

        for source in [
            "wikipedia:Albert_Einstein]",
            "wikipedia:Albert_Einstein]]",
            "wikipedia:Albert_Einstein]]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().span_start() == 0
                && parser.current().token == Token::InputStart
            {
                parser.step().unwrap();
            }
            assert!(
                wikidot_unlabeled_interwiki(&mut parser, None).is_some(),
                "{source}",
            );
        }

        for source in [
            "[wikipedia:Albert_Einstein Upper]",
            "[unknown:Path label]",
            "[javascript:alert(1) label]",
            "[https://example.com label]",
            "[h\u{0001}ttp://example.com label]",
        ] {
            let tokenization = crate::tokenize(source);
            let _ = crate::parse(&tokenization, &page_info, &settings);
        }

        assert!(!wikidot_target_has_discarded_control_in_scheme_prefix(
            "not-a-scheme"
        ));
        assert!(!wikidot_target_has_discarded_control_in_scheme_prefix(
            "http://x"
        ));
        assert!(!wikidot_target_has_discarded_control_in_scheme_prefix(
            "http://"
        ));
        assert!(wikidot_target_has_discarded_control_in_scheme_prefix(
            "\u{0001}http://x"
        ));
        assert!(wikidot_target_has_discarded_control_in_scheme_prefix(
            "ht\u{0001}tp://x"
        ));
        assert!(!wikidot_target_has_discarded_control_in_scheme_prefix(
            "http://x\u{0001}"
        ));
        assert!(!wikidot_target_has_discarded_control_inside_scheme_prefix(
            "not-a-scheme"
        ));
        assert!(!wikidot_target_has_discarded_control_inside_scheme_prefix(
            "http://x"
        ));
        assert!(!wikidot_target_has_discarded_control_inside_scheme_prefix(
            "\u{0001}http://x"
        ));
        assert!(wikidot_target_has_discarded_control_inside_scheme_prefix(
            "ht\u{0001}tp://x"
        ));
        assert!(!wikidot_target_has_discarded_control_inside_scheme_prefix(
            "http://x\u{0001}"
        ));
        assert!(!wikidot_target_has_discarded_control_inside_scheme_prefix(
            "mailto:user@example.com"
        ));
    }
}
