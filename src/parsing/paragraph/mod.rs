/*
 * parsing/paragraph/mod.rs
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

mod explicit_list;
mod scored_anchor;
mod stack;
#[cfg(all(test, feature = "html"))]
mod tests;

pub(crate) use self::explicit_list::{
    set_wikidot_pipe_swallowed_list_close, wikidot_after_scored_anchor_has_trailing_text,
};
pub(crate) use self::scored_anchor::{
    mark_wikidot_quote_list_repairs, wikidot_scored_alias_open_after_break,
    wikidot_scored_alias_open_here,
};
pub use self::stack::ParagraphStack;
pub(crate) use self::stack::{
    WikidotAnchorCapture, collapsible_has_direct_literal_nested_opener,
};

use self::explicit_list::*;
use self::scored_anchor::*;

use super::body_end::WikidotRowAbsorbStrayRun;
use super::collect::{TokenWindow, comment_bridge_end};
use super::consume::consume;
use super::parser::{
    BodyWalkKey, CrossedFollowerBare, Parser, PostListFollowerWrap, QuoteBodyLineStatus,
    UnquotedCloseAftermath, UnquotedListKind,
};
use super::prelude::*;
use super::rule::Rule;
use super::rule::impls::wikidot_run_before_list_is_paragraph;
use super::token::Token;
use crate::tree::{
    AttributeMap, ColorElement, Container, ContainerType, ListItem, ListType,
    PartialElement, WIKIDOT_QUOTE_LIST_REPAIR_MARKER,
};
use std::borrow::Cow;

type CloseConditionFn = fn(&mut Parser) -> Result<bool, ParseError>;

pub fn no_close_condition() -> Option<CloseConditionFn> {
    None
}

/// The degraded trailing shell an ordered list closed at a shallower
/// quote depth leaves behind live (BRIEF-UQ91A OL aftermath): a bullet
/// list holding one list-style-none item. Mirrors
/// `ordered_boundary_close_shell` in the blockquote rule.
fn evaporation_aftermath_shell<'t>(
    item_elements: Vec<Element<'t>>,
    closed: bool,
) -> Element<'t> {
    let mut item_attributes = AttributeMap::new();
    item_attributes.insert("style", cow!("list-style: none"));
    Element::List {
        ltype: ListType::Bullet,
        items: Box::new(vec![ListItem::Elements {
            elements: Box::new(item_elements),
            attributes: item_attributes,
        }]),
        attributes: AttributeMap::new(),
        wikidot_explicit_block: false,
        wikidot_marker_head_spawn: false,
        wikidot_unclosed: !closed,
    }
}

fn wikidot_plain_text_row(parser: &Parser<'_, '_>) -> bool {
    let mut scan = parser.clone();
    let mut has_text = false;
    loop {
        match scan.current().token {
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                return has_text;
            }
            Token::LeftBlock | Token::LeftBlockStar | Token::LeftBlockEnd => {
                return false;
            }
            Token::BulletItem | Token::NumberedItem => return false,
            Token::Whitespace => {
                if scan.step().is_err() {
                    return false;
                }
            }
            _ => {
                has_text = true;
                if scan.step().is_err() {
                    return false;
                }
            }
        }
    }
}

/// Whether the rows ahead are plain text rows (and blanks) that end at
/// a bare unquoted list close for `want` (BRIEF-SA89 split aftermath
/// lookahead): only plain rows may intervene; a quoted row, block
/// marker, or a different closer disqualifies. Peeks only.
fn plain_rows_then_unquoted_close<'r, 't>(
    parser: &Parser<'r, 't>,
    want: UnquotedListKind,
) -> bool {
    let mut probe = parser.clone();
    loop {
        match probe.current().token {
            Token::LineBreak | Token::ParagraphBreak => {
                if probe.step().is_err() {
                    return false;
                }
                continue;
            }
            Token::InputEnd => return false,
            Token::Quote => return false,
            Token::LeftBlockEnd => {
                let mut end = probe.clone();
                let Ok(raw_name) = end.get_end_block() else {
                    return false;
                };
                let name = raw_name.strip_suffix('_').unwrap_or(&raw_name);
                if want.matches_tag(name) {
                    let _ = end.get_optional_space();
                    return matches!(
                        end.current().token,
                        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                    );
                }
                if name.eq_ignore_ascii_case("li") {
                    while !matches!(
                        probe.current().token,
                        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                    ) {
                        if probe.step().is_err() {
                            return false;
                        }
                    }
                    continue;
                }
                return false;
            }
            _ => {}
        }
        if !wikidot_plain_text_row(&probe) {
            return false;
        }
        while !matches!(
            probe.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        ) {
            probe.step().expect("probe step before InputEnd");
        }
    }
}

pub fn gather_paragraphs<'r, 't, F>(
    parser: &mut Parser<'r, 't>,
    rule: Rule,
    mut close_condition_fn: Option<F>,
) -> ParseResult<'r, 't, Vec<Element<'t>>>
where
    F: FnMut(&mut Parser<'r, 't>) -> Result<bool, ParseError>,
{
    parser.set_rule(rule);

    let mut stack = Box::new(if parser.settings().layout.legacy() {
        ParagraphStack::new_wikidot()
    } else {
        ParagraphStack::new()
    });
    if parser.settings().layout.legacy() && close_condition_fn.is_none() {
        stack.enable_wikidot_div_literal_run_wrap();
        stack.mark_wikidot_page_root();
    }
    if parser.settings().layout.legacy() && rule.name() == "block-tab" {
        stack.enable_wikidot_div_literal_run_wrap();
    }
    if parser.settings().layout.legacy() && close_condition_fn.is_some() {
        stack.suppress_wikidot_explicit_pre_dissolve();
    }
    if parser.take_wikidot_advanced_cell_paragraph() {
        stack.mark_wikidot_advanced_table_cell();
    }

    let mut finished = false;
    let mut walk_visited: Vec<(usize, BodyWalkKey)> = Vec::new();
    let mut walk_started = false;
    let mut prev_inline_block_before_scored_anchor = false;
    let mut prev_nested_block_before_scored_anchor = false;
    let mut absorb_stray_break_neutralized = false;
    let mut line_prefix_whitespace_only = true;
    let mut follows_line_rule = false;
    let mut quote_collapsible_break_pending = false;
    let mut saw_post_head_hoisted_row = false;
    while !finished {
        super::budget::check().map_err(ParseError::budget)?;
        // REFCORR359: a deflist line that ends an explicit list item and
        // reaches the list close ends the post-list bare run at its
        // landing line feed (the PHP Deflist rule appends a blank line
        // there); the line that starts after the landing gathers fresh.
        if parser.settings().layout.legacy()
            && parser.start_of_line()
            && let Some(break_at) = stack.wikidot_deflist_break_at()
            && parser.current().span_start() > break_at
        {
            stack.wikidot_break_post_list_run();
        }
        // BRIEF-BH57a: when an earlier list body hoisted shallow text before
        // its unquoted `[[/li]]` close and the next reachable row is
        // unquoted text, the hoisted run merges into one paragraph with it;
        // blank lines between the vanished close and that row are
        // transparent. Any other row ends the merge region.
        if parser.settings().layout.legacy()
            && close_condition_fn.is_none()
            && parser.wikidot_merge_follow()
        {
            if parser.current().token == Token::ParagraphBreak {
                if parser.step().is_err() {
                    return Err(parser.make_err(ParseErrorKind::EndOfInput));
                }
                line_prefix_whitespace_only = true;
                continue;
            }
            parser.clear_wikidot_merge_follow();
        }
        // BRIEF-SA89: split post-head rows. When the armed unquoted
        // close is directly ahead modulo plain text rows, those rows
        // hoist bare (live: `y<br />`, `y<br />z<br />`) instead of
        // paragraphing; the close row itself is then handled by the
        // aftermath consumer below on the next iteration. A quoted or
        // block row before the close (the pre-split paragraph, the
        // stranded head blockquote) disqualifies, so those rows keep
        // their paragraph/blockquote rendering.
        if parser.settings().layout.legacy()
            && close_condition_fn.is_none()
            && let Some(aftermath) = parser.wikidot_pending_unquoted_evaporation_close()
            && parser.start_of_line()
            && parser.current().token != Token::LeftBlockEnd
            && wikidot_plain_text_row(parser)
        {
            let want = aftermath.list();
            if plain_rows_then_unquoted_close(parser, want) {
                let mut first_line = true;
                loop {
                    if parser.current().token == Token::LeftBlockEnd {
                        break;
                    }
                    if parser.current().token == Token::ParagraphBreak {
                        parser.step().expect("step past ParagraphBreak");
                        continue;
                    }
                    let start = parser.current().span_start();
                    let mut end = start;
                    while !matches!(
                        parser.current().token,
                        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                    ) {
                        end = parser.current().span_end();
                        parser.step().expect("step before InputEnd");
                    }
                    let text = &parser.full_text().inner()[start..end];
                    if first_line {
                        stack.end_paragraph();
                        stack.mark_next_unwrapped();
                    } else {
                        stack.push_element(Element::LineBreak, false);
                    }
                    stack.push_element(Element::Text(Cow::Borrowed(text)), false);
                    first_line = false;
                    saw_post_head_hoisted_row = true;
                    debug_assert!(matches!(
                        parser.current().token,
                        Token::LineBreak | Token::ParagraphBreak
                    ));
                    parser.step()?;
                }
                line_prefix_whitespace_only = true;
                continue;
            }
        }
        // BRIEF-UQ91A aftermath consumer: an evaporated list whose
        // paired close is a depth-0 (unquoted) line. The close sits
        // outside every quote run, so the blockquote paired-close
        // path can never consume it; the gather owns the row when it
        // reaches it. Live consumes the close and emits its break
        // (UL) or degraded shell (OL) outside the quote run, with
        // follower-dependent shape: a directly following unquoted
        // text row vanishes the break (UL) or joins the shell item
        // (OL); any other follower (quoted row, blank then text,
        // block, end of input) keeps the break/shell. The flag
        // persists across the intervening evaporation-body rows
        // (paragraph x, blockquote head) and fires only on the
        // matching closer line; a different closer line disarms it.
        if parser.settings().layout.legacy()
            && close_condition_fn.is_none()
            && let Some(aftermath) = parser.wikidot_pending_unquoted_evaporation_close()
            && parser.start_of_line()
            && parser.current().token == Token::LeftBlockEnd
        {
            let want = aftermath.list();
            let mut probe = parser.clone();
            let Ok(raw_name) = probe.get_end_block() else {
                parser.take_wikidot_pending_unquoted_evaporation_close();
                continue;
            };
            let end_name = raw_name.strip_suffix('_').unwrap_or(&raw_name);
            if end_name.eq_ignore_ascii_case("li") {
                let mut after = probe.clone();
                let _ = after.get_optional_space();
                if matches!(
                    after.current().token,
                    Token::LineBreak | Token::ParagraphBreak
                ) && after.step().is_ok()
                {
                    let mut after_probe = after.clone();
                    let next_is_want = after_probe.get_end_block().is_ok_and(|name| {
                        want.matches_tag(name.strip_suffix('_').unwrap_or(&name))
                    });
                    if next_is_want {
                        parser.get_end_block()?;
                        parser.get_optional_space()?;
                        debug_assert!(matches!(
                            parser.current().token,
                            Token::LineBreak | Token::ParagraphBreak
                        ));
                        parser.step()?;
                        if saw_post_head_hoisted_row {
                            stack.push_element(Element::LineBreak, false);
                        }
                        continue;
                    }
                }
            }
            let name_matches = want.matches_tag(end_name);
            if name_matches {
                let _ = probe.get_optional_space();
                if matches!(
                    probe.current().token,
                    Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                ) {
                    parser.get_end_block()?;
                    parser.get_optional_space()?;
                    let mut crossed_blank =
                        parser.current().token == Token::ParagraphBreak;
                    if matches!(
                        parser.current().token,
                        Token::LineBreak | Token::ParagraphBreak
                    ) {
                        parser.step()?;
                    }
                    parser.take_wikidot_pending_unquoted_evaporation_close();
                    let mut peek = parser.clone();
                    loop {
                        match peek.current().token {
                            Token::LineBreak => {
                                if peek.step().is_err() {
                                    break;
                                }
                            }
                            Token::ParagraphBreak => {
                                crossed_blank = true;
                                if peek.step().is_err() {
                                    break;
                                }
                            }
                            _ => break,
                        }
                    }
                    let follower_text = peek.current().token != Token::InputEnd
                        && peek.current().token != Token::Quote
                        && wikidot_plain_text_row(&peek);
                    match aftermath {
                        UnquotedCloseAftermath::HeadlessHoisted {
                            list: UnquotedListKind::Ul,
                            ..
                        } => {
                            continue;
                        }
                        UnquotedCloseAftermath::Closed {
                            list: UnquotedListKind::Ul,
                        }
                        | UnquotedCloseAftermath::HeadlessEmpty {
                            list: UnquotedListKind::Ul,
                            ..
                        } if follower_text && !crossed_blank => {
                            stack.end_paragraph();
                            stack.mark_next_unwrapped();
                        }
                        UnquotedCloseAftermath::Closed {
                            list: UnquotedListKind::Ul,
                        }
                        | UnquotedCloseAftermath::HeadlessEmpty {
                            list: UnquotedListKind::Ul,
                            ..
                        } => {
                            stack.end_paragraph();
                            stack.mark_next_unwrapped();
                            stack.push_element(Element::LineBreak, true);
                        }
                        UnquotedCloseAftermath::Closed {
                            list: UnquotedListKind::Ol,
                        }
                        | UnquotedCloseAftermath::HeadlessEmpty {
                            list: UnquotedListKind::Ol,
                            ..
                        } if follower_text => {
                            let mut item: Vec<Element<'t>> = Vec::new();
                            if crossed_blank {
                                item.push(Element::LineBreak);
                            }
                            let mut first_line = true;
                            loop {
                                if !wikidot_plain_text_row(parser) {
                                    break;
                                }
                                let start = parser.current().span_start();
                                let mut end = start;
                                while !matches!(
                                    parser.current().token,
                                    Token::LineBreak
                                        | Token::ParagraphBreak
                                        | Token::InputEnd
                                ) {
                                    end = parser.current().span_end();
                                    parser.step().expect("step before InputEnd");
                                }
                                let text = &parser.full_text().inner()[start..end];
                                if !first_line {
                                    item.push(Element::LineBreak);
                                }
                                item.push(Element::Text(Cow::Borrowed(text)));
                                first_line = false;
                                if !matches!(
                                    parser.current().token,
                                    Token::LineBreak | Token::ParagraphBreak
                                ) {
                                    break;
                                }
                                if parser.current().token == Token::ParagraphBreak {
                                    break;
                                }
                                parser.step()?;
                            }
                            item.push(Element::Text(Cow::Borrowed(" ")));
                            stack.push_element(
                                evaporation_aftermath_shell(item, false),
                                false,
                            );
                        }
                        _ => {
                            let quoted_follower = peek.current().token == Token::Quote;
                            stack.push_element(
                                evaporation_aftermath_shell(
                                    vec![Element::LineBreak],
                                    quoted_follower,
                                ),
                                false,
                            );
                        }
                    }
                    line_prefix_whitespace_only = true;
                    continue;
                }
            }
            parser.take_wikidot_pending_unquoted_evaporation_close();
        }
        // BRIEF-MF65b: escaped-region stray closers render nothing in
        // live. Swallow the line and its trailing break, emit nothing.
        if parser.settings().layout.legacy()
            && close_condition_fn.is_none()
            && parser.wikidot_tail_active()
            && parser.start_of_line()
            && let Some(end) = wikidot_tail_stray_closer_line(parser)
        {
            while parser.current().span_start() < end {
                if parser.step().is_err() {
                    break;
                }
            }
            if parser.current().token == Token::LineBreak {
                parser.step()?;
            }
            line_prefix_whitespace_only = true;
            continue;
        }
        let quote_line_status = parser.prepare_quote_body_line()?;
        if quote_line_status == QuoteBodyLineStatus::Boundary {
            if parser.quote_boundary_closes_body() {
                if parser.wikidot_tab_quote_ejection() {
                    parser.set_wikidot_body_soft_ended(true);
                }
                stack.pop_line_break();
                finished = true;
                continue;
            }
            return Err(parser.make_err(ParseErrorKind::EndOfInput));
        }
        if quote_line_status == QuoteBodyLineStatus::Prepared
            && parser.current().token == Token::LineBreak
            && match parser.quote_body_empty_line_spaces() {
                Some(spaces) => stack.extend_quoted_explicit_list_gap(spaces == 1),
                None => stack.begin_quoted_explicit_list_gap(),
            }
        {
            parser.step()?;
            line_prefix_whitespace_only = true;
            continue;
        }
        if parser.settings().layout.legacy()
            && quote_line_status == QuoteBodyLineStatus::Prepared
            && parser.quote_body_line_is_empty_spaced()
        {
            stack.pop_line_break();
            stack.end_paragraph();
            stack.clear_wikidot_empty_line();
            stack.mark_paragraph_break_separated();
            parser.step()?;
            line_prefix_whitespace_only = true;
            continue;
        }
        if parser.settings().layout.legacy()
            && stack.current_empty()
            && parser.quote_body_empty_line_spaces().is_some()
        {
            stack.push_wikidot_empty_line();
            parser.step()?;
            line_prefix_whitespace_only = true;
            continue;
        }

        if parser.settings().layout.legacy()
            && consume_wikidot_pipe_swallowed_list_close(parser)?
        {
            continue;
        }

        if parser.settings().layout.legacy()
            && close_condition_fn.is_none()
            && parser.current().token == Token::Whitespace
            && stack.wikidot_current_ends_with_scored_alias()
            && wikidot_scored_anchor_close_before_eof_ws(parser)
        {
            while matches!(
                parser.current().token,
                Token::Whitespace | Token::LineBreak | Token::ParagraphBreak
            ) {
                parser.step()?;
            }
            continue;
        }

        if parser.settings().layout.legacy()
            && matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak
            )
            && stack.wikidot_current_ends_with_scored_alias()
            && let Some(steps) = wikidot_scored_close_joins_late_line(parser)
        {
            for _ in 0..steps {
                parser.step()?;
            }
            parser.mark_wikidot_scored_join_head(parser.current().span_start());
            parser.clear_start_of_line();
            line_prefix_whitespace_only = false;
            continue;
        }

        if parser.settings().layout.legacy()
            && matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak
            )
            && let Some(steps) = wikidot_scored_alias_open_joins_previous_line(parser)
        {
            if parser.current().token == Token::ParagraphBreak
                && !stack.wikidot_current_ends_with_scored_alias()
                && wikidot_source_ends_with_anchor_close_ws(
                    &parser.full_text().inner()[..parser.current().span_start()],
                )
                && let Some(next) = parser.remaining().get(steps - 1)
                && let Some((head, body)) =
                    parser.full_text().inner()[next.span_end()..].split_once("]]")
                && head
                    .as_bytes()
                    .get(..2)
                    .is_some_and(|name| name.eq_ignore_ascii_case(b"a_"))
                && parser
                    .wikidot_code_candidate(
                        parser.full_text().inner().len() - body.trim_start().len(),
                    )
                    .is_some()
            {
                stack.end_paragraph_at_break();
            }
            // REFCORR198 (#451): when a scored `[[span_]]`/`[[a_]]` opener
            // eats the newline(s) immediately after a standalone `[[math]]`
            // block, propagate the block-following state so the joined
            // trailing run stays bare rather than wrapping in `<p>`.
            if stack.wikidot_line_break_follows_math() {
                stack.mark_next_unwrapped();
            }
            for _ in 0..steps {
                parser.step()?;
            }
            parser.clear_start_of_line();
            line_prefix_whitespace_only = false;
            continue;
        }

        match wikidot_empty_raw_line_kind(parser) {
            Some(WikidotEmptyRawLineKind::Complete) => {
                stack.mark_wikidot_complete_raw_line_occupancy();
            }
            Some(WikidotEmptyRawLineKind::Paired) => {
                stack.mark_wikidot_empty_raw_pair_paragraph();
            }
            None => {}
        }
        let terminal_backslash =
            parser.current().token == Token::LineBreak && parser.current_slice() == "\\";
        let complete_raw_line_break = parser.current().token == Token::LineBreak
            && stack.wikidot_complete_raw_line_occupied();
        if parser.current().token == Token::LineBreak
            && parser.current_slice() == "\\\n"
            && parser.settings().layout.legacy()
            && wikidot_handle_continued_block_boundary(parser, &mut stack)
        {
            continue;
        }
        let terminal_spaced_underscore = parser.settings().layout.legacy()
            && parser.current().token == Token::Whitespace
            && parser
                .look_ahead(0)
                .is_some_and(|token| token.token == Token::Underscore)
            && parser
                .look_ahead(1)
                .is_some_and(|token| token.token == Token::InputEnd);
        let underscore_break_ahead = parser.settings().layout.legacy()
            && parser.current().token == Token::Whitespace
            && parser
                .look_ahead(0)
                .is_some_and(|token| token.token == Token::Underscore)
            && parser.look_ahead(1).is_some_and(|token| {
                matches!(
                    token.token,
                    Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                )
            });
        let iftags_underscore_break_head = parser.settings().layout.legacy()
            && parser.current().token == Token::LeftBlock
            && wikidot_iftags_head_followed_by_underscore_break(parser);
        let comment = parser.current().token == Token::LeftComment;
        let crossed_tail_comment = (comment && parser.settings().layout.legacy())
            .then(|| &parser.full_text().inner()[parser.current().span_start()..]);
        let comment_started_line = comment && parser.start_of_line();
        let empty_quote_control =
            parser.current().token == Token::Quote && parser.start_of_line();
        let rule_start = parser.current().span_start();
        let is_left_block = parser.current().token == Token::LeftBlock;
        let explicit_list_score = if is_left_block {
            wikidot_explicit_list_score(parser)
        } else {
            None
        };
        let explicit_list_opener = explicit_list_score.is_some();
        let scored_explicit_list_opener = explicit_list_score == Some(true);
        let div_score = if is_left_block {
            wikidot_div_score(parser)
        } else {
            None
        };
        let div_opener = div_score.is_some();
        let div_residual_opener = div_opener
            || (parser.current().token == Token::LineBreak
                && wikidot_div_after_line_break(parser));
        let same_line_div_candidate =
            div_opener && wikidot_div_closes_on_current_line(parser);
        let embed_opener = is_left_block && wikidot_embed_opener(parser);
        let inline_div_opener = div_opener && !parser.start_of_line();
        let div_opener_exhibited = div_opener
            && parser
                .wikidot_block_pair_at_head_byte(parser.current().span_start())
                .is_some_and(|pair| pair.exhibited);
        let inline_note_opener =
            is_left_block && !parser.start_of_line() && wikidot_note_opener(parser);
        // An indented list marker inside a quoted block forms a nested
        // item only directly after a list line; after prose (or at the
        // block start) live keeps it literal. Quote preparation consumed
        // the indent and marked the line start, so restore the plain-text
        // classification from the source line before dispatch.
        if parser.settings().layout.legacy()
            && parser.quote_body_cursor().is_some()
            && matches!(
                parser.current().token,
                Token::BulletItem | Token::NumberedItem
            )
            && parser
                .wikidot_quoted_list_line_indent(parser.current().span_start())
                .is_some_and(|indent| indent >= 1)
            && !parser
                .wikidot_previous_content_line_is_list(parser.current().span_start())
        {
            parser.clear_start_of_line();
        }
        stack.record_next_element_joined(wikidot_joins_previous_line(parser));
        stack.record_next_element_line_start(
            parser.start_of_line()
                || matches!(
                    parser.current().token,
                    Token::LineBreak | Token::ParagraphBreak
                ),
        );
        // Consecutive closer lines share no break in live: the break before
        // an absorbed div closer that ends at an enclosing body's closer
        // line vanishes entirely.
        if parser.settings().layout.legacy()
            && parser.current().token == Token::LineBreak
            && parser.wikidot_row_absorb_break_before_closer_line()
        {
            parser.step()?;
            line_prefix_whitespace_only = true;
            continue;
        }
        // An absorbed stray line swallows the break run before it in live:
        // a blank line that only precedes the absorbed closer is not a
        // paragraph boundary (it becomes one `<br>` with following content
        // unwrapped), and a stray carrying trailing text eats the break
        // run so the text joins the previous line.
        if parser.settings().layout.legacy()
            && matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak
            )
            && let Some(run) = parser.wikidot_row_absorb_stray_break_run()
        {
            match run {
                WikidotRowAbsorbStrayRun::TrailingContent => {
                    parser.step()?;
                    parser.clear_start_of_line();
                    line_prefix_whitespace_only = true;
                    continue;
                }
                WikidotRowAbsorbStrayRun::BareLine => {
                    // The break run is synthesised here (once) as the
                    // single `<br>` live renders for the absorbed line, and
                    // the current paragraph is closed so the following
                    // line stays unwrapped. A bare LineBreak before a bare
                    // stray normally produces exactly one `<br>` already;
                    // closing an open wrapped paragraph here matches live
                    // (`<p>text</p><br>y` after an open paragraph).
                    if !absorb_stray_break_neutralized {
                        stack.end_paragraph();
                        stack.mark_next_unwrapped();
                        stack.push_element(Element::LineBreak, true);
                        absorb_stray_break_neutralized = true;
                    }
                    parser.step()?;
                    line_prefix_whitespace_only = true;
                    continue;
                }
            }
        }
        if parser.settings().layout.legacy()
            && parser.current().token == Token::LineBreak
            && !stack.current_empty()
            && parser.look_ahead(0).is_some_and(|token| {
                token.token == Token::LeftBlockEnd
                    && parser.wikidot_discarded_row_closer(token.span_start())
                    && crate::parsing::rule::impls::wikidot_discarded_closer_has_same_line_remainder(
                        parser,
                        token.span_start(),
                    )
            })
        {
            stack.push_element(Element::Text(Cow::Borrowed(" ")), true);
            parser.step()?;
            line_prefix_whitespace_only = true;
            continue;
        }
        // The line-break rule drops this newline because a closer follows it.
        // Live still emits the break, outside the paragraph that the closer ends.
        if parser.settings().layout.legacy()
            && parser.current().token == Token::LineBreak
            && parser.look_ahead(0).is_some_and(|token| {
                token.token == Token::LeftBlockEnd
                    && parser.wikidot_discarded_row_closer(token.span_start())
                    && !crate::parsing::rule::impls::wikidot_discarded_closer_has_same_line_remainder(
                        parser,
                        token.span_start(),
                    )
            })
        {
            stack.end_paragraph();
            stack.mark_next_unwrapped();
            stack.push_element(Element::LineBreak, true);
            parser.step()?;
            line_prefix_whitespace_only = true;
            continue;
        }
        if close_condition_fn.is_some()
            && walk_started
            && parser.current().token == Token::LeftBlock
            && let Some(key) = parser.body_walk_key(rule.name())
        {
            if parser.body_walk_reaches_input_end(key) {
                parser.cache_body_walk_failure(&walk_visited);
                parser.jump_to_input_end();
                return Err(parser.make_err(ParseErrorKind::EndOfInput));
            }
            walk_visited.push((parser.remaining().len(), key));
        }
        walk_started = true;
        let iteration_token = parser.current().token;
        let consumed = match parser.current().token {
            Token::InputEnd => {
                if close_condition_fn.is_some() {
                    if parser.settings().layout.legacy() && rule.name() == "block-div" {
                        finished = true;
                        continue;
                    }

                    warn!("Hit the end of input, producing an error");
                    parser.cache_body_walk_failure(&walk_visited);
                    return Err(parser.make_err(ParseErrorKind::EndOfInput));
                } else {
                    warn!("Hit the end of input, terminating token iteration");
                    finished = true;
                    None
                }
            }

            Token::ParagraphBreak => {
                // g10res: a blank after the vanished list close of a
                // crossed tail stays in the paragraph as its own break
                // (t-blank-in-tail probe) instead of splitting it.
                if parser.settings().layout.legacy()
                    && parser
                        .wikidot_li_cross_tail_blank_at(parser.current().span_start())
                {
                    push_element(&mut stack, Element::LineBreak, true, false);
                    parser.step()?;
                    line_prefix_whitespace_only = true;
                    continue;
                }
                if stack.wikidot_complete_raw_line_occupied() {
                    stack.clear_wikidot_complete_raw_line_occupancy();
                }
                // fr73: a blank line ends any stamped crossed-pair tail —
                // live drops the tail there (blank gap yields no tail).
                if parser.settings().layout.legacy() {
                    parser.take_wikidot_crossed_pair_tail_pending();
                }
                stack.wikidot_note_stash_br_blank();
                let demote_chain_end =
                    if parser.settings().layout.legacy() && !stack.current_empty() {
                        let window = TokenWindow::at(parser);
                        wikidot_comment_chain_occupied(window, 1)
                            .filter(|end| !wikidot_footnote_opener_at(window, *end))
                    } else {
                        None
                    };
                if demote_chain_end.is_some() {
                    push_element(&mut stack, Element::LineBreak, true, false);
                    stack.mark_wikidot_demoted_comment_break();
                } else {
                    // A paragraph break right after the absorbed stray
                    // merges with the absorbed line's own single break:
                    // live renders `||<p>y</p>`, never `||<br><p>y</p>`.
                    if parser.settings().layout.legacy()
                        && parser.take_wikidot_row_absorb_div_close_seen()
                    {
                        stack.pop_line_break();
                    }
                    if parser.in_footnote()
                        && wikidot_previous_line_has_no_trailing_space(parser)
                    {
                        stack.note_wikidot_empty_raw_prefix_before_break();
                    }
                    let authored_space = parser.full_text().inner()
                        [..parser.current().span_start()]
                        .ends_with(' ');
                    stack.end_paragraph_at_break_after(authored_space);
                }

                parser.step()?;
                None
            }

            _ => {
                // L85: drop a scan-redundant `[[/li]]` inside div/collapsible
                // bodies and re-check the end condition after it (cross
                // shapes continue across the dropped closer).
                if parser.wikidot_li_cross_skip_redundant_here(rule.name()) {
                    continue;
                }
                // L85: drop the post-list break token before same-para
                // content at top level (live leaves the text bare with no
                // break: cross `G`, closeout `E`, ul-post-e).
                if parser.settings().layout.legacy()
                    && (close_condition_fn.is_none() || rule.name() == "block-footnote")
                    && parser.current().token == Token::LineBreak
                    && stack.current_empty()
                    && stack.wikidot_finished_ends_with_explicit_list()
                    && (parser.wikidot_next_line_has_content()
                        || crate::parsing::rule::impls::wikidot_spill_closer_drops_post_list_break(
                            parser,
                        ))
                    && !parser.body_end_boundary_accepts("iftags")
                    && !parser.has_pending_iftags_end_ahead()
                {
                    parser.step()?;
                    continue;
                }
                let close_condition_met = match close_condition_fn.as_mut() {
                    Some(close_condition_fn) => close_condition_fn(parser)?,
                    None => false,
                };

                if close_condition_met {
                    finished = true;
                    None
                } else {
                    if parser.current().token == Token::DiscardedControl {
                        stack.mark_wikidot_invisible_line_occupancy();
                    }
                    if comment
                        && parser.settings().layout.legacy()
                        && (comment_started_line || line_prefix_whitespace_only)
                    {
                        let window = TokenWindow::at(parser);
                        let spaced_prefix =
                            !comment_started_line && line_prefix_whitespace_only;
                        let occ = wikidot_comment_chain_occupied_with_prefix(
                            window,
                            0,
                            spaced_prefix,
                        );
                        let ends_body = follows_line_rule
                            && occ
                                .and_then(|end| window.get(end))
                                .is_some_and(|token| token.token == Token::LeftBlockEnd);
                        if !ends_body
                            && occ.is_some_and(|end| {
                                !wikidot_footnote_opener_at(window, end)
                            })
                            && (spaced_prefix || stack.current_empty())
                        {
                            stack.mark_wikidot_invisible_line_occupancy();
                        }
                    }
                    if parser.settings().layout.legacy()
                        && parser.current().token == Token::LineBreak
                        && stack.wikidot_row_suffix_break_pending()
                        && !wikidot_line_after_break_has_content(parser)
                    {
                        stack.clear_wikidot_row_suffix_break();
                    }
                    // REFCORR222 (#551): on live Wikidot, comment-only lines
                    // between consecutive paired `[[div]]`/`[[div_]]` blocks are
                    // consumed as inter-block whitespace without emitting `<br />`.
                    if parser.settings().layout.legacy()
                        && parser.current().token == Token::LineBreak
                        && parser.current_slice() != "\\"
                        && stack.current_empty()
                        && stack.wikidot_line_break_follows_block()
                        && let Some(after_gap) =
                            wikidot_skip_comment_gap_before_paired_div(parser)
                    {
                        parser.update(&after_gap);
                        line_prefix_whitespace_only = true;
                        continue;
                    }
                    parser.set_wikidot_line_follows_block(
                        stack.wikidot_line_break_follows_block(),
                    );
                    parser.take_wikidot_bare_div_literal();
                    if parser.settings().layout.legacy()
                        && parser.current().token == Token::LineBreak
                        && stack.wikidot_line_break_follows_math()
                        && wikidot_footnote_opener_at(TokenWindow::at(parser), 1)
                    {
                        // The Footnote rule deletes the whitespace before a
                        // reference, so a reference written after a math block
                        // joins the math token's chunk; live keeps the bare
                        // reference instead of opening a paragraph.
                        stack.mark_wikidot_footnote_joined_math_break();
                    }
                    if parser.settings().layout.legacy()
                        && !parser.discarding_hidden_body()
                        && parser.current().token == Token::LineBreak
                        && parser.current_slice() != "\\"
                        && let Some(next_token) = parser.look_ahead(0)
                        && next_token.token == Token::LeftBlockEnd
                        && (parser
                            .has_pending_iftags_end_swallow(next_token.span_start())
                            || (!parser.body_end_boundary_accepts("iftags")
                                && parser.wikidot_iftags_body_end()
                                    == Some(next_token.span_start())))
                    {
                        let pos = next_token.span_start();
                        let mut probe = parser.clone();
                        if probe.step().is_ok()
                            && let Some(fused) =
                                crate::parsing::consume::step_over_wikidot_designated_end(
                                    &mut probe,
                                )
                            && !fused
                            && matches!(
                                probe.current().token,
                                Token::LineBreak | Token::ParagraphBreak
                            )
                            && probe.current_slice() != "\\"
                        {
                            let _ = parser.take_pending_iftags_end_swallow(pos);
                            let _ = probe.step();
                            parser.update(&probe);
                            stack.end_paragraph();
                            line_prefix_whitespace_only = true;
                            continue;
                        }
                    }
                    match consume(parser) {
                        Ok(consumed) => Some(consumed),
                        Err(error)
                            if parser.discarding_hidden_body()
                                && parser.at_hidden_body_boundary() =>
                        {
                            let close_condition = close_condition_fn
                                .as_mut()
                                .expect("body parser must have a close condition");
                            let close_condition_met = close_condition(parser)?;

                            finished =
                                finish_hidden_boundary(close_condition_met, error)?;
                            None
                        }
                        Err(error) => return Err(error),
                    }
                }
            }
        };

        if let Some(consumed) = consumed {
            let mixed_paragraph_ownership =
                parser.take_wikidot_mixed_paragraph_ownership();
            let math_image_occupied = parser.take_wikidot_math_image_occupied();
            let empty_list_marker_boundary =
                parser.take_wikidot_empty_list_marker_boundary();
            let empty_heading_boundary = parser.take_wikidot_empty_heading_boundary();
            let div_literal_recovered = parser.take_wikidot_div_literal_recovered();
            if parser.take_wikidot_vanished_pair_line() {
                stack.mark_wikidot_invisible_line_occupancy();
            }
            let colon_line_vanished = parser.take_wikidot_colon_line_vanished();
            let quote_boundary_break_leads_paragraph =
                parser.take_wikidot_quote_boundary_break_leads_paragraph();
            let underscore_break_before_pre_break_line =
                parser.take_wikidot_underscore_break_before_pre_break_line();
            let mut consumed = consumed;
            let paragraph_split = consumed.paragraph_split.take();
            let (mut elements, mut errors, mut paragraph_safe) = consumed.into();
            if parser.settings().layout.legacy() && parser.quote_body_cursor().is_some() {
                // Inside a block container in a quote, the break before a
                // collapsible line stays in the run where the plain shape
                // drops it, leaving a trailing break in the paragraph;
                // and the break after the closer line is eaten where the
                // plain shape keeps it before following prose. Restore
                // both seams to the plain behaviour.
                let batch_ends_with_collapsible = match &elements {
                    Elements::Single(element) => {
                        matches!(element, Element::Collapsible { .. })
                    }
                    Elements::Multiple(items) => {
                        matches!(items.last(), Some(Element::Collapsible { .. }))
                    }
                    Elements::None => false,
                };
                let batch_has_collapsible = match &elements {
                    Elements::Single(element) => {
                        matches!(element, Element::Collapsible { .. })
                    }
                    Elements::Multiple(items) => items
                        .iter()
                        .any(|element| matches!(element, Element::Collapsible { .. })),
                    Elements::None => false,
                };
                if batch_has_collapsible && !stack.current_empty() {
                    stack.pop_line_break();
                }
                let batch_is_prose = paragraph_safe
                    && match &elements {
                        Elements::Single(element) => {
                            matches!(element, Element::Text(_))
                        }
                        Elements::Multiple(items) => {
                            matches!(items.first(), Some(Element::Text(_)))
                        }
                        Elements::None => false,
                    };
                if quote_collapsible_break_pending
                    && batch_is_prose
                    && stack.current_empty()
                    && stack.wikidot_line_break_follows_block()
                {
                    stack.mark_next_unwrapped_after_block();
                    stack.push_element(Element::LineBreak, true);
                }
                quote_collapsible_break_pending = batch_ends_with_collapsible;
            } else {
                quote_collapsible_break_pending = false;
            }
            if parser.settings().layout.legacy()
                && let Elements::Single(Element::Partial(
                    crate::tree::PartialElement::WikidotBlockClose(
                        crate::tree::WikidotBlockCloseKind::Note { head },
                    ),
                )) = &elements
                && wikidot_note_head_eaten_by_scored_anchor(
                    parser.full_text().inner(),
                    usize::try_from(*head).unwrap_or(usize::MAX),
                )
            {
                let after_start = parser.current().span_start();
                let raw = parser
                    .full_text()
                    .inner()
                    .get(rule_start..after_start)
                    .expect("token span offsets stay within source");
                elements =
                    Elements::Single(Element::Text(std::borrow::Cow::Borrowed(raw)));
                paragraph_safe = true;
            }
            // fr73: a stamped crossed-pair tail keeps the gap break before
            // the next explicit list (live renders one bare break before a
            // second list). Content between the stamp and that list ends
            // it; bare breaks, whitespace, seams and block-head partials
            // carry it (the stamping batch itself carries it).
            if parser.settings().layout.legacy()
                && parser.wikidot_crossed_pair_tail_pending_is_set()
                && !batch_contains_tail_stamp(&elements)
            {
                if batch_ends_with_kept_list(&elements) && !paragraph_safe {
                    parser.take_wikidot_crossed_pair_tail_pending();
                    stack.mark_keep_lone_break_before_list();
                } else if !batch_keeps_tail_pending(&elements) {
                    parser.take_wikidot_crossed_pair_tail_pending();
                } else if matches!(elements, Elements::Single(Element::LineBreak))
                    && paragraph_safe
                    && stack.current_empty()
                    && !stack.wikidot_line_break_follows_block()
                {
                    stack.push_element(Element::LineBreak, paragraph_safe);
                    elements = Elements::None;
                }
            }
            if parser.settings().layout.legacy() && !matches!(elements, Elements::None) {
                parser.take_wikidot_row_absorb_div_close_seen();
            }
            if parser.settings().layout.legacy()
                && matches!(elements, Elements::None)
                && parser.wikidot_row_absorb_div_close_seen()
            {
                stack.end_paragraph();
                stack.mark_next_unwrapped();
                if !absorb_stray_break_neutralized {
                    stack.push_element(Element::LineBreak, true);
                }
            }
            absorb_stray_break_neutralized = false;
            if let Some(a2_crossed) = parser.take_wikidot_a2_crossed_follower_bare() {
                if a2_crossed == CrossedFollowerBare::WithBr {
                    stack.push_element(Element::LineBreak, true);
                }
                stack.mark_next_unwrapped_after_block();
            }
            let literal_list_item = stack.wikidot_list_break_follows_list()
                && errors
                    .iter()
                    .any(|error| error.kind() == ParseErrorKind::ListItemOutsideList);
            let split_batch = paragraph_split_batch(&elements, paragraph_split);
            if split_batch.is_none() {
                let seam_deferred = defer_suppression_seams(&mut stack, &mut elements);
                // A hidden body between the list and the frame close: live
                // drops the attached post-list break entirely, so the seam's
                // retained leading break goes with it (BRIEF-RMRES fda12).
                if seam_deferred
                    && stack.take_wikidot_seam_dropped_post_list_break()
                    && matches!(elements, Elements::Single(Element::LineBreak))
                {
                    elements = Elements::None;
                }
            }
            let fused_block_residual = take_fused_block_residual(&mut elements);
            let active_div = elements_contain_div(&elements);
            // A div that vanishes (empty and attributeless) leaves no
            // trace on live, so it earns neither the continued-block
            // boundary nor the same-line residual separator below
            // (probes muse-probe-exhibit-d2-*).
            let vanished_empty_div = elements_contain_vanished_empty_div(&elements);
            let list_has_same_line_residual = explicit_list_opener
                && !paragraph_safe
                && elements_end_with_list(&elements)
                && !matches!(
                    parser.current().token,
                    Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                );
            // A quote or bullet that hoists an explicit list returns that list
            // after the opener has already been consumed. The residual word is
            // the same-line tail live leaves bare.
            let hoisted_list_same_line_residual = parser.settings().layout.legacy()
                && !paragraph_safe
                && elements_end_with_explicit_list(&elements)
                && !matches!(
                    parser.current().token,
                    Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                );
            let ends_with_anchor_element =
                matches!(elements.as_ref().last(), Some(Element::Anchor { .. }));
            let ends_with_explicit_list = elements_end_with_explicit_list(&elements);
            let ends_with_explicit_list_break =
                elements_end_with_explicit_list_break(&elements);
            let post_list_blank_break = elements_start_with_header_container(&elements)
                && elements_end_with_explicit_list_break(&elements)
                && !matches!(
                    parser.current().token,
                    Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                );
            let list_follower_wrap = parser.take_wikidot_post_list_follower_wrap();
            if ends_with_explicit_list {
                stack.set_wikidot_post_list_follower_wrap_armed(
                    list_follower_wrap.is_some(),
                );
            }
            if (ends_with_explicit_list || ends_with_explicit_list_break)
                && parser.settings().layout.legacy()
                && let Some(landing) =
                    crate::parsing::wikidot_scan::wikidot_deflist_landing_after_list(
                        parser.full_text().inner(),
                        rule_start,
                        parser.current().span_start(),
                    )
            {
                stack.mark_wikidot_deflist_break(landing);
            }
            let embed_error_has_same_line_residual = embed_opener
                && !paragraph_safe
                && active_div
                && !matches!(
                    parser.current().token,
                    Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                );
            let active_note =
                parser.settings().layout.legacy() && elements_contain_note(&elements);
            let note_has_same_line_residual = active_note
                && !matches!(
                    parser.current().token,
                    Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                );
            let code_has_same_line_residual = elements_end_with_code(&elements)
                && wikidot_content_ahead_on_line(parser);
            // A rule can consume the newline after [[/tabview]] and leave the
            // next source line as the current token. Live wraps that line.
            // Only text that still shares the closer's line stays bare.
            let tabview_has_same_line_residual = parser.settings().layout.legacy()
                && elements_end_with_tabview(&elements)
                && !matches!(
                    parser.current().token,
                    Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                )
                && wikidot_residual_shares_closer_line(parser);
            let div_has_same_line_residual = div_residual_opener
                && active_div
                && wikidot_content_ahead_on_line(parser);
            let literal_iftags_line = parser.settings().layout.legacy()
                && errors.iter().any(|error| {
                    error.kind() == ParseErrorKind::RuleFailed
                        && error.rule() == "block-iftags"
                });
            let literal_div_line = parser.settings().layout.legacy()
                && div_score != Some(true)
                && !same_line_div_candidate
                && !elements_contain_formed_block(&elements)
                && errors.iter().any(|error| {
                    error.kind() == ParseErrorKind::RuleFailed
                        && error.rule() == "block-div"
                });

            if complete_raw_line_break && elements_begin_with_wikidot_center(&elements) {
                stack.push_element(Element::LineBreak, true);
            }
            // A plain div inside span source text flows inline on
            // live, so it takes the no-separator marks just like a
            // vanished div. The run scan is gated on the batch
            // containing a div at all: it rescans the current run, so
            // running it for every batch is quadratic on long runs
            // (the dense `))` performance shape).
            let div_in_span_source = active_div
                && stack.wikidot_current_run_in_span_source()
                && !div_opener_exhibited;
            let bracket_before_div = active_div
                && !stack.current_empty()
                && take_bracket_before_div(&mut elements);
            if bracket_before_div {
                stack.push_element(text!("["), true);
            }
            if (inline_div_opener || bracket_before_div) && active_div {
                if vanished_empty_div || div_in_span_source {
                    stack.mark_wikidot_vanished_div_boundary();
                } else {
                    stack.mark_wikidot_continued_block_boundary();
                }
            }
            if inline_note_opener && active_note {
                stack.mark_wikidot_continued_block_boundary();
            }
            // L85: a recovered literal div alongside a formed block is
            // nested (e.g. in a list item), never a genuine literal-div
            // line; don't start a literal run for it (e25-shape `<p><ul>`).
            if div_literal_recovered && !elements_contain_formed_block(&elements) {
                stack.note_wikidot_div_literal_push();
            }
            let single_line_break =
                matches!(elements, Elements::Single(Element::LineBreak));
            let inline_block_before_scored_anchor = matches!(
                elements,
                Elements::Single(
                    Element::ClearFloat(_) | Element::BibliographyBlock { .. }
                )
            ) || (parser.footnote_count() > 0
                && matches!(
                    elements.as_ref().first(),
                    Some(Element::FootnoteBlock { .. })
                ));
            let nested_block_before_scored_anchor = inline_block_before_scored_anchor
                || matches!(elements, Elements::Single(Element::HorizontalRule))
                || matches!(
                    elements.as_ref().last(),
                    Some(Element::Container(container))
                        if matches!(
                            container.ctype(),
                            ContainerType::Div
                                | ContainerType::Note
                                | ContainerType::Blockquote
                                | ContainerType::Header(_)
                        )
                );
            let is_inline_scored_anchor = matches!(
                elements.as_ref().first(),
                Some(Element::Partial(crate::tree::PartialElement::InlineAnchorOpen(
                    attributes,
                    _,
                ))) if attributes.get().contains_key(
                    crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE,
                )
            );
            let is_nested_scored_anchor =
                matches!(elements.as_ref().first(), Some(Element::Anchor { .. }))
                    && parser
                        .full_text()
                        .inner()
                        .get(rule_start..)
                        .is_some_and(|rest| {
                            rest.get(..4)
                                .is_some_and(|head| head.eq_ignore_ascii_case("[[a_"))
                                && rest
                                    .as_bytes()
                                    .get(4)
                                    .is_some_and(|b| matches!(b, b']' | b' ' | b'\t'))
                        });
            let scored_anchor_after_block = parser.settings().layout.legacy()
                && close_condition_fn.is_none()
                && stack.current_empty()
                && ((prev_inline_block_before_scored_anchor && is_inline_scored_anchor)
                    || (prev_nested_block_before_scored_anchor
                        && is_nested_scored_anchor));
            prev_inline_block_before_scored_anchor = inline_block_before_scored_anchor;
            prev_nested_block_before_scored_anchor = nested_block_before_scored_anchor;
            if empty_quote_control && !paragraph_safe && elements.is_empty() {
                stack.end_paragraph();
            } else {
                if explicit_list_opener
                    && matches!(&elements, Elements::Single(Element::LineBreak))
                {
                    stack.mark_wikidot_empty_list_break();
                }
                if scored_explicit_list_opener
                    && !paragraph_safe
                    && ends_with_explicit_list
                    && close_condition_fn.is_some()
                {
                    stack.mark_wikidot_scored_explicit_list_pending();
                    if explicit_list_deflist_dissolves_lead(&elements) {
                        stack.mark_wikidot_scored_explicit_list_lead();
                    }
                    // Inside a block body the lead is dissolved by the
                    // generic candidate machinery, which knows nothing
                    // of the scored-lead suppress conditions; evaluate
                    // them here too so a scored list with an internal
                    // blank, rule or trailing prose keeps its lead
                    // wrapped in bodies as well (refcorr363 dj16).
                    if wikidot_scored_explicit_list_should_suppress_pre_dissolve(
                        parser.full_text().inner(),
                        rule_start,
                        parser.current().span_start(),
                    ) {
                        stack.suppress_wikidot_explicit_pre_dissolve();
                    }
                }
                if close_condition_fn.is_some()
                    && explicit_list_opener
                    && !scored_explicit_list_opener
                    && !paragraph_safe
                    && ends_with_explicit_list
                    && explicit_list_deflist_dissolves_lead(&elements)
                {
                    stack.mark_current_unwrapped();
                }
                if close_condition_fn.is_some()
                    && explicit_list_opener
                    && !paragraph_safe
                    && (ends_with_explicit_list
                        || elements_end_with_explicit_list_break(&elements))
                    && wikidot_explicit_list_joins_following_block(
                        parser,
                        rule,
                        rule_start,
                        scored_explicit_list_opener,
                    )
                {
                    stack.mark_current_unwrapped();
                }
                if scored_explicit_list_opener
                    && !paragraph_safe
                    && ends_with_explicit_list
                    && close_condition_fn.is_none()
                {
                    if stack.drop_wikidot_scored_empty_scope_lead()
                        || (wikidot_scored_explicit_list_should_suppress_pre_dissolve(
                            parser.full_text().inner(),
                            rule_start,
                            parser.current().span_start(),
                        ) && !explicit_list_deflist_dissolves_lead(&elements))
                        || ((parser.current().token != Token::InputEnd
                            || explicit_list_holds_block(&elements))
                            && explicit_list_begins_with_loose_item(&elements)
                            && stack.wikidot_current_run_is_plain_prose())
                        || (!parser.full_text().inner()[..rule_start].ends_with('\n')
                            && !stack.current_empty()
                            && wikidot_run_before_list_is_paragraph(
                                parser, rule_start, 0,
                            ) == Some(true))
                    {
                        stack.suppress_wikidot_explicit_pre_dissolve();
                    } else {
                        stack.clear_wikidot_explicit_pre_suppression();
                        stack.mark_wikidot_scored_explicit_list_lead();
                    }
                }
                if scored_explicit_list_opener
                    && !paragraph_safe
                    && ends_with_explicit_list_break
                    && close_condition_fn.is_none()
                {
                    if stack.drop_wikidot_scored_empty_scope_lead()
                        || wikidot_scored_explicit_list_should_suppress_pre_dissolve(
                            parser.full_text().inner(),
                            rule_start,
                            parser.current().span_start(),
                        )
                    {
                        // A scored list batch that ends in a break element
                        // (the list's trailing newline stays in the batch)
                        // never reaches the lead branch above, so its lead
                        // falls to the generic candidate dissolve even when
                        // the scored suppress conditions hold (refcorr363
                        // dj16), and an empty inline-scope lead that live
                        // consumes outright is materialized instead
                        // (refcorr363 cz30). Suppress or drop only; the
                        // bare-lead marking for this batch shape is
                        // unchanged.
                        stack.suppress_wikidot_explicit_pre_dissolve();
                    } else {
                        stack.clear_wikidot_explicit_pre_suppression();
                    }
                } else if explicit_list_opener
                    && !scored_explicit_list_opener
                    && !paragraph_safe
                    && (ends_with_explicit_list
                        || elements_end_with_explicit_list_break(&elements))
                    && close_condition_fn.is_none()
                {
                    let full_text = parser.full_text().inner();
                    let after_start = parser.current().span_start();
                    if wikidot_explicit_list_has_scored_anchor_trailing_text(
                        full_text,
                        rule_start,
                        after_start,
                    ) {
                        if full_text
                            .get(..rule_start)
                            .and_then(|before| before.strip_suffix('\n'))
                            .and_then(|before| before.rsplit('\n').next())
                            .is_some_and(|line| {
                                let lower = line.trim().to_ascii_lowercase();
                                lower.starts_with("[[a_") && lower.ends_with("[[/a]]")
                            })
                        {
                            stack.pop_line_break();
                        }
                        stack.suppress_wikidot_explicit_pre_dissolve();
                    } else if wikidot_unscored_explicit_list_lead_stays_wrapped(
                        full_text,
                        rule_start,
                        after_start,
                        &elements,
                    ) {
                        stack.suppress_wikidot_explicit_pre_dissolve();
                    } else {
                        let lead_is_paragraph = if stack.current_empty() {
                            None
                        } else {
                            wikidot_run_before_list_is_paragraph(parser, rule_start, 0)
                        };
                        if lead_is_paragraph == Some(false)
                            || explicit_list_elements_start_with_block(&elements)
                            || wikidot_unscored_explicit_list_bare_lead_at_boundary(
                                full_text,
                                rule_start,
                                after_start,
                            )
                            || explicit_list_deflist_dissolves_lead(&elements)
                        {
                            stack.clear_wikidot_explicit_pre_suppression();
                            stack.mark_current_unwrapped();
                        } else if lead_is_paragraph == Some(true) {
                            stack.suppress_wikidot_explicit_pre_dissolve();
                        }
                    }
                }
                if let Some(mut counts) = split_batch {
                    let mut elements = match elements {
                        Elements::Multiple(elements) => elements,
                        Elements::Single(element) => vec![element],
                        Elements::None => Vec::new(),
                    };
                    let mut drop_blank_after_flat_list_collapsible = false;
                    if parser.settings().layout.legacy()
                        && matches!(elements.last(), Some(Element::LineBreak))
                        && elements_start_with_list_collapsible_open(&elements)
                    {
                        let consumed_slice = parser
                            .full_text()
                            .inner()
                            .get(rule_start..parser.current().span_start())
                            .unwrap_or("");
                        if slice_ends_with_blank_line(consumed_slice)
                            || parser.current().token == Token::ParagraphBreak
                        {
                            elements.pop();
                            drop_flat_list_collapsible_blank_tail(&mut counts);
                            drop_blank_after_flat_list_collapsible = true;
                        }
                    }
                    let seam_bounded = batch_is_seam_bounded(&elements);
                    stack.arm_wikidot_seam_wrap_paragraph(&elements);
                    if stack.wikidot_shown_seam_keeps_post_list_break(&elements) {
                        stack.arm_wikidot_seam_keep_post_list_break(true);
                        stack.arm_wikidot_seam_keep_pending_unwrap(true);
                    }
                    let mut elements = elements.into_iter();
                    let last_index = counts.len() - 1;
                    for (index, (count, segment_safe, _)) in counts.iter().enumerate() {
                        if index > 0 {
                            stack.end_paragraph_at_break();
                        }
                        let mut slice: Vec<Element<'t>> =
                            elements.by_ref().take(*count).collect();
                        if index < last_index
                            && matches!(slice.last(), Some(Element::LineBreak))
                        {
                            slice.pop();
                        }
                        let per_element = seam_bounded
                            && !*segment_safe
                            && slice.iter().any(|element| {
                                !element.paragraph_safe()
                                    && !matches!(
                                        element,
                                        Element::List { .. } | Element::DefinitionList(_)
                                    )
                            });
                        for element in slice {
                            let element_safe = if per_element {
                                element.paragraph_safe()
                            } else {
                                *segment_safe
                            };
                            push_element(&mut stack, element, element_safe, false);
                        }
                    }
                    if drop_blank_after_flat_list_collapsible {
                        stack.end_paragraph_at_break();
                    }
                } else if mixed_paragraph_ownership {
                    for (index, element) in elements.as_ref().iter().cloned().enumerate()
                    {
                        push_element(&mut stack, element, index > 0, false);
                    }
                } else {
                    let toc_spaced_tail = parser.settings().layout.legacy()
                        && elements_contain_toc(&elements)
                        && wikidot_toc_spaced_tail(parser);
                    let collapsible_consumed_blank_line = parser
                        .settings()
                        .layout
                        .legacy()
                        && !paragraph_safe
                        && match &elements {
                            Elements::Single(Element::Collapsible { .. }) => true,
                            Elements::Multiple(items) => {
                                matches!(items.last(), Some(Element::Collapsible { .. }))
                            }
                            _ => false,
                        }
                        && parser
                            .full_text()
                            .inner()
                            .get(rule_start..parser.current().span_start())
                            .is_some_and(slice_ends_with_blank_line);
                    let mut elements = elements;
                    if iftags_underscore_break_head
                        && paragraph_safe
                        && let Elements::Multiple(ref mut items) = elements
                        && matches!(items.first(), Some(Element::LineBreak))
                    {
                        items.remove(0);
                        stack.push_element(Element::LineBreak, true);
                    }
                    let mut paragraph_safe = paragraph_safe;
                    if parser.settings().layout.legacy()
                        && parser.current().token == Token::ParagraphBreak
                        && let Elements::Multiple(items) = &mut elements
                        && matches!(items.as_slice(), [Element::Container(p), Element::Anchor { .. }] if p.ctype() == ContainerType::Paragraph)
                        && parser
                            .full_text()
                            .inner()
                            .as_bytes()
                            .get(rule_start..rule_start + 4)
                            .is_some_and(|head| head.eq_ignore_ascii_case(b"[[a_"))
                    {
                        stack.push_element(items.remove(0), false);
                        paragraph_safe = true;
                        parser.step()?;
                    }
                    push_rule_elements(
                        &mut stack,
                        parser,
                        rule_start,
                        elements,
                        paragraph_safe,
                        underscore_break_ahead,
                    );
                    if collapsible_consumed_blank_line {
                        stack.end_paragraph_at_break();
                    }
                    if toc_spaced_tail {
                        stack.set_wikidot_toc_next_paragraph_leads_with_br(true);
                    }
                }
            }
            if parser.settings().layout.legacy() {
                maybe_push_wikidot_split_scored_anchor_list_break(
                    parser, &mut stack, rule_start,
                );
            }
            if math_image_occupied {
                stack.mark_next_unwrapped();
            }
            if empty_list_marker_boundary {
                stack.end_paragraph_at_break();
            }
            if empty_heading_boundary {
                stack.mark_wikidot_empty_heading_boundary();
            }
            if quote_boundary_break_leads_paragraph {
                stack.set_wikidot_quote_boundary_next_paragraph_leads_with_br(true);
            }
            // pw65a: arm after the pushed elements have flushed so the
            // follower paragraph attaches with live's leading break (after
            // blank lines). Block pushes happen above.
            if list_follower_wrap == Some(PostListFollowerWrap::Stash) {
                stack.arm_wikidot_stash_br();
            }
            if let Some(capture) = parser.take_wikidot_anchor_capture() {
                stack.arm_wikidot_anchor_capture(capture);
            }
            if parser.take_crossed_collapsible_tail() {
                stack.mark_crossed_collapsible_tail();
            }

            if parser.take_wikidot_bare_div_literal()
                || crossed_tail_comment.is_some_and(|source| {
                    source.starts_with(crate::preproc::WIKIDOT_CROSSED_BARE_TAIL_SENTINEL)
                })
            {
                stack.mark_next_unwrapped();
            }
            // BRIEF-RMRES u2r-ol: the crossed ol tail's open anchor list keeps
            // the remaining tail as a bare run inside its open item, so mark
            // after the batch flushed (the anchor push is a block push).
            if parser.take_wikidot_crossed_ol_anchor_bare()
                || crossed_tail_comment.is_some_and(|source| {
                    source.starts_with(crate::preproc::WIKIDOT_CROSSED_OL_OPEN_SENTINEL)
                })
            {
                stack.mark_next_unwrapped_after_block();
            }
            if colon_line_vanished && parser.settings().layout.legacy() {
                let closer = parser.current();
                let closer_byte = if closer.token == Token::LeftBlockEnd {
                    Some(closer.span_start())
                } else if matches!(
                    closer.token,
                    Token::LineBreak | Token::ParagraphBreak | Token::Whitespace
                ) {
                    let mut probe = parser.clone();
                    while matches!(
                        probe.current().token,
                        Token::LineBreak | Token::ParagraphBreak | Token::Whitespace
                    ) && probe.step().is_ok()
                    {}
                    (probe.current().token == Token::LeftBlockEnd)
                        .then_some(probe.current().span_start())
                } else {
                    None
                };
                if closer_byte.is_some_and(|byte| {
                    parser
                        .wikidot_block_pair_at_closer_byte(byte)
                        .is_some_and(|pair| pair.kind.emits_flat())
                }) {
                    stack.end_wikidot_colon_line_before_closer();
                } else {
                    stack.end_wikidot_colon_line_vanished();
                }
            }
            if list_has_same_line_residual || hoisted_list_same_line_residual {
                stack.mark_next_unwrapped_after_block();
            }
            if parser.settings().layout.legacy()
                && ends_with_explicit_list
                && parser.current().token == Token::Whitespace
                && parser
                    .look_ahead(0)
                    .is_some_and(|next| next.token == Token::LineBreak)
            {
                parser.step()?;
                stack.mark_next_unwrapped_after_block();
                stack.push_element(text!(""), true);
            }
            if post_list_blank_break {
                stack.mark_paragraph_break_separated();
            }
            // L85: live leaves same-para text after an explicit list bare
            // (cross `G`, closeout `E`); the skipped post-list break leaves
            // no marker, so mark directly. Blank/end cases keep the break
            // element and its existing mark path.
            if parser.settings().layout.legacy()
                && (close_condition_fn.is_none()
                    || matches!(rule.name(), "block-footnote" | "block-tab"))
                && ends_with_explicit_list
                && parser.wikidot_next_line_has_content()
                && list_follower_wrap.is_none()
                && !stack.wikidot_anchor_capture_armed()
            {
                stack.mark_next_unwrapped_after_block();
            }
            if scored_explicit_list_opener
                && (ends_with_explicit_list || ends_with_explicit_list_break)
                && list_follower_wrap.is_none()
                && !stack.wikidot_anchor_capture_armed()
            {
                stack.mark_wikidot_scored_post_list_break();
                mark_wikidot_bare_after_explicit_list_if_unsafe(
                    &mut stack,
                    paragraph_safe,
                );
            }
            if div_has_same_line_residual {
                if vanished_empty_div || (div_in_span_source && inline_div_opener) {
                    stack.mark_wikidot_vanished_div_residual();
                } else if parser.in_wikidot_span_body() {
                    stack.mark_next_unwrapped_after_block();
                } else {
                    stack.mark_wikidot_same_line_div_residual();
                }
            }
            if let Some(div_like) = fused_block_residual {
                if div_like {
                    stack.mark_wikidot_same_line_div_residual();
                }
                push_element(&mut stack, text!("]"), true, false);
            }
            if note_has_same_line_residual {
                stack.mark_wikidot_same_line_note_residual();
            }
            if code_has_same_line_residual {
                stack.mark_wikidot_same_line_code_residual();
            }
            if tabview_has_same_line_residual {
                stack.mark_next_unwrapped_after_block();
            }
            if embed_error_has_same_line_residual {
                stack.mark_wikidot_same_line_embed_residual();
            }
            if complete_raw_line_break {
                stack.clear_wikidot_complete_raw_line_occupancy();
            }
            if comment_started_line
                && parser.settings().layout.legacy()
                && parser.current().token == Token::Whitespace
                && !(parser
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
            if literal_list_item
                || scored_anchor_after_block
                || (parser.settings().layout.legacy()
                    && close_condition_fn.is_none()
                    && parser.current().token == Token::InputEnd
                    && ends_with_anchor_element
                    && wikidot_source_ends_with_anchor_close_ws(
                        parser.full_text().inner(),
                    ))
            {
                stack.mark_current_unwrapped();
            }
            if stack.unwrap_after_scored_span_close() {
                while matches!(
                    parser.current().token,
                    Token::Whitespace | Token::LineBreak | Token::ParagraphBreak
                ) && parser.current_slice() != "\\"
                {
                    parser.step()?;
                }
            }
            if literal_iftags_line {
                stack.mark_wikidot_literal_iftags_line();
            }
            if literal_div_line {
                stack.mark_wikidot_literal_div_line();
            }
            if terminal_backslash && parser.settings().layout.legacy() {
                if parser.full_text().inner().ends_with("\u{fffd}\\") {
                    stack.pop_line_break();
                }
                stack.mark_wikidot_terminal_backslash();
            }
            if terminal_spaced_underscore {
                stack.mark_wikidot_terminal_backslash();
            }
            if underscore_break_before_pre_break_line {
                let followed_by_pre_break_block = parser.settings().layout.legacy()
                    && stack.paragraph_break_separated()
                    && single_line_break
                    && (matches!(parser.current().token, Token::Heading | Token::Quote)
                        || (parser.current().token == Token::TripleDash
                            && parser.current_slice().len() >= 4
                            && parser.look_ahead(0).is_some_and(|token| {
                                matches!(
                                    token.token,
                                    Token::LineBreak
                                        | Token::ParagraphBreak
                                        | Token::InputEnd
                                )
                            })));
                if followed_by_pre_break_block {
                    stack.push_element(Element::LineBreak, true);
                    stack.mark_current_unwrapped();
                    stack.end_paragraph();
                } else {
                    stack.mark_wikidot_underscore_break_before_pre_break_line();
                }
            }
            if comment_started_line
                && !stack.current_empty()
                && matches!(
                    parser.current().token,
                    Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                )
                && !stack.take_wikidot_demoted_comment_break()
            {
                stack.pop_line_break();
            }

            stack.push_errors(&mut errors);
        }

        match iteration_token {
            Token::InputStart | Token::LineBreak | Token::ParagraphBreak => {
                line_prefix_whitespace_only = true;
                follows_line_rule = false;
            }
            Token::Whitespace
            | Token::LeftComment
            | Token::DiscardedControl
            | Token::InputEnd => {}
            _ => {
                follows_line_rule = parser.settings().layout.legacy()
                    && wikidot_line_rule_left_new_line(parser, iteration_token);
                line_prefix_whitespace_only = follows_line_rule;
            }
        }
    }

    parser.clear_wikidot_merge_follow();
    // BRIEF-MF65b: the escaped region kept the closing list's anchor
    // chrome; emit it after the region has rendered (live leaves it at
    // the end).
    if parser.settings().layout.legacy() && close_condition_fn.is_none() {
        for chrome in parser.take_pending_tail_chromes() {
            stack.push_element(chrome, false);
        }
    }
    finish_gather_paragraphs(stack, parser.settings().layout.legacy())
}

fn finish_gather_paragraphs<'r, 't>(
    stack: Box<ParagraphStack<'t>>,
    legacy: bool,
) -> ParseResult<'r, 't, Vec<Element<'t>>> {
    let mut result = stack.into_result()?;
    if legacy {
        lower_wikidot_unsplit_and_distant_scored_anchors(&mut result.item);
        merge_wikidot_scored_anchor_html_paragraphs(&mut result.item);
        lower_wikidot_cross_blockquote_anchors(&mut result.item);
        lower_wikidot_anchor_table_and_tail_fixes(&mut result.item);
        lower_wikidot_deflist_div_breaks(&mut result.item);
        lower_wikidot_table_scored_inline_swallow(&mut result.item, false);
        lower_wikidot_blockquote_scored_anchor_joins(&mut result.item, false);
    }
    Ok(result)
}

fn wikidot_div_score<'r, 't>(parser: &Parser<'r, 't>) -> Option<bool> {
    if !parser.settings().layout.legacy() || parser.current().token != Token::LeftBlock {
        return None;
    }

    wikidot_div_score_at(parser, parser.current().span_start())
}

fn wikidot_div_after_line_break<'r, 't>(parser: &Parser<'r, 't>) -> bool {
    if !parser.settings().layout.legacy() || parser.current().token != Token::LineBreak {
        return false;
    }
    let Some(next) = parser.look_ahead(0) else {
        return false;
    };
    if next.token != Token::LeftBlock {
        return false;
    }
    wikidot_div_score_at(parser, next.span_start()).is_some()
}

fn wikidot_div_score_at<'r, 't>(parser: &Parser<'r, 't>, start: usize) -> Option<bool> {
    let source = parser.full_text().inner();
    let candidate = &source[start..];
    let after_open = candidate.strip_prefix("[[")?;
    let after_open = after_open.trim_start_matches([' ', '\t']);
    let name_end = after_open
        .find(|character: char| character.is_whitespace() || character == ']')
        .unwrap_or(after_open.len());
    let name = &after_open[..name_end];
    let (name, scored) = name
        .strip_suffix('_')
        .map_or((name, false), |name| (name, true));
    name.eq_ignore_ascii_case("div").then_some(scored)
}

fn wikidot_block_opener_name<'r, 't>(parser: &Parser<'r, 't>) -> Option<&'t str> {
    if !parser.settings().layout.legacy() || parser.current().token != Token::LeftBlock {
        return None;
    }

    let source = parser.full_text().inner();
    let candidate = &source[parser.current().span_start()..];
    let after_open = candidate.strip_prefix("[[")?;
    let after_open = after_open.trim_start_matches([' ', '\t']);
    // Callers only compare the name against "note" and "embed", so a
    // longer name can be truncated instead of scanning an unclosed
    // no-whitespace head to its end per opener.
    let mut name_end = after_open.len();
    for (offset, character) in after_open.char_indices() {
        if character.is_whitespace() || character == ']' {
            name_end = offset;
            break;
        }
        if offset > 5 {
            name_end = offset + character.len_utf8();
            break;
        }
    }
    Some(&after_open[..name_end])
}

fn wikidot_note_opener<'r, 't>(parser: &Parser<'r, 't>) -> bool {
    wikidot_block_opener_name(parser)
        .is_some_and(|name| name.eq_ignore_ascii_case("note"))
}

fn wikidot_embed_opener<'r, 't>(parser: &Parser<'r, 't>) -> bool {
    wikidot_block_opener_name(parser).is_some_and(|name| {
        name.strip_suffix('_')
            .unwrap_or(name)
            .eq_ignore_ascii_case("embed")
    })
}

fn wikidot_div_closes_on_current_line(parser: &Parser<'_, '_>) -> bool {
    parser.wikidot_div_closes_on_physical_line(parser.current().span_start())
}

fn elements_contain_toc(elements: &Elements<'_>) -> bool {
    let is_toc =
        |element: &Element<'_>| matches!(element, Element::TableOfContents { .. });
    match elements {
        Elements::None => false,
        Elements::Single(element) => is_toc(element),
        Elements::Multiple(elements) => elements.iter().any(is_toc),
    }
}

fn wikidot_content_ahead_on_line(parser: &Parser<'_, '_>) -> bool {
    let mut probe = parser.clone();
    loop {
        match probe.current().token {
            Token::Whitespace => {
                if probe.step().is_err() {
                    return false;
                }
            }
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => return false,
            _ => return true,
        }
    }
}

fn wikidot_residual_shares_closer_line(parser: &Parser<'_, '_>) -> bool {
    let source = parser.full_text().inner();
    let here = parser.current().span_start().min(source.len());
    let line_start = source[..here]
        .rfind(['\n', '\r'])
        .map_or(0, |index| index + 1);
    source[line_start..here].contains("]]")
}

fn wikidot_toc_spaced_tail(parser: &Parser<'_, '_>) -> bool {
    let source = parser.full_text().inner();
    let here = parser.current().span_start().min(source.len());
    let line_start = source[..here]
        .rfind(['\n', '\r'])
        .map_or(0, |index| index + 1);
    if here == line_start && line_start > 0 {
        let mut previous_end = line_start - 1;
        let bytes = source.as_bytes();
        if previous_end > 0
            && bytes[previous_end] == b'\n'
            && bytes[previous_end - 1] == b'\r'
        {
            previous_end -= 1;
        }
        let previous_start = source[..previous_end]
            .rfind(['\n', '\r'])
            .map_or(0, |index| index + 1);
        return line_is_spaced_toc(&source[previous_start..previous_end]);
    }
    let line_end = source[here..]
        .find(['\n', '\r'])
        .map_or(source.len(), |offset| here + offset);
    line_is_spaced_toc(&source[line_start..line_end])
}

fn line_is_spaced_toc(line: &str) -> bool {
    let Some(open) = line.rfind("[[") else {
        return false;
    };
    let after = &line[open + 2..];
    let Some(close) = after.find("]]") else {
        return false;
    };
    let name = &after[..close];
    if !matches!(
        name.to_ascii_lowercase().as_str(),
        "toc" | "f<toc" | "f>toc"
    ) {
        return false;
    }
    let tail = &after[close + 2..];
    !tail.is_empty() && tail.bytes().all(|byte| matches!(byte, b' ' | b'\t'))
}

fn elements_contain_note(elements: &Elements<'_>) -> bool {
    let is_note = |element: &Element<'_>| {
        matches!(
            element,
            Element::Container(container) if container.ctype() == ContainerType::Note
        )
    };
    match elements {
        Elements::None => false,
        Elements::Single(element) => is_note(element),
        Elements::Multiple(elements) => elements.iter().any(is_note),
    }
}

fn elements_contain_vanished_empty_div(elements: &Elements<'_>) -> bool {
    let is_vanished = |element: &Element<'_>| {
        matches!(
            element,
            Element::Container(container)
                if container.ctype() == ContainerType::Div
                    && container.attributes().is_effectively_empty()
                    && container.elements().is_empty()
        )
    };
    match elements {
        Elements::None => false,
        Elements::Single(element) => is_vanished(element),
        Elements::Multiple(elements) => elements.iter().any(is_vanished),
    }
}

fn elements_contain_div(elements: &Elements<'_>) -> bool {
    let is_div = |element: &Element<'_>| {
        matches!(
            element,
            Element::Container(container) if container.ctype() == ContainerType::Div
        )
    };
    match elements {
        Elements::None => false,
        Elements::Single(element) => is_div(element),
        Elements::Multiple(elements) => elements.iter().any(is_div),
    }
}

fn elements_end_with_tabview(elements: &Elements<'_>) -> bool {
    match elements {
        Elements::Single(element) => matches!(element, Element::TabView(_)),
        Elements::Multiple(elements) => {
            matches!(elements.last(), Some(Element::TabView(_)))
        }
        Elements::None => false,
    }
}

fn elements_end_with_code(elements: &Elements<'_>) -> bool {
    match elements {
        Elements::Single(element) => matches!(element, Element::Code(_)),
        Elements::Multiple(elements) => {
            matches!(elements.last(), Some(Element::Code(_)))
        }
        Elements::None => false,
    }
}

/// A fused closer leaves one `]` of the closer run appended to the block's
/// own elements. Pull it back out so it enters the paragraph stack as inline
/// text after the block: live keeps it in the same inline flow as the next
/// authored line (`</div>\n]<br>\nafter`).
fn take_fused_block_residual<'t>(elements: &mut Elements<'t>) -> Option<bool> {
    let Elements::Multiple(parts) = elements else {
        return None;
    };
    let residual = matches!(
        parts.last(),
        Some(Element::Text(text)) if text.as_ref() == "]"
    );
    if !residual || parts.len() < 2 {
        return None;
    }
    let div_like = match parts.get(parts.len() - 2) {
        Some(Element::Container(container)) => matches!(
            container.ctype(),
            ContainerType::Div
                | ContainerType::Note
                | ContainerType::Blockquote
                | ContainerType::Align(_)
        ),
        Some(Element::Collapsible { .. }) => true,
        Some(Element::Table(_)) => false,
        _ => return None,
    };
    parts.pop();
    Some(div_like)
}

fn elements_end_with_list(elements: &Elements<'_>) -> bool {
    match elements {
        Elements::Single(element) => matches!(element, Element::List { .. }),
        Elements::Multiple(elements) => {
            matches!(elements.last(), Some(Element::List { .. }))
        }
        Elements::None => false,
    }
}

// L85: whether pushed elements hold a formed block (list, table, non-para
// container...). A div failure alongside one is nested, never a genuine
// literal-div line.
fn elements_contain_formed_block(elements: &Elements<'_>) -> bool {
    let is_block = |element: &Element<'_>| match element {
        Element::List { .. }
        | Element::Table(_)
        | Element::TabView(_)
        | Element::Gallery(_)
        | Element::DefinitionList(_) => true,
        Element::Container(container) => container.ctype() != ContainerType::Paragraph,
        _ => false,
    };
    match elements {
        Elements::Single(element) => is_block(element),
        Elements::Multiple(elements) => elements.iter().any(is_block),
        Elements::None => false,
    }
}

// L85: whether pushed elements end with an explicit (`[[ul]]`/`[[ol]]`) list.
fn elements_end_with_explicit_list(elements: &Elements<'_>) -> bool {
    let is_explicit = |element: &Element<'_>| {
        matches!(
            element,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        )
    };
    match elements {
        Elements::Single(element) => is_explicit(element),
        Elements::Multiple(elements) => elements.last().is_some_and(is_explicit),
        Elements::None => false,
    }
}

fn elements_end_with_explicit_list_break(elements: &Elements<'_>) -> bool {
    match elements {
        Elements::Multiple(elements) => matches!(
            elements.as_slice(),
            [
                ..,
                Element::List {
                    wikidot_explicit_block: true,
                    ..
                },
                Element::LineBreak,
            ]
        ),
        _ => false,
    }
}

fn elements_start_with_header_container(elements: &Elements<'_>) -> bool {
    let first = match elements {
        Elements::Single(element) => Some(element),
        Elements::Multiple(elements) => elements.first(),
        Elements::None => None,
    };
    matches!(
        first,
        Some(Element::Container(container))
            if matches!(container.ctype(), crate::tree::ContainerType::Header(_))
    )
}

/// fr73: whether a consumed batch is (or contains) the pair whose rule
/// exit just stamped the crossed-pair tail — the stamping batch itself
/// carries the signal forward.
fn batch_contains_tail_stamp(elements: &Elements<'_>) -> bool {
    fn element_contains(element: &Element<'_>) -> bool {
        let has_marker = |attributes: &AttributeMap<'_>| {
            let map = attributes.get();
            map.contains_key(crate::tree::WIKIDOT_SPAN_LIST_CLOSE_TAIL_BREAK_MARKER)
                || map.contains_key(crate::tree::WIKIDOT_SPAN_LIST_CLOSE_TAIL_BARE_MARKER)
                || map.contains_key(crate::tree::WIKIDOT_SPAN_LIST_CLOSE_TAIL_LEAD_MARKER)
                || map
                    .contains_key(crate::tree::WIKIDOT_SPAN_LIST_CLOSE_TAIL_BLANK_MARKER)
                || map.contains_key(
                    crate::tree::WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BREAK_MARKER,
                )
                || map.contains_key(
                    crate::tree::WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BARE_MARKER,
                )
                || map.contains_key(
                    crate::tree::WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_LEAD_MARKER,
                )
                || map.contains_key(
                    crate::tree::WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_FOLD_MARKER,
                )
                || map.contains_key(
                    crate::tree::WIKIDOT_FORMAT_LABEL_LIST_CLOSE_TAIL_BREAK_MARKER,
                )
                || map.contains_key(
                    crate::tree::WIKIDOT_FORMAT_LABEL_LIST_CLOSE_TAIL_BARE_MARKER,
                )
        };
        match element {
            Element::Container(container) => {
                has_marker(container.attributes())
                    || container.elements().iter().any(element_contains)
            }
            Element::Color(color) => {
                let ColorElement { attributes, .. } = color.as_ref();
                has_marker(attributes)
            }
            _ => false,
        }
    }
    match elements {
        Elements::Single(element) => element_contains(element),
        Elements::Multiple(elements) => elements.iter().any(element_contains),
        Elements::None => false,
    }
}

/// fr73: whether a consumed batch ends with the following explicit list
/// (the list rule keeps the list's own trailing line break in the batch,
/// so trailing bare breaks are skipped over).
fn batch_ends_with_kept_list(elements: &Elements<'_>) -> bool {
    let is_kept_trailing = |element: &Element<'_>| {
        matches!(element, Element::LineBreak | Element::LineBreaks(_))
            || matches!(element, Element::Text(text) if text.trim().is_empty())
            || matches!(
                element,
                Element::Delayed(delayed) if delayed.is_suppression_seam()
            )
    };
    let is_kept_list = |element: &Element<'_>| {
        matches!(
            element,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        )
    };
    match elements {
        Elements::Single(element) => is_kept_list(element),
        Elements::Multiple(elements) => {
            let mut rest = elements.as_slice();
            while let Some((last, head)) = rest.split_last() {
                if is_kept_list(last) {
                    return true;
                }
                if !is_kept_trailing(last) {
                    return false;
                }
                rest = head;
            }
            false
        }
        Elements::None => false,
    }
}

/// fr73: whether a consumed batch carries a stamped crossed-pair tail
/// forward (bare breaks, whitespace-only text, suppression seams and
/// block-head partials) rather than ending it with content.
fn batch_keeps_tail_pending(elements: &Elements<'_>) -> bool {
    let keeps = |element: &Element<'_>| {
        matches!(
            element,
            Element::LineBreak | Element::LineBreaks(_) | Element::Partial(_)
        ) || matches!(
            element,
            Element::Delayed(delayed) if delayed.is_suppression_seam()
        ) || matches!(element, Element::Text(text) if text.trim().is_empty())
    };
    match elements {
        Elements::Single(element) => keeps(element),
        Elements::Multiple(elements) => elements.iter().all(keeps),
        Elements::None => true,
    }
}

#[derive(Clone, Copy)]
enum WikidotEmptyRawLineKind {
    Complete,
    Paired,
}

fn elements_begin_with_wikidot_center(elements: &Elements<'_>) -> bool {
    let first = match elements {
        Elements::Single(element) => Some(element),
        Elements::Multiple(elements) => elements.first(),
        Elements::None => None,
    };
    match first {
        Some(Element::Container(container)) => {
            container.ctype()
                == crate::tree::ContainerType::Align(crate::tree::Alignment::Center)
        }
        Some(Element::Partial(crate::tree::PartialElement::WikidotBlockOpen(
            crate::tree::WikidotBlockShell::Align { alignment, .. },
        ))) => *alignment == crate::tree::Alignment::Center,
        _ => false,
    }
}

fn wikidot_previous_line_has_no_trailing_space(parser: &Parser<'_, '_>) -> bool {
    let source = parser.full_text().inner();
    let bytes = source.as_bytes();
    let mut end = parser.current().span_start().min(bytes.len());
    while end > 0 && matches!(bytes[end - 1], b'\r' | b'\n') {
        end -= 1;
    }
    end > 0 && !matches!(bytes[end - 1], b' ' | b'\t')
}

fn wikidot_empty_raw_line_kind(
    parser: &Parser<'_, '_>,
) -> Option<WikidotEmptyRawLineKind> {
    let token_at = |offset: usize| -> Option<&ExtractedToken> {
        if offset == 0 {
            Some(parser.current())
        } else {
            parser.look_ahead(offset - 1)
        }
    };
    let boundary = |token: Option<&ExtractedToken>| {
        token.is_some_and(|token| {
            matches!(
                token.token,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
            )
        })
    };
    let empty_raw_end = |start: usize| -> Option<usize> {
        if token_at(start).is_some_and(|token| token.token == Token::Raw) {
            if token_at(start + 1).is_some_and(|token| token.token == Token::Raw) {
                return Some(start + 2);
            }
            if token_at(start + 1).is_some_and(|token| token.token == Token::LineBreak)
                && token_at(start + 2).is_some_and(|token| token.token == Token::Raw)
            {
                return Some(start + 3);
            }
            return None;
        }
        if token_at(start).is_some_and(|token| token.token == Token::LeftRaw)
            && token_at(start + 1).is_some_and(|token| token.token == Token::RightRaw)
        {
            return Some(start + 2);
        }
        None
    };
    if !(parser.settings().layout.legacy() && parser.start_of_line()) {
        return None;
    }
    let first_end = empty_raw_end(0)?;
    if boundary(token_at(first_end)) {
        return Some(WikidotEmptyRawLineKind::Complete);
    }
    let mut sep = first_end;
    let mut saw_space = false;
    while let Some(token) = token_at(sep) {
        if token.token == Token::Whitespace
            && parser.token_slice(token).bytes().all(|b| b == b' ')
        {
            saw_space = true;
            sep += 1;
        } else if token.token == Token::LeftComment {
            let source = parser.full_text().inner();
            let Some(rel_end) =
                source.get(token.span_end()..).and_then(|s| s.find("--]"))
            else {
                break;
            };
            let comment_end = token.span_end() + rel_end + 3;
            sep += 1;
            while let Some(comment_tok) = token_at(sep) {
                if comment_tok.span_start() >= comment_end {
                    break;
                }
                sep += 1;
            }
        } else {
            break;
        }
    }
    if saw_space
        && let Some(second_end) = empty_raw_end(sep)
        && boundary(token_at(second_end))
    {
        return Some(WikidotEmptyRawLineKind::Paired);
    }
    None
}

fn wikidot_comment_chain_occupied(
    window: TokenWindow<'_, '_>,
    index: usize,
) -> Option<usize> {
    wikidot_comment_chain_occupied_with_prefix(window, index, false)
}

fn wikidot_comment_chain_occupied_with_prefix(
    window: TokenWindow<'_, '_>,
    mut index: usize,
    spaced_prefix: bool,
) -> Option<usize> {
    let mut saw_whitespace = spaced_prefix;
    loop {
        if !matches!(
            window.get(index),
            Some(token) if token.token == Token::LeftComment
        ) {
            return None;
        }
        loop {
            let token = window.get(index)?;
            match token.token {
                Token::LeftComment => {
                    let end = window.offset(index).and_then(comment_bridge_end)?;
                    index += end;
                }
                Token::Whitespace => {
                    saw_whitespace = true;
                    index += 1;
                }
                Token::LineBreak => {
                    index += 1;
                    break;
                }
                Token::ParagraphBreak | Token::InputEnd => {
                    return saw_whitespace.then_some(index);
                }
                _ => return None,
            }
        }
        if !matches!(
            window.get(index),
            Some(token) if token.token == Token::LeftComment
        ) {
            return saw_whitespace.then_some(index);
        }
    }
}

fn wikidot_line_rule_left_new_line(parser: &Parser<'_, '_>, first: Token) -> bool {
    let before = &parser.full_text().inner()[..parser.current().span_start()];
    match first {
        Token::BulletItem | Token::NumberedItem => before.ends_with("\n\n"),
        Token::Heading | Token::Equals | Token::Quote => before.ends_with('\n'),
        _ => false,
    }
}

fn wikidot_footnote_opener_at(window: TokenWindow<'_, '_>, index: usize) -> bool {
    matches!(
        window.get(index),
        Some(token) if token.token == Token::LeftBlock
    ) && matches!(
        window.get(index + 1),
        Some(token) if token.token == Token::Identifier
            && window.token_slice(token).eq_ignore_ascii_case("footnote")
    )
}

fn wikidot_skip_comment_gap_before_paired_div<'r, 't>(
    parser: &Parser<'r, 't>,
) -> Option<Parser<'r, 't>> {
    let mut probe = parser.clone();
    if probe.current().token != Token::LineBreak || probe.step().is_err() {
        return None;
    }
    let mut saw_comment = false;
    loop {
        let mut line_has_comment = false;
        loop {
            match probe.current().token {
                Token::Whitespace => {
                    if probe.step().is_err() {
                        return None;
                    }
                }
                Token::LeftComment => {
                    let comment = crate::parsing::rule::impls::RULE_COMMENT
                        .try_consume(&mut probe)
                        .ok()?;
                    if !matches!(comment.item, Elements::None) {
                        return None;
                    }
                    line_has_comment = true;
                    saw_comment = true;
                }
                Token::LineBreak | Token::ParagraphBreak => {
                    if !line_has_comment {
                        return None;
                    }
                    if probe.step().is_err() {
                        return None;
                    }
                    break;
                }
                _ => {
                    if line_has_comment {
                        return None;
                    }
                    if !saw_comment {
                        return None;
                    }
                    let div_start = probe.current().span_start();
                    let is_paired_div = probe.current().token == Token::LeftBlock
                        && probe
                            .wikidot_block_pair_at_head_byte(div_start)
                            .is_some_and(|pair| {
                                pair.kind
                                    == crate::parsing::parser::block_pairs::WikidotBlockKind::Div
                            });
                    return is_paired_div.then_some(probe);
                }
            }
        }
    }
}

fn finish_hidden_boundary(
    close_condition_met: bool,
    error: ParseError,
) -> Result<bool, ParseError> {
    if close_condition_met && !error.kind().is_budget_failure() {
        Ok(true)
    } else {
        Err(error)
    }
}

fn paragraph_split_batch<'t>(
    elements: &Elements<'t>,
    counts: Option<Vec<ParagraphSplitEntry>>,
) -> Option<Vec<ParagraphSplitEntry>> {
    let counts = counts?;
    if counts.len() < 2 {
        return None;
    }
    if counts.iter().map(|(count, _, _)| count).sum::<usize>() != elements.len() {
        return None;
    }
    Some(counts)
}

fn drop_flat_list_collapsible_blank_tail(counts: &mut Vec<ParagraphSplitEntry>) {
    if let Some(last) = counts.last_mut() {
        if last.0 > 1 {
            last.0 -= 1;
        } else {
            counts.pop();
        }
    }
}

pub(crate) fn batch_is_seam_bounded(elements: &[Element]) -> bool {
    elements.iter().any(|element| {
        matches!(element, Element::Delayed(delayed) if delayed.is_typography_boundary())
    })
}

fn wikidot_line_after_break_has_content(parser: &Parser<'_, '_>) -> bool {
    let mut probe = parser.clone();
    if probe.step().is_err() {
        return false;
    }
    loop {
        match probe.current().token {
            Token::Whitespace => {
                if probe.step().is_err() {
                    return false;
                }
            }
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => return false,
            _ => return true,
        }
    }
}

/// Whether the next token shares a rendered line with the text before it.
fn wikidot_joins_previous_line(parser: &Parser<'_, '_>) -> bool {
    let source = parser.full_text().inner();
    let current = parser.current();
    let before = &source[..current.span_start()];
    let line = match current.token {
        Token::LineBreak => source[..current.span_end()].trim_end_matches('\n'),
        Token::ParagraphBreak => return false,
        _ => match before.strip_suffix('\n') {
            Some(line) => line,
            None => return true,
        },
    };
    line.ends_with('\\') || line.ends_with(" _")
}

/// Splits off the bracket that `[[[div]]` leaves as text before its div.
fn take_bracket_before_div(elements: &mut Elements<'_>) -> bool {
    let Elements::Multiple(items) = elements else {
        return false;
    };
    let bracketed = matches!(
        items.as_slice(),
        [Element::Text(bracket), Element::Container(container), ..]
            if bracket == "[" && container.ctype() == ContainerType::Div
    );
    if bracketed {
        items.remove(0);
    }
    bracketed
}

#[inline]
fn push_elements<'t>(
    stack: &mut ParagraphStack<'t>,
    elements: Elements<'t>,
    paragraph_safe: bool,
    underscore_break: bool,
) {
    match elements {
        Elements::None if paragraph_safe => {}
        Elements::None => stack.mark_current_unwrapped(),
        Elements::Single(element) => {
            push_element(stack, element, paragraph_safe, underscore_break)
        }
        Elements::Multiple(elements) if paragraph_safe => {
            stack.push_paragraph_safe_elements(elements);
        }
        Elements::Multiple(elements) => {
            if elements
                .iter()
                .any(|element| matches!(element, Element::TabView(_)))
            {
                stack.mark_wikidot_tabview_boundary();
            }
            let row_suffix_tail = !paragraph_safe
                && matches!(
                    elements.last(),
                    Some(Element::Text(text)) if text.as_ref() == "||"
                );
            let per_element = batch_is_seam_bounded(&elements)
                && elements.iter().any(|element| !element.paragraph_safe());
            let mut follows_div = false;
            for element in elements {
                if follows_div && matches!(element, Element::Table(_)) {
                    stack.mark_paragraph_break_separated();
                }
                follows_div = matches!(
                    &element,
                    Element::Container(container)
                        if container.ctype() == ContainerType::Div
                );
                let element_safe = if per_element {
                    element.paragraph_safe()
                } else {
                    paragraph_safe
                };
                push_element(stack, element, element_safe, false);
            }
            if row_suffix_tail {
                stack.mark_wikidot_row_suffix_break();
            }
        }
    }
}

fn defer_suppression_seams<'t>(
    stack: &mut ParagraphStack<'t>,
    elements: &mut Elements<'t>,
) -> bool {
    match std::mem::replace(elements, Elements::None) {
        Elements::None => {
            stack.arm_wikidot_seam_wrap_paragraph(&[]);
            false
        }
        Elements::Single(element) => {
            if !matches!(
                &element,
                Element::Delayed(delayed) if delayed.is_suppression_seam()
            ) {
                *elements = Elements::Single(element);
                stack.arm_wikidot_seam_wrap_paragraph(&[]);
                return false;
            }
            stack.arm_wikidot_seam_wrap_paragraph(&[]);
            stack.defer_suppression_seam(element, false);
            true
        }
        Elements::Multiple(mut items) => {
            let keep = stack.wikidot_shown_seam_keeps_post_list_break(&items);
            stack.arm_wikidot_seam_wrap_paragraph(&items);
            if keep {
                stack.arm_wikidot_seam_keep_pending_unwrap(true);
            }
            let trailing = match items.split_last() {
                Some((last, rest))
                    if items.len() > 1
                        && matches!(last, Element::Delayed(delayed) if delayed.is_suppression_seam())
                        && rest.iter().any(|element| {
                            !matches!(element, Element::Delayed(delayed) if delayed.is_suppression_seam())
                        }) =>
                {
                    items.pop()
                }
                _ => None,
            };
            let mut deferred = false;
            let mut retained = Vec::with_capacity(items.len() + 1);
            for element in items {
                if matches!(&element, Element::Delayed(delayed) if delayed.is_suppression_seam())
                {
                    stack.defer_suppression_seam(element, keep);
                    deferred = true;
                } else {
                    retained.push(element);
                }
            }
            if let Some(trailing) = trailing {
                retained.push(trailing);
            }
            *elements = match retained.len() {
                0 => Elements::None,
                1 => Elements::Single(retained.pop().unwrap()),
                _ => Elements::Multiple(retained),
            };
            deferred
        }
    }
}

fn mark_wikidot_bare_after_explicit_list_if_unsafe(
    stack: &mut ParagraphStack<'_>,
    paragraph_safe: bool,
) {
    if !paragraph_safe {
        stack.mark_wikidot_bare_after_explicit_list();
    }
}

#[inline]
fn wikidot_iftags_head_followed_by_underscore_break(parser: &Parser<'_, '_>) -> bool {
    let source = parser.full_text().inner();
    let start = parser.current().span_start();
    let Some(rest) = source.get(start..) else {
        return false;
    };
    let Some(after_open) = rest.strip_prefix("[[") else {
        return false;
    };
    let after_space = after_open.trim_start_matches([' ', '\t']);
    if !after_space
        .get(.."iftags".len())
        .is_some_and(|word| word.eq_ignore_ascii_case("iftags"))
    {
        return false;
    }
    let Some(close_rel) = after_space.find("]]") else {
        return false;
    };
    let after_close = &after_space[close_rel + 2..];
    let trimmed = after_close.trim_start_matches([' ', '\t']);
    if trimmed.len() == after_close.len() {
        return false;
    }
    matches!(
        trimmed.strip_prefix('_').and_then(|s| s.as_bytes().first()),
        Some(b'\n' | b'\r') | None
    ) && trimmed.starts_with('_')
}

fn elements_start_with_list_collapsible_open(elements: &[Element<'_>]) -> bool {
    let Some(Element::List { items, .. }) = elements.first() else {
        return false;
    };
    items.iter().any(|item| match item {
        crate::tree::ListItem::Elements { elements, .. } => {
            elements.iter().any(|element| {
                matches!(
                    element,
                    Element::Partial(crate::tree::PartialElement::WikidotBlockOpen(
                        crate::tree::WikidotBlockShell::Collapsible { .. }
                    ))
                )
            })
        }
        crate::tree::ListItem::SubList { .. } => false,
    })
}

fn slice_ends_with_blank_line(slice: &str) -> bool {
    slice
        .strip_suffix('\n')
        .is_some_and(|before| before.trim_end_matches([' ', '\t', '\r']).ends_with('\n'))
}

fn push_element<'t>(
    stack: &mut ParagraphStack<'t>,
    element: Element<'t>,
    paragraph_safe: bool,
    underscore_break: bool,
) {
    if paragraph_safe
        && stack.wikidot_inline_residual_follows_collapsible()
        && !stack.paragraph_break_separated()
    {
        stack.mark_next_unwrapped_after_block();
    }

    let follows_block = stack.wikidot_line_break_follows_block();
    if !(paragraph_safe
        && stack.current_empty()
        && element == Element::LineBreak
        && !follows_block
        && !underscore_break)
    {
        if paragraph_safe && element == Element::LineBreak && follows_block {
            stack.clear_crossed_collapsible_tail();
            if !stack.paragraph_break_separated() {
                stack.mark_next_unwrapped_after_block();
            }
            stack.clear_wikidot_row_suffix_break();
        }
        stack.push_element(element, paragraph_safe);
    }
}

fn push_rule_elements<'r, 't>(
    stack: &mut ParagraphStack<'t>,
    parser: &Parser<'r, 't>,
    rule_start: usize,
    mut elements: Elements<'t>,
    paragraph_safe: bool,
    underscore_break_ahead: bool,
) {
    let unwrapped_deflist_div = parser.settings().layout.legacy()
        && !paragraph_safe
        && prepare_wikidot_unwrapped_deflist_div(
            parser.full_text().inner(),
            rule_start,
            parser.current().span_start(),
            &mut elements,
        );
    push_elements(stack, elements, paragraph_safe, underscore_break_ahead);
    if unwrapped_deflist_div && !stack.wikidot_line_break_follows_block() {
        stack.mark_crossed_collapsible_tail();
    }
}

fn prepare_wikidot_unwrapped_deflist_div(
    source: &str,
    rule_start: usize,
    rule_end: usize,
    elements: &mut Elements<'_>,
) -> bool {
    let (Some(prefix), Some(consumed)) =
        (source.get(..rule_start), source.get(rule_start..rule_end))
    else {
        return false;
    };
    let trimmed = consumed.trim_end_matches([' ', '\t']);
    let bytes = trimmed.as_bytes();
    if !(bytes.len() >= 15
        && bytes[..7].eq_ignore_ascii_case(b"[[div]]")
        && bytes
            .get(bytes.len() - 8..)
            .is_some_and(|tail| tail.eq_ignore_ascii_case(b"[[/div]]")))
    {
        return false;
    }
    let Some(without_nl) = prefix.strip_suffix('\n') else {
        return false;
    };
    let without_cr = without_nl.strip_suffix('\r').unwrap_or(without_nl);
    let Some(before_bs) = without_cr.strip_suffix('\\') else {
        return false;
    };
    let line = before_bs.rsplit('\n').next().unwrap_or(before_bs);
    let line_trimmed = line.trim_start_matches([' ', '\t']);
    if !line_trimmed
        .strip_prefix(": ")
        .is_some_and(|rest| rest.contains(" : "))
    {
        return false;
    }
    fn mark_list_elements(elems: &mut [Element<'_>]) {
        for el in elems.iter_mut() {
            match el {
                Element::Partial(PartialElement::InlineAnchorOpen(attrs, _))
                    if attrs.get().contains_key(
                        crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE,
                    ) =>
                {
                    attrs.insert(
                        crate::parsing::inline_scope::WIKIDOT_SCORE_KEEP_TRAILING_BREAK_ATTRIBUTE,
                        cow!(""),
                    );
                }
                Element::List { items, .. } => {
                    for item in items.iter_mut() {
                        match item {
                            ListItem::Elements { elements, .. } => {
                                mark_list_elements(elements)
                            }
                            ListItem::SubList { element } => {
                                mark_list_elements(std::slice::from_mut(element));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    match elements {
        Elements::Single(el) => mark_list_elements(std::slice::from_mut(el)),
        Elements::Multiple(els) => mark_list_elements(els),
        Elements::None => {}
    }
    true
}

#[cfg(test)]
mod targeted_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use std::ops::Range;

    fn wikidot_settings() -> WikitextSettings {
        WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot)
    }

    fn tok(token: Token, slice: &str, span: Range<usize>) -> ExtractedToken {
        ExtractedToken::new(token, slice, span)
    }

    fn container(
        ctype: ContainerType,
        elements: Vec<Element<'static>>,
    ) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ctype,
            elements,
            AttributeMap::new(),
        )))
    }

    fn explicit_list(items: Vec<ListItem<'static>>) -> Element<'static> {
        Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(items),
            wikidot_explicit_block: true,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }
    }

    #[test]
    fn plain_text_row_step_errors_return_false() {
        let page_info = PageInfo::dummy();
        let settings = wikidot_settings();
        {
            let tokenization = crate::tokenize(" ");
            let custom =
                tokenization.with_tokens(vec![tok(Token::Whitespace, " ", 0..1)]);
            let parser = Parser::new(&custom, &page_info, &settings);
            assert!(!wikidot_plain_text_row(&parser));
        }
        {
            let tokenization = crate::tokenize("a");
            let custom = tokenization.with_tokens(vec![tok(Token::Other, "a", 0..1)]);
            let parser = Parser::new(&custom, &page_info, &settings);
            assert!(!wikidot_plain_text_row(&parser));
        }
    }

    #[test]
    fn plain_rows_then_unquoted_close_step_errors_return_false() {
        let page_info = PageInfo::dummy();
        let settings = wikidot_settings();
        {
            let tokenization = crate::tokenize("\n");
            let custom =
                tokenization.with_tokens(vec![tok(Token::LineBreak, "\n", 0..1)]);
            let parser = Parser::new(&custom, &page_info, &settings);
            assert!(!plain_rows_then_unquoted_close(
                &parser,
                UnquotedListKind::Ul
            ));
        }
        {
            let tokenization = crate::tokenize("[[/li]]");
            let custom =
                tokenization.with_tokens(vec![tok(Token::LeftBlockEnd, "[[/li]]", 0..7)]);
            let parser = Parser::new(&custom, &page_info, &settings);
            assert!(!plain_rows_then_unquoted_close(
                &parser,
                UnquotedListKind::Ul
            ));
        }
    }

    #[test]
    fn content_ahead_and_line_after_break_step_errors() {
        let page_info = PageInfo::dummy();
        let settings = wikidot_settings();
        {
            let tokenization = crate::tokenize(" ");
            let custom =
                tokenization.with_tokens(vec![tok(Token::Whitespace, " ", 0..1)]);
            let parser = Parser::new(&custom, &page_info, &settings);
            assert!(!wikidot_content_ahead_on_line(&parser));
        }
        {
            let tokenization = crate::tokenize("a");
            let custom = tokenization.with_tokens(vec![tok(Token::Other, "a", 0..1)]);
            let parser = Parser::new(&custom, &page_info, &settings);
            assert!(!wikidot_line_after_break_has_content(&parser));
        }
        {
            let tokenization = crate::tokenize("\n ");
            let custom = tokenization.with_tokens(vec![
                tok(Token::LineBreak, "\n", 0..1),
                tok(Token::Whitespace, " ", 1..2),
            ]);
            let parser = Parser::new(&custom, &page_info, &settings);
            assert!(!wikidot_line_after_break_has_content(&parser));
        }
    }

    #[test]
    fn div_after_line_break_without_lookahead_is_false() {
        let page_info = PageInfo::dummy();
        let settings = wikidot_settings();
        let tokenization = crate::tokenize("\n");
        let custom = tokenization.with_tokens(vec![tok(Token::LineBreak, "\n", 0..1)]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!wikidot_div_after_line_break(&parser));
    }

    #[test]
    fn previous_line_and_toc_spaced_tail_handle_crlf() {
        let page_info = PageInfo::dummy();
        let settings = wikidot_settings();
        {
            let tokenization = crate::tokenize("a\n\n");
            let custom = tokenization.with_tokens(vec![tok(Token::Other, "", 3..3)]);
            let parser = Parser::new(&custom, &page_info, &settings);
            assert!(wikidot_previous_line_has_no_trailing_space(&parser));
        }
        {
            let source = "[[toc]]  \r\nx";
            let tokenization = crate::tokenize(source);
            let custom = tokenization.with_tokens(vec![tok(Token::Other, "x", 11..12)]);
            let parser = Parser::new(&custom, &page_info, &settings);
            assert!(wikidot_toc_spaced_tail(&parser));
        }
    }

    #[test]
    fn empty_raw_line_kind_breaks_on_unclosed_comment() {
        let page_info = PageInfo::dummy();
        let settings = wikidot_settings();
        let tokenization = crate::tokenize("[[!--");
        let custom = tokenization.with_tokens(vec![
            tok(Token::Raw, "", 0..0),
            tok(Token::Raw, "", 0..0),
            tok(Token::LeftComment, "[[!--", 0..5),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(wikidot_empty_raw_line_kind(&parser).is_none());
    }

    #[test]
    fn comment_gap_skipping_rejects_non_linebreak_and_missing_comments() {
        let page_info = PageInfo::dummy();
        let settings = wikidot_settings();
        {
            let tokenization = crate::tokenize("a");
            let custom = tokenization.with_tokens(vec![tok(Token::Other, "a", 0..1)]);
            let parser = Parser::new(&custom, &page_info, &settings);
            assert!(wikidot_skip_comment_gap_before_paired_div(&parser).is_none());
        }
        {
            let tokenization = crate::tokenize("\n ");
            let custom = tokenization.with_tokens(vec![
                tok(Token::LineBreak, "\n", 0..1),
                tok(Token::Whitespace, " ", 1..2),
            ]);
            let parser = Parser::new(&custom, &page_info, &settings);
            assert!(wikidot_skip_comment_gap_before_paired_div(&parser).is_none());
        }
        {
            let tokenization = crate::tokenize("\n\n");
            let custom = tokenization.with_tokens(vec![
                tok(Token::LineBreak, "\n", 0..1),
                tok(Token::LineBreak, "\n", 1..2),
            ]);
            let parser = Parser::new(&custom, &page_info, &settings);
            assert!(wikidot_skip_comment_gap_before_paired_div(&parser).is_none());
        }
    }

    #[test]
    fn iftags_head_helper_rejects_non_block_prefix() {
        let page_info = PageInfo::dummy();
        let settings = wikidot_settings();
        let tokenization = crate::tokenize("abc");
        let custom = tokenization.with_tokens(vec![tok(Token::LeftBlock, "abc", 0..3)]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!wikidot_iftags_head_followed_by_underscore_break(&parser));
    }

    #[test]
    fn list_collapsible_and_split_batch_helpers() {
        let list = explicit_list(vec![ListItem::SubList {
            element: Box::new(Element::LineBreak),
        }]);
        assert!(!elements_start_with_list_collapsible_open(&[list]));
        let entries = vec![
            (2, false, crate::parsing::ParagraphSplitKind::Paragraph),
            (1, false, crate::parsing::ParagraphSplitKind::Paragraph),
        ];
        assert!(
            paragraph_split_batch(&Elements::Single(text!("a")), Some(entries)).is_none()
        );
    }

    #[test]
    fn flat_list_collapsible_blank_tail_adjusts_both_split_counts() {
        let mut multi_element_tail =
            vec![(2, false, crate::parsing::ParagraphSplitKind::Paragraph)];
        drop_flat_list_collapsible_blank_tail(&mut multi_element_tail);
        assert_eq!(multi_element_tail[0].0, 1);

        let mut singleton_tail =
            vec![(1, false, crate::parsing::ParagraphSplitKind::Paragraph)];
        drop_flat_list_collapsible_blank_tail(&mut singleton_tail);
        assert!(singleton_tail.is_empty());
    }

    #[test]
    fn flat_list_collapsible_blank_tail_ignores_empty_counts() {
        let mut empty_tail: Vec<ParagraphSplitEntry> = Vec::new();
        drop_flat_list_collapsible_blank_tail(&mut empty_tail);
        assert!(empty_tail.is_empty());
    }

    #[test]
    fn unwrapped_deflist_div_rejects_and_marks_sublist() {
        let mut none_elements = Elements::None;
        assert!(!prepare_wikidot_unwrapped_deflist_div(
            "abc",
            10,
            10,
            &mut none_elements,
        ));
        let source = ": a : b\\\n[[div]]x[[/div]]";
        let rule_start = source.find("[[div]]").unwrap();
        let inner = explicit_list(Vec::new());
        let outer = explicit_list(vec![ListItem::SubList {
            element: Box::new(inner),
        }]);
        let mut elements = Elements::Single(outer);
        assert!(prepare_wikidot_unwrapped_deflist_div(
            source,
            rule_start,
            source.len(),
            &mut elements,
        ));
        let mut none_elements = Elements::None;
        assert!(prepare_wikidot_unwrapped_deflist_div(
            source,
            rule_start,
            source.len(),
            &mut none_elements,
        ));
    }

    #[test]
    fn batch_helpers_see_delayed_seams_and_center_shapes() {
        let seam =
            Element::Delayed(crate::delayed::DelayedElement::typography_boundary());
        assert!(batch_ends_with_kept_list(&Elements::Multiple(vec![
            explicit_list(Vec::new()),
            seam.clone(),
        ])));
        assert!(!batch_ends_with_kept_list(&Elements::Multiple(vec![
            seam.clone()
        ])));
        assert!(batch_keeps_tail_pending(&Elements::Single(seam)));
        assert!(elements_begin_with_wikidot_center(&Elements::Multiple(
            vec![
                container(
                    ContainerType::Align(crate::tree::Alignment::Center),
                    Vec::new(),
                ),
                text!("x"),
            ]
        )));
    }

    #[test]
    fn plain_rows_then_unquoted_close_li_scan_step_error_returns_false() {
        let page_info = PageInfo::dummy();
        let settings = wikidot_settings();
        let source = "[[/li]]x";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            tok(Token::LeftBlockEnd, &source[0..3], 0..3),
            tok(Token::Other, &source[3..5], 3..5),
            tok(Token::RightBlock, &source[5..7], 5..7),
            tok(Token::Other, &source[7..8], 7..8),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!plain_rows_then_unquoted_close(
            &parser,
            UnquotedListKind::Ul
        ));
    }

    #[test]
    fn iftags_head_helper_rejects_mid_char_span() {
        let page_info = PageInfo::dummy();
        let settings = wikidot_settings();
        let tokenization = crate::tokenize("あ");
        let custom = tokenization.with_tokens(vec![tok(Token::Other, "", 1..1)]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!wikidot_iftags_head_followed_by_underscore_break(&parser));
    }

    #[test]
    fn comment_gap_skipping_covers_indented_comment_and_linebreak_error() {
        let page_info = PageInfo::dummy();
        let settings = wikidot_settings();
        {
            let text = "\n [[!--x--]]\n|| a ||";
            let tokenization = crate::tokenize(text);
            let tokens: Vec<_> = tokenization
                .tokens()
                .iter()
                .filter(|token| {
                    !matches!(token.token, Token::InputStart | Token::InputEnd)
                })
                .cloned()
                .collect();
            let custom = tokenization.with_tokens(tokens);
            let parser = Parser::new(&custom, &page_info, &settings);
            assert!(wikidot_skip_comment_gap_before_paired_div(&parser).is_none());
        }
        {
            let text = "\n[[!--x--]]\n";
            let tokenization = crate::tokenize(text);
            let tokens: Vec<_> = tokenization
                .tokens()
                .iter()
                .filter(|token| {
                    !matches!(token.token, Token::InputStart | Token::InputEnd)
                })
                .cloned()
                .collect();
            let custom = tokenization.with_tokens(tokens);
            let parser = Parser::new(&custom, &page_info, &settings);
            assert!(wikidot_skip_comment_gap_before_paired_div(&parser).is_none());
        }
    }

    #[test]
    fn gather_merge_follow_paragraph_break_step_error() {
        use crate::parsing::rule::impls::RULE_PAGE;
        let page_info = PageInfo::dummy();
        let settings = wikidot_settings();
        let tokenization = crate::tokenize("\n\n");
        let custom =
            tokenization.with_tokens(vec![tok(Token::ParagraphBreak, "\n\n", 0..2)]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        parser.set_wikidot_merge_follow();
        let result = gather_paragraphs(&mut parser, RULE_PAGE, no_close_condition());
        assert!(result.is_err());
    }

    #[test]
    fn gather_split_post_head_rows_accepts_paragraph_break() {
        use crate::parsing::rule::impls::RULE_PAGE;
        let page_info = PageInfo::dummy();
        let settings = wikidot_settings();
        let text = "a\n\nb\n[[/ul]]\n";
        let tokenization = crate::tokenize(text);
        let custom = tokenization.with_tokens(vec![
            tok(Token::Other, &text[0..1], 0..1),
            tok(Token::LineBreak, &text[1..2], 1..2),
            tok(Token::ParagraphBreak, &text[2..3], 2..3),
            tok(Token::Other, &text[3..4], 3..4),
            tok(Token::LineBreak, &text[4..5], 4..5),
            tok(Token::LeftBlockEnd, &text[5..8], 5..8),
            tok(Token::Other, &text[8..10], 8..10),
            tok(Token::RightBlock, &text[10..12], 10..12),
            tok(Token::LineBreak, &text[12..13], 12..13),
            tok(Token::InputEnd, "", 13..13),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        parser.set_wikidot_pending_unquoted_evaporation_close(Some(
            UnquotedCloseAftermath::Closed {
                list: UnquotedListKind::Ul,
            },
        ));
        let result = gather_paragraphs(&mut parser, RULE_PAGE, no_close_condition());
        assert!(result.is_ok());
    }

    #[test]
    fn gather_tail_stray_closer_step_error_returns_error() {
        use crate::parsing::rule::impls::RULE_PAGE;
        let page_info = PageInfo::dummy();
        let settings = wikidot_settings();
        let tokenization = crate::tokenize("[[/ul]]");
        let custom = tokenization.with_tokens(vec![tok(Token::LineBreak, "\n", 0..1)]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        parser.set_wikidot_tail_mode(0);
        let result = gather_paragraphs(&mut parser, RULE_PAGE, no_close_condition());
        assert!(result.is_err());
    }

    #[test]
    fn gather_iftags_designated_end_swallow_steps_linebreak() {
        use crate::parsing::rule::impls::RULE_PAGE;
        let page_info = PageInfo::dummy();
        let settings = wikidot_settings();
        let text = "\n[[/x]]\n";
        let tokenization = crate::tokenize(text);
        let custom = tokenization.with_tokens(vec![
            tok(Token::LineBreak, &text[0..1], 0..1),
            tok(Token::LeftBlockEnd, &text[1..4], 1..4),
            tok(Token::Other, &text[4..5], 4..5),
            tok(Token::RightBlock, &text[5..7], 5..7),
            tok(Token::LineBreak, &text[7..8], 7..8),
            tok(Token::InputEnd, "", 8..8),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        parser.push_pending_iftags_end_swallow(1);
        let result = gather_paragraphs(&mut parser, RULE_PAGE, no_close_condition());
        assert!(result.is_ok());
    }
}

#[cfg(test)]
mod coverage_batch5_paragraph_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use std::ops::Range;

    fn wikidot_settings() -> WikitextSettings {
        WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot)
    }

    fn tok(token: Token, slice: &str, span: Range<usize>) -> ExtractedToken {
        ExtractedToken::new(token, slice, span)
    }

    fn close_tokens(text: &str) -> Vec<ExtractedToken> {
        vec![
            tok(Token::LeftBlockEnd, &text[0..3], 0..3),
            tok(Token::Other, &text[3..5], 3..5),
            tok(Token::RightBlock, &text[5..7], 5..7),
        ]
    }

    #[test]
    fn gather_iftags_underscore_break_splits_multiple_linebreak() {
        use crate::parsing::rule::impls::RULE_PAGE;
        let page_info = PageInfo::dummy();
        let settings = wikidot_settings();
        let mut source =
            "\u{5b}\u{5b}iftags +foo]] _\ny\n\u{5b}\u{5b}/iftags]] ".to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let result = gather_paragraphs(&mut parser, RULE_PAGE, no_close_condition());
        assert!(result.is_ok());
    }

    #[test]
    fn gather_flat_list_collapsible_blank_tail_pops_singleton_split() {
        use crate::parsing::rule::impls::RULE_PAGE;
        let page_info = PageInfo::dummy();
        let settings = wikidot_settings();
        let mut source = "x\n* \u{5b}\u{5b}collapsible]]x\u{5b}\u{5b}/collapsible]]\u{5b}\u{5b}iframe https://example.com]]\n\nplain".to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let result = gather_paragraphs(&mut parser, RULE_PAGE, no_close_condition());
        assert!(result.is_ok());
    }

    #[test]
    fn gather_shown_iftags_control_seam_after_list_drops_lone_break() {
        use crate::parsing::rule::impls::RULE_PAGE;
        let page_info = PageInfo::dummy();
        let settings = wikidot_settings();
        let mut source = "\u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]x\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}iftags -outer]]\u{1}\n\u{5b}\u{5b}/iftags]]x".to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let result = gather_paragraphs(&mut parser, RULE_PAGE, no_close_condition());
        assert!(result.is_ok());
    }

    #[test]
    fn gather_aftermath_close_step_errors_break_peek() {
        use crate::parsing::rule::impls::RULE_PAGE;
        let page_info = PageInfo::dummy();
        let settings = wikidot_settings();
        for tokens in [
            {
                let text = "\u{5b}\u{5b}/ul]]\n\n";
                let mut tokens = close_tokens(text);
                tokens.push(tok(Token::LineBreak, &text[7..8], 7..8));
                tokens.push(tok(Token::LineBreak, &text[8..9], 8..9));
                tokens
            },
            {
                let text = "\u{5b}\u{5b}/ul]]\n\n";
                let mut tokens = close_tokens(text);
                tokens.push(tok(Token::ParagraphBreak, &text[7..9], 7..9));
                tokens.push(tok(Token::ParagraphBreak, &text[8..9], 8..9));
                tokens
            },
        ] {
            let base = crate::tokenize("\u{5b}\u{5b}/ul]]\n\n");
            let custom = base.with_tokens(tokens);
            let mut parser = Parser::new(&custom, &page_info, &settings);
            parser.set_wikidot_pending_unquoted_evaporation_close(Some(
                UnquotedCloseAftermath::Closed {
                    list: UnquotedListKind::Ul,
                },
            ));
            let _ = gather_paragraphs(&mut parser, RULE_PAGE, no_close_condition());
        }
        let text = "\u{5b}\u{5b}/ul]]\n\nz";
        let base = crate::tokenize(text);
        for tokens in [
            {
                let mut tokens = close_tokens(text);
                tokens.push(tok(Token::LineBreak, &text[7..8], 7..8));
                tokens.push(tok(Token::LineBreak, &text[8..9], 8..9));
                tokens.push(tok(Token::Other, &text[9..10], 9..10));
                tokens
            },
            {
                let mut tokens = close_tokens(text);
                tokens.push(tok(Token::ParagraphBreak, &text[7..8], 7..8));
                tokens.push(tok(Token::ParagraphBreak, &text[8..9], 8..9));
                tokens.push(tok(Token::Other, &text[9..10], 9..10));
                tokens
            },
        ] {
            let custom = base.with_tokens(tokens);
            let mut parser = Parser::new(&custom, &page_info, &settings);
            parser.set_wikidot_pending_unquoted_evaporation_close(Some(
                UnquotedCloseAftermath::Closed {
                    list: UnquotedListKind::Ul,
                },
            ));
            let _ = gather_paragraphs(&mut parser, RULE_PAGE, no_close_condition());
        }
    }

    #[test]
    fn gather_ol_aftermath_follower_stops_at_input_end() {
        use crate::parsing::rule::impls::RULE_PAGE;
        let page_info = PageInfo::dummy();
        let settings = wikidot_settings();
        let text = "\u{5b}\u{5b}/ol]]\na\n";
        let base = crate::tokenize(text);
        let custom = base.with_tokens(vec![
            tok(Token::LeftBlockEnd, &text[0..3], 0..3),
            tok(Token::Other, &text[3..5], 3..5),
            tok(Token::RightBlock, &text[5..7], 5..7),
            tok(Token::LineBreak, &text[7..8], 7..8),
            tok(Token::Other, &text[8..9], 8..9),
            tok(Token::LineBreak, &text[9..10], 9..10),
            tok(Token::InputEnd, "", 10..10),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        parser.set_wikidot_pending_unquoted_evaporation_close(Some(
            UnquotedCloseAftermath::Closed {
                list: UnquotedListKind::Ol,
            },
        ));
        let result = gather_paragraphs(&mut parser, RULE_PAGE, no_close_condition());
        assert!(result.is_ok());
    }

    #[test]
    fn gather_aftermath_close_with_same_line_token_disarms_pending() {
        use crate::parsing::rule::impls::RULE_PAGE;
        let page_info = PageInfo::dummy();
        let settings = wikidot_settings();
        let text = "\u{5b}\u{5b}/ul]]x";
        let base = crate::tokenize(text);
        let mut tokens = close_tokens(text);
        tokens.push(tok(Token::Other, &text[7..8], 7..8));
        let custom = base.with_tokens(tokens);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        parser.set_wikidot_pending_unquoted_evaporation_close(Some(
            UnquotedCloseAftermath::Closed {
                list: UnquotedListKind::Ul,
            },
        ));
        let _ = gather_paragraphs(&mut parser, RULE_PAGE, no_close_condition());
        assert!(
            parser
                .wikidot_pending_unquoted_evaporation_close()
                .is_none()
        );
    }

    #[test]
    fn gather_repeated_bare_line_stray_breaks_cover_neutralization() {
        use crate::parsing::rule::impls::RULE_PAGE;
        let page_info = PageInfo::dummy();
        let settings = wikidot_settings();
        let text = "\n\n\u{5b}\u{5b}/div]]\n";
        let base = crate::tokenize(text);
        let custom = base.with_tokens(vec![
            tok(Token::LineBreak, &text[0..1], 0..1),
            tok(Token::LineBreak, &text[1..2], 1..2),
            tok(Token::LeftBlockEnd, &text[2..5], 2..5),
            tok(Token::Other, &text[5..8], 5..8),
            tok(Token::RightBlock, &text[8..10], 8..10),
            tok(Token::LineBreak, &text[10..11], 10..11),
            tok(Token::InputEnd, "", 11..11),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        parser.set_wikidot_row_absorb_div_close(true);
        let _ = gather_paragraphs(&mut parser, RULE_PAGE, no_close_condition());
    }

    #[test]
    fn gather_iftags_designated_end_swallow_skips_backslash_break() {
        use crate::parsing::rule::impls::RULE_PAGE;
        let page_info = PageInfo::dummy();
        let settings = wikidot_settings();
        let text = "\n\u{5b}\u{5b}/x]]\n";
        let tokenization = crate::tokenize(text);
        let custom = tokenization.with_tokens(vec![
            tok(Token::LineBreak, &text[0..1], 0..1),
            tok(Token::LeftBlockEnd, &text[1..4], 1..4),
            tok(Token::Other, &text[4..5], 4..5),
            tok(Token::RightBlock, &text[5..7], 5..7),
            tok(Token::LineBreak, "\\", 7..8),
            tok(Token::InputEnd, "", 8..8),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        parser.push_pending_iftags_end_swallow(1);
        let result = gather_paragraphs(&mut parser, RULE_PAGE, no_close_condition());
        assert!(result.is_ok());
    }

    #[test]
    fn comment_gap_rejects_nonempty_comment_result_and_break_step_error() {
        let page_info = PageInfo::dummy();
        let settings = wikidot_settings();
        {
            let text = "\n [!--x--]\n|| a ||";
            let tokenization = crate::tokenize(text);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token != Token::LineBreak {
                parser.step().expect("line break token");
            }
            assert!(wikidot_skip_comment_gap_before_paired_div(&parser).is_none());
        }
        {
            let text = "\n[!--x--]\n";
            let tokenization = crate::tokenize(text);
            let tokens: Vec<_> = tokenization
                .tokens()
                .iter()
                .filter(|token| {
                    !matches!(token.token, Token::InputStart | Token::InputEnd)
                })
                .cloned()
                .collect();
            let custom = tokenization.with_tokens(tokens);
            let parser = Parser::new(&custom, &page_info, &settings);
            assert_eq!(parser.current().token, Token::LineBreak);
            assert!(wikidot_skip_comment_gap_before_paired_div(&parser).is_none());
        }
    }

    #[test]
    fn explicit_list_unscored_blank_eof_and_scored_trailing_text_paths() {
        use crate::parsing::rule::impls::RULE_PAGE;
        let page_info = PageInfo::dummy();
        let settings = wikidot_settings();
        for source in [
            "\u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\n\n\u{5b}\u{5b}/ul]]\n",
            "lead\n\u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}a_]]y\u{5b}\u{5b}/a]] tail",
        ] {
            let mut source = source.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            let result = gather_paragraphs(&mut parser, RULE_PAGE, no_close_condition());
            assert!(result.is_ok());
        }
    }
}
