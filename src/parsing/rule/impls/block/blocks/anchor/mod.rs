/*
 * parsing/rule/impls/block/blocks/anchor/mod.rs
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

mod lookahead;
mod scored_split;
mod void_body;

#[cfg(all(test, feature = "html"))]
mod tests;

pub(super) use self::lookahead::wikidot_preceded_by_underscore_break;
use self::lookahead::{
    WikidotAnchorOpenerSim, anchor_closers_eaten_by_code_token,
    wikidot_after_sibling_scored_registers_score, wikidot_anchor_body_single_line,
    wikidot_anchor_close_followed_by_horiz_ws_break,
    wikidot_classify_unscored_anchor_nested_scored_split,
    wikidot_deferred_outer_anchor_duplicate_prefix,
    wikidot_immediately_after_explicit_list, wikidot_matching_anchor_close_start,
    wikidot_nested_anchor_stays_literal, wikidot_nested_scored_inner_anchor_ends_at_eof,
    wikidot_newlines_after_anchor_close, wikidot_next_line_is_scored_anchor_inline_cont,
    wikidot_next_line_starts_native_list, wikidot_next_line_starts_pipe_table_or_deflist,
    wikidot_preceded_by_native_list_or_deflist_line,
    wikidot_prefix_has_unclosed_tab_or_collapsible,
    wikidot_scored_anchor_followed_by_bare_block,
    wikidot_scored_anchor_in_demoted_div_before_explicit_list,
    wikidot_scored_anchor_leads_explicit_list_with_scored_tail,
    wikidot_simulate_anchor_opener, wikidot_skip_scored_anchor_blank_leading_ws,
    wikidot_unshielded_anchor_has_closer,
};
use self::scored_split::{
    parse_wikidot_post_block_scored_anchor_blank_tail,
    parse_wikidot_scored_anchor_inline_bq_nested_anchor,
    parse_wikidot_scored_anchor_nested_deflist_sibling_split,
    parse_wikidot_scored_anchor_nested_unscored_native_list_split,
    parse_wikidot_scored_anchor_sibling_native_list_split,
    parse_wikidot_unscored_anchor_distant_scored_split,
    parse_wikidot_unscored_anchor_native_list_scored_split,
    parse_wikidot_unscored_anchor_nested_scored_split,
    wikidot_classify_scored_anchor_inline_bq_nested_anchor,
    wikidot_classify_scored_anchor_nested_deflist_sibling_split,
    wikidot_classify_scored_anchor_nested_unscored_native_list_split,
    wikidot_classify_scored_anchor_sibling_native_list_split,
    wikidot_classify_unscored_anchor_distant_scored_split,
    wikidot_classify_unscored_anchor_native_list_scored_split,
    wikidot_post_block_scored_anchor_blank_tail,
};
use self::void_body::{
    is_wikidot_heading_line, parse_wikidot_scored_anchor_block_body,
    wikidot_classify_scored_anchor_block_body,
};
use super::prelude::*;
use super::{
    clear_wikidot_space_only_fused_open, follows_separator_or_line_start,
    is_ascii_separator,
};
use crate::parsing::inline_scope::{
    WIKIDOT_LITERAL_NESTED_ANCHOR_ATTRIBUTE,
    WIKIDOT_SCORE_ANCHOR_AFTER_ANCHOR_BLANK_ATTRIBUTE,
    WIKIDOT_SCORE_ANCHOR_AFTER_ANCHOR_BREAK_ATTRIBUTE,
    WIKIDOT_SCORE_ANCHOR_AFTER_LIST_ATTRIBUTE, WIKIDOT_SCORE_ANCHOR_ATTRIBUTE,
    WIKIDOT_SCORE_ANCHOR_UNWRAPPED_ATTRIBUTE, WIKIDOT_SCORE_KEEP_CLOSING_BREAK_ATTRIBUTE,
    WIKIDOT_SCORE_KEEP_PRECEDING_BREAK_ATTRIBUTE,
    WIKIDOT_SCORE_KEEP_TRAILING_BREAK_ATTRIBUTE,
};
use crate::parsing::strip_newlines;
use crate::tree::{AnchorTarget, AttributeMap, PartialElement};
use std::borrow::Cow;

pub const BLOCK_ANCHOR: BlockRule = BlockRule {
    kind: BlockKind::Anchor,
    name: "block-anchor",
    accepts_names: &["a", "anchor"],
    accepts_star: true,
    accepts_score: true,
    accepts_newlines_outside_body: false,
    parse_fn,
};

fn parse_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Parsing anchor block (name '{name}', in-head {in_head}, star {flag_star})");
    assert_block_name(&BLOCK_ANCHOR, name);
    if parser.settings().layout.legacy() && flag_star {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let arguments = parser.get_head_map_wikidot(&BLOCK_ANCHOR, in_head)?;
    let injected_footer = parser.settings().layout.legacy()
        && parser.full_text().inner()[opener_start..parser.current().span_start()]
            .contains(crate::tree::WIKIDOT_FOOTNOTE_ATTRIBUTE_INJECTION_SENTINEL);
    if injected_footer {
        parser.set_footnote_block();
    }
    if parser.settings().layout.legacy()
        && parser.fused_name_residual().is_some()
        && clear_wikidot_space_only_fused_open(parser, opener_start, name)?
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy() && !parser.has_body_end_block(&BLOCK_ANCHOR) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let sim_opener =
        if parser.settings().layout.legacy() && name.eq_ignore_ascii_case("a") {
            wikidot_simulate_anchor_opener(parser, opener_start)
        } else {
            None
        };
    if parser.settings().layout.legacy()
        && name.eq_ignore_ascii_case("a")
        && matches!(sim_opener, Some(WikidotAnchorOpenerSim::LiteralWithUrls))
    {
        return Err(parser.make_err(ParseErrorKind::AnchorBlockWithInsufficientClosers));
    }
    if (name.eq_ignore_ascii_case("a") || name.eq_ignore_ascii_case("anchor"))
        && !flag_score
    {
        let remaining = crate::parsing::parser::wikidot_remaining_anchor_closer_markers(
            parser,
            opener_start,
            parser.settings().layout.legacy(),
        );
        let depth_before = crate::parsing::parser::wikidot_anchor_block_open_depth_before(
            parser,
            opener_start,
        );
        if remaining <= depth_before
            && !matches!(sim_opener, Some(WikidotAnchorOpenerSim::Claimed { .. }))
            && !(parser.settings().layout.legacy()
                && wikidot_unshielded_anchor_has_closer(parser, opener_start))
        {
            return Err(
                parser.make_err(ParseErrorKind::AnchorBlockWithInsufficientClosers)
            );
        }
    }
    // A greedy iframe URL tail can absorb the anchor's only closer; live then
    // leaves the opener literal instead of dropping the open tag.
    if parser.settings().layout.legacy()
        && parser.wikidot_greedy_tail_eats_closers(opener_start, &["a", "anchor"])
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && (name.eq_ignore_ascii_case("a") || name.eq_ignore_ascii_case("anchor"))
        && anchor_closers_eaten_by_code_token(parser, opener_start)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let mut attributes = if parser.settings().layout.legacy() {
        arguments.to_wikidot_anchor_attribute_map(parser.settings())
    } else {
        arguments.to_attribute_map(parser.settings())
    };
    if injected_footer {
        attributes.insert_raw(
            cow!(crate::tree::WIKIDOT_FOOTNOTE_ATTRIBUTE_INJECTION_MARKER),
            cow!(""),
        );
    }

    let target = if flag_star {
        Some(AnchorTarget::NewTab)
    } else {
        None
    };

    let legacy = parser.settings().layout.legacy();
    let source = parser.full_text().inner();
    let body_source_start = parser.current().span_start();
    let anchor_body_start = source
        .get(..body_source_start)
        .and_then(|source| source.rfind("]]"))
        .map(|close| close + 2);

    if legacy && name.eq_ignore_ascii_case("a") {
        if !matches!(sim_opener, Some(WikidotAnchorOpenerSim::Claimed { .. }))
            && wikidot_nested_anchor_stays_literal(source, opener_start)
            && let Some(head_source) = source.get(opener_start..body_source_start)
        {
            let mut literal_attributes = AttributeMap::new();
            literal_attributes.insert(
                WIKIDOT_LITERAL_NESTED_ANCHOR_ATTRIBUTE,
                Cow::Borrowed(head_source),
            );
            parser.enter_wikidot_anchor_body();
            return ok!(Element::Partial(PartialElement::InlineAnchorOpen(
                literal_attributes,
                None,
            )));
        }
        let is_inner_split = matches!(
            sim_opener,
            Some(WikidotAnchorOpenerSim::Claimed {
                is_inner_split: true,
                ..
            })
        );
        if flag_score
            && !is_inner_split
            && let Some(kind) = wikidot_classify_scored_anchor_block_body(
                source,
                opener_start,
                body_source_start,
            )
        {
            return parse_wikidot_scored_anchor_block_body(
                parser,
                opener_start,
                attributes,
                target,
                kind,
            );
        }
        if flag_score
            && !is_inner_split
            && let Some((inner_open_start, inner_close_start, outer_close_start)) =
                wikidot_classify_scored_anchor_inline_bq_nested_anchor(
                    source,
                    opener_start,
                    body_source_start,
                )
        {
            return parse_wikidot_scored_anchor_inline_bq_nested_anchor(
                parser,
                attributes,
                target,
                inner_open_start,
                inner_close_start,
                outer_close_start,
            );
        }
        if flag_score
            && !is_inner_split
            && let Some(spec) = wikidot_classify_scored_anchor_sibling_native_list_split(
                source,
                body_source_start,
            )
        {
            return parse_wikidot_scored_anchor_sibling_native_list_split(
                parser, attributes, target, spec,
            );
        }
        if flag_score
            && !is_inner_split
            && let Some(spec) =
                wikidot_classify_scored_anchor_nested_unscored_native_list_split(
                    source,
                    body_source_start,
                )
        {
            return parse_wikidot_scored_anchor_nested_unscored_native_list_split(
                parser, attributes, target, spec,
            );
        }
        if flag_score
            && !is_inner_split
            && let Some(spec) =
                wikidot_classify_scored_anchor_nested_deflist_sibling_split(
                    source,
                    body_source_start,
                )
        {
            return parse_wikidot_scored_anchor_nested_deflist_sibling_split(
                parser, attributes, target, spec,
            );
        }
        if flag_score
            && !is_inner_split
            && (parser.wikidot_line_follows_block()
                || source[..opener_start]
                    .strip_suffix('\n')
                    .and_then(|before| before.rsplit('\n').next())
                    .is_some_and(is_wikidot_heading_line))
            && source[..opener_start].ends_with('\n')
            && !parser.in_wikidot_collapsible()
            && !parser.in_footnote()
            && !wikidot_anchor_close_followed_by_horiz_ws_break(
                source,
                parser.current().span_start(),
            )
            && let Some((close_start, close_end)) =
                wikidot_post_block_scored_anchor_blank_tail(source, body_source_start)
        {
            return parse_wikidot_post_block_scored_anchor_blank_tail(
                parser,
                attributes,
                target,
                close_start,
                close_end,
            );
        }
        if !flag_score
            && let Some((openers, closers)) =
                wikidot_classify_unscored_anchor_native_list_scored_split(
                    source,
                    opener_start,
                    body_source_start,
                )
        {
            return parse_wikidot_unscored_anchor_native_list_scored_split(
                parser, attributes, target, &openers, &closers,
            );
        }
        if !flag_score
            && let Some((openers, closers)) =
                wikidot_classify_unscored_anchor_nested_scored_split(
                    source,
                    body_source_start,
                )
        {
            return parse_wikidot_unscored_anchor_nested_scored_split(
                parser, attributes, target, &openers, &closers,
            );
        }
        if !flag_score
            && let Some((inner_open_start, inner_close_start, outer_close_start)) =
                wikidot_classify_unscored_anchor_distant_scored_split(
                    source,
                    body_source_start,
                )
        {
            return parse_wikidot_unscored_anchor_distant_scored_split(
                parser,
                attributes,
                target,
                inner_open_start,
                inner_close_start,
                outer_close_start,
            );
        }
        let mut attributes = attributes;
        let after_explicit_list =
            flag_score && wikidot_immediately_after_explicit_list(parser, opener_start);
        let line_start_for_bq = source[..opener_start].rfind('\n').map_or(0, |i| i + 1);
        let bq_prefix = &source[line_start_for_bq..opener_start];
        let bq_gt = bq_prefix.bytes().take_while(|&b| b == b'>').count();
        let in_bq_line = bq_gt > 0 && bq_prefix.as_bytes().get(bq_gt) == Some(&b' ');
        let suppress_sibling_score = flag_score
            && !in_bq_line
            && matches!(
                sim_opener,
                Some(WikidotAnchorOpenerSim::Claimed { pass, close_end, .. })
                    if pass > 0
                        && !wikidot_after_sibling_scored_registers_score(
                            source,
                            opener_start,
                            close_end,
                        )
            );
        let suppress_outer_sibling_score = flag_score
            && !in_bq_line
            && matches!(
                sim_opener,
                Some(WikidotAnchorOpenerSim::Claimed {
                    pass: 0,
                    outer_unscored_inner_with_sibling: true,
                    ..
                })
            );
        let suppress_distant_blank_inner_score = flag_score
            && matches!(
                sim_opener,
                Some(WikidotAnchorOpenerSim::Claimed {
                    inner_scored_before_distant_blank_close: true,
                    ..
                })
            );
        let unsplit_scored_inner = flag_score
            && matches!(
                sim_opener,
                Some(WikidotAnchorOpenerSim::Claimed {
                    inner_has_unsplit_literal: true,
                    ..
                })
            );
        if suppress_sibling_score
            && let Some(WikidotAnchorOpenerSim::Claimed { close_end, .. }) = sim_opener
        {
            let line_start = source[..opener_start].rfind('\n').map_or(0, |i| i + 1);
            let line_prefix =
                source[line_start..opener_start].trim_start_matches([' ', '\t']);
            let in_list_line = line_prefix.starts_with("* ")
                || line_prefix.starts_with("# ")
                || (line_prefix.starts_with(':') && line_prefix[1..].contains(": "));
            let in_deferred_outer_list_line = in_list_line && {
                let lower = line_prefix.to_ascii_lowercase();
                let opens = lower.matches("[[a ").count()
                    + lower.matches("[[a_").count()
                    + lower.matches("[[a]]").count();
                let closes = lower.matches("[[/a]]").count();
                opens == closes
            };
            let after = source.get(close_end..).unwrap_or("");
            let collapses_single_nl = !in_list_line
                && after.starts_with('\n')
                && !after.starts_with("\n\n")
                && after.len() > 1;
            let collapses_deferred_list_nl = in_deferred_outer_list_line
                && after.starts_with('\n')
                && !after.starts_with("\n\n\n")
                && {
                    let rest = after.strip_prefix("\n\n").unwrap_or(&after[1..]);
                    let next_line = rest.split('\n').next().unwrap_or("");
                    let next_trimmed = next_line.trim_start_matches([' ', '\t']);
                    next_trimmed.starts_with("* ")
                        || next_trimmed.starts_with("# ")
                        || (next_trimmed.starts_with(':')
                            && next_trimmed[1..].contains(": "))
                };
            if collapses_single_nl || collapses_deferred_list_nl {
                let close_start = close_end - 6;
                let mut body_elements = Vec::new();
                let mut errors = Vec::new();
                while parser.current().token != Token::InputEnd
                    && parser.current().span_start() < close_start
                {
                    let (elems, errs, _) =
                        crate::parsing::consume::consume(parser)?.into();
                    errors.extend(errs);
                    body_elements.extend(elems);
                }
                let _ = parser.get_end_block()?;
                let mut trailing_marker = None;
                assert!(
                    matches!(
                        parser.current().token,
                        Token::LineBreak | Token::ParagraphBreak
                    ),
                    "anchor collapsed newline must be followed by a line or paragraph break"
                );
                parser.step()?;
                parser.clear_start_of_line();
                if collapses_deferred_list_nl
                    && matches!(
                        parser.current().token,
                        Token::BulletItem | Token::NumberedItem
                    )
                {
                    trailing_marker = Some(parser.current_slice());
                    parser.step()?;
                    parser.clear_start_of_line();
                }
                let anchor_elem = Element::Anchor {
                    elements: Box::new(body_elements),
                    attributes,
                    target,
                };
                if let Some(marker) = trailing_marker {
                    return ok!(
                        true;
                        Elements::Multiple(vec![anchor_elem, Element::Text(Cow::Borrowed(marker))]),
                        errors
                    );
                }
                return ok!(true; anchor_elem, errors);
            }
        }
        let nested_scored_eof = flag_score
            && !suppress_sibling_score
            && !suppress_distant_blank_inner_score
            && wikidot_nested_scored_inner_anchor_ends_at_eof(
                parser,
                opener_start,
                body_source_start,
            );
        if flag_score {
            if !suppress_sibling_score
                && !suppress_outer_sibling_score
                && !suppress_distant_blank_inner_score
                && !wikidot_scored_anchor_leads_explicit_list_with_scored_tail(
                    source,
                    body_source_start,
                )
                && !wikidot_scored_anchor_in_demoted_div_before_explicit_list(
                    source,
                    opener_start,
                    body_source_start,
                )
            {
                attributes.insert(WIKIDOT_SCORE_ANCHOR_ATTRIBUTE, cow!(""));
            }
            if wikidot_preceded_by_underscore_break(source, opener_start, 2) {
                attributes.insert(WIKIDOT_SCORE_KEEP_PRECEDING_BREAK_ATTRIBUTE, cow!(""));
            }
            if suppress_distant_blank_inner_score {
                attributes.insert_raw(cow!("data-ftml-distant-scored-close"), cow!(""));
            }
            if unsplit_scored_inner {
                attributes.insert_raw(cow!("data-ftml-unsplit-scored-anchor"), cow!(""));
            }
            if let Some(close_start) =
                wikidot_matching_anchor_close_start(source, body_source_start)
            {
                if wikidot_preceded_by_underscore_break(source, close_start, usize::MAX) {
                    attributes
                        .insert(WIKIDOT_SCORE_KEEP_CLOSING_BREAK_ATTRIBUTE, cow!(""));
                }
                let Some(after_close) = source.get(close_start + 6..) else {
                    unreachable!("close_start points at 6-byte ASCII anchor closer");
                };
                let bytes = after_close.as_bytes();
                if bytes.len() >= 3
                    && matches!(bytes[0], b' ' | b'\t')
                    && bytes[1] == b'_'
                    && matches!(bytes[2], b'\r' | b'\n')
                {
                    attributes
                        .insert(WIKIDOT_SCORE_KEEP_TRAILING_BREAK_ATTRIBUTE, cow!(""));
                }
            }
            if after_explicit_list {
                attributes.insert(WIKIDOT_SCORE_ANCHOR_AFTER_LIST_ATTRIBUTE, cow!(""));
            }
            match wikidot_newlines_after_anchor_close(source, opener_start) {
                Some(1) => {
                    attributes.insert(
                        WIKIDOT_SCORE_ANCHOR_AFTER_ANCHOR_BREAK_ATTRIBUTE,
                        cow!(""),
                    );
                }
                Some(n) if n >= 2 => {
                    attributes.insert(
                        WIKIDOT_SCORE_ANCHOR_AFTER_ANCHOR_BLANK_ATTRIBUTE,
                        cow!(""),
                    );
                }
                _ => {}
            }
            let starts_next_physical_line = matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak
            );
            if starts_next_physical_line || arguments.has_empty_key() {
                attributes.insert(WIKIDOT_SCORE_ANCHOR_UNWRAPPED_ATTRIBUTE, cow!(""));
            }
        }
        let source = parser.full_text().inner();
        let head_start = opener_start + 2;
        let fused_surplus = parser.fused_name_residual().is_some_and(|position| {
            position == head_start + name.len() + 3
                && source.get(head_start..head_start + name.len()) == Some(name)
                && source.as_bytes().get(head_start + name.len()) == Some(&b']')
        });
        if fused_surplus {
            parser.clear_fused_name_residual();
        }
        if nested_scored_eof
            || (flag_score
                && parser.wikidot_line_follows_block()
                && source[..opener_start].ends_with('\n')
                && !wikidot_anchor_close_followed_by_horiz_ws_break(
                    source,
                    parser.current().span_start(),
                ))
            || (flag_score
                && !parser.in_wikidot_collapsible()
                && !parser.in_footnote()
                && !wikidot_prefix_has_unclosed_tab_or_collapsible(
                    &source[..opener_start],
                )
                && wikidot_scored_anchor_followed_by_bare_block(
                    source,
                    body_source_start,
                ))
        {
            parser.mark_wikidot_bare_div_literal();
        }
        parser.enter_wikidot_anchor_body();
        let anchor =
            Element::Partial(PartialElement::InlineAnchorOpen(attributes, target));
        if fused_surplus {
            return ok!(Elements::Multiple(vec![anchor, text!("]")]));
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
                return ok!(anchor);
            }
            if parser.current().token == Token::LineBreak
                && (wikidot_next_line_starts_native_list(parser)
                    || wikidot_next_line_starts_pipe_table_or_deflist(parser)
                    || (parser.in_wikidot_single_line_content()
                        && wikidot_preceded_by_native_list_or_deflist_line(
                            &source[..opener_start],
                        )
                        && wikidot_next_line_is_scored_anchor_inline_cont(parser)))
            {
                parser.step()?;
                parser.clear_start_of_line();
                return ok!(anchor);
            }
        }
        let skip_leading_ws = if flag_score {
            true
        } else {
            follows_separator_or_line_start(&parser.full_text().inner()[..opener_start])
        };
        if flag_score && in_head {
            wikidot_skip_scored_anchor_blank_leading_ws(parser, opener_start);
        }
        if in_head
            && parser.current().token == Token::Whitespace
            && skip_leading_ws
            && !parser.look_ahead(0).is_some_and(|token| {
                matches!(token.token, Token::LineBreak | Token::ParagraphBreak)
            })
            && wikidot_anchor_body_single_line(
                parser.full_text().inner(),
                parser.current().span_end(),
            )
        {
            parser.step()?;
        }
        let leading_break_separator = in_head
            && !flag_score
            && parser.current().token == Token::Whitespace
            && parser
                .look_ahead(0)
                .is_some_and(|token| token.token == Token::LineBreak);
        if !in_head || leading_break_separator {
            let source = parser.full_text().inner();
            let leading_separator = source[..parser.current().span_start()]
                .rfind("]]")
                .map(|close| close + 2)
                .is_some_and(|body_start| {
                    source[body_start..].starts_with(is_ascii_separator)
                        && !follows_separator_or_line_start(&source[..opener_start])
                });
            if leading_separator {
                return ok!(Elements::Multiple(vec![text!(" "), anchor]));
            }
        }
        if let Some(outer_attrs) =
            wikidot_deferred_outer_anchor_duplicate_prefix(source, opener_start)
        {
            let close_outer =
                Element::Partial(PartialElement::InlineAnchorClose(Box::new(cow!(""))));
            let reopen_outer =
                Element::Partial(PartialElement::InlineAnchorOpen(outer_attrs, None));
            return ok!(Elements::Multiple(vec![close_outer, reopen_outer, anchor]));
        }
        return ok!(anchor);
    }

    let (mut elements, errors, paragraph_safe) =
        parser.get_body_elements(&BLOCK_ANCHOR, false)?.into();
    let fused_close = parser.wikidot_body_closed_with_fused_close(&BLOCK_ANCHOR);
    let body_source = anchor_body_start.and_then(|start| {
        let close_end = parser.current().span_start();
        let close_start = source.get(..close_end)?.rfind("[[/")?;
        source.get(start..close_start)
    });
    let body_has_content =
        body_source.is_some_and(|body| !body.trim_matches(is_ascii_separator).is_empty());
    let leading_separator = legacy
        && body_source.is_some_and(|body| body.starts_with(is_ascii_separator))
        && !follows_separator_or_line_start(&source[..opener_start]);
    let trailing_separator = legacy
        && body_has_content
        && body_source.is_some_and(|body| body.ends_with(is_ascii_separator))
        && !matches!(
            parser.current().token,
            Token::Whitespace
                | Token::LineBreak
                | Token::ParagraphBreak
                | Token::InputEnd
        );
    if legacy && body_source.is_some_and(|body| body.starts_with(is_ascii_separator)) {
        trim_leading_separator(&mut elements);
    }
    if legacy && body_source.is_some_and(|body| body.ends_with(is_ascii_separator)) {
        trim_trailing_separator(&mut elements);
    }
    if flag_score {
        strip_newlines(&mut elements);
        if parser.settings().layout.legacy()
            && matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak
            )
        {
            parser.step()?;
        }
    }

    let element = Element::Anchor {
        elements: Box::new(elements),
        attributes,
        target,
    };
    let output = match (leading_separator, trailing_separator) {
        (false, false) => Elements::Single(element),
        (true, false) => Elements::Multiple(vec![text!(" "), element]),
        (false, true) => Elements::Multiple(vec![element, text!(" ")]),
        (true, true) => Elements::Multiple(vec![text!(" "), element, text!(" ")]),
    };

    let output = if fused_close {
        match output {
            Elements::Single(element) => Elements::Multiple(vec![element, text!("]")]),
            Elements::Multiple(mut elements) => {
                elements.push(text!("]"));
                Elements::Multiple(elements)
            }
            Elements::None => {
                unreachable!("anchor separator match never produces Elements::None")
            }
        }
    } else {
        output
    };

    success_elements_with_paragraph_safety(
        paragraph_safe || (flag_score && parser.settings().layout.legacy()),
        output,
        errors,
    )
}

fn trim_leading_separator(elements: &mut Vec<Element<'_>>) {
    while let Some(Element::Text(text)) = elements.first_mut() {
        let trimmed = text.trim_start_matches(is_ascii_separator).len();
        if trimmed == text.len() {
            return;
        }
        if trimmed == 0 {
            elements.remove(0);
        } else {
            let start = text.len() - trimmed;
            text.to_mut().drain(..start);
            return;
        }
    }
}

fn trim_trailing_separator(elements: &mut Vec<Element<'_>>) {
    while let Some(Element::Text(text)) = elements.last_mut() {
        let trimmed = text.trim_end_matches(is_ascii_separator).len();
        if trimmed == text.len() {
            return;
        }
        if trimmed == 0 {
            elements.pop();
        } else {
            text.to_mut().truncate(trimmed);
            return;
        }
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_anchor_mod_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::Element;
    use std::borrow::Cow;

    #[test]
    fn trim_separator_helpers_cover_empty_partial_and_removed_elements() {
        let mut elements = vec![Element::Text(Cow::Borrowed("  x"))];
        trim_leading_separator(&mut elements);
        assert!(matches!(
            elements.as_slice(),
            [Element::Text(text)] if text == "x"
        ));

        let mut elements = vec![Element::Text(Cow::Borrowed("  ")), Element::LineBreak];
        trim_leading_separator(&mut elements);
        assert_eq!(elements.len(), 1);
        assert!(matches!(elements[0], Element::LineBreak));

        let mut elements = vec![Element::Text(Cow::Borrowed("x"))];
        trim_leading_separator(&mut elements);
        assert!(matches!(
            elements.as_slice(),
            [Element::Text(text)] if text == "x"
        ));

        let mut elements = vec![Element::Text(Cow::Borrowed("x  "))];
        trim_trailing_separator(&mut elements);
        assert!(matches!(
            elements.as_slice(),
            [Element::Text(text)] if text == "x"
        ));

        let mut elements = vec![Element::LineBreak, Element::Text(Cow::Borrowed("  "))];
        trim_trailing_separator(&mut elements);
        assert_eq!(elements.len(), 1);
        assert!(matches!(elements[0], Element::LineBreak));

        let mut elements = vec![Element::Text(Cow::Borrowed("x"))];
        trim_trailing_separator(&mut elements);
        assert!(matches!(
            elements.as_slice(),
            [Element::Text(text)] if text == "x"
        ));
    }

    #[test]
    fn anchor_block_parse_covers_legacy_and_modern_separator_and_fused_shapes() {
        let info = PageInfo::dummy();
        let legacy = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let modern = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        for source in [
            "[[anchor]] text [[/anchor]]",
            "x[[anchor]] text [[/anchor]]y",
            "x[[anchor]] text[[/anchor]]y",
            "x[[anchor]]text [[/anchor]]y",
            "[[anchor]]body[[/anchor]]]",
            "x[[anchor]] text [[/anchor]]]y",
            "[[anchor_]]body[[/anchor]]\nnext",
            "* [[a_ href=\"#x\"]]one[[/a]] [[a_ href=\"#y\"]]two[[/a]]\n* next",
        ] {
            let tokenization = crate::tokenize(source);
            let (_tree, _errors) = crate::parse(&tokenization, &info, &legacy).into();
        }
        for source in [
            "[[a href=\"#x\"]]body[[/a]]",
            "x[[a href=\"#x\"]] body [[/a]]y",
            "[[a href=\"#x\"]]body[[/a]]]",
            "x[[a href=\"#x\"]] body [[/a]]]y",
            "[[anchor href=\"#x\"]]body[[/anchor]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (_tree, _errors) = crate::parse(&tokenization, &info, &modern).into();
        }
    }

    #[test]
    fn anchor_bottom_path_covers_separators_fused_and_scored_legacy() {
        let info = PageInfo::dummy();
        let legacy = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for (source, opener_start, flag_score) in [
            ("x[[anchor]] text [[/anchor]]y", 1, false),
            ("x[[anchor]] text[[/anchor]]y", 1, false),
            ("x[[anchor]]text [[/anchor]]y", 1, false),
            ("x[[anchor]]text[[/anchor]]y", 1, false),
            ("x[[anchor]] text [[/anchor]]]y", 1, false),
            ("[[anchor_]]body[[/anchor]]\nnext", 0, true),
            ("x[[anchor_]] text [[/anchor]]y", 1, true),
            ("[[anchor]]text [[/anchor]]\n", 0, false),
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &info, &legacy);
            while parser.current().span_start() <= opener_start
                || parser.current().token == Token::LeftBlock
                || parser.current().token == Token::Identifier
            {
                parser.step().expect("advance to right block");
            }
            let _ = parse_fn(
                &mut parser,
                "anchor",
                opener_start,
                false,
                flag_score,
                false,
            );
        }
    }

    #[test]
    fn anchor_legacy_head_path_covers_body_separators_fused_and_scored() {
        let info = PageInfo::dummy();
        let legacy = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for (source, opener_start, flag_score) in [
            ("x\u{5b}\u{5b}anchor]] text \u{5b}\u{5b}/a]]y", 1, false),
            ("\u{5b}\u{5b}anchor]] text \u{5b}\u{5b}/a]]y", 0, false),
            ("x\u{5b}\u{5b}anchor]] text\u{5b}\u{5b}/a]]y", 1, false),
            ("x\u{5b}\u{5b}anchor]]text \u{5b}\u{5b}/a]]y", 1, false),
            ("x\u{5b}\u{5b}anchor]] text \u{5b}\u{5b}/a]]]y", 1, false),
            ("\u{5b}\u{5b}anchor]]body\u{5b}\u{5b}/a]]]", 0, false),
            ("\u{5b}\u{5b}anchor_]]\ntext\n\u{5b}\u{5b}/a]]", 0, true),
            ("x\u{5b}\u{5b}anchor_]] text \u{5b}\u{5b}/a]]y", 1, true),
            ("x\u{5b}\u{5b}anchor_]]text \u{5b}\u{5b}/a]]\nnext", 1, true),
            ("\u{5b}\u{5b}anchor]]text \u{5b}\u{5b}/a]]\nnext", 0, false),
            ("x\u{5b}\u{5b}anchor]]text \u{5b}\u{5b}/a]]\nnext", 1, false),
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &info, &legacy);
            while parser.current().span_start() <= opener_start
                || parser.current().token == Token::LeftBlock
                || parser.current().token == Token::Identifier
            {
                parser.step().expect("advance to right block");
            }
            parser.set_block(&BLOCK_ANCHOR);
            let result =
                parse_fn(&mut parser, "anchor", opener_start, false, flag_score, true);
            assert!(result.is_ok(), "{result:?} for {source:?}");
        }
    }

    #[test]
    fn anchor_suppressed_sibling_score_covers_plain_and_list_followers() {
        let info = PageInfo::dummy();
        let legacy = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\u{5b}\u{5b}a]]x\u{5b}\u{5b}/a]]\u{5b}\u{5b}a_ href=\"#x\"]]y\u{5b}\u{5b}/a]]\nnext",
            "* \u{5b}\u{5b}a]]x\u{5b}\u{5b}/a]] \u{5b}\u{5b}a_ href=\"#x\"]]y\u{5b}\u{5b}/a]]\n* next",
            "* \u{5b}\u{5b}a]]x\u{5b}\u{5b}/a]] \u{5b}\u{5b}a_ href=\"#x\"]]y\u{5b}\u{5b}/a]]\n# next",
            "* \u{5b}\u{5b}a]]x\u{5b}\u{5b}/a]] \u{5b}\u{5b}a_ href=\"#x\"]]y\u{5b}\u{5b}/a]]\n\n* next",
            "* \u{5b}\u{5b}a]]x\u{5b}\u{5b}/a]] \u{5b}\u{5b}a_ href=\"#x\"]]y\u{5b}\u{5b}/a]]\nplain",
            "* \u{5b}\u{5b}a]]x\u{5b}\u{5b}/a]] \u{5b}\u{5b}a_ href=\"#x\"]]y\u{5b}\u{5b}/a]]\n\n\n* next",
        ] {
            let tokenization = crate::tokenize(source);
            let (_tree, _errors) = crate::parse(&tokenization, &info, &legacy).into();
        }
    }
}
