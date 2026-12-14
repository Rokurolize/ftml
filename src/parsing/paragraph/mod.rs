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

mod stack;
#[cfg(test)]
mod stack_orders;

pub use self::stack::ParagraphStack;
pub(crate) use self::stack::{
    WikidotAnchorCapture, collapsible_has_direct_literal_nested_opener,
};

use super::body_end::WikidotRowAbsorbStrayRun;
use super::collect::{TokenWindow, comment_bridge_end};
use super::consume::consume;
use super::parser::{
    BodyWalkKey, CrossedFollowerBare, Parser, PostListFollowerWrap, QuoteBodyLineStatus,
    UnquotedCloseAftermath, UnquotedListKind,
};
use super::prelude::*;
use super::rule::Rule;
use super::token::Token;
use crate::tree::{
    AttributeMap, Container, ContainerType, ListItem, ListType, PartialElement,
    WIKIDOT_QUOTE_LIST_REPAIR_MARKER,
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
        items: vec![ListItem::Elements {
            elements: item_elements,
            attributes: item_attributes,
        }],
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
) -> bool
where
    'r: 't,
{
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
            if probe.step().is_err() {
                return false;
            }
        }
    }
}

pub fn gather_paragraphs<'r, 't, F>(
    parser: &mut Parser<'r, 't>,
    rule: Rule,
    mut close_condition_fn: Option<F>,
) -> ParseResult<'r, 't, Vec<Element<'t>>>
where
    'r: 't,
    F: FnMut(&mut Parser<'r, 't>) -> Result<bool, ParseError>,
{
    parser.set_rule(rule);

    let mut stack = if parser.settings().layout.legacy() {
        ParagraphStack::new_wikidot()
    } else {
        ParagraphStack::new()
    };
    if parser.settings().layout.legacy() && close_condition_fn.is_none() {
        stack.enable_wikidot_div_literal_run_wrap();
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
    let mut literal_gallery_pending = false;
    let mut prev_was_clear_float = false;
    let mut prev_bibliography_end: Option<usize> = None;
    let mut absorb_stray_break_neutralized = false;
    let mut line_prefix_whitespace_only = true;
    let mut saw_post_head_hoisted_row = false;
    while !finished {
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
                        if parser.step().is_err() {
                            return Err(parser.make_err(ParseErrorKind::EndOfInput));
                        }
                        continue;
                    }
                    let start = parser.current().span.start;
                    let mut end = start;
                    while !matches!(
                        parser.current().token,
                        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                    ) {
                        end = parser.current().span.end;
                        if parser.step().is_err() {
                            return Err(parser.make_err(ParseErrorKind::EndOfInput));
                        }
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
                    if matches!(
                        parser.current().token,
                        Token::LineBreak | Token::ParagraphBreak
                    ) {
                        parser.step()?;
                    } else {
                        break;
                    }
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
                        if matches!(
                            parser.current().token,
                            Token::LineBreak | Token::ParagraphBreak
                        ) {
                            parser.step()?;
                        }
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
                                let start = parser.current().span.start;
                                let mut end = start;
                                while !matches!(
                                    parser.current().token,
                                    Token::LineBreak
                                        | Token::ParagraphBreak
                                        | Token::InputEnd
                                ) {
                                    end = parser.current().span.end;
                                    if parser.step().is_err() {
                                        break;
                                    }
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
            while parser.current().span.start < end {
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
        if parser.settings().layout.legacy()
            && quote_line_status == QuoteBodyLineStatus::Prepared
            && parser.quote_body_line_is_empty_spaced()
        {
            stack.pop_line_break();
            stack.end_paragraph();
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
            parser.mark_wikidot_scored_join_head(parser.current().span.start);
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
            parser.current().token == Token::LineBreak && parser.current().slice == "\\";
        let complete_raw_line_break = parser.current().token == Token::LineBreak
            && stack.wikidot_complete_raw_line_occupied();
        if parser.current().token == Token::LineBreak
            && parser.current().slice == "\\\n"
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
        let comment_started_line = comment && parser.start_of_line();
        let empty_quote_control =
            parser.current().token == Token::Quote && parser.start_of_line();
        let rule_start = parser.current().span.start;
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
                .wikidot_block_pair_at_head_byte(parser.current().span.start)
                .is_some_and(|pair| pair.exhibited);
        let inline_note_opener =
            is_left_block && !parser.start_of_line() && wikidot_note_opener(parser);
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
                    && parser.wikidot_discarded_row_closer(token.span.start)
                    && crate::parsing::rule::impls::wikidot_discarded_closer_has_same_line_remainder(
                        parser,
                        token.span.start,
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
                    && parser.wikidot_discarded_row_closer(token.span.start)
                    && !crate::parsing::rule::impls::wikidot_discarded_closer_has_same_line_remainder(
                        parser,
                        token.span.start,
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
                    && parser.wikidot_li_cross_tail_blank_at(parser.current().span.start)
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
                    stack.end_paragraph_at_break();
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
                    && close_condition_fn.is_none()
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
                    if literal_gallery_pending && wikidot_literal_gallery_close(parser) {
                        stack.end_paragraph();
                        literal_gallery_pending = false;
                    }
                    if parser.current().token == Token::DiscardedControl {
                        let keep_empty =
                            parser.current().slice.chars().all(|character| {
                                matches!(character as u32,
                                0x01..=0x08 | 0x0e..=0x1a | 0x1c..=0x1f)
                            });
                        stack.mark_discarded_control(keep_empty);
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
                        if occ.is_some_and(|end| !wikidot_footnote_opener_at(window, end))
                        {
                            if spaced_prefix && !stack.current_empty() {
                                stack.mark_control_only_line();
                            } else if stack.current_empty() {
                                stack.mark_wikidot_invisible_line_occupancy();
                            }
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
                        && parser.current().slice != "\\"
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
                    parser.take_wikidot_rawold_empty_owner();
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
                        && parser.current().slice != "\\"
                        && let Some(next_token) = parser.look_ahead(0)
                        && next_token.token == Token::LeftBlockEnd
                        && (parser.has_pending_iftags_end_swallow(next_token.span.start)
                            || (!parser.body_end_boundary_accepts("iftags")
                                && parser.wikidot_iftags_body_end()
                                    == Some(next_token.span.start)))
                    {
                        let pos = next_token.span.start;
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
                            && probe.current().slice != "\\"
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
            if parser.settings().layout.legacy()
                && let Elements::Single(Element::Partial(
                    crate::tree::PartialElement::WikidotBlockClose(
                        crate::tree::WikidotBlockCloseKind::Note { head },
                    ),
                )) = &elements
                && wikidot_note_head_eaten_by_scored_anchor(
                    parser.full_text().inner(),
                    *head,
                )
            {
                let after_start = parser.current().span.start;
                if let Some(raw) = parser.full_text().inner().get(rule_start..after_start)
                {
                    elements =
                        Elements::Single(Element::Text(std::borrow::Cow::Borrowed(raw)));
                    paragraph_safe = true;
                }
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
            let literal_gallery_line = parser.settings().layout.legacy()
                && errors.iter().any(|error| {
                    error.kind() == ParseErrorKind::RuleFailed
                        && error.rule() == "block-gallery"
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
            if inline_div_opener && active_div {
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
            let is_clear_float =
                matches!(elements, Elements::Single(Element::ClearFloat(_)));
            let bibliography_end = matches!(
                elements,
                Elements::Single(Element::BibliographyBlock { .. })
            )
            .then_some(parser.current().span.start);
            let scored_anchor_after_clear_float = prev_was_clear_float
                && parser.settings().layout.legacy()
                && close_condition_fn.is_none()
                && stack.current_empty()
                && matches!(
                    elements.as_ref().first(),
                    Some(Element::Partial(crate::tree::PartialElement::InlineAnchorOpen(
                        attributes,
                        _,
                    ))) if attributes.get().contains_key(
                        crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE,
                    )
                );
            let scored_anchor_after_bibliography = prev_bibliography_end.is_some_and(
                |_| {
                    parser
                        .full_text()
                        .inner()
                        .get(..rule_start)
                        .is_some_and(|before| {
                            let trimmed =
                                before.trim_end_matches([' ', '\t', '\r', '\n']);
                            before[trimmed.len()..]
                                .bytes()
                                .filter(|&b| b == b'\n')
                                .count()
                                <= 2
                        })
                },
            ) && parser.settings().layout.legacy()
                && close_condition_fn.is_none()
                && stack.current_empty()
                && matches!(
                    elements.as_ref().first(),
                    Some(Element::Partial(crate::tree::PartialElement::InlineAnchorOpen(
                        attributes,
                        _,
                    ))) if attributes.get().contains_key(
                        crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE,
                    )
                );
            prev_was_clear_float = is_clear_float;
            prev_bibliography_end = bibliography_end;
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
                }
                if scored_explicit_list_opener
                    && !paragraph_safe
                    && ends_with_explicit_list
                    && close_condition_fn.is_none()
                {
                    if wikidot_scored_explicit_list_should_suppress_pre_dissolve(
                        parser.full_text().inner(),
                        rule_start,
                        parser.current().span.start,
                    ) {
                        stack.suppress_wikidot_explicit_pre_dissolve();
                    } else {
                        stack.mark_wikidot_scored_explicit_list_lead();
                    }
                } else if explicit_list_opener
                    && !scored_explicit_list_opener
                    && !paragraph_safe
                    && (ends_with_explicit_list
                        || elements_end_with_explicit_list_break(&elements))
                    && close_condition_fn.is_none()
                {
                    let full_text = parser.full_text().inner();
                    let after_start = parser.current().span.start;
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
                    } else if wikidot_unscored_explicit_list_bare_lead_at_boundary(
                        full_text,
                        rule_start,
                        after_start,
                    ) {
                        stack.mark_current_unwrapped();
                    } else if wikidot_unscored_explicit_list_has_internal_blank_at_eof(
                        full_text,
                        rule_start,
                        after_start,
                    ) {
                        stack.suppress_wikidot_explicit_pre_dissolve();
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
                            .get(rule_start..parser.current().span.start)
                            .unwrap_or("");
                        if slice_ends_with_blank_line(consumed_slice)
                            || parser.current().token == Token::ParagraphBreak
                        {
                            elements.pop();
                            if let Some(last) = counts.last_mut() {
                                if last.0 > 1 {
                                    last.0 -= 1;
                                } else {
                                    counts.pop();
                                }
                            }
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
                    let Elements::Multiple(mut elements) = elements else {
                        unreachable!(
                            "mixed paragraph ownership requires multiple elements"
                        );
                    };
                    let owner = elements.remove(0);
                    push_element(&mut stack, owner, false, false);
                    for element in elements {
                        push_element(&mut stack, element, true, false);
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
                            .get(rule_start..parser.current().span.start)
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

            if parser.take_wikidot_bare_div_literal() {
                stack.mark_next_unwrapped();
            }
            if parser.take_wikidot_rawold_empty_owner() {
                stack.mark_wikidot_empty_raw_pair_paragraph();
            }
            // BRIEF-RMRES u2r-ol: the crossed ol tail's open anchor list keeps
            // the remaining tail as a bare run inside its open item, so mark
            // after the batch flushed (the anchor push is a block push).
            if parser.take_wikidot_crossed_ol_anchor_bare() {
                stack.mark_next_unwrapped_after_block();
            }
            if colon_line_vanished && parser.settings().layout.legacy() {
                stack.end_wikidot_colon_line_vanished();
            }
            if list_has_same_line_residual || hoisted_list_same_line_residual {
                stack.mark_next_unwrapped_after_block();
            }
            if post_list_blank_break {
                stack.mark_paragraph_break_separated();
            }
            // L85: live leaves same-para text after an explicit list bare
            // (cross `G`, closeout `E`); the skipped post-list break leaves
            // no marker, so mark directly. Blank/end cases keep the break
            // element and its existing mark path.
            if parser.settings().layout.legacy()
                && close_condition_fn.is_none()
                && ends_with_explicit_list
                && parser.wikidot_next_line_has_content()
                && list_follower_wrap.is_none()
                && !stack.wikidot_anchor_capture_armed()
            {
                stack.mark_next_unwrapped_after_block();
            }
            if scored_explicit_list_opener
                && !paragraph_safe
                && ends_with_explicit_list
                && list_follower_wrap.is_none()
                && !stack.wikidot_anchor_capture_armed()
            {
                stack.mark_wikidot_bare_after_explicit_list();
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
                || scored_anchor_after_clear_float
                || scored_anchor_after_bibliography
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
            if literal_iftags_line {
                stack.mark_wikidot_literal_iftags_line();
            }
            if literal_div_line {
                stack.mark_wikidot_literal_div_line();
            }
            if literal_gallery_line {
                literal_gallery_pending = true;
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
                            && parser.current().slice.len() >= 4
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
                prev_was_clear_float = false;
            }
            Token::Whitespace
            | Token::LeftComment
            | Token::DiscardedControl
            | Token::InputEnd => {}
            _ => {
                line_prefix_whitespace_only = false;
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

#[inline(never)]
fn finish_gather_paragraphs<'r, 't>(
    stack: ParagraphStack<'t>,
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

/// #879 (`rc302-09/10/11`) & #884 (`rc303-12`):
/// - For an inner split scored `[[a_]]` wrapping an unsplit literal `[[a` opener,
///   preserve the `<br />` after the first `[[/a]]`, strip the trailing `<br />`
///   before the second `[[/a]]`, and unwrap the paragraph when at EOF (or glue
///   across a single `\n` after the second `[[/a]]`).
/// - For an unscored outer `[[a]]` with a scored inner `[[a_]]` whose distant
///   closer lands in a later paragraph across `\n\n`, unwrap that trailing
///   paragraph and drop its unmatched `InlineAnchorClose`.
#[inline(never)]
fn lower_wikidot_unsplit_and_distant_scored_anchors<'t>(elements: &mut Vec<Element<'t>>) {
    let mut saw_distant_scored_close = false;
    let mut i = 0;
    while i < elements.len() {
        if let Element::Container(c) = &mut elements[i]
            && c.ctype() == ContainerType::Paragraph
        {
            let p_elems = c.elements_mut();
            let mut distant_idx = None;
            for (idx, elem) in p_elems.iter_mut().enumerate() {
                if let Element::Partial(PartialElement::InlineAnchorOpen(attrs, _)) = elem
                    && attrs.remove("data-ftml-distant-scored-close").is_some()
                {
                    saw_distant_scored_close = true;
                    distant_idx = Some(idx);
                }
            }
            if let Some(d_idx) = distant_idx
                && p_elems[..d_idx].iter().any(is_anchor_open)
                && !p_elems[..d_idx].iter().any(is_anchor_close)
            {
                let mut hoisted_space = false;
                if d_idx > 0
                    && let Element::Text(prev) = &mut p_elems[d_idx - 1]
                {
                    let trimmed = prev.trim_end_matches(' ');
                    if trimmed.len() != prev.len() {
                        hoisted_space = true;
                        if trimmed.is_empty() {
                            p_elems.remove(d_idx - 1);
                        } else {
                            let len = trimmed.len();
                            prev.to_mut().truncate(len);
                        }
                    }
                }
                let insert_at = if hoisted_space
                    && d_idx > 0
                    && !matches!(p_elems.get(d_idx - 1), Some(Element::Text(_)))
                {
                    d_idx - 1
                } else {
                    d_idx
                };
                p_elems.insert(
                    insert_at,
                    Element::Partial(PartialElement::InlineAnchorClose(
                        std::borrow::Cow::Borrowed("[[/a]]"),
                    )),
                );
                if hoisted_space {
                    p_elems.insert(
                        insert_at + 1,
                        Element::Text(std::borrow::Cow::Borrowed(" ")),
                    );
                }
            }
            if let Some(open_idx) = p_elems.iter().position(|e| {
                matches!(
                    e,
                    Element::Partial(PartialElement::InlineAnchorOpen(attrs, _))
                        if attrs.get().contains_key("data-ftml-unsplit-scored-anchor")
                )
            }) {
                if let Element::Partial(PartialElement::InlineAnchorOpen(attrs, _)) =
                    &mut p_elems[open_idx]
                {
                    attrs.remove("data-ftml-unsplit-scored-anchor");
                    attrs.remove(
                        crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE,
                    );
                }
                let mut open_pos = open_idx;
                if open_pos > 0 && matches!(p_elems[open_pos - 1], Element::LineBreak) {
                    p_elems.remove(open_pos - 1);
                    open_pos -= 1;
                }
                if open_pos > 0
                    && p_elems[..open_pos].iter().any(is_anchor_open)
                    && !p_elems[..open_pos].iter().any(is_anchor_close)
                {
                    p_elems.insert(
                        open_pos,
                        Element::Partial(PartialElement::InlineAnchorClose(
                            std::borrow::Cow::Borrowed("[[/a]]"),
                        )),
                    );
                    open_pos += 1;
                }
                if open_pos + 1 < p_elems.len()
                    && matches!(p_elems[open_pos + 1], Element::LineBreak)
                {
                    p_elems.remove(open_pos + 1);
                }
                if let Some(first_rel) = p_elems[open_pos + 1..]
                    .iter()
                    .position(|e| is_anchor_close(e))
                {
                    let first_close = open_pos + 1 + first_rel;
                    if let Some(second_rel) = p_elems[first_close + 1..]
                        .iter()
                        .position(|e| is_anchor_close(e))
                    {
                        let mut second_close = first_close + 1 + second_rel;
                        if second_close > first_close + 1
                            && matches!(p_elems[second_close - 1], Element::LineBreak)
                        {
                            p_elems.remove(second_close - 1);
                            second_close -= 1;
                        }
                        if second_close + 1 == p_elems.len() {
                            p_elems.remove(second_close);
                            let Element::Container(mut para) = elements.remove(i) else {
                                unreachable!();
                            };
                            let bare = std::mem::take(para.elements_mut());
                            let inserted = bare.len();
                            elements.splice(i..i, bare);
                            i += inserted;
                            continue;
                        } else {
                            p_elems.remove(second_close);
                            if second_close < p_elems.len()
                                && matches!(p_elems[second_close], Element::LineBreak)
                            {
                                p_elems.remove(second_close);
                            }
                        }
                    }
                }
            } else if saw_distant_scored_close
                && p_elems.last().is_some_and(is_anchor_close)
                && !p_elems[..p_elems.len() - 1].iter().any(is_anchor_open)
            {
                p_elems.pop();
                if matches!(p_elems.last(), Some(Element::LineBreak)) {
                    p_elems.pop();
                }
                saw_distant_scored_close = false;
                let Element::Container(mut para) = elements.remove(i) else {
                    unreachable!();
                };
                let bare = std::mem::take(para.elements_mut());
                let inserted = bare.len();
                elements.splice(i..i, bare);
                i += inserted;
                continue;
            }
        }
        i += 1;
    }
}

fn is_wikidot_scored_anchor_open(elem: &Element<'_>) -> bool {
    // Helper above uses `wikidot_list_ends_with_split_scored_anchor_tail`.
    matches!(
        elem,
        Element::Partial(PartialElement::InlineAnchorOpen(attrs, _))
            if attrs
                .get()
                .contains_key(crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE)
    )
}

#[inline(never)]
fn maybe_push_wikidot_split_scored_anchor_list_break<'r, 't>(
    parser: &Parser<'r, 't>,
    stack: &mut ParagraphStack<'t>,
    rule_start: usize,
) {
    if matches!(
        parser.current().token,
        Token::InputEnd | Token::ParagraphBreak
    ) {
        return;
    }
    let source = parser.full_text().inner();
    let cur_start = parser.current().span.start;
    let Some(span) = source.get(rule_start..cur_start) else {
        return;
    };
    if !(span.starts_with("* ") || span.starts_with("# ")) {
        return;
    }
    let Some(trimmed_span) = span
        .strip_suffix('\n')
        .or_else(|| (parser.current().token == Token::LineBreak).then_some(span))
    else {
        return;
    };
    if wikidot_list_ends_with_split_scored_anchor_tail(trimmed_span)
        && !source
            .get(cur_start..)
            .is_some_and(|rest| rest.starts_with("\n\n"))
    {
        stack.push_element(Element::LineBreak, true);
    }
}

#[inline(never)]
fn wikidot_list_ends_with_split_scored_anchor_tail(span: &str) -> bool {
    let Some(before_close) = span.strip_suffix("[[/a]]") else {
        return false;
    };
    let Some(tail_body) = before_close.strip_suffix('\n') else {
        return false;
    };
    let Some(inner_close_pos) = tail_body.rfind("[[/a]]") else {
        return false;
    };
    let tail = &tail_body[inner_close_pos + 6..];
    if tail.trim().is_empty() || tail.contains("\n\n") {
        return false;
    }
    let before_inner_close = &tail_body[..inner_close_pos];
    let Some(outer_open_pos) = before_inner_close.rfind("[[a_") else {
        return false;
    };
    let inside = &before_inner_close[outer_open_pos + 4..];
    inside.contains("[[a ") || inside.contains("[[a]]")
}

fn find_wikidot_scored_anchor_close(
    elements: &[Element<'_>],
    open_idx: usize,
) -> Option<usize> {
    if open_idx >= elements.len() || !is_wikidot_scored_anchor_open(&elements[open_idx]) {
        return None;
    }
    for (off, elem) in elements[open_idx + 1..].iter().enumerate() {
        if is_block_like_element(elem) {
            return None;
        }
        if matches!(elem, Element::Partial(PartialElement::InlineAnchorClose(_))) {
            return Some(open_idx + 1 + off);
        }
    }
    None
}

fn ends_with_wikidot_scored_anchor(elements: &[Element<'_>]) -> bool {
    let Some(Element::Partial(PartialElement::InlineAnchorClose(_))) = elements.last()
    else {
        return false;
    };
    for elem in elements[..elements.len() - 1].iter().rev() {
        if is_block_like_element(elem)
            || matches!(elem, Element::Partial(PartialElement::InlineAnchorClose(_)))
        {
            return false;
        }
        if matches!(
            elem,
            Element::Partial(PartialElement::InlineAnchorOpen(_, _))
        ) {
            return is_wikidot_scored_anchor_open(elem);
        }
    }
    false
}

fn starts_with_wikidot_scored_anchor(elements: &[Element<'_>]) -> bool {
    if elements.first().is_some_and(is_wikidot_scored_anchor_open) {
        return true;
    }
    if elements.len() == 1
        && let Element::Container(p) = &elements[0]
        && p.ctype() == ContainerType::Paragraph
    {
        return p
            .elements()
            .first()
            .is_some_and(is_wikidot_scored_anchor_open);
    }
    false
}

fn strip_wikidot_scored_inline_markers(elements: &mut Vec<Element<'_>>) {
    let mut out = Vec::with_capacity(elements.len());
    for mut elem in elements.drain(..) {
        let stripped = match &mut elem {
            Element::Partial(PartialElement::InlineAnchorOpen(attrs, _)) => attrs
                .remove(crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE)
                .is_some(),
            Element::Partial(PartialElement::InlineSpanOpen(attrs, _, _)) => {
                attrs.remove("data-ftml-score-span").is_some()
            }
            _ => false,
        };
        if stripped {
            while matches!(
                out.last(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            ) {
                out.pop();
            }
        }
        out.push(elem);
    }
    *elements = out;
}

fn trim_wikidot_scored_div_anchor_newlines<'t>(elements: &mut [Element<'t>]) {
    for elem in elements {
        if let Element::Text(text) = elem {
            let trimmed = text.trim_matches('\n');
            if trimmed.len() != text.len() {
                *text = std::borrow::Cow::Owned(trimmed.to_string());
            }
        }
    }
}

fn unwrap_single_paragraph<'t>(mut elements: Vec<Element<'t>>) -> Vec<Element<'t>> {
    if elements.len() == 1
        && matches!(
            &elements[0],
            Element::Container(p) if p.ctype() == ContainerType::Paragraph
        )
        && let Element::Container(mut p) = elements.remove(0)
    {
        return std::mem::take(p.elements_mut());
    }
    elements
}

fn align_literal_tags(alignment: crate::tree::Alignment) -> (&'static str, &'static str) {
    match alignment {
        crate::tree::Alignment::Center => ("[[=]]", "[[/=]]"),
        crate::tree::Alignment::Right => ("[[>]]", "[[/>]]"),
        crate::tree::Alignment::Left => ("[[<]]", "[[/<]]"),
        crate::tree::Alignment::Justify => ("[[==]]", "[[/==]]"),
    }
}

/// #868-#875 (`refcorr300` / `refcorr301`): Inside a legacy Wikidot blockquote,
/// scored `[[a_]]` triggers `bq_scored_join` across deflist/list continuations,
/// collapses `[[note]]`/`[[div]]`/`[[div_]]`/`[[=]]` opener newlines when
/// immediately followed by scored `[[a_]]`, scopes scored `[[a_]]` inside nested
/// `<div>`, and dissolves following align/tabview/native-list/deflist blocks
/// onto the scored anchor line (wrapping in `<p>` when preceded by inline text).
fn lower_wikidot_blockquote_scored_anchor_joins<'t>(
    elements: &mut Vec<Element<'t>>,
    in_blockquote: bool,
) {
    for elem in elements.iter_mut() {
        if let Element::Container(c) = elem {
            match c.ctype() {
                ContainerType::Blockquote => {
                    lower_wikidot_blockquote_scored_anchor_joins(c.elements_mut(), true);
                }
                ContainerType::Div if in_blockquote => {
                    let inner = c.elements_mut();
                    if !starts_with_wikidot_scored_anchor(inner)
                        && inner.iter().any(is_wikidot_scored_anchor_open)
                        && !inner.iter().any(|e| {
                            is_block_like_element(e)
                                && !matches!(
                                    e,
                                    Element::Container(p)
                                        if p.ctype() == ContainerType::Paragraph
                                )
                        })
                    {
                        let mut flat = Vec::new();
                        for mut item in inner.drain(..) {
                            if let Element::Container(ref mut p) = item
                                && p.ctype() == ContainerType::Paragraph
                            {
                                flat.extend(std::mem::take(p.elements_mut()));
                            } else {
                                flat.push(item);
                            }
                        }
                        strip_wikidot_scored_inline_markers(&mut flat);
                        inner.push(Element::Container(Container::new(
                            ContainerType::Paragraph,
                            flat,
                            AttributeMap::new(),
                        )));
                    }
                }
                _ => {}
            }
        }
    }

    if !in_blockquote {
        return;
    }

    let mut i = 0;
    while i < elements.len() {
        // 1. DefinitionList + scored anchor / Paragraph continuation (rc300-01/02/05/08).
        if matches!(&elements[i], Element::DefinitionList(items) if !items.is_empty()) {
            if i + 1 < elements.len()
                && let Some(close_idx) = find_wikidot_scored_anchor_close(elements, i + 1)
            {
                let anchor: Vec<_> = elements.drain(i + 1..=close_idx).collect();
                if let Element::DefinitionList(items) = &mut elements[i]
                    && let Some(last) = items.last_mut()
                {
                    last.value_elements.extend(anchor);
                }
                continue;
            }
            let dl_ends_scored = matches!(
                &elements[i],
                Element::DefinitionList(items)
                    if items
                        .last()
                        .is_some_and(|item| ends_with_wikidot_scored_anchor(&item.value_elements))
            );
            if dl_ends_scored
                && i + 1 < elements.len()
                && matches!(
                    &elements[i + 1],
                    Element::Container(p) if p.ctype() == ContainerType::Paragraph
                )
                && let Element::Container(mut p) = elements.remove(i + 1)
            {
                if let Element::DefinitionList(items) = &mut elements[i]
                    && let Some(last) = items.last_mut()
                {
                    last.value_elements.extend(std::mem::take(p.elements_mut()));
                }
                continue;
            }
        }

        // 2. Native List + scored anchor / Paragraph + same-type List (rc300-03/04/07).
        if let Element::List {
            ltype,
            items,
            wikidot_explicit_block: false,
            ..
        } = &elements[i]
            && matches!(items.last(), Some(crate::tree::ListItem::Elements { .. }))
        {
            let ltype = *ltype;
            if i + 1 < elements.len()
                && let Some(close_idx) = find_wikidot_scored_anchor_close(elements, i + 1)
            {
                let anchor: Vec<_> = elements.drain(i + 1..=close_idx).collect();
                if let Element::List { items, .. } = &mut elements[i]
                    && let Some(crate::tree::ListItem::Elements {
                        elements: li_elems,
                        ..
                    }) = items.last_mut()
                {
                    li_elems.extend(anchor);
                }
                continue;
            }
            let list_ends_scored = matches!(
                items.last(),
                Some(crate::tree::ListItem::Elements { elements: li_elems, .. })
                    if ends_with_wikidot_scored_anchor(li_elems)
            );
            if list_ends_scored
                && i + 1 < elements.len()
                && matches!(
                    &elements[i + 1],
                    Element::Container(p) if p.ctype() == ContainerType::Paragraph
                )
                && let Element::Container(mut p) = elements.remove(i + 1)
            {
                if let Element::List { items, .. } = &mut elements[i]
                    && let Some(crate::tree::ListItem::Elements {
                        elements: li_elems,
                        ..
                    }) = items.last_mut()
                {
                    li_elems.extend(std::mem::take(p.elements_mut()));
                }
                if i + 1 < elements.len()
                    && matches!(
                        &elements[i + 1],
                        Element::List {
                            ltype: lt2,
                            wikidot_explicit_block: false,
                            ..
                        } if *lt2 == ltype
                    )
                    && let Element::List {
                        items: more_items, ..
                    } = elements.remove(i + 1)
                    && let Element::List { items, .. } = &mut elements[i]
                {
                    items.extend(more_items);
                }
                continue;
            }
        }

        // 3. `[[note]]` starting with scored anchor collapses literal inside `<p>` (rc300-11/12).
        if let Element::Container(note) = &elements[i]
            && note.ctype() == ContainerType::Note
            && note.attributes().get().is_empty()
            && starts_with_wikidot_scored_anchor(note.elements())
            && let Element::Container(mut note) = elements.remove(i)
        {
            let inner = unwrap_single_paragraph(std::mem::take(note.elements_mut()));
            let mut p_elems = Vec::with_capacity(inner.len() + 4);
            p_elems.push(Element::Text(std::borrow::Cow::Borrowed("[[note]]")));
            p_elems.extend(inner);
            p_elems.push(Element::Text(std::borrow::Cow::Borrowed("[[/note]]")));
            if i < elements.len() {
                if matches!(&elements[i], Element::LineBreak) {
                    p_elems.push(elements.remove(i));
                    while i < elements.len() && !is_block_like_element(&elements[i]) {
                        p_elems.push(elements.remove(i));
                    }
                } else if matches!(
                    &elements[i],
                    Element::Container(p) if p.ctype() == ContainerType::Paragraph
                ) && let Element::Container(mut p) = elements.remove(i)
                {
                    p_elems.push(Element::LineBreak);
                    p_elems.extend(std::mem::take(p.elements_mut()));
                } else if !is_block_like_element(&elements[i]) {
                    p_elems.push(Element::LineBreak);
                    while i < elements.len() && !is_block_like_element(&elements[i]) {
                        p_elems.push(elements.remove(i));
                    }
                }
            }
            strip_wikidot_scored_inline_markers(&mut p_elems);
            elements.insert(
                i,
                Element::Container(Container::new(
                    ContainerType::Paragraph,
                    p_elems,
                    AttributeMap::new(),
                )),
            );
            i += 1;
            continue;
        }

        // 4. `[[div]]`/`[[div_]]`/`[[=]]`/`[[>]]`/`[[<]]`/`[[==]]` starting with
        // scored anchor collapses opener newline and stays literal (rc301-01/02/11).
        if let Element::Container(c) = &elements[i]
            && starts_with_wikidot_scored_anchor(c.elements())
        {
            let literal_tags = match c.ctype() {
                ContainerType::Div => {
                    let is_scored_div = c
                        .attributes()
                        .get()
                        .contains_key(crate::tree::WIKIDOT_SCORED_DIV_MARKER);
                    let only_internal_attrs =
                        c.attributes().get().len() == usize::from(is_scored_div);
                    if only_internal_attrs {
                        Some((
                            if is_scored_div { "[[div_]]" } else { "[[div]]" },
                            "[[/div]]",
                            is_scored_div,
                        ))
                    } else {
                        None
                    }
                }
                ContainerType::Align(alignment) => {
                    let (open, close) = align_literal_tags(alignment);
                    Some((open, close, false))
                }
                _ => None,
            };
            if let Some((open_tag, close_tag, trim_newlines)) = literal_tags
                && let Element::Container(mut c) = elements.remove(i)
            {
                let is_div = c.ctype() == ContainerType::Div;
                let mut inner = unwrap_single_paragraph(std::mem::take(c.elements_mut()));
                if trim_newlines {
                    trim_wikidot_scored_div_anchor_newlines(&mut inner);
                }
                let mut replacement = Vec::with_capacity(inner.len() + 2);
                replacement.push(Element::Text(std::borrow::Cow::Borrowed(open_tag)));
                replacement.extend(inner);
                replacement.push(Element::Text(std::borrow::Cow::Borrowed(close_tag)));
                if !in_blockquote
                    && is_div
                    && i > 0
                    && ends_with_wikidot_scored_anchor(&elements[..i])
                {
                    let mut prefix_start = i;
                    while prefix_start > 0
                        && !is_block_like_element(&elements[prefix_start - 1])
                    {
                        prefix_start -= 1;
                    }
                    let mut p_elems: Vec<_> = elements.drain(prefix_start..i).collect();
                    p_elems.extend(replacement);
                    strip_wikidot_scored_inline_markers(&mut p_elems);
                    elements.insert(
                        prefix_start,
                        Element::Container(Container::new(
                            ContainerType::Paragraph,
                            p_elems,
                            AttributeMap::new(),
                        )),
                    );
                    i = prefix_start + 1;
                    continue;
                }
                let inserted = replacement.len();
                elements.splice(i..i, replacement);
                i += inserted;
                continue;
            }
        }

        // 5. Scored anchor followed by Table(Advanced), Align, TabView, native List,
        // or DefinitionList (rc300-15, rc301-09/10/12/13/14/15/16).
        if let Some(close_idx) = find_wikidot_scored_anchor_close(elements, i)
            && close_idx + 1 < elements.len()
        {
            let mut prefix_start = i;
            while prefix_start > 0 && !is_block_like_element(&elements[prefix_start - 1])
            {
                prefix_start -= 1;
            }
            let has_inline_prefix = prefix_start < i
                && elements[prefix_start..i]
                    .iter()
                    .any(|e| !matches!(e, Element::LineBreak));

            let has_intervening_lb = close_idx + 2 < elements.len()
                && matches!(elements[close_idx + 1], Element::LineBreak);
            let next_idx = if has_intervening_lb {
                close_idx + 2
            } else {
                close_idx + 1
            };
            let is_adv_table = matches!(
                &elements[next_idx],
                Element::Table(t) if t.table_type == crate::tree::TableType::Advanced
            );
            if is_adv_table && has_inline_prefix {
                if has_intervening_lb {
                    elements.remove(close_idx + 1);
                }
                let mut p_elems: Vec<_> =
                    elements.drain(prefix_start..=close_idx).collect();
                strip_wikidot_scored_inline_markers(&mut p_elems);
                elements.insert(
                    prefix_start,
                    Element::Container(Container::new(
                        ContainerType::Paragraph,
                        p_elems,
                        AttributeMap::new(),
                    )),
                );
                i = prefix_start + 1;
                continue;
            }

            let dissolved_tail: Option<Vec<Element<'t>>> = match &elements[next_idx] {
                Element::Container(c)
                    if matches!(c.ctype(), ContainerType::Align(_))
                        && !starts_with_wikidot_scored_anchor(c.elements()) =>
                {
                    let ContainerType::Align(alignment) = c.ctype() else {
                        unreachable!();
                    };
                    let (open_tag, close_tag) = align_literal_tags(alignment);
                    let Element::Container(mut c) = elements.remove(next_idx) else {
                        unreachable!();
                    };
                    let inner = unwrap_single_paragraph(std::mem::take(c.elements_mut()));
                    let mut out = Vec::with_capacity(inner.len() + 4);
                    out.push(Element::Text(std::borrow::Cow::Borrowed(open_tag)));
                    out.push(Element::LineBreak);
                    out.extend(inner);
                    out.push(Element::LineBreak);
                    out.push(Element::Text(std::borrow::Cow::Borrowed(close_tag)));
                    Some(out)
                }
                Element::TabView(_) => {
                    let Element::TabView(tabs) = elements.remove(next_idx) else {
                        unreachable!();
                    };
                    let mut out = Vec::new();
                    out.push(Element::Text(std::borrow::Cow::Borrowed("[[tabview]]")));
                    out.push(Element::LineBreak);
                    for item in tabs {
                        match item {
                            crate::tree::TabViewItem::Tab(tab)
                            | crate::tree::TabViewItem::Remote(tab) => {
                                out.push(Element::Text(std::borrow::Cow::Owned(
                                    format!("[[tab {}]]", tab.label),
                                )));
                                out.push(Element::LineBreak);
                                out.extend(unwrap_single_paragraph(tab.elements));
                                out.push(Element::LineBreak);
                                out.push(Element::Text(std::borrow::Cow::Borrowed(
                                    "[[/tab]]",
                                )));
                                out.push(Element::LineBreak);
                            }
                            crate::tree::TabViewItem::Content(elems) => {
                                out.extend(elems);
                                out.push(Element::LineBreak);
                            }
                        }
                    }
                    out.push(Element::Text(std::borrow::Cow::Borrowed("[[/tabview]]")));
                    Some(out)
                }
                Element::List {
                    wikidot_explicit_block: false,
                    ..
                } => {
                    let Element::List { ltype, items, .. } = elements.remove(next_idx)
                    else {
                        unreachable!();
                    };
                    let marker = match ltype {
                        crate::tree::ListType::Bullet
                        | crate::tree::ListType::Generic => "* ",
                        crate::tree::ListType::Numbered => "# ",
                    };
                    let mut out = Vec::new();
                    for (idx, item) in items.into_iter().enumerate() {
                        if idx > 0 {
                            out.push(Element::LineBreak);
                        }
                        if let crate::tree::ListItem::Elements {
                            elements: li_elems,
                            ..
                        } = item
                        {
                            out.push(Element::Text(std::borrow::Cow::Borrowed(marker)));
                            out.extend(li_elems);
                        }
                    }
                    Some(out)
                }
                Element::DefinitionList(_) => {
                    let Element::DefinitionList(items) = elements.remove(next_idx) else {
                        unreachable!();
                    };
                    let mut out = Vec::new();
                    for (idx, item) in items.into_iter().enumerate() {
                        if idx > 0 {
                            out.push(Element::LineBreak);
                        }
                        out.push(Element::Text(std::borrow::Cow::Borrowed(": ")));
                        out.extend(item.key_elements);
                        out.push(Element::Text(std::borrow::Cow::Borrowed(" : ")));
                        out.extend(item.value_elements);
                    }
                    Some(out)
                }
                _ => None,
            };

            if let Some(tail) = dissolved_tail {
                if has_intervening_lb {
                    elements.remove(close_idx + 1);
                }
                if has_inline_prefix {
                    let mut p_elems: Vec<_> =
                        elements.drain(prefix_start..=close_idx).collect();
                    p_elems.extend(tail);
                    strip_wikidot_scored_inline_markers(&mut p_elems);
                    elements.insert(
                        prefix_start,
                        Element::Container(Container::new(
                            ContainerType::Paragraph,
                            p_elems,
                            AttributeMap::new(),
                        )),
                    );
                    i = prefix_start + 1;
                } else {
                    let inserted = tail.len();
                    let insert_at = close_idx + 1;
                    elements.splice(insert_at..insert_at, tail);
                    i = insert_at + inserted;
                }
                continue;
            }
        }

        i += 1;
    }
}

/// #859 (`refcorr297` / `refcorr298`): When a simple `||` pipe table is
/// immediately followed by a scored `[[a_]]` (or scored `[[span_]]` before a
/// nested blockquote), live `Table.php` swallows the first line of the scored
/// inline construct (plus any joined continuation or nested `<blockquote>`
/// opener on that boundary).
fn lower_wikidot_table_scored_inline_swallow<'t>(
    elements: &mut Vec<Element<'t>>,
    in_blockquote: bool,
) -> Vec<Element<'t>> {
    let mut hoisted_after_bq = Vec::new();
    let mut i = 0;
    while i < elements.len() {
        // #955/#956/#957 (rc328-16/17/18): Unscored `[[a]]` opening in a Paragraph
        // and closing inside an immediately following Blockquote that starts with
        // an inner scored `[[a_]]...[[/a]]` followed by a nested Blockquote or
        // continuation line.
        if i + 1 < elements.len()
            && let (Element::Container(first), Element::Container(second)) =
                (&elements[i], &elements[i + 1])
            && first.ctype() == ContainerType::Paragraph
            && second.ctype() == ContainerType::Blockquote
            && let Some((_, clean_attrs, target, false, _)) =
                inspect_trailing_open_anchor(first.elements())
            && lower_wikidot_unscored_outer_bq_inner_scored(
                &mut elements[i..=i + 1],
                &clean_attrs,
                target,
            )
        {
            i += 2;
            continue;
        }

        if let Element::Container(bq) = &mut elements[i]
            && bq.ctype() == ContainerType::Blockquote
        {
            let hoisted =
                lower_wikidot_table_scored_inline_swallow(bq.elements_mut(), true);
            if !hoisted.is_empty() {
                let inserted = hoisted.len();
                elements.splice(i + 1..i + 1, hoisted);
                i += 1 + inserted;
                continue;
            }
            i += 1;
            continue;
        }

        if matches!(
            &elements[i],
            Element::Table(table) if table.table_type == crate::tree::TableType::Simple
        ) && i + 1 < elements.len()
        {
            let start_idx = if matches!(elements[i + 1], Element::LineBreak)
                && i + 2 < elements.len()
            {
                i + 2
            } else {
                i + 1
            };
            // Top-level multiline scored `[[a_]]` already lowered to a bare
            // `Element::Anchor` directly after `Table(Simple)` (rc298-13).
            let top_level_anchor_lb = if !in_blockquote
                && let Element::Anchor {
                    elements: anchor_elems,
                    ..
                } = &elements[start_idx]
                && let Some(lb_idx) = anchor_elems
                    .iter()
                    .position(|e| matches!(e, Element::LineBreak))
                && lb_idx + 1 < anchor_elems.len()
            {
                Some(lb_idx)
            } else {
                None
            };
            if let Some(lb_idx) = top_level_anchor_lb {
                let Element::Anchor {
                    elements: mut anchor_elems,
                    ..
                } = elements.remove(start_idx)
                else {
                    unreachable!();
                };
                if start_idx == i + 2 {
                    elements.remove(i + 1);
                }
                let tail: Vec<_> = anchor_elems.drain(lb_idx + 1..).collect();
                let tail_len = tail.len();
                elements.splice(i + 1..i + 1, tail);
                i += 1 + tail_len;
                continue;
            }
            let is_scored_anchor = matches!(
                &elements[start_idx],
                Element::Partial(PartialElement::InlineAnchorOpen(attrs, _))
                    if attrs.get().contains_key(
                        crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE
                    )
            );
            let is_scored_span = matches!(
                &elements[start_idx],
                Element::Partial(PartialElement::InlineSpanOpen(attrs, _, _))
                    if attrs.get().contains_key("data-ftml-score-span")
            );
            if is_scored_anchor || is_scored_span {
                let close_idx = elements[start_idx + 1..].iter().enumerate().find_map(
                    |(off, elem)| {
                        if is_block_like_element(elem) {
                            return Some(None);
                        }
                        let is_close = if is_scored_anchor {
                            matches!(
                                elem,
                                Element::Partial(PartialElement::InlineAnchorClose(_))
                            )
                        } else {
                            matches!(
                                elem,
                                Element::Partial(PartialElement::InlineSpanClose(_))
                            )
                        };
                        if is_close {
                            Some(Some(start_idx + 1 + off))
                        } else {
                            None
                        }
                    },
                );
                if let Some(Some(close_idx)) = close_idx {
                    let first_lb = elements[start_idx + 1..close_idx]
                        .iter()
                        .position(|e| matches!(e, Element::LineBreak))
                        .map(|off| start_idx + 1 + off);
                    if is_scored_anchor
                        && let Some(lb_idx) = first_lb
                        && lb_idx + 1 < close_idx
                    {
                        // Multiline scored `[[a_]]` (rc298-10..13): swallow line 1
                        // and leave remaining lines bare outside `<a>`.
                        elements.remove(close_idx);
                        elements.drain(i + 1..=lb_idx);
                        i += 1;
                        continue;
                    }
                    if in_blockquote
                        && first_lb.is_none()
                        && close_idx + 1 < elements.len()
                    {
                        if matches!(
                            &elements[close_idx + 1],
                            Element::Container(c) if c.ctype() == ContainerType::Blockquote
                        ) {
                            // Nested `>>` blockquote opener swallowed (rc298-01, 02, 16).
                            elements.drain(i + 1..=close_idx);
                            let Element::Container(inner_bq) = elements.remove(i + 1)
                            else {
                                unreachable!();
                            };
                            let inner_elems = Vec::<Element>::from(inner_bq);
                            let inner_len = inner_elems.len();
                            elements.splice(i + 1..i + 1, inner_elems);
                            let after_inner = i + 1 + inner_len;
                            if after_inner < elements.len() {
                                hoisted_after_bq.extend(elements.drain(after_inner..));
                            }
                            break;
                        }
                        if is_scored_anchor
                            && elements[close_idx + 1..]
                                .iter()
                                .all(|e| !is_block_like_element(e))
                        {
                            // Same-depth continuation or same-line tail swallowed
                            // (rc297-07, rc297-11, rc298-04).
                            elements.drain(i + 1..);
                            break;
                        }
                    }
                }
            }
        }
        i += 1;
    }
    hoisted_after_bq
}

/// #852 (`Div.php`): When a definition-list value opens an unscored `[[div]]`
/// (whose body starts with a `<p>`) or a multiline scored `[[div_]]`, live
/// Wikidot closes `</dl>` at the line/paragraph boundary and leaks the
/// remainder outside the definition list.
fn lower_wikidot_deflist_div_breaks<'t>(elements: &mut Vec<Element<'t>>) {
    let mut i = 0;
    while i < elements.len() {
        let split_info = if let Element::DefinitionList(items) = &elements[i] {
            items.iter().enumerate().find_map(|(idx, item)| {
                let [Element::Container(div)] = item.value_elements.as_slice() else {
                    return None;
                };
                if div.ctype() != ContainerType::Div {
                    return None;
                }
                let is_scored = div
                    .attributes()
                    .get()
                    .contains_key(crate::tree::WIKIDOT_SCORED_DIV_MARKER);
                if !is_scored
                    && matches!(
                        div.elements().first(),
                        Some(Element::Container(p)) if p.ctype() == ContainerType::Paragraph
                    )
                {
                    Some((idx, None))
                } else if is_scored
                    && let Some(lb_pos) = div
                        .elements()
                        .iter()
                        .position(|e| matches!(e, Element::LineBreak))
                    && lb_pos > 0
                    && lb_pos + 1 < div.elements().len()
                {
                    Some((idx, Some(lb_pos)))
                } else {
                    None
                }
            })
        } else {
            None
        };

        if let Some((idx, lb_opt)) = split_info {
            let Element::DefinitionList(items) = &mut elements[i] else {
                unreachable!();
            };
            let trailing_items = items.split_off(idx + 1);
            let mut after = Vec::new();
            if let Some(lb_pos) = lb_opt {
                let Some(Element::Container(div)) = items[idx].value_elements.first_mut()
                else {
                    unreachable!();
                };
                let rest: Vec<_> = div.elements_mut().drain(lb_pos..).skip(1).collect();
                after.extend(rest);
                if !trailing_items.is_empty() {
                    after.push(Element::DefinitionList(trailing_items));
                } else if i + 1 < elements.len()
                    && matches!(
                        &elements[i + 1],
                        Element::Container(p) if p.ctype() == ContainerType::Paragraph
                    )
                {
                    let Element::Container(next_p) = elements.remove(i + 1) else {
                        unreachable!();
                    };
                    after.push(Element::LineBreak);
                    after.extend(Vec::<Element>::from(next_p));
                }
            } else {
                let Element::Container(div) = items[idx].value_elements.remove(0) else {
                    unreachable!();
                };
                after.extend(Vec::<Element>::from(div));
                after.push(Element::LineBreak);
                if !trailing_items.is_empty() {
                    after.push(Element::DefinitionList(trailing_items));
                } else if i + 1 < elements.len()
                    && matches!(
                        &elements[i + 1],
                        Element::Container(p) if p.ctype() == ContainerType::Paragraph
                    )
                {
                    let Element::Container(next_p) = elements.remove(i + 1) else {
                        unreachable!();
                    };
                    after.extend(Vec::<Element>::from(next_p));
                }
            }
            let inserted = after.len();
            elements.splice(i + 1..i + 1, after);
            i += 1 + inserted;
            continue;
        }
        i += 1;
    }
}

fn merge_wikidot_scored_anchor_html_paragraphs<'t>(elements: &mut Vec<Element<'t>>) {
    let mut i = 0;
    while i + 1 < elements.len() {
        let merge = matches!(
            (&elements[i], &elements[i + 1]),
            (Element::Container(first), Element::Container(second))
                if first.ctype() == ContainerType::Paragraph
                    && second.ctype() == ContainerType::Paragraph
                    && matches!(
                        first.elements().last(),
                        Some(Element::Partial(
                            crate::tree::PartialElement::InlineAnchorClose(_)
                        ))
                    )
                    && first.elements().iter().rev().skip(1).any(|elem| {
                        matches!(
                            elem,
                            Element::Partial(
                                crate::tree::PartialElement::InlineAnchorOpen(attrs, _)
                            ) if attrs.get().contains_key(
                                crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE
                            )
                        )
                    })
                    && matches!(
                        second.elements().first(),
                        Some(Element::Html { .. })
                    )
        );
        if merge {
            let Element::Container(mut next) = elements.remove(i + 1) else {
                unreachable!();
            };
            if let Element::Container(first) = &mut elements[i] {
                first
                    .elements_mut()
                    .extend(std::mem::take(next.elements_mut()));
            }
        } else {
            i += 1;
        }
    }
}

fn clean_wikidot_anchor_attributes<'t>(attrs: &AttributeMap<'t>) -> AttributeMap<'t> {
    let mut clean = AttributeMap::new();
    for (key, value) in attrs.get() {
        if !key.starts_with("data-ftml-") {
            clean.insert(key.as_ref(), value.clone());
        }
    }
    clean
}

fn is_wikidot_scored_anchor_attrs(attrs: &AttributeMap<'_>) -> bool {
    attrs
        .get()
        .contains_key(crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE)
        && !attrs.get().contains_key("data-ftml-literal-nested-anchor")
}

fn is_wikidot_unscored_anchor_attrs(attrs: &AttributeMap<'_>) -> bool {
    !attrs
        .get()
        .contains_key(crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE)
        && !attrs.get().contains_key("data-ftml-literal-nested-anchor")
}

fn is_anchor_open(elem: &Element<'_>) -> bool {
    matches!(elem, Element::Partial(PartialElement::InlineAnchorOpen(..)))
}

fn is_anchor_close(elem: &Element<'_>) -> bool {
    matches!(elem, Element::Partial(PartialElement::InlineAnchorClose(_)))
}

fn has_any_anchor_partial(elems: &[Element<'_>]) -> bool {
    elems
        .iter()
        .any(|e| is_anchor_open(e) || is_anchor_close(e))
}

/// Inspects a flat inline slice for zero or more balanced `[Open, ..., Close]`
/// pairs followed by a single trailing unclosed `Open` with non-empty content
/// after it. Returns `(open_idx, clean_attrs, target, scored, had_prior_pair)`.
fn inspect_trailing_open_anchor<'t>(
    elems: &[Element<'t>],
) -> Option<(
    usize,
    AttributeMap<'t>,
    Option<crate::tree::AnchorTarget>,
    bool,
    bool,
)> {
    let mut open_idx: Option<usize> = None;
    let mut prior_pairs = 0usize;
    for (idx, elem) in elems.iter().enumerate() {
        if is_anchor_open(elem) {
            if open_idx.is_some() {
                return None;
            }
            open_idx = Some(idx);
        } else if is_anchor_close(elem) {
            open_idx?;
            open_idx = None;
            prior_pairs += 1;
        }
    }
    let idx = open_idx?;
    if idx + 1 >= elems.len() {
        return None;
    }
    if let Element::Partial(PartialElement::InlineAnchorOpen(attrs, target)) = &elems[idx]
    {
        let scored = is_wikidot_scored_anchor_attrs(attrs);
        if !scored && !is_wikidot_unscored_anchor_attrs(attrs) {
            return None;
        }
        return Some((
            idx,
            clean_wikidot_anchor_attributes(attrs),
            *target,
            scored,
            prior_pairs > 0,
        ));
    }
    None
}

/// Lowers all balanced `[Open, ..., Close]` pairs and the final unclosed
/// `[Open, ...tail...]` in `elems` into concrete `Element::Anchor` nodes.
fn lower_inline_anchors_with_trailing_open<'t>(elems: &mut Vec<Element<'t>>) {
    let mut out = Vec::with_capacity(elems.len());
    let mut iter = std::mem::take(elems).into_iter();
    while let Some(elem) = iter.next() {
        if let Element::Partial(PartialElement::InlineAnchorOpen(attrs, target)) = elem {
            let clean = clean_wikidot_anchor_attributes(&attrs);
            let mut body = Vec::new();
            for next in iter.by_ref() {
                if is_anchor_close(&next) {
                    break;
                }
                body.push(next);
            }
            out.push(Element::Anchor {
                elements: body,
                attributes: clean,
                target,
            });
        } else {
            out.push(elem);
        }
    }
    *elems = out;
}

/// Checks whether a `Paragraph`'s elements end with `[..., InlineAnchorClose]`
/// (with non-empty content before the close and no other anchor partials).
fn para_ends_with_single_anchor_close(elems: &[Element<'_>]) -> bool {
    elems.len() >= 2
        && is_anchor_close(elems.last().unwrap())
        && !has_any_anchor_partial(&elems[..elems.len() - 1])
}

/// Checks whether a `Paragraph`'s elements contain a single `InlineAnchorClose`
/// immediately followed by `LineBreak` and non-empty continuation elements.
/// Returns the index of `InlineAnchorClose`.
fn para_anchor_close_before_continuation(elems: &[Element<'_>]) -> Option<usize> {
    let mut close_idx = None;
    for (idx, elem) in elems.iter().enumerate() {
        if is_anchor_open(elem) {
            return None;
        }
        if is_anchor_close(elem) {
            if close_idx.is_some() {
                return None;
            }
            close_idx = Some(idx);
        }
    }
    let idx = close_idx?;
    if idx > 0 && idx + 2 < elems.len() && matches!(elems[idx + 1], Element::LineBreak) {
        Some(idx)
    } else {
        None
    }
}

fn empty_anchor<'t>(
    attrs: &AttributeMap<'t>,
    target: Option<crate::tree::AnchorTarget>,
) -> Element<'t> {
    Element::Anchor {
        elements: Vec::new(),
        attributes: attrs.clone(),
        target,
    }
}

fn is_block_like_element(elem: &Element<'_>) -> bool {
    matches!(
        elem,
        Element::Container(c)
            if matches!(
                c.ctype(),
                ContainerType::Paragraph
                    | ContainerType::Blockquote
                    | ContainerType::Div
                    | ContainerType::Header(_)
                    | ContainerType::Hidden
            )
    ) || matches!(
        elem,
        Element::List { .. }
            | Element::Table { .. }
            | Element::Code(_)
            | Element::Collapsible { .. }
            | Element::TabView(_)
    )
}

fn elements_contain_anchor(elems: &[Element<'_>]) -> bool {
    for elem in elems {
        match elem {
            Element::Anchor { .. }
            | Element::Partial(PartialElement::InlineAnchorOpen(..)) => return true,
            Element::Container(c) if elements_contain_anchor(c.elements()) => {
                return true;
            }
            Element::Table(t)
                if t.rows.iter().any(|r| {
                    r.cells.iter().any(|c| elements_contain_anchor(&c.elements))
                }) =>
            {
                return true;
            }
            Element::TabView(items)
                if items
                    .iter()
                    .any(|it| elements_contain_anchor(it.elements())) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// REFCORR330 (#962/#963/#964):
/// - Unwrap `<p>[[a]]...<br /></p>` between `[[table]]` (inside an unclosed
///   unscored outer `[[a]]`) and `<dl>` (`refcorr330-12/13/14`).
/// - Close an unclosed outer scored `[[a_]]` before `[[table]]`/`[[tabview]]`
///   containing an inner anchor and drop the unmatched outer `[[/a]]` after a
///   trailing paragraph (`refcorr330-07/10`).
/// - Strip the single `<br />` between an inner anchor closer and literal
///   `[[/tab]]` inside a dissolved scored-anchor `[[tabview]]` (`refcorr330-08/09`).
#[inline(never)]
fn elems_concat_contains(elems: &[Element<'_>], needle: &str) -> bool {
    let mut buf = String::new();
    for e in elems {
        if let Element::Text(t) = e {
            buf.push_str(t);
            if buf.contains(needle) {
                return true;
            }
        } else {
            buf.clear();
        }
    }
    false
}

fn elems_text_starts_with(elems: &[Element<'_>], needle: &str) -> bool {
    let mut buf = String::new();
    for e in elems {
        if let Element::Text(t) = e {
            buf.push_str(t);
            if buf.len() >= needle.len() {
                return buf.starts_with(needle);
            }
        } else {
            break;
        }
    }
    buf.starts_with(needle)
}

fn lower_wikidot_anchor_table_and_tail_fixes<'t>(elements: &mut Vec<Element<'t>>) {
    // 1. Strip `<br />` between inner anchor closer and literal `[[/tab]]` (refcorr330-08/09).
    for elem in elements.iter_mut() {
        if let Element::Container(c) = elem
            && c.ctype() == ContainerType::Paragraph
            && starts_with_wikidot_scored_anchor(c.elements())
            && elems_concat_contains(c.elements(), "[[tabview]]")
        {
            let p_elems = c.elements_mut();
            let mut j = 0;
            while j + 2 < p_elems.len() {
                let is_inner_close = matches!(
                    p_elems[j],
                    Element::Partial(PartialElement::InlineAnchorClose(_))
                        | Element::Anchor { .. }
                );
                if is_inner_close
                    && matches!(p_elems[j + 1], Element::LineBreak)
                    && elems_text_starts_with(&p_elems[j + 2..], "[[/tab]]")
                {
                    p_elems.remove(j + 1);
                } else {
                    j += 1;
                }
            }
        }
    }

    // 2. Lower bare `InlineAnchorOpen(inner) ... LineBreak` between `Table(Advanced)`
    // (preceded by unclosed unscored outer `[[a]]`) and `DefinitionList` into concrete
    // bare `Element::Anchor`s so `inline_scope` does not wrap them in `<p>` (refcorr330-12/13/14).
    let mut i = 1;
    while i + 2 < elements.len() {
        let outer_open: Option<(
            AttributeMap<'t>,
            Option<crate::tree::AnchorTarget>,
            bool,
        )> = match &elements[i - 1] {
            Element::Container(p)
                if p.ctype() == ContainerType::Paragraph && p.elements().len() == 1 =>
            {
                if let Element::Partial(PartialElement::InlineAnchorOpen(attrs, target)) =
                    &p.elements()[0]
                    && is_wikidot_unscored_anchor_attrs(attrs)
                {
                    Some((clean_wikidot_anchor_attributes(attrs), *target, true))
                } else {
                    None
                }
            }
            Element::Partial(PartialElement::InlineAnchorOpen(attrs, target))
                if is_wikidot_unscored_anchor_attrs(attrs) =>
            {
                Some((clean_wikidot_anchor_attributes(attrs), *target, false))
            }
            _ => None,
        };
        let is_adv_table = matches!(
            &elements[i],
            Element::Table(t) if t.table_type == crate::tree::TableType::Advanced
        );
        if let Some((outer_attrs, outer_target, outer_in_para)) = outer_open
            && is_adv_table
            && let Element::Partial(PartialElement::InlineAnchorOpen(
                inner_attrs,
                inner_target,
            )) = &elements[i + 1]
            && is_wikidot_unscored_anchor_attrs(inner_attrs)
        {
            let inner_clean = clean_wikidot_anchor_attributes(inner_attrs);
            let inner_t = *inner_target;
            let mut dl_idx = i + 2;
            while dl_idx < elements.len()
                && !is_block_like_element(&elements[dl_idx])
                && !matches!(elements[dl_idx], Element::DefinitionList(_))
                && !is_anchor_open(&elements[dl_idx])
                && !is_anchor_close(&elements[dl_idx])
            {
                dl_idx += 1;
            }
            if dl_idx > i + 2
                && dl_idx < elements.len()
                && matches!(elements[dl_idx], Element::DefinitionList(_))
                && matches!(elements[dl_idx - 1], Element::LineBreak)
            {
                if outer_in_para {
                    if let Element::Container(p_mut) = &mut elements[i - 1] {
                        p_mut.elements_mut()[0] =
                            empty_anchor(&outer_attrs, outer_target);
                    }
                } else {
                    elements[i - 1] = empty_anchor(&outer_attrs, outer_target);
                }
                let mut inner_elems: Vec<_> = elements.drain(i + 1..dl_idx).collect();
                inner_elems.remove(0); // remove inner InlineAnchorOpen
                let lowered = vec![
                    empty_anchor(&outer_attrs, outer_target),
                    Element::Anchor {
                        elements: inner_elems,
                        attributes: inner_clean,
                        target: inner_t,
                    },
                ];
                elements.splice(i + 1..i + 1, lowered);
                // Drop up to 2 unmatched `InlineAnchorClose`s after the DefinitionList
                // (one for the inner `[[/a]]` and one for the outer `[[/a]]`).
                let mut dropped = 0usize;
                let mut scan = i + 4; // after empty_anchor, inner_anchor, DefinitionList
                while scan < elements.len() && dropped < 2 {
                    if is_anchor_close(&elements[scan]) {
                        elements.remove(scan);
                        dropped += 1;
                        continue;
                    }
                    if is_anchor_open(&elements[scan]) {
                        break;
                    }
                    if let Element::Container(c) = &mut elements[scan]
                        && c.ctype() == ContainerType::Paragraph
                    {
                        let pe = c.elements_mut();
                        let mut k = 0;
                        while k < pe.len() && dropped < 2 {
                            if is_anchor_open(&pe[k]) {
                                break;
                            }
                            if is_anchor_close(&pe[k]) {
                                pe.remove(k);
                                dropped += 1;
                            } else {
                                k += 1;
                            }
                        }
                        if pe.is_empty() {
                            elements.remove(scan);
                            continue;
                        }
                    }
                    scan += 1;
                }
                i += 3;
                continue;
            }
        }
        i += 1;
    }

    // 3. Unclosed outer scored `[[a_]]` followed by non-paragraph block(s) where a
    // Table(Advanced) or TabView contains an inner anchor, followed by a tail ending
    // in `InlineAnchorClose` (refcorr330-07/10).
    let mut i = 0;
    while i < elements.len() {
        let open_info: Option<(
            AttributeMap<'t>,
            Option<crate::tree::AnchorTarget>,
            bool,
        )> = match &elements[i] {
            Element::Partial(PartialElement::InlineAnchorOpen(attrs, target))
                if is_wikidot_scored_anchor_attrs(attrs) =>
            {
                Some((clean_wikidot_anchor_attributes(attrs), *target, false))
            }
            Element::Container(p)
                if p.ctype() == ContainerType::Paragraph && p.elements().len() == 1 =>
            {
                if let Element::Partial(PartialElement::InlineAnchorOpen(attrs, target)) =
                    &p.elements()[0]
                    && is_wikidot_scored_anchor_attrs(attrs)
                {
                    Some((clean_wikidot_anchor_attributes(attrs), *target, true))
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some((clean_attrs, target, in_para)) = open_info {
            let mut j = i + 1;
            let mut saw_inner_anchor_block = false;
            while j < elements.len()
                && ((is_block_like_element(&elements[j])
                    && !matches!(
                        &elements[j],
                        Element::Container(c) if c.ctype() == ContainerType::Paragraph
                    ))
                    || matches!(elements[j], Element::LineBreak | Element::LineBreaks(_))
                    || matches!(
                        &elements[j],
                        Element::Text(t) if t.chars().all(|c| matches!(c, '\n' | ' ' | '\t'))
                    ))
            {
                let is_anchor_holder = matches!(
                    &elements[j],
                    Element::Table(t) if t.table_type == crate::tree::TableType::Advanced
                ) || matches!(&elements[j], Element::TabView(_));
                if is_anchor_holder
                    && elements_contain_anchor(std::slice::from_ref(&elements[j]))
                {
                    saw_inner_anchor_block = true;
                }
                j += 1;
            }
            if saw_inner_anchor_block
                && j < elements.len()
                && let Element::Container(p) = &elements[j]
                && p.ctype() == ContainerType::Paragraph
                && para_ends_with_single_anchor_close(p.elements())
            {
                if in_para {
                    if let Element::Container(p_mut) = &mut elements[i] {
                        p_mut.elements_mut()[0] = empty_anchor(&clean_attrs, target);
                    }
                } else {
                    elements[i] = empty_anchor(&clean_attrs, target);
                }
                if let Element::Container(tail_mut) = &mut elements[j] {
                    tail_mut.elements_mut().pop();
                }
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
}

#[inline(never)]
fn lower_wikidot_unscored_outer_bq_inner_scored<'t>(
    pair: &mut [Element<'t>],
    outer_attrs: &AttributeMap<'t>,
    outer_target: Option<crate::tree::AnchorTarget>,
) -> bool {
    let Element::Container(second) = &pair[1] else {
        return false;
    };
    let bq_elems = second.elements();

    // Case A (rc328-16 / rc328-17):
    // `[..., inner scored anchor, Blockquote([Paragraph([..., InlineAnchorClose])])]`
    if bq_elems.len() >= 2
        && let Some(Element::Container(child_bq)) = bq_elems.last()
        && child_bq.ctype() == ContainerType::Blockquote
        && child_bq.elements().len() == 1
        && let Some(Element::Container(child_p)) = child_bq.elements().first()
        && child_p.ctype() == ContainerType::Paragraph
        && para_ends_with_single_anchor_close(child_p.elements())
    {
        let lead_slice = &bq_elems[..bq_elems.len() - 1];
        let scored_inner_range: Option<(bool, usize)> = if lead_slice.len() == 1
            && let Element::Container(lp) = &lead_slice[0]
            && lp.ctype() == ContainerType::Paragraph
            && let Some(c_idx) = find_wikidot_scored_anchor_close(lp.elements(), 0)
            && c_idx + 1 == lp.elements().len()
        {
            Some((true, c_idx))
        } else if let Some(c_idx) = find_wikidot_scored_anchor_close(lead_slice, 0)
            && c_idx + 1 == lead_slice.len()
        {
            Some((false, c_idx))
        } else {
            None
        };
        if let Some((in_para, _)) = scored_inner_range {
            if let Element::Container(first_mut) = &mut pair[0] {
                lower_inline_anchors_with_trailing_open(first_mut.elements_mut());
            }
            if let Element::Container(second_mut) = &mut pair[1] {
                let mut child_bq_elem = second_mut.elements_mut().pop().unwrap();
                let mut lead_elems = if in_para {
                    match second_mut.elements_mut().remove(0) {
                        Element::Container(mut p) => std::mem::take(p.elements_mut()),
                        _ => unreachable!(),
                    }
                } else {
                    std::mem::take(second_mut.elements_mut())
                };
                let (inner_attrs, inner_target) = match lead_elems.remove(0) {
                    Element::Partial(PartialElement::InlineAnchorOpen(a, t)) => {
                        (clean_wikidot_anchor_attributes(&a), t)
                    }
                    _ => unreachable!(),
                };
                lead_elems.pop(); // remove inner InlineAnchorClose
                let inner_anchor = Element::Anchor {
                    elements: lead_elems,
                    attributes: inner_attrs,
                    target: inner_target,
                };
                if let Element::Container(cbq) = &mut child_bq_elem {
                    let mut inner_p = match cbq.elements_mut().remove(0) {
                        Element::Container(mut p) => std::mem::take(p.elements_mut()),
                        _ => unreachable!(),
                    };
                    inner_p.pop(); // remove outer InlineAnchorClose
                    *cbq.elements_mut() = inner_p;
                }
                *second_mut.elements_mut() = vec![
                    empty_anchor(outer_attrs, outer_target),
                    empty_anchor(outer_attrs, outer_target),
                    inner_anchor,
                    child_bq_elem,
                ];
            }
            return true;
        }
    }

    // Case B (rc328-18):
    // `[Paragraph([scored_open, ..., scored_close, LineBreak?, cont..., outer_close])]`
    // or bare `[scored_open, ..., scored_close, LineBreak?, cont..., outer_close]`
    let (in_para, close_idx, total_len) = if bq_elems.len() == 1
        && let Element::Container(p) = &bq_elems[0]
        && p.ctype() == ContainerType::Paragraph
        && let Some(c_idx) = find_wikidot_scored_anchor_close(p.elements(), 0)
        && c_idx + 2 <= p.elements().len()
        && is_anchor_close(p.elements().last().unwrap())
        && !p.elements()[c_idx + 1..p.elements().len() - 1]
            .iter()
            .any(|e| is_anchor_open(e) || is_anchor_close(e))
    {
        (true, c_idx, p.elements().len())
    } else if let Some(c_idx) = find_wikidot_scored_anchor_close(bq_elems, 0)
        && c_idx + 2 <= bq_elems.len()
        && is_anchor_close(bq_elems.last().unwrap())
        && !bq_elems[c_idx + 1..bq_elems.len() - 1]
            .iter()
            .any(|e| is_anchor_open(e) || is_anchor_close(e))
    {
        (false, c_idx, bq_elems.len())
    } else {
        return false;
    };

    if total_len <= close_idx + 2 {
        return false;
    }

    if let Element::Container(first_mut) = &mut pair[0] {
        lower_inline_anchors_with_trailing_open(first_mut.elements_mut());
    }
    if let Element::Container(second_mut) = &mut pair[1] {
        let mut all = if in_para {
            match second_mut.elements_mut().remove(0) {
                Element::Container(mut p) => std::mem::take(p.elements_mut()),
                _ => unreachable!(),
            }
        } else {
            std::mem::take(second_mut.elements_mut())
        };
        let mut rest = all.split_off(close_idx + 1);
        rest.pop(); // remove outer InlineAnchorClose
        while matches!(rest.first(), Some(Element::LineBreak)) {
            rest.remove(0);
        }
        let (inner_attrs, inner_target) = match all.remove(0) {
            Element::Partial(PartialElement::InlineAnchorOpen(a, t)) => {
                (clean_wikidot_anchor_attributes(&a), t)
            }
            _ => unreachable!(),
        };
        all.pop(); // remove inner InlineAnchorClose
        let inner_anchor = Element::Anchor {
            elements: all,
            attributes: inner_attrs,
            target: inner_target,
        };
        let mut new_bq = vec![
            empty_anchor(outer_attrs, outer_target),
            empty_anchor(outer_attrs, outer_target),
            inner_anchor,
            Element::LineBreak,
        ];
        new_bq.extend(rest);
        *second_mut.elements_mut() = new_bq;
    }
    true
}

fn lower_wikidot_cross_blockquote_anchors<'t>(elements: &mut Vec<Element<'t>>) {
    let mut i = 0;
    while i < elements.len() {
        // #844 / rc286-12: Bare scored `[[a_]]` inline run before a single-paragraph
        // Blockquote whose paragraph has `Close, LineBreak, continuation`.
        if !is_block_like_element(&elements[i]) {
            let mut bq_idx = i;
            while bq_idx < elements.len() && !is_block_like_element(&elements[bq_idx]) {
                bq_idx += 1;
            }
            if bq_idx < elements.len()
                && let Element::Container(bq) = &elements[bq_idx]
                && bq.ctype() == ContainerType::Blockquote
                && bq.elements().len() == 1
                && let Some(Element::Container(bq_para)) = bq.elements().first()
                && bq_para.ctype() == ContainerType::Paragraph
                && let Some(close_idx) =
                    para_anchor_close_before_continuation(bq_para.elements())
                && let Some((_, clean_attrs, target, true, false)) =
                    inspect_trailing_open_anchor(&elements[i..bq_idx])
            {
                let mut lead: Vec<_> = elements.drain(i..bq_idx).collect();
                lower_inline_anchors_with_trailing_open(&mut lead);
                elements.insert(
                    i,
                    Element::Container(Container::new(
                        ContainerType::Paragraph,
                        lead,
                        AttributeMap::new(),
                    )),
                );
                if let Element::Container(bq_mut) = &mut elements[i + 1] {
                    if let Element::Container(bq_para_mut) = &mut bq_mut.elements_mut()[0]
                    {
                        bq_para_mut.elements_mut().drain(close_idx..close_idx + 2);
                    }
                    bq_mut
                        .elements_mut()
                        .insert(0, empty_anchor(&clean_attrs, target));
                }
                i += 2;
                continue;
            }
        }

        // #844: Scored `[[a_]]` opening in a Paragraph with content and closing
        // inside an immediately following single-paragraph Blockquote.
        if i + 1 < elements.len()
            && let (Element::Container(first), Element::Container(second)) =
                (&elements[i], &elements[i + 1])
            && first.ctype() == ContainerType::Paragraph
            && second.ctype() == ContainerType::Blockquote
            && second.elements().len() == 1
            && let Some(Element::Container(bq_para)) = second.elements().first()
            && bq_para.ctype() == ContainerType::Paragraph
            && para_ends_with_single_anchor_close(bq_para.elements())
            && let Some((_, clean_attrs, target, true, false)) =
                inspect_trailing_open_anchor(first.elements())
        {
            if let Element::Container(first_mut) = &mut elements[i] {
                lower_inline_anchors_with_trailing_open(first_mut.elements_mut());
            }
            if let Element::Container(second_mut) = &mut elements[i + 1] {
                let mut inner = match second_mut.elements_mut().remove(0) {
                    Element::Container(mut p) => std::mem::take(p.elements_mut()),
                    _ => unreachable!(),
                };
                inner.pop(); // remove InlineAnchorClose
                second_mut.elements_mut().push(Element::Anchor {
                    elements: inner,
                    attributes: clean_attrs,
                    target,
                });
            }
            i += 2;
            continue;
        }

        if let Element::Container(bq) = &mut elements[i]
            && bq.ctype() == ContainerType::Blockquote
        {
            let lowered_depth_drop_cont =
                lower_wikidot_blockquote_anchor_tree(bq.elements_mut());
            if lowered_depth_drop_cont
                && i + 1 < elements.len()
                && !is_block_like_element(&elements[i + 1])
            {
                // #820 (rc288-04): trailing bare inline text after a lowered
                // depth-drop scored-anchor blockquote wraps in `<p>`.
                let mut end = i + 1;
                while end < elements.len() && !is_block_like_element(&elements[end]) {
                    end += 1;
                }
                let tail: Vec<_> = elements.drain(i + 1..end).collect();
                elements.insert(
                    i + 1,
                    Element::Container(Container::new(
                        ContainerType::Paragraph,
                        tail,
                        AttributeMap::new(),
                    )),
                );
            }
        }
        i += 1;
    }
}

/// Finds a single-branch leading `Blockquote` chain ending in a `Blockquote`
/// whose elements have a single trailing unclosed scored `InlineAnchorOpen`
/// (no prior pairs, no child blockquotes). Intermediate blockquotes may have
/// either `[child_bq]` or `[child_bq, Paragraph(no anchor partials)]`.
fn inspect_scored_depth_drop_chain<'t>(
    bq_elems: &[Element<'t>],
) -> Option<(usize, AttributeMap<'t>, Option<crate::tree::AnchorTarget>)> {
    if let Some((_, attrs, target, true, false)) = inspect_trailing_open_anchor(bq_elems)
        && !bq_elems.iter().any(|e| {
            matches!(e, Element::Container(c) if c.ctype() == ContainerType::Blockquote)
        })
    {
        return Some((0, attrs, target));
    }
    let valid_intermediate = match bq_elems {
        [Element::Container(child)] if child.ctype() == ContainerType::Blockquote => true,
        [Element::Container(child), Element::Container(para)]
            if child.ctype() == ContainerType::Blockquote
                && para.ctype() == ContainerType::Paragraph
                && !has_any_anchor_partial(para.elements()) =>
        {
            true
        }
        _ => false,
    };
    if !valid_intermediate {
        return None;
    }
    let Element::Container(child) = &bq_elems[0] else {
        unreachable!();
    };
    let (depth, attrs, target) = inspect_scored_depth_drop_chain(child.elements())?;
    Some((depth + 1, attrs, target))
}

fn lower_scored_depth_drop_chain<'t>(
    bq_elems: &mut Vec<Element<'t>>,
    depth: usize,
    attrs: &AttributeMap<'t>,
    target: Option<crate::tree::AnchorTarget>,
) {
    if depth == 0 {
        lower_inline_anchors_with_trailing_open(bq_elems);
        return;
    }
    if let Element::Container(child) = &mut bq_elems[0] {
        lower_scored_depth_drop_chain(child.elements_mut(), depth - 1, attrs, target);
    }
    if depth == 1 {
        bq_elems.insert(1, empty_anchor(attrs, target));
    }
}

/// Lowers cross-depth anchor crossings inside a `Blockquote`'s children.
/// Returns `true` if a depth-drop scored-anchor continuation (#820/#843/#845)
/// was lowered at this blockquote level.
fn lower_wikidot_blockquote_anchor_tree<'t>(elems: &mut Vec<Element<'t>>) -> bool {
    // 1. Multi-step bounce (#843, rc293-01):
    //    `[Blockquote([Blockquote([Open(scored), d3])]), Paragraph(d1), Blockquote([Paragraph(d2, Close, LB, tail)])]`
    if elems.len() == 3
        && let (
            Element::Container(first_bq),
            Element::Container(mid_para),
            Element::Container(last_bq),
        ) = (&elems[0], &elems[1], &elems[2])
        && first_bq.ctype() == ContainerType::Blockquote
        && first_bq.elements().len() == 1
        && mid_para.ctype() == ContainerType::Paragraph
        && !has_any_anchor_partial(mid_para.elements())
        && last_bq.ctype() == ContainerType::Blockquote
        && last_bq.elements().len() == 1
        && let Some(Element::Container(last_para)) = last_bq.elements().first()
        && last_para.ctype() == ContainerType::Paragraph
        && let Some(close_idx) =
            para_anchor_close_before_continuation(last_para.elements())
        && let Some((chain_depth, attrs, target)) =
            inspect_scored_depth_drop_chain(first_bq.elements())
        && chain_depth >= 1
    {
        if let Element::Container(first_mut) = &mut elems[0] {
            lower_scored_depth_drop_chain(
                first_mut.elements_mut(),
                chain_depth,
                &attrs,
                target,
            );
        }
        if let Element::Container(mid_mut) = &mut elems[1] {
            let inner = std::mem::take(mid_mut.elements_mut());
            mid_mut.elements_mut().push(Element::Anchor {
                elements: inner,
                attributes: attrs.clone(),
                target,
            });
        }
        if let Element::Container(last_mut) = &mut elems[2] {
            if let Element::Container(last_para_mut) = &mut last_mut.elements_mut()[0] {
                last_para_mut.elements_mut().drain(close_idx..close_idx + 2);
            }
            last_mut
                .elements_mut()
                .insert(0, empty_anchor(&attrs, target));
        }
        return true;
    }

    // 2. Depth-drop scored anchor with continuation (#820/#843/#845:
    //    rc288-01, rc288-02, rc288-04, rc293-02, rc293-08, rc293-09):
    //    `[Blockquote(chain...), Paragraph(d1, Close, LB, tail)]`
    if elems.len() == 2
        && let (Element::Container(first_bq), Element::Container(close_para)) =
            (&elems[0], &elems[1])
        && first_bq.ctype() == ContainerType::Blockquote
        && close_para.ctype() == ContainerType::Paragraph
        && let Some(close_idx) =
            para_anchor_close_before_continuation(close_para.elements())
        && let Some((chain_depth, attrs, target)) =
            inspect_scored_depth_drop_chain(first_bq.elements())
    {
        if let Element::Container(first_mut) = &mut elems[0] {
            lower_scored_depth_drop_chain(
                first_mut.elements_mut(),
                chain_depth,
                &attrs,
                target,
            );
        }
        if let Element::Container(close_mut) = &mut elems[1] {
            close_mut.elements_mut().drain(close_idx..close_idx + 2);
        }
        if chain_depth == 0 {
            elems.insert(1, empty_anchor(&attrs, target));
        }
        return true;
    }

    // 3. Unscored `[[a]]` with trailing ` _` before depth-drop + continuation (#845, rc293-10):
    //    `[Blockquote([Paragraph([Open(unscored), ..., LineBreak])]), Paragraph(d1, Close, LB, tail)]`
    if elems.len() == 2
        && let (Element::Container(first_bq), Element::Container(close_para)) =
            (&elems[0], &elems[1])
        && first_bq.ctype() == ContainerType::Blockquote
        && first_bq.elements().len() == 1
        && let Some(Element::Container(inner_para)) = first_bq.elements().first()
        && inner_para.ctype() == ContainerType::Paragraph
        && matches!(inner_para.elements().last(), Some(Element::LineBreak))
        && let Some((_, attrs, target, false, false)) =
            inspect_trailing_open_anchor(inner_para.elements())
        && close_para.ctype() == ContainerType::Paragraph
        && let Some(close_idx) =
            para_anchor_close_before_continuation(close_para.elements())
    {
        if let Element::Container(first_mut) = &mut elems[0] {
            if let Element::Container(inner_para_mut) = &mut first_mut.elements_mut()[0] {
                lower_inline_anchors_with_trailing_open(inner_para_mut.elements_mut());
            }
            first_mut.elements_mut().push(empty_anchor(&attrs, target));
        }
        if let Element::Container(close_mut) = &mut elems[1] {
            let p_elems = close_mut.elements_mut();
            let before: Vec<_> = p_elems.drain(..close_idx).collect();
            p_elems.remove(0); // remove InlineAnchorClose, keep LineBreak + tail
            p_elems.insert(
                0,
                Element::Anchor {
                    elements: before,
                    attributes: attrs,
                    target,
                },
            );
        }
        return false;
    }

    // 4. Scored step-up with continuation (#820, rc288-03) or second scored anchor
    //    step-up without continuation (#821, rc288-06, rc288-07):
    //    `[...inline..., Blockquote([Paragraph(..., Close, ...)]), ...optional trailing...]`
    if let Some(bq_idx) = elems.iter().position(
        |e| matches!(e, Element::Container(c) if c.ctype() == ContainerType::Blockquote),
    ) && bq_idx > 0
        && let Some((_, _attrs, _target, true, had_prior_pair)) =
            inspect_trailing_open_anchor(&elems[..bq_idx])
        && let Element::Container(child_bq) = &elems[bq_idx]
        && child_bq.elements().len() == 1
        && let Some(Element::Container(child_para)) = child_bq.elements().first()
        && child_para.ctype() == ContainerType::Paragraph
    {
        if let Some(close_idx) =
            para_anchor_close_before_continuation(child_para.elements())
        {
            // rc288-03: remove InlineAnchorClose + LineBreak, glue d2tail.
            let mut lead: Vec<_> = elems.drain(..bq_idx).collect();
            lower_inline_anchors_with_trailing_open(&mut lead);
            if let Element::Container(child_mut) = &mut elems[0]
                && let Element::Container(child_para_mut) =
                    &mut child_mut.elements_mut()[0]
            {
                child_para_mut
                    .elements_mut()
                    .drain(close_idx..close_idx + 2);
            }
            elems.splice(0..0, lead);
            return false;
        }
        if had_prior_pair && para_ends_with_single_anchor_close(child_para.elements()) {
            // #821 (rc288-06, rc288-07): second scored anchor on line crossing into
            // nested blockquote unwraps `<p>x3</p>` -> `x3`.
            let mut lead: Vec<_> = elems.drain(..bq_idx).collect();
            lower_inline_anchors_with_trailing_open(&mut lead);
            if let Element::Container(child_mut) = &mut elems[0] {
                let mut inner = match child_mut.elements_mut().remove(0) {
                    Element::Container(mut p) => std::mem::take(p.elements_mut()),
                    _ => unreachable!(),
                };
                inner.pop(); // remove InlineAnchorClose
                *child_mut.elements_mut() = inner;
            }
            elems.splice(0..0, lead);
            return false;
        }
    }

    // 5. Second scored anchor depth-drop without continuation (#821, rc288-08):
    //    `[Blockquote([...paired..., Open(scored), x2]), Paragraph([x3, Close])]`
    if elems.len() == 2
        && let (Element::Container(first_bq), Element::Container(close_para)) =
            (&elems[0], &elems[1])
        && first_bq.ctype() == ContainerType::Blockquote
        && close_para.ctype() == ContainerType::Paragraph
        && para_ends_with_single_anchor_close(close_para.elements())
        && let Some((_, attrs, target, true, true)) =
            inspect_trailing_open_anchor(first_bq.elements())
    {
        if let Element::Container(first_mut) = &mut elems[0] {
            lower_inline_anchors_with_trailing_open(first_mut.elements_mut());
        }
        let mut inner = match elems.remove(1) {
            Element::Container(mut p) => std::mem::take(p.elements_mut()),
            _ => unreachable!(),
        };
        inner.pop(); // remove InlineAnchorClose
        elems.push(Element::Anchor {
            elements: inner,
            attributes: attrs,
            target,
        });
        return false;
    }

    // 6. Unscored lead + scored second anchor step-up without continuation (#821, rc288-09):
    //    `[Paragraph([...paired..., Open(scored), x2]), Blockquote([Paragraph([x3, Close])])]`
    if elems.len() == 2
        && let (Element::Container(first_para), Element::Container(child_bq)) =
            (&elems[0], &elems[1])
        && first_para.ctype() == ContainerType::Paragraph
        && child_bq.ctype() == ContainerType::Blockquote
        && child_bq.elements().len() == 1
        && let Some(Element::Container(child_para)) = child_bq.elements().first()
        && child_para.ctype() == ContainerType::Paragraph
        && para_ends_with_single_anchor_close(child_para.elements())
        && let Some((_, attrs, target, true, true)) =
            inspect_trailing_open_anchor(first_para.elements())
    {
        if let Element::Container(first_mut) = &mut elems[0] {
            lower_inline_anchors_with_trailing_open(first_mut.elements_mut());
        }
        if let Element::Container(child_mut) = &mut elems[1] {
            let mut inner = match child_mut.elements_mut().remove(0) {
                Element::Container(mut p) => std::mem::take(p.elements_mut()),
                _ => unreachable!(),
            };
            inner.pop(); // remove InlineAnchorClose
            child_mut.elements_mut().push(Element::Anchor {
                elements: inner,
                attributes: attrs,
                target,
            });
        }
        return false;
    }

    // Recurse into nested Blockquotes (e.g. rc288-02, rc293-09: `>>>` -> `>>`).
    let mut any_depth_drop_cont = false;
    for elem in elems.iter_mut() {
        if let Element::Container(child) = elem
            && child.ctype() == ContainerType::Blockquote
        {
            any_depth_drop_cont |=
                lower_wikidot_blockquote_anchor_tree(child.elements_mut());
        }
    }
    any_depth_drop_cont
}

/// Live's blockquote rule reassembles quoted lines for the later rules, so a
/// closed numbered list on the last quoted line can absorb the blockquote's
/// own close token when a scored alias close ate the newline in front of it.
/// libtidy then repairs the crossing and leaves a stray unclosed `<ul>`
/// opener after the quote. Marks that last blockquote so the Wikidot renderer
/// emits those bytes (nothing when footnotes append a footer after the body).
pub(crate) fn mark_wikidot_quote_list_repairs(
    elements: &mut [Element<'_>],
    has_trailing_footer: bool,
) {
    if has_trailing_footer {
        return;
    }
    let Some(last) = elements.last_mut() else {
        return;
    };
    if !wikidot_crossed_numbered_quote(last) {
        return;
    }
    let Element::Container(container) = last else {
        return;
    };
    container
        .attributes_mut()
        .insert(WIKIDOT_QUOTE_LIST_REPAIR_MARKER, cow!(""));
}

fn wikidot_crossed_numbered_quote(element: &Element<'_>) -> bool {
    let Element::Container(container) = element else {
        return false;
    };
    if container.ctype() != ContainerType::Blockquote {
        return false;
    }
    match container.elements().last() {
        Some(Element::List {
            ltype: ListType::Numbered,
            items,
            ..
        }) => items.last().is_some_and(|item| match item {
            ListItem::Elements { elements, .. } => {
                ParagraphStack::wikidot_run_ends_with_scored_alias(elements)
            }
            ListItem::SubList { .. } => false,
        }),
        Some(inner @ Element::Container(inner_container))
            if inner_container.ctype() == ContainerType::Blockquote =>
        {
            wikidot_crossed_numbered_quote(inner)
        }
        _ => false,
    }
}

/// Live Wikidot's span and anchor rules delete the whitespace run in front of
/// a scored `[[span_]]` or `[[a_]]` opener from that run's first newline on,
/// so the newline does not separate the previous line from the opener's
/// chunk. Spaces before that first newline stay. Returns the number of run
/// tokens to skip when a paired scored alias opener follows; an unpaired
/// opener is literal text and keeps its break.
fn wikidot_scored_alias_open_joins_previous_line<'r, 't>(
    parser: &Parser<'r, 't>,
) -> Option<usize>
where
    'r: 't,
{
    if !parser.settings().layout.legacy() {
        return None;
    }
    debug_assert!(matches!(
        parser.current().token,
        Token::LineBreak | Token::ParagraphBreak
    ));
    wikidot_scored_alias_open_in_run(parser, true)
}

pub(crate) fn wikidot_scored_alias_open_after_break<'r, 't>(
    parser: &Parser<'r, 't>,
) -> bool
where
    'r: 't,
{
    parser.settings().layout.legacy()
        && matches!(
            parser.look_ahead(0).map(|token| token.token),
            Some(Token::LineBreak | Token::ParagraphBreak)
        )
        && wikidot_scored_alias_open_in_run(parser, false).is_some()
}

pub(crate) fn wikidot_scored_alias_open_here<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    if !parser.settings().layout.legacy() || parser.current().token != Token::LeftBlock {
        return false;
    }
    let source = parser.full_text().inner();
    let head = &source[parser.current().span.end.min(source.len())..];
    let name_end = head
        .find(|character: char| character.is_whitespace() || character == ']')
        .unwrap_or(head.len());
    let Some(base) = head[..name_end].strip_suffix('_') else {
        return false;
    };
    if !(base.eq_ignore_ascii_case("span") || base.eq_ignore_ascii_case("a")) {
        return false;
    }
    let mut probe = parser.clone();
    crate::parsing::rule::impls::RULE_BLOCK
        .try_consume(&mut probe)
        .is_ok()
}

/// Scans one whitespace/break run for a scored alias opener. The run starts
/// at the parser's current token (`start_at_current`, used when that token is
/// the first newline) or at the next token (used when the current token is
/// the whitespace before the break). The opener only eats the run when its
/// rule really pairs, so the block rule is replayed on a probe parser
/// positioned at the opener.
fn wikidot_scored_alias_open_in_run<'r, 't>(
    parser: &Parser<'r, 't>,
    start_at_current: bool,
) -> Option<usize>
where
    'r: 't,
{
    let source = parser.full_text().inner();
    let mut steps = 0usize;
    let mut saw_break = false;
    let mut index = 0usize;
    loop {
        let (token, remaining_index) = if start_at_current && index == 0 {
            (parser.current(), 0)
        } else {
            let remaining_index = if start_at_current { index - 1 } else { index };
            (parser.remaining().get(remaining_index)?, remaining_index)
        };
        match token.token {
            Token::LineBreak | Token::ParagraphBreak => {
                saw_break = true;
                steps += 1;
            }
            Token::Whitespace => steps += 1,
            Token::LeftBlock => {
                if !saw_break {
                    return None;
                }
                let head = source.get(token.span.end..)?;
                let name_end = head
                    .find(|character: char| character.is_whitespace() || character == ']')
                    .unwrap_or(head.len());
                let base = head[..name_end].strip_suffix('_')?;
                if !(base.eq_ignore_ascii_case("span") || base.eq_ignore_ascii_case("a"))
                {
                    return None;
                }
                if start_at_current && index == 0 {
                    return None;
                }
                let mut probe = parser.clone();
                probe.step_to_remaining(remaining_index);
                let rule = crate::parsing::rule::impls::RULE_BLOCK;
                return rule.try_consume(&mut probe).ok().map(|_| steps);
            }
            _ => return None,
        }
        index += 1;
    }
}

/// Live Wikidot's span rule deletes the whitespace run after a scored
/// `[[/span]]` or `[[/a]]` when that run starts with a newline, before the
/// list, definition, table, alignment, tabview and center rules look for a
/// line start. Returns the tokens to skip when the next line begins one of
/// those constructs; earlier line rules (quote, heading, rule lines) and
/// plain text keep their existing handling.
fn wikidot_source_ends_with_anchor_close_ws(source: &str) -> bool {
    let trimmed = source.trim_end_matches([' ', '\t', '\r', '\n']);
    trimmed
        .len()
        .checked_sub(6)
        .is_some_and(|start| trimmed.as_bytes()[start..].eq_ignore_ascii_case(b"[[/a]]"))
}

fn wikidot_scored_anchor_close_before_eof_ws(parser: &Parser<'_, '_>) -> bool {
    let source = parser.full_text().inner();
    let start = parser.current().span.start;
    let before = source.get(..start).unwrap_or("");
    let ends_with_anchor_close = before
        .len()
        .checked_sub(6)
        .is_some_and(|idx| before.as_bytes()[idx..].eq_ignore_ascii_case(b"[[/a]]"));
    if !ends_with_anchor_close {
        return false;
    }
    std::iter::once(parser.current())
        .chain(parser.remaining().iter())
        .all(|token| {
            matches!(
                token.token,
                Token::Whitespace
                    | Token::LineBreak
                    | Token::ParagraphBreak
                    | Token::InputEnd
            )
        })
}

fn wikidot_scored_close_joins_late_line(parser: &Parser<'_, '_>) -> Option<usize> {
    let source = parser.full_text().inner();
    let start = parser.current().span.start;
    if !source[..start].ends_with("]]") {
        return None;
    }
    let tokens = std::iter::once(parser.current()).chain(parser.remaining().iter());
    let mut steps = 0;
    let mut window = tokens.skip_while(|token| {
        let skip = matches!(
            token.token,
            Token::LineBreak | Token::ParagraphBreak | Token::Whitespace
        );
        if skip {
            steps += 1;
        }
        skip
    });
    let first = window.next()?;
    let second = window.next().map(|token| token.token);
    let late = match first.token {
        Token::BulletItem | Token::NumberedItem | Token::Colon | Token::Equals => {
            second == Some(Token::Whitespace)
        }
        Token::TableColumn
        | Token::TableColumnRight
        | Token::TableColumnCenter
        | Token::TableColumnTitle => true,
        Token::LeftBlock => {
            let head = &source[first.span.end..];
            let name_end = head
                .find(|c: char| c.is_whitespace() || c == ']')
                .unwrap_or(head.len());
            let name = &head[..name_end];
            ["=", "==", "<", ">", "tabview", "tabs"]
                .iter()
                .any(|late| name.eq_ignore_ascii_case(late))
        }
        _ => false,
    };
    late.then_some(steps)
}

fn wikidot_literal_gallery_close<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    if !parser.start_of_line() || parser.current().token != Token::LeftBlockEnd {
        return false;
    }

    let mut close = parser.clone();
    close
        .get_end_block()
        .is_ok_and(|name| name.eq_ignore_ascii_case("gallery"))
        && matches!(
            close.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        )
}

/// BRIEF-MF65b: in the escaped region (after a numbered lost-owner
/// formation closed its enclosing numbered list), a bare `[[/li]]`,
/// `[[/ol]]` or `[[/ul]]` alone on its line is a silent no-op in live.
/// Returns the byte one past the line's `]]` when the current line is one.
fn wikidot_tail_stray_closer_line<'r, 't>(parser: &Parser<'r, 't>) -> Option<usize>
where
    'r: 't,
{
    let source = parser.full_text().inner();
    let start = parser.current().span.start.min(source.len());
    let line_start = source[..start].rfind('\n').map_or(0, |offset| offset + 1);
    let line_end = source[start..]
        .find('\n')
        .map_or(source.len(), |offset| start + offset);
    let raw = &source[line_start..line_end];
    let line = raw.trim_matches([' ', '\t']);
    let inner = line
        .strip_prefix("[[/")
        .and_then(|inner| inner.strip_suffix("]]"))
        .map(str::trim);
    let is_stray = matches!(inner, Some(name)
        if name.eq_ignore_ascii_case("li")
            || name.eq_ignore_ascii_case("ol")
            || name.eq_ignore_ascii_case("ul"));
    if !is_stray {
        return None;
    }
    let lead = raw.len() - raw.trim_start_matches([' ', '\t']).len();
    Some(line_start + lead + line.len())
}

#[derive(Clone, Copy)]
struct WikidotPipeSwallowedListClose {
    source_len: usize,
    close_start: usize,
    close_end: usize,
}

thread_local! {
    static WIKIDOT_PIPE_SWALLOWED_LIST_CLOSE: std::cell::Cell<
        Option<WikidotPipeSwallowedListClose>,
    > = const { std::cell::Cell::new(None) };
}

pub(crate) fn set_wikidot_pipe_swallowed_list_close(
    source_len: usize,
    close_start: usize,
    close_end: usize,
) {
    WIKIDOT_PIPE_SWALLOWED_LIST_CLOSE.with(|cell| {
        cell.set(Some(WikidotPipeSwallowedListClose {
            source_len,
            close_start,
            close_end,
        }));
    });
}

fn consume_wikidot_pipe_swallowed_list_close(
    parser: &mut Parser<'_, '_>,
) -> Result<bool, ParseError> {
    if !parser.settings().layout.legacy() || parser.discarding_hidden_body() {
        return Ok(false);
    }
    let source_len = parser.full_text().inner().len();
    let Some(state) = WIKIDOT_PIPE_SWALLOWED_LIST_CLOSE.with(|cell| cell.get()) else {
        return Ok(false);
    };
    if state.source_len != source_len {
        WIKIDOT_PIPE_SWALLOWED_LIST_CLOSE.with(|cell| cell.set(None));
        return Ok(false);
    }
    let matches_here = parser.current().span.start == state.close_start
        || (parser.current().token == Token::LineBreak
            && parser
                .look_ahead(0)
                .is_some_and(|tok| tok.span.start == state.close_start));
    if !matches_here {
        return Ok(false);
    }
    WIKIDOT_PIPE_SWALLOWED_LIST_CLOSE.with(|cell| cell.set(None));
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < state.close_end
    {
        parser.step()?;
    }
    Ok(true)
}

#[inline(never)]
fn wikidot_unscored_explicit_list_has_internal_blank_at_eof(
    full_text: &str,
    rule_start: usize,
    after_start: usize,
) -> bool {
    full_text
        .get(rule_start..after_start)
        .is_some_and(|c| c.contains("\n\n") || c.contains("\r\n\r\n"))
        && full_text
            .get(after_start..)
            .is_some_and(|r| r.bytes().all(|b| b == b'\n'))
}

#[inline(never)]
fn wikidot_unscored_explicit_list_bare_lead_at_boundary(
    full_text: &str,
    rule_start: usize,
    after_start: usize,
) -> bool {
    let Some(before) = full_text.get(..rule_start) else {
        return false;
    };
    let consumed = full_text.get(rule_start..after_start).unwrap_or("");
    let rest = full_text.get(after_start..).unwrap_or("");
    let at_eof = rest.bytes().all(|b| b == b'\n');
    if !before.ends_with('\n') {
        return false;
    }
    if consumed.contains("\n\n") || consumed.contains("\r\n\r\n") {
        return false;
    }
    let before_nl = &before[..before.len() - 1];
    if before_nl.ends_with('\n') {
        return false;
    }
    let Some(prev_nl) = before_nl.rfind('\n') else {
        return false;
    };
    if before_nl[..prev_nl].trim().is_empty() {
        return false;
    }
    if at_eof {
        return true;
    }
    let consumed_trailing_nls =
        consumed.bytes().rev().take_while(|&b| b == b'\n').count();
    let rest_leading_nls = rest.bytes().take_while(|&b| b == b'\n').count();
    let total_nls = consumed_trailing_nls + rest_leading_nls;
    if !(1..=2).contains(&total_nls) {
        return false;
    }
    let next_line = rest[rest_leading_nls..].split('\n').next().unwrap_or("");
    let next_line = next_line.strip_suffix('\r').unwrap_or(next_line);
    let is_heading = {
        let pluses = next_line.bytes().take_while(|&b| b == b'+').count();
        (1..=6).contains(&pluses)
            && next_line.as_bytes().get(pluses).is_some_and(|&b| b == b' ')
            && !next_line[pluses + 1..].trim().is_empty()
    };
    let is_horiz = {
        let trimmed = next_line.trim_end_matches([' ', '\t']);
        trimmed.len() >= 4 && trimmed.bytes().all(|b| b == b'-')
    };
    is_heading || is_horiz
}

/// REFCORR204 (#473): when a root scored explicit list (`[[ul_]]`/`[[ol_]]`)
/// has a non-pipe prose lead and is followed across 1-2 newlines by trailing
/// prose (rather than EOF or a block rule such as `----`), live Wikidot keeps
/// the preceding prose wrapped in `<p>...</p>` while leaving the trailing prose
/// bare.
fn wikidot_note_head_eaten_by_scored_anchor(source: &str, opener_start: usize) -> bool {
    let Some(rest) = source.get(opener_start..) else {
        return false;
    };
    let Some(head) = rest.get(.."[[note]]".len()) else {
        return false;
    };
    if !head.eq_ignore_ascii_case("[[note]]") {
        return false;
    }
    let after_head = &rest["[[note]]".len()..];
    let Some(after_nl) = after_head
        .strip_prefix("\r\n")
        .or_else(|| after_head.strip_prefix('\n'))
    else {
        return false;
    };
    let Some(prefix) = after_nl.get(..4) else {
        return false;
    };
    if !prefix.eq_ignore_ascii_case("[[a_")
        || !matches!(after_nl.as_bytes().get(4), Some(b']' | b' ' | b'\t'))
    {
        return false;
    }
    after_nl.to_ascii_lowercase().contains("[[/a]]")
}

fn wikidot_scored_explicit_list_span_end(text: &str) -> Option<usize> {
    let head = text.get(..5)?;
    if !(head.eq_ignore_ascii_case("[[ul_") || head.eq_ignore_ascii_case("[[ol_")) {
        return None;
    }
    if !matches!(text.as_bytes().get(5), Some(b']' | b' ' | b'\t')) {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut depth = 0usize;
    let mut cursor = 0usize;
    while cursor < bytes.len() {
        if bytes[cursor] == b'['
            && bytes.get(cursor + 1) == Some(&b'[')
            && let Some(close_rel) = lower[cursor + 2..].find("]]")
        {
            let inner = lower[cursor + 2..cursor + 2 + close_rel].trim();
            let word = inner.split_ascii_whitespace().next().unwrap_or("");
            let after_tag = cursor + 2 + close_rel + 2;
            let closing = word.starts_with('/');
            let base = word.trim_start_matches('/').trim_end_matches('_');
            if base == "ul" || base == "ol" {
                if closing {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return Some(after_tag);
                    }
                } else {
                    depth += 1;
                }
            }
            cursor = after_tag;
            continue;
        }
        cursor += 1;
    }
    None
}

fn wikidot_scored_explicit_list_has_trailing_prose(
    full_text: &str,
    rule_start: usize,
    after_start: usize,
) -> bool {
    let Some(before) = full_text.get(..rule_start) else {
        return false;
    };
    let trimmed_before = before.trim_end_matches([' ', '\t', '\r', '\n']);
    if trimmed_before.is_empty() {
        return false;
    }
    let prev_line = trimmed_before.rsplit('\n').next().unwrap_or(trimmed_before);
    if prev_line.contains("||") {
        return false;
    }

    let mut cur_start = rule_start;
    let mut cur_after = after_start;
    let after_nl = loop {
        let consumed = full_text.get(cur_start..cur_after).unwrap_or("");
        let rest = full_text.get(cur_after..).unwrap_or("");
        let consumed_trailing_nls =
            consumed.bytes().rev().take_while(|&b| b == b'\n').count();
        let rest_leading_nls = rest.bytes().take_while(|&b| b == b'\n').count();
        let total_nls = consumed_trailing_nls + rest_leading_nls;
        if !(1..=2).contains(&total_nls) {
            return false;
        }
        let candidate = &rest[rest_leading_nls..];
        if let Some(span_len) = wikidot_scored_explicit_list_span_end(candidate) {
            cur_start = cur_after + rest_leading_nls;
            cur_after = cur_start + span_len;
            continue;
        }
        break candidate;
    };
    let next_line = after_nl.split('\n').next().unwrap_or("");
    let next_line = next_line.strip_suffix('\r').unwrap_or(next_line);
    let trimmed = next_line.trim_end_matches([' ', '\t']);
    if trimmed.is_empty() {
        return false;
    }
    // Block starters that do not join as trailing prose.
    if trimmed.len() >= 4 && trimmed.bytes().all(|b| b == b'-') {
        return false;
    }
    let pluses = next_line.bytes().take_while(|&b| b == b'+').count();
    if (1..=6).contains(&pluses) {
        let after_pluses = &next_line[pluses..];
        if after_pluses.starts_with(' ') || after_pluses.starts_with("* ") {
            return false;
        }
    }
    if next_line.starts_with('>')
        || next_line.starts_with("= ")
        || next_line.starts_with(": ")
        || next_line.starts_with("||")
    {
        return false;
    }
    if next_line.starts_with("[[/") {
        let lower = next_line.to_ascii_lowercase();
        if !lower.starts_with("[[/blockquote]]")
            && !lower.starts_with("[[/cell]]")
            && !lower.starts_with("[[/hcell]]")
        {
            return false;
        }
    }
    let trimmed_start = next_line.trim_start_matches(' ');
    if trimmed_start.starts_with("* ") || trimmed_start.starts_with("# ") {
        return false;
    }
    if next_line.starts_with("[[") {
        let lower = next_line.to_ascii_lowercase();
        let is_inline = lower.starts_with("[[[")
            || lower.starts_with("[[$")
            || lower.starts_with("[[span")
            || lower.starts_with("[[size")
            || lower.starts_with("[[a ")
            || lower.starts_with("[[a]")
            || lower.starts_with("[[/blockquote]]")
            || lower.starts_with("[[/cell]]")
            || lower.starts_with("[[/hcell]]")
            || (lower.starts_with("[[a_")
                && wikidot_after_scored_anchor_has_trailing_text(after_nl));
        if !is_inline {
            return false;
        }
    }
    // REFCORR244 (#651): a trailing unscored [[ul]]/[[ol]] closing at EOF
    // keeps the prior root lead bare (no <p> wrap).
    if let Some((_, rest_after_next)) = after_nl.split_once('\n') {
        let rest_trimmed = rest_after_next.trim_start_matches([' ', '\t']);
        let lower_rest = rest_trimmed.to_ascii_lowercase();
        let close_tag = if lower_rest.starts_with("[[ul]]")
            || lower_rest.starts_with("[[ul ")
        {
            Some("[[/ul]]")
        } else if lower_rest.starts_with("[[ol]]") || lower_rest.starts_with("[[ol ") {
            Some("[[/ol]]")
        } else {
            None
        };
        if let Some(close_tag) = close_tag
            && let Some(close_pos) = lower_rest.rfind(close_tag)
            && rest_trimmed[close_pos + close_tag.len()..]
                .trim()
                .is_empty()
        {
            return false;
        }
    }
    true
}

pub(crate) fn wikidot_after_scored_anchor_has_trailing_text(after_nl: &str) -> bool {
    let trimmed_start = after_nl.trim_start_matches([' ', '\t']);
    let Some(head) = trimmed_start.get(..4) else {
        return false;
    };
    if !head.eq_ignore_ascii_case("[[a_")
        || !trimmed_start
            .as_bytes()
            .get(4)
            .is_some_and(|&b| b == b' ' || b == b'\t' || b == b']')
    {
        return false;
    }
    let line_end = trimmed_start.find('\n').unwrap_or(trimmed_start.len());
    let line = &trimmed_start[..line_end];
    let Some(close_rel) = line.to_ascii_lowercase().find("[[/a]]") else {
        return false;
    };
    let same_line_tail = line[close_rel + 6..].trim_matches([' ', '\t', '\r']);
    if !same_line_tail.is_empty() {
        return true;
    }
    let Some(next_lines) = trimmed_start.get(line_end + 1..) else {
        return false;
    };
    let next_line = next_lines.split('\n').next().unwrap_or("");
    !next_line.trim_matches([' ', '\t', '\r']).is_empty()
}

fn wikidot_explicit_list_has_scored_anchor_trailing_text(
    full_text: &str,
    rule_start: usize,
    after_start: usize,
) -> bool {
    let consumed = full_text.get(rule_start..after_start).unwrap_or("");
    let rest = full_text.get(after_start..).unwrap_or("");
    let consumed_trailing_nls =
        consumed.bytes().rev().take_while(|&b| b == b'\n').count();
    let rest_leading_nls = rest.bytes().take_while(|&b| b == b'\n').count();
    let total_nls = consumed_trailing_nls + rest_leading_nls;
    (1..=2).contains(&total_nls)
        && wikidot_after_scored_anchor_has_trailing_text(&rest[rest_leading_nls..])
}

#[inline(never)]
fn wikidot_handle_continued_block_boundary(
    parser: &mut Parser<'_, '_>,
    stack: &mut ParagraphStack<'_>,
) -> bool {
    if wikidot_continued_div_is_demoted(parser) && parser.step().is_ok() {
        parser.clear_start_of_line();
        return true;
    }
    stack.mark_wikidot_continued_block_boundary();
    false
}

#[inline(never)]
fn wikidot_continued_div_is_demoted(parser: &Parser<'_, '_>) -> bool {
    let Some(after) = parser.full_text().inner().get(parser.current().span.end..) else {
        return false;
    };
    let Some(nl) = after.find('\n') else {
        return false;
    };
    let head = after[..nl].trim_end_matches([' ', '\t', '\r']);
    if !head
        .get(..5)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[div"))
        || !matches!(head.as_bytes().get(5), Some(b' ' | b'\t' | b']'))
        || !head.ends_with("]]")
    {
        return false;
    }
    let body = &after[nl + 1..];
    let scored_child = (body
        .get(..4)
        .is_some_and(|p| p.eq_ignore_ascii_case("[[a_"))
        && matches!(body.as_bytes().get(4), Some(b' ' | b'\t' | b']')))
        || (body
            .get(..7)
            .is_some_and(|p| p.eq_ignore_ascii_case("[[span_"))
            && matches!(body.as_bytes().get(7), Some(b' ' | b'\t' | b']')));
    scored_child || !body.to_ascii_lowercase().contains("[[/div]]")
}

#[inline(never)]
fn wikidot_scored_explicit_list_should_suppress_pre_dissolve(
    full_text: &str,
    rule_start: usize,
    after_start: usize,
) -> bool {
    match wikidot_explicit_list_anchor_wrapper_score(full_text, rule_start, after_start) {
        Some(true) => false,
        Some(false) => true,
        None => {
            wikidot_scored_explicit_list_has_internal_blank(
                full_text.get(rule_start..after_start).unwrap_or(""),
            ) || wikidot_scored_explicit_list_has_trailing_prose(
                full_text,
                rule_start,
                after_start,
            )
        }
    }
}

/// REFCORR274 (#764) & REFCORR278 (#781): when a scored explicit list
/// (`[[ul_]]`/`[[ol_]]`) is wrapped directly inside an empty `[[a_ ...]]\n...\n[[/a]]`
/// (scored) vs `[[a ...]]\n...\n[[/a]]` (unscored), live Wikidot leaves the
/// scored `<a ...></a>` bare and wraps the unscored `<p><a ...></a></p>`.
#[inline(never)]
fn wikidot_explicit_list_anchor_wrapper_score(
    full_text: &str,
    rule_start: usize,
    after_start: usize,
) -> Option<bool> {
    let before = full_text.get(..rule_start)?;
    let before_nl = before
        .strip_suffix("\r\n")
        .or_else(|| before.strip_suffix('\n'))?;
    let prev_line = before_nl
        .rsplit('\n')
        .next()
        .unwrap_or(before_nl)
        .trim_matches([' ', '\t', '\r']);
    let lower = prev_line.to_ascii_lowercase();
    if !(lower.ends_with("]]") && !lower.contains("[[/a]]")) {
        return None;
    }
    let scored = if lower.starts_with("[[a_")
        && matches!(lower.as_bytes().get(4), Some(b' ' | b'\t' | b']'))
    {
        true
    } else if lower.starts_with("[[a")
        && matches!(lower.as_bytes().get(3), Some(b' ' | b'\t' | b']'))
    {
        false
    } else {
        return None;
    };
    let rest = full_text
        .get(after_start..)?
        .trim_start_matches([' ', '\t', '\r', '\n']);
    if !rest
        .get(..6)
        .is_some_and(|head| head.eq_ignore_ascii_case("[[/a]]"))
    {
        return None;
    }
    if scored && !rest[6..].trim_matches([' ', '\t', '\r', '\n']).is_empty() {
        return None;
    }
    Some(scored)
}

fn wikidot_scored_explicit_list_has_internal_blank(list_source: &str) -> bool {
    let Some(head_close) = list_source.find("]]") else {
        return false;
    };
    let rest = &list_source[head_close + 2..];
    let lower = rest.to_ascii_lowercase();
    let body_end = lower
        .rfind("[[/ul]]")
        .or_else(|| lower.rfind("[[/ol]]"))
        .unwrap_or(rest.len());
    let body = rest[..body_end].trim_matches([' ', '\t', '\r', '\n']);
    let mut saw_content = false;
    let mut saw_blank = false;
    for line in body.split('\n') {
        let trimmed = line.trim_matches([' ', '\t', '\r']);
        if trimmed.is_empty() {
            if saw_content {
                saw_blank = true;
            }
        } else {
            if saw_blank {
                return true;
            }
            saw_content = true;
        }
    }
    false
}

fn wikidot_explicit_list_score<'r, 't>(parser: &Parser<'r, 't>) -> Option<bool>
where
    'r: 't,
{
    if !parser.settings().layout.legacy() || parser.current().token != Token::LeftBlock {
        return None;
    }

    let mut probe = parser.clone();
    probe.get_block_name(false).ok().and_then(
        |crate::parsing::rule::impls::block::BlockHeadName {
             name,
             had_segment: segment,
             ..
         }| {
            let (view, scored) = match name.strip_suffix('_') {
                Some(stripped) => (stripped, true),
                None => (name.as_ref(), false),
            };
            ((view.eq_ignore_ascii_case("ol") || view.eq_ignore_ascii_case("ul"))
                && probe.head_word_view_is_actionable(
                    matches!(name, Cow::Borrowed(_)),
                    segment,
                    view,
                ))
            .then_some(scored)
        },
    )
}

fn wikidot_div_score<'r, 't>(parser: &Parser<'r, 't>) -> Option<bool>
where
    'r: 't,
{
    if !parser.settings().layout.legacy() || parser.current().token != Token::LeftBlock {
        return None;
    }

    wikidot_div_score_at(parser, parser.current().span.start)
}

fn wikidot_div_after_line_break<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    if !parser.settings().layout.legacy() || parser.current().token != Token::LineBreak {
        return false;
    }
    let Some(next) = parser.look_ahead(0) else {
        return false;
    };
    if next.token != Token::LeftBlock {
        return false;
    }
    wikidot_div_score_at(parser, next.span.start).is_some()
}

fn wikidot_div_score_at<'r, 't>(parser: &Parser<'r, 't>, start: usize) -> Option<bool>
where
    'r: 't,
{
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

fn wikidot_block_opener_name<'r, 't>(parser: &Parser<'r, 't>) -> Option<&'t str>
where
    'r: 't,
{
    if !parser.settings().layout.legacy() || parser.current().token != Token::LeftBlock {
        return None;
    }

    let source = parser.full_text().inner();
    let candidate = &source[parser.current().span.start..];
    let after_open = candidate.strip_prefix("[[")?;
    let after_open = after_open.trim_start_matches([' ', '\t']);
    let name_end = after_open
        .find(|character: char| character.is_whitespace() || character == ']')
        .unwrap_or(after_open.len());
    Some(&after_open[..name_end])
}

fn wikidot_note_opener<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    wikidot_block_opener_name(parser)
        .is_some_and(|name| name.eq_ignore_ascii_case("note"))
}

fn wikidot_embed_opener<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    wikidot_block_opener_name(parser).is_some_and(|name| {
        name.strip_suffix('_')
            .unwrap_or(name)
            .eq_ignore_ascii_case("embed")
    })
}

fn wikidot_div_closes_on_current_line(parser: &Parser<'_, '_>) -> bool {
    parser.wikidot_div_closes_on_physical_line(parser.current().span.start)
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
    let here = parser.current().span.start.min(source.len());
    let line_start = source[..here]
        .rfind(['\n', '\r'])
        .map_or(0, |index| index + 1);
    source[line_start..here].contains("]]")
}

fn wikidot_toc_spaced_tail(parser: &Parser<'_, '_>) -> bool {
    let source = parser.full_text().inner();
    let here = parser.current().span.start.min(source.len());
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
            Element::Color { attributes, .. } => has_marker(attributes),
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
    let mut end = parser.current().span.start.min(bytes.len());
    while end > 0 && matches!(bytes[end - 1], b'\r' | b'\n') {
        end -= 1;
    }
    end > 0 && !matches!(bytes[end - 1], b' ' | b'\t')
}

fn wikidot_empty_raw_line_kind(
    parser: &Parser<'_, '_>,
) -> Option<WikidotEmptyRawLineKind> {
    let token_at = |offset: usize| -> Option<&ExtractedToken<'_>> {
        if offset == 0 {
            Some(parser.current())
        } else {
            parser.look_ahead(offset - 1)
        }
    };
    let boundary = |token: Option<&ExtractedToken<'_>>| {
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
        if token.token == Token::Whitespace && token.slice.bytes().all(|b| b == b' ') {
            saw_space = true;
            sep += 1;
        } else if token.token == Token::LeftComment {
            let source = parser.full_text().inner();
            let Some(rel_end) = source.get(token.span.end..).and_then(|s| s.find("--]"))
            else {
                break;
            };
            let comment_end = token.span.end + rel_end + 3;
            sep += 1;
            while let Some(comment_tok) = token_at(sep) {
                if comment_tok.span.start >= comment_end {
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

fn wikidot_footnote_opener_at(window: TokenWindow<'_, '_>, index: usize) -> bool {
    matches!(
        window.get(index),
        Some(token) if token.token == Token::LeftBlock
    ) && matches!(
        window.get(index + 1),
        Some(token) if token.token == Token::Identifier
            && token.slice.eq_ignore_ascii_case("footnote")
    )
}

fn wikidot_skip_comment_gap_before_paired_div<'r, 't>(
    parser: &Parser<'r, 't>,
) -> Option<Parser<'r, 't>>
where
    'r: 't,
{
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
                    let div_start = probe.current().span.start;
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
    if close_condition_met {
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
            for element in elements {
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
    match elements {
        Elements::None => {
            stack.arm_wikidot_seam_wrap_paragraph(&[]);
            return false;
        }
        Elements::Single(element) => {
            let is_seam = matches!(
                element,
                Element::Delayed(delayed) if delayed.is_suppression_seam()
            );
            if !is_seam {
                stack.arm_wikidot_seam_wrap_paragraph(&[]);
                return false;
            }
        }
        Elements::Multiple(_) => {}
    }

    let mut deferred = false;
    let original = std::mem::replace(elements, Elements::None);
    let keep = match &original {
        Elements::Multiple(items) => {
            stack.wikidot_shown_seam_keeps_post_list_break(items)
        }
        _ => false,
    };
    match &original {
        Elements::Multiple(items) => stack.arm_wikidot_seam_wrap_paragraph(items),
        _ => stack.arm_wikidot_seam_wrap_paragraph(&[]),
    }
    if keep {
        stack.arm_wikidot_seam_keep_pending_unwrap(true);
    }
    *elements = match original {
        Elements::Single(element) if matches!(&element, Element::Delayed(delayed) if delayed.is_suppression_seam()) =>
        {
            stack.defer_suppression_seam(element, keep);
            deferred = true;
            Elements::None
        }
        Elements::Multiple(items) => {
            let mut items = items;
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
            match retained.len() {
                0 => Elements::None,
                1 => Elements::Single(retained.pop().unwrap()),
                _ => Elements::Multiple(retained),
            }
        }
        other => other,
    };
    deferred
}

#[inline]
fn wikidot_iftags_head_followed_by_underscore_break(parser: &Parser<'_, '_>) -> bool {
    let source = parser.full_text().inner();
    let start = parser.current().span.start;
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

#[inline(never)]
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
            parser.current().span.start,
            &mut elements,
        );
    push_elements(stack, elements, paragraph_safe, underscore_break_ahead);
    if unwrapped_deflist_div && !stack.wikidot_line_break_follows_block() {
        stack.mark_crossed_collapsible_tail();
    }
}

#[inline(never)]
fn prepare_wikidot_unwrapped_deflist_div(
    source: &str,
    rule_start: usize,
    rule_end: usize,
    elements: &mut Elements<'_>,
) -> bool {
    let Some(consumed) = source.get(rule_start..rule_end) else {
        return false;
    };
    let trimmed = consumed.trim_end_matches([' ', '\t']);
    let bytes = trimmed.as_bytes();
    if !(bytes.len() >= 15
        && bytes[..7].eq_ignore_ascii_case(b"[[div]]")
        && bytes[bytes.len() - 8..].eq_ignore_ascii_case(b"[[/div]]"))
    {
        return false;
    }
    let Some(prefix) = source.get(..rule_start) else {
        return false;
    };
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
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn render_wikidot(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{errors:?}");
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    fn render_wikijump(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{errors:?}");
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    fn render_wikidot_allowing_errors(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn wikidot_block_boundary_breaks() {
        assert_eq!(
            render_wikidot("[[=]]\n+ h\n[[/=]]\n\n a"),
            "<div style=\"text-align: center;\"><h1 id=\"toc0\"><span>h</span></h1></div><p>a</p>",
        );
        assert_eq!(
            render_wikidot("[[=]]\n+ h\n[[/=]]\n\na"),
            "<div style=\"text-align: center;\"><h1 id=\"toc0\"><span>h</span></h1></div><p>a</p>",
        );
        assert_eq!(
            render_wikidot(
                "> [[div]]\n> [[image a.png link=\"x\"]]\n> [[div]]\n> c\n> [[/div]]\n> [[/div]]"
            ),
            "<blockquote><div><a href=\"/x\"><img src=\"/local--files/some-page/a.png\" alt=\"a.png\" class=\"image\"></a><div><p>c</p></div></div></blockquote>",
        );
        assert_eq!(
            render_wikidot("> [[div]]\n> x\n> [[div]]\n> c\n> [[/div]]\n> [[/div]]"),
            "<blockquote><div><p>x</p><div><p>c</p></div></div></blockquote>",
        );
        assert_eq!(
            render_wikidot("> a\n> [[div]]\n> c\n> [[/div]]"),
            "<blockquote><p>a</p><div><p>c</p></div></blockquote>",
        );
        assert_eq!(
            render_wikidot_allowing_errors("||[[div]]\n[[/div]]\n[[/div]]"),
            "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n</tr>\n</table><br />\n[[/div]]",
        );
        assert_eq!(
            render_wikidot_allowing_errors("||a||\n[[/div]]"),
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><p>[[/div]]</p>",
        );
        assert_eq!(
            render_wikidot_allowing_errors("||[[div]]\n[[/div]]\n\n[[/div]]"),
            "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n</tr>\n</table><p>[[/div]]</p>",
        );
    }

    #[test]
    fn wikijump_inline_containers_split_at_paragraph_breaks() {
        for (source, expected) in [
            (
                "Para [[span]]A1 one\n\npara two B2[[/span]] C3",
                "<p>Para <span>A1 one</span></p><p><span>para two B2</span> C3</p>",
            ),
            (
                "Para [[span class=\"x\"]]A1 one\n\npara two B2[[/span]] C3",
                concat!(
                    "<p>Para <span class=\"x\">A1 one</span></p>",
                    "<p><span class=\"x\">para two B2</span> C3</p>",
                ),
            ),
            (
                "Para [[size 150%]]A1 one\n\npara two B2[[/size]] C3",
                concat!(
                    "<p>Para <span style=\"font-size: 150%;\">A1 one</span></p>",
                    "<p><span style=\"font-size: 150%;\">para two B2</span> C3</p>",
                ),
            ),
            (
                "Para [[b]]A1 one\n\npara two B2[[/b]] C3",
                "<p>Para <strong>A1 one</strong></p><p><strong>para two B2</strong> C3</p>",
            ),
            (
                "Para [[i]]A1 one\n\npara two B2[[/i]] C3",
                "<p>Para <em>A1 one</em></p><p><em>para two B2</em> C3</p>",
            ),
            (
                "[[span]]A\n\nB\n\nC[[/span]]",
                "<p><span>A</span></p><p><span>B</span></p><p><span>C</span></p>",
            ),
            (
                "[[span]]A [[span]]B\n\nC[[/span]] D[[/span]]",
                concat!(
                    "<p><span>A <span>B</span></span></p>",
                    "<p><span><span>C</span> D</span></p>",
                ),
            ),
            (
                "x [[span]]\n\nA[[/span]] y",
                "<p>x</p><p><span>A</span> y</p>",
            ),
            (
                "x [[span]]A\n\n[[/span]] y",
                "<p>x <span>A</span></p><p> y</p>",
            ),
            ("x [[span]]\n\n[[/span]] y", "<p>x</p><p> y</p>"),
            (
                "[[div]]Para [[span]]A1\n\nB2[[/span]] C3[[/div]]",
                "<div><p>Para <span>A1</span></p><p><span>B2</span> C3</p></div>",
            ),
        ] {
            assert_eq!(render_wikijump(source), expected, "{source}");
        }

        assert_eq!(
            render_wikijump("Para [[span]]A1 one\npara two B2[[/span]] C3"),
            "<p>Para <span>A1 one<br>para two B2</span> C3</p>",
        );
    }

    #[test]
    fn non_paragraph_safe_multiple_elements_do_not_reserve_current_paragraph() {
        let mut stack = ParagraphStack::new();
        push_elements(
            &mut stack,
            Elements::Multiple(vec![Element::HorizontalRule, Element::HorizontalRule]),
            false,
            false,
        );

        assert_eq!(stack.current_capacity(), 0);
    }

    #[test]
    fn empty_non_paragraph_safe_result_unwraps_pending_content() {
        let mut stack = ParagraphStack::new();
        stack.push_element(text!("alpha"), true);
        stack.push_element(Element::LineBreak, true);

        push_elements(&mut stack, Elements::None, false, false);

        assert_eq!(
            stack.into_elements(),
            vec![text!("alpha"), Element::LineBreak],
        );
    }

    #[test]
    fn empty_quote_control_does_not_leave_a_line_break() {
        assert_eq!(render_wikidot("a\n>b"), "<p>a</p>");
    }

    #[test]
    fn wikidot_nbsp_only_line_stays_in_its_surrounding_paragraph() {
        assert_eq!(
            render_wikidot("Alpha\n\u{00a0}\nBeta"),
            "<p>Alpha<br />\n&nbsp;<br />\nBeta</p>",
        );
    }

    #[test]
    fn wikidot_html_block_starts_a_new_paragraph() {
        assert_eq!(
            render_wikidot(
                "before\n[[html]]\n<b>first</b>\n[[/html]]\nmiddle\n[[html]]\n<b>second</b>\n[[/html]]\nafter",
            ),
            concat!(
                "<p>before</p>",
                "<p><iframe src=\"/some-page/html/0584ea04273c626d8ea0a38a1d5f08634ccb0c16-1060131486549624153\" allowtransparency=\"true\" frameborder=\"0\" class=\"html-block-iframe\"></iframe><br />\n",
                "middle</p>",
                "<p><iframe src=\"/some-page/html/ddc4c61b41193eeafef01bebd3092268bb7cfb97-389445466868732322\" allowtransparency=\"true\" frameborder=\"0\" class=\"html-block-iframe\"></iframe><br />\n",
                "after</p>",
            ),
        );
    }

    #[test]
    fn hidden_boundary_propagates_a_mismatched_child_close_error() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("plain");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let finished = finish_hidden_boundary(
            true,
            parser.make_err(ParseErrorKind::BlockExpectedEnd),
        )
        .unwrap();
        let error = parser.make_err(ParseErrorKind::BlockExpectedEnd);
        let propagated = finish_hidden_boundary(false, error).unwrap_err();

        assert!(finished);
        assert_eq!(propagated.kind(), ParseErrorKind::BlockExpectedEnd);
    }

    #[test]
    fn discarded_controls_are_invisible_without_losing_physical_line_occupancy() {
        assert_eq!(render_wikidot("\0\t \t\t\nΩ"), "<p><br />\nΩ</p>",);
        assert_eq!(
            render_wikidot("\u{0007}\talpha \u{000b} beta"),
            "<p>alpha beta</p>",
        );
    }

    #[test]
    fn discarded_control_remains_a_structural_syntax_barrier() {
        assert_eq!(render_wikidot("\0> quote"), "<p>&gt; quote</p>",);
    }

    #[test]
    fn discarded_control_does_not_preserve_leading_line_whitespace() {
        assert_eq!(
            render_wikidot("a\r\u{0001}\t\u{fffd}\0b"),
            "<p>a<br />\nb</p>",
        );
    }

    #[test]
    fn wikidot_preserves_an_underscore_at_the_start_of_a_line() {
        assert_eq!(render_wikidot("_\na"), "<p>_<br />\na</p>");
        assert_eq!(render_wikidot(" _\na"), "<p><br />\na</p>");
    }

    #[test]
    fn wikidot_terminal_spaced_underscore_emits_two_line_breaks() {
        assert_eq!(render_wikidot("a\\ _"), "\n\na\\<br />\n<br />\n");
    }

    #[test]
    fn wikidot_terminal_backslash_becomes_an_unwrapped_line_break() {
        assert_eq!(render_wikidot("\\"), "");
        assert_eq!(render_wikidot("alpha\\"), "\n\nalpha<br />\n");
        assert_eq!(
            render_wikidot("first\nsecond\\"),
            "\n\nfirst<br />\nsecond<br />\n",
        );
        assert_eq!(
            render_wikidot("paragraph\n\nlast\\"),
            "<p>paragraph</p>\nlast<br />\n",
        );
        assert_eq!(render_wikidot("a\u{fffd}\\"), "\n\na1");
    }

    #[test]
    fn wikidot_comment_only_line_does_not_leave_a_line_break() {
        assert_eq!(
            render_wikidot("alpha\n[!-- hidden --]\nomega"),
            "<p>alpha<br />\nomega</p>",
        );
        assert_eq!(
            render_wikidot("alpha\n[!-- hidden --]\n\nomega"),
            "<p>alpha</p><p>omega</p>",
        );
        assert_eq!(
            render_wikidot("alpha\n[!-- hidden --] visible\nomega"),
            "<p>alpha visible<br />\nomega</p>",
        );
        assert_eq!(
            render_wikidot("before [!-- hidden --] after"),
            "<p>before after</p>",
        );
        assert_eq!(
            render_wikidot(
                "[!-- --]OMEGA_TRUE[!-- --]\n[!-- OMEGA_FALSE[!-- --]\n[!-- 2 OMEGA_COMMENT --]\nOMEGA_AFTER",
            ),
            "<p>OMEGA_TRUE<br />\nOMEGA_AFTER</p>",
        );
        assert_eq!(
            render_wikidot("before\n\n[!-- --]\nbranch body\n[!----]\n\n\nmiddle"),
            "<p>before</p><p>branch body</p><p>middle</p>",
        );
    }

    #[test]
    fn wikidot_comment_after_advanced_list_preserves_the_list_break() {
        assert_eq!(
            render_wikidot(
                "[[ol]][[li]]before[[/li]][[/ol]]\n\n[!-- hidden --]\n[[ul]][[li]]after[[/li]][[/ul]]",
            ),
            "<ol>\n<li>before</li>\n</ol><br />\n<ul>\n<li>after</li>\n</ul><br />\n",
        );
    }

    #[test]
    fn wikidot_aligned_image_paragraph_break_keeps_newline_before_bare_run() {
        assert_eq!(
            render_wikidot(
                "FLOAT RIGHT [[f>image landscape.jpg]]\n\nEXTERNAL [[image https://example.com/some-image.webp]]",
            ),
            concat!(
                "<p>FLOAT RIGHT</p>",
                "<div class=\"image-container floatright\">",
                "<img src=\"/local--files/some-page/landscape.jpg\" alt=\"landscape.jpg\" class=\"image\">",
                "</div>",
                "\nEXTERNAL ",
                "<img src=\"https://example.com/some-image.webp\" alt=\"some-image.webp\" class=\"image\">",
            ),
        );

        assert_eq!(
            render_wikidot("[[f>image landscape.jpg]]\n\nplain"),
            concat!(
                "<div class=\"image-container floatright\">",
                "<img src=\"/local--files/some-page/landscape.jpg\" alt=\"landscape.jpg\" class=\"image\">",
                "</div>",
                "<p>plain</p>",
            ),
        );

        assert_eq!(
            render_wikidot(
                "[[f>image landscape.jpg]]\nEXTERNAL [[image https://example.com/some-image.webp]]",
            ),
            concat!(
                "<div class=\"image-container floatright\">",
                "<img src=\"/local--files/some-page/landscape.jpg\" alt=\"landscape.jpg\" class=\"image\">",
                "</div>",
                "EXTERNAL ",
                "<img src=\"https://example.com/some-image.webp\" alt=\"some-image.webp\" class=\"image\">",
            ),
        );

        assert_eq!(
            render_wikidot("[[f>image landscape.jpg]]\n\n"),
            concat!(
                "<div class=\"image-container floatright\">",
                "<img src=\"/local--files/some-page/landscape.jpg\" alt=\"landscape.jpg\" class=\"image\">",
                "</div>",
            ),
        );
    }

    #[test]
    fn line_after_block_is_unwrapped_only_in_wikidot_layout() {
        let page_info = PageInfo::dummy();
        let input = "[[div]]\nblock\n[[/div]]\nafter";
        let render = |layout| {
            let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
            let tokenization = crate::tokenize(input);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(errors.is_empty(), "{layout:?}: {errors:#?}");
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let wikidot = render(Layout::Wikidot);
        let wikijump = render(Layout::Wikijump);
        assert!(wikidot.contains("</div><br />\nafter"), "{wikidot}");
        assert!(!wikidot.contains("<p>after</p>"), "{wikidot}");
        assert!(wikijump.contains("</div><p>after</p>"), "{wikijump}");
    }

    #[test]
    fn wikidot_explicit_list_single_newline_before_tabview_omits_break() {
        let single_nl = render_wikidot(
            "[[ul]][[li]]x[[/li]][[/ul]]\n[[tabview]][[tab A]]hi[[/tab]][[/tabview]]",
        );
        assert!(
            single_nl.starts_with("<ul>\n<li>x</li>\n</ul><div id=\"wiki-tabview-"),
            "{single_nl}",
        );

        let blank_nl = render_wikidot(
            "[[ul]][[li]]x[[/li]][[/ul]]\n\n[[tabview]][[tab A]]hi[[/tab]][[/tabview]]",
        );
        assert!(
            blank_nl
                .starts_with("<ul>\n<li>x</li>\n</ul><br />\n<div id=\"wiki-tabview-"),
            "{blank_nl}",
        );
    }

    #[test]
    fn wikidot_explicit_list_blank_line_before_div_omits_break() {
        assert_eq!(
            render_wikidot(
                "[[ul]][[li]]x[[/li]][[/ul]]\n\n[[div class=\"d\"]]\nhi\n[[/div]]",
            ),
            "<ul>\n<li>x</li>\n</ul><div class=\"d\"><p>hi</p></div>",
        );
        assert_eq!(
            render_wikidot(
                "[[ol]][[li]]x[[/li]][[/ol]]\n\n[[div class=\"d\"]]\nhi\n[[/div]]",
            ),
            "<ol>\n<li>x</li>\n</ol><div class=\"d\"><p>hi</p></div>",
        );
        assert_eq!(
            render_wikidot(
                "[[ul]][[li]]x[[/li]][[/ul]]\n[[div class=\"d\"]]\nhi\n[[/div]]",
            ),
            "<ul>\n<li>x</li>\n</ul><br />\n<div class=\"d\"><p>hi</p></div>",
        );
    }

    #[test]
    fn wikidot_explicit_list_blank_line_before_definition_list_keeps_break() {
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]b[[/li]]\n[[/ul]]\n\n: term : def"),
            "<ul>\n<li>b</li>\n</ul><br />\n<dl>\n<dt>term</dt>\n<dd>def</dd>\n</dl>\n",
        );
        assert_eq!(
            render_wikidot(
                "[[ul]]\n[[li]]b[[/li]]\n[[/ul]]\n\n: term : def\n\n[[ul]]\n[[li]]c[[/li]]\n[[/ul]]\n\n|| cell ||",
            ),
            concat!(
                "<ul>\n<li>b</li>\n</ul><br />\n",
                "<dl>\n<dt>term</dt>\n<dd>def</dd>\n</dl>\n",
                "<ul>\n<li>c</li>\n</ul><br />\n",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>cell</td>\n</tr>\n</table>",
            ),
        );
        assert_eq!(
            render_wikidot(
                "[[ol]]\n[[li]]b[[/li]]\n[[/ol]]\n\n: term : def\n\n[[ol]]\n[[li]]c[[/li]]\n[[/ol]]\n\n|| cell ||",
            ),
            concat!(
                "<ol>\n<li>b</li>\n</ol><br />\n",
                "<dl>\n<dt>term</dt>\n<dd>def</dd>\n</dl>\n",
                "<ol>\n<li>c</li>\n</ol><br />\n",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>cell</td>\n</tr>\n</table>",
            ),
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]b[[/li]]\n[[/ul]]\n: term : def"),
            "<ul>\n<li>b</li>\n</ul>\n: term : def",
        );
    }

    /// REFCORR204 (#473): preceding prose before a scored explicit list
    /// (`[[ul_]]`/`[[ol_]]`) wraps in `<p>...</p>` when trailing prose joins
    /// after the close, while staying bare at EOF or before block rules (`----`).
    #[test]
    fn wikidot_refcorr204_scored_explicit_list_lead_prose_parity() {
        let cases = [
            (
                "rc204-473-witness",
                "Before\n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\nAfter",
                "<p>Before</p><ul>\n<li>a</li>\n</ul>\nAfter",
            ),
            (
                "rc204-473-var-ol",
                "Before\n\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]\n\nAfter",
                "<p>Before</p><ol>\n<li>a</li>\n</ol>\nAfter",
            ),
            (
                "rc204-473-var-scored-li-literal",
                "Before\n\n[[ul_]]\n[[li_]]a[[/li]]\n[[/ul]]\n\nAfter",
                "<p>Before</p><ul>\n<li style=\"list-style: none\">[[li_]]a[[/li]]</li>\n</ul>\nAfter",
            ),
            (
                "rc204-473-var-single-nl-after",
                "Before\n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\nAfter",
                "<p>Before</p><ul>\n<li>a</li>\n</ul>\nAfter",
            ),
            (
                "rc204-473-var-single-nl-before",
                "Before\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\nAfter",
                "<p>Before</p><ul>\n<li>a</li>\n</ul>\nAfter",
            ),
            (
                "rc204-473-var-trailing-spaces",
                "Before   \n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\nAfter",
                "<p>Before</p><ul>\n<li>a</li>\n</ul>\nAfter",
            ),
            (
                "rc204-473-ctrl-after-horiz",
                "Before\n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\n----",
                "Before<ul>\n<li>a</li>\n</ul><hr>",
            ),
            (
                "rc204-473-ctrl-eof",
                "Before\n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]",
                "Before<ul>\n<li>a</li>\n</ul>",
            ),
            (
                "rc204-473-ctrl-unscored",
                "Before\n\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\nAfter",
                "<p>Before</p><ul>\n<li>a</li>\n</ul><br />\nAfter",
            ),
        ];
        for (case_id, input, expected) in cases {
            let actual = if case_id == "rc204-473-var-scored-li-literal" {
                render_wikidot_allowing_errors(input)
            } else {
                render_wikidot(input)
            };
            assert_eq!(actual, expected, "case {case_id}");
        }
    }

    #[test]
    fn wikidot_scored_explicit_list_keeps_blank_line_prose_bare() {
        assert_eq!(
            render_wikidot("[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\nafter-ul"),
            "<ul>\n<li>a</li>\n</ul>\nafter-ul",
        );
        assert_eq!(
            render_wikidot(
                "[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\nafter-ul\n\n[[ol_]]\n[[li]]1[[/li]]\n[[/ol]]\n\n[[ol_]]\n[[li]]2[[/li]]\n[[/ol]]",
            ),
            "<ul>\n<li>a</li>\n</ul>\nafter-ul<ol>\n<li>1</li>\n</ol><ol>\n<li>2</li>\n</ol>",
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\nafter-ul"),
            "<ul>\n<li>a</li>\n</ul><br />\nafter-ul",
        );
    }

    #[test]
    fn wikidot_scored_explicit_list_leaves_single_newline_root_lead_bare() {
        assert_eq!(
            render_wikidot("lead\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]"),
            "lead<ol>\n<li>a</li>\n</ol>",
        );
        assert_eq!(
            render_wikidot(
                "lead\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[div]]\n[[ul_]]\n[[li]]b[[/li]]\n[[/ul]]\n[[/div]]",
            ),
            "lead<ul>\n<li>a</li>\n</ul><div><ul>\n<li>b</li>\n</ul></div>",
        );
        assert_eq!(
            render_wikidot("lead\n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]"),
            "lead<ul>\n<li>a</li>\n</ul>",
        );
        assert_eq!(
            render_wikidot("lead\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]"),
            "<p>lead<br /></p><ul>\n<li>a</li>\n</ul><br />\n",
        );
    }

    #[test]
    fn wikidot_scored_explicit_list_unwraps_rejected_table_blank_line_lead() {
        assert_eq!(
            render_wikidot_allowing_errors(
                "[[table]]\n[[row]][[cell]]lead[[/row]]\n[[/table]]  \n\n[[ul_]]\n[[li]]x[[/li]]\n[[/ul]]",
            ),
            "[[table]]<br />\n[[row]][[cell]]lead[[/row]]<br />\n[[/table]]<ul>\n<li>x</li>\n</ul>",
        );
        assert_eq!(
            render_wikidot_allowing_errors(
                "[[table]]\n[[row]][[cell]]lead[[/row]]\n[[/table]]  \n\n[[ol_]]\n[[li]]x[[/li]]\n[[/ol]]",
            ),
            "[[table]]<br />\n[[row]][[cell]]lead[[/row]]<br />\n[[/table]]<ol>\n<li>x</li>\n</ol>",
        );
        assert_eq!(
            render_wikidot_allowing_errors(
                "[[table]]\n[[row]][[cell]]lead[[/row]]\n[[/table]]  \n\n[[ul]]\n[[li]]x[[/li]]\n[[/ul]]",
            ),
            "<p>[[table]]<br />\n[[row]][[cell]]lead[[/row]]<br />\n[[/table]]</p><ul>\n<li>x</li>\n</ul><br />\n",
        );
        // Live-verified REFCORR256 #695 (superseding synthetic #295 control):
        // scored `[[ul_]]` after plain prose in a table cell omits `<br />`.
        assert_eq!(
            render_wikidot(
                "[[table]]\n[[row]][[cell]]\nlead\n[[ul_]]\n[[li]]x[[/li]]\n[[/ul]]\n[[/cell]][[/row]]\n[[/table]]",
            ),
            "<table>\n<tr>\n<td>lead<ul>\n<li>x</li>\n</ul></td>\n</tr>\n</table>",
        );
    }

    #[test]
    fn wikidot_scored_explicit_list_after_blank_size_opener_does_not_emit_leading_paragraph()
     {
        assert_eq!(
            render_wikidot_allowing_errors(
                "[[size 120%]]\n\n[[ol_]]\n[[li]] \ny\n\n[[li]]a[[/li]]\n[[/ol]] [[/size]]",
            ),
            "<ol>\n<li><span style=\"font-size:120%;\"><br />\ny<br />\n<br /></span>\n<p><span style=\"font-size:120%;\">[[li]]a</span></p>\n</li>\n</ol>",
        );
        assert_eq!(
            render_wikidot(
                "[[size 120%]]\n\n[[ol_]]\n[[li]] \ny\n\na[[/li]]\n[[/ol]] [[/size]]",
            ),
            "<ol>\n<li><span style=\"font-size:120%;\"><br />\ny<br />\n<br /></span>\n<p><span style=\"font-size:120%;\">a</span></p>\n</li>\n</ol>",
        );
    }

    #[test]
    fn wikidot_underscore_break_after_blank_line_before_heading_emits_two_breaks() {
        let root_notoc = render_wikidot("START\n\n _\n+* H1HEAD\n\nEND");
        assert_eq!(
            root_notoc,
            "<p>START</p><br />\n<br />\n<h1><span>H1HEAD</span></h1><p>END</p>",
        );

        let root_toc = render_wikidot("START\n\n _\n+ H2HEAD\n\nEND");
        assert_eq!(
            root_toc,
            "<p>START</p><br />\n<br />\n<h1 id=\"toc0\"><span>H2HEAD</span></h1><p>END</p>",
        );
    }

    #[test]
    fn wikidot_center_and_list_collapsible_blank_line_wraps_following_paragraph() {
        let center_empty = render_wikidot("= [[collapsible]][[/collapsible]]\n\nAFTER");
        assert!(
            center_empty.ends_with("</div></div></div><p>AFTER</p>"),
            "{center_empty}",
        );

        let center_nonempty =
            render_wikidot("= [[collapsible]]x[[/collapsible]]\n\nAFTER");
        assert!(
            center_nonempty.ends_with("</div></div></div><p>AFTER</p>"),
            "{center_nonempty}",
        );

        let center_tail =
            render_wikidot("= lead [[collapsible]]x[[/collapsible]] tail\n\nAFTER");
        assert!(
            center_tail.ends_with("</div></div></div>\ntail<p>AFTER</p>"),
            "{center_tail}",
        );

        let bullet_collapsible =
            render_wikidot("* [[collapsible]][[/collapsible]]\n\nAFTER");
        assert!(
            bullet_collapsible.ends_with("</li>\n</ul><p>AFTER</p>"),
            "{bullet_collapsible}",
        );

        let ordered_collapsible =
            render_wikidot("# [[collapsible]]x[[/collapsible]]\n\nAFTER");
        assert!(
            ordered_collapsible.ends_with("<p>x</p><p>AFTER</p>"),
            "{ordered_collapsible}",
        );
    }

    #[test]
    fn wikidot_refcorr198_math_and_standalone_block_lead_parity() {
        for (name, source, expected, allow_errors) in [
            (
                "i451-witness",
                "[[math]]\na\n[[/math]]\nAfter\n[[span_]]b[[/span]]\n[[math]]\nc\n[[/math]]",
                "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} a \\end{equation}</div>After<span>b</span><span class=\"equation-number\">(2)</span>\n<div class=\"math-equation\" id=\"equation-2\">\\begin{equation} c \\end{equation}</div>",
                false,
            ),
            (
                "i451-var-single-math",
                "After\n[[span_]]b[[/span]]\n[[math]]\nc\n[[/math]]",
                "After<span>b</span><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} c \\end{equation}</div>",
                false,
            ),
            (
                "i451-var-math-align",
                "After\n[[span_]]b[[/span]]\n[[math type=\"align\"]]\nx = y\n[[/math]]",
                "After<span>b</span><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{align} x = y \\end{align}</div>",
                false,
            ),
            (
                "i451-var-math-blank-line",
                "After\n[[span_]]b[[/span]]\n\n[[math]]\nc\n[[/math]]",
                "After<span>b</span><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} c \\end{equation}</div>",
                false,
            ),
            (
                "i451-var-code",
                "After\n[[span_]]b[[/span]]\n[[code type=\"php\"]]\necho 1;\n[[/code]]",
                "After<span>b</span><div class=\"code\">\n<div class=\"hl-main\">\n<pre><span class=\"hl-code\">echo 1;</span></pre></div>\n</div>",
                false,
            ),
            (
                "i451-var-horiz",
                "After\n[[span_]]b[[/span]]\n----",
                "After<span>b</span><hr>",
                false,
            ),
            (
                "i451-var-clearfloat",
                "After\n[[span_]]b[[/span]]\n~~~~",
                "After<span>b</span><div style=\"clear:both; height: 0px; font-size: 1px\"></div>",
                false,
            ),
            (
                "i451-var-trailing-prose",
                "After\n[[span_]]b[[/span]]\n[[math]]\nc\n[[/math]]\n[[span_]]d[[/span]]\nTail",
                "After<span>b</span><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} c \\end{equation}</div><span>d</span>Tail",
                false,
            ),
            (
                "i451-ctrl-plain-prose-math",
                "After\n[[math]]\nc\n[[/math]]",
                "<p>After</p><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} c \\end{equation}</div>",
                false,
            ),
            (
                "i451-ctrl-unscored-span-math",
                "After\n[[span]]b[[/span]]\n[[math]]\nc\n[[/math]]",
                "<p>After<br />\n<span>b</span></p><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} c \\end{equation}</div>",
                false,
            ),
            (
                "i451-ctrl-divalign",
                "After\n[[span_]]b[[/span]]\n[[=]]\nc\n[[/=]]",
                "<p>After<span>b</span>[[=]]<br />\nc<br />\n[[/=]]</p>",
                true,
            ),
            (
                "i451-var-empty-scored-span-math",
                "[[span_]][[/span]]\n[[math]]\nc\n[[/math]]",
                "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} c \\end{equation}</div>",
                false,
            ),
        ] {
            let actual = if allow_errors {
                render_wikidot_allowing_errors(source)
            } else {
                render_wikidot(source)
            };
            assert_eq!(actual, expected, "{name}");
        }
    }

    #[test]
    fn utf8_multibyte_paragraph_helpers_do_not_panic() {
        // Byte 5 is a char boundary ("aaあ" = 2 + 3 bytes), while byte 4 is mid-char.
        assert!(!wikidot_note_head_eaten_by_scored_anchor(
            "[[note]]\naaあ",
            0
        ));
        assert!(!wikidot_note_head_eaten_by_scored_anchor(
            "[[note]]\na😀",
            0
        ));
        // Byte 6 is a char boundary ("aaaあ" = 3 + 3 bytes), while byte 5 is mid-char.
        assert!(wikidot_scored_explicit_list_span_end("aaaあ").is_none());
        assert!(wikidot_scored_explicit_list_span_end("aa😀").is_none());
        let html = render_wikidot("[[note]]\naaあ\n[[/note]]\n\naaaあ");
        assert!(html.contains("aaあ"));
    }

    #[test]
    fn wikidot_refcorr288_and_refcorr293_cross_blockquote_anchor_parity() {
        let cases = [
            (
                "rc288-01",
                ">> [[a_ href=\"/a2\"]]d2\n> d1[[/a]]\n> tail",
                "<blockquote><blockquote><a href=\"/a2\">d2</a></blockquote><a href=\"/a2\"></a><p>d1tail</p></blockquote>",
            ),
            (
                "rc288-02",
                ">>> [[a_ href=\"/a2\"]]d3\n>> d2[[/a]]\n>> tail",
                "<blockquote><blockquote><blockquote><a href=\"/a2\">d3</a></blockquote><a href=\"/a2\"></a><p>d2tail</p></blockquote></blockquote>",
            ),
            (
                "rc288-03",
                "> [[a_ href=\"/a2\"]]d1\n>> d2[[/a]]\n>> tail",
                "<blockquote><a href=\"/a2\">d1</a><blockquote><p>d2tail</p></blockquote></blockquote>",
            ),
            (
                "rc288-04",
                ">> [[a_ href=\"/a2\"]]d2\n> d1[[/a]]\n> tail\nafter",
                "<blockquote><blockquote><a href=\"/a2\">d2</a></blockquote><a href=\"/a2\"></a><p>d1tail</p></blockquote><p>after</p>",
            ),
            (
                "rc288-06",
                "> [[a_ href=\"/a7a\"]]x1[[/a]] [[a_ href=\"/a7b\"]]x2\n>> x3[[/a]]",
                "<blockquote><a href=\"/a7a\">x1</a> <a href=\"/a7b\">x2</a><blockquote>x3</blockquote></blockquote>",
            ),
            (
                "rc288-07",
                "> [[a_ href=\"/a7a\"]]x1[[/a]] [[a_ href=\"/a7b\"]]x2\n>> x3[[/a]]\n> tail",
                "<blockquote><a href=\"/a7a\">x1</a> <a href=\"/a7b\">x2</a><blockquote>x3</blockquote><p>tail</p></blockquote>",
            ),
            (
                "rc288-08",
                ">> [[a_ href=\"/a7a\"]]x1[[/a]] [[a_ href=\"/a7b\"]]x2\n> x3[[/a]]",
                "<blockquote><blockquote><a href=\"/a7a\">x1</a> <a href=\"/a7b\">x2</a></blockquote><a href=\"/a7b\">x3</a></blockquote>",
            ),
            (
                "rc288-09",
                "> [[a href=\"/a7a\"]]x1[[/a]] [[a_ href=\"/a7b\"]]x2\n>> x3[[/a]]",
                "<blockquote><p><a href=\"/a7a\">x1</a> <a href=\"/a7b\">x2</a></p><blockquote><a href=\"/a7b\">x3</a></blockquote></blockquote>",
            ),
            (
                "rc293-01",
                ">>> [[a_ href=\"/m1\"]]d3\n> d1\n>> d2[[/a]]\n>> tail",
                "<blockquote><blockquote><blockquote><a href=\"/m1\">d3</a></blockquote><a href=\"/m1\"></a></blockquote><p><a href=\"/m1\">d1</a></p><blockquote><a href=\"/m1\"></a><p>d2tail</p></blockquote></blockquote>",
            ),
            (
                "rc293-02",
                ">>> [[a_ href=\"/m1\"]]d3\n>> d2\n> d1[[/a]]\n> tail",
                "<blockquote><blockquote><blockquote><a href=\"/m1\">d3</a></blockquote><a href=\"/m1\"></a><p>d2</p></blockquote><p>d1tail</p></blockquote>",
            ),
            (
                "rc293-05",
                "[[div]]\n[[a_ href=\"/m4\"]]c1\n> q1[[/a]]\n[[/div]]",
                "<p>[[div]]<a href=\"/m4\">c1</a></p><blockquote><a href=\"/m4\">q1</a></blockquote><p>[[/div]]</p>",
            ),
            (
                "rc293-08",
                ">> [[a_ href=\"/a1\"]]d2 _\n> d1[[/a]]\n> tail",
                "<blockquote><blockquote><a href=\"/a1\">d2<br /></a></blockquote><a href=\"/a1\"></a><p>d1tail</p></blockquote>",
            ),
            (
                "rc293-09",
                ">>> [[a_ href=\"/a1\"]]d3 _\n>> d2[[/a]]\n>> tail",
                "<blockquote><blockquote><blockquote><a href=\"/a1\">d3<br /></a></blockquote><a href=\"/a1\"></a><p>d2tail</p></blockquote></blockquote>",
            ),
            (
                "rc293-10",
                ">> [[a href=\"/a1\"]]d2 _\n> d1[[/a]]\n> tail",
                "<blockquote><blockquote><p><a href=\"/a1\">d2<br /></a></p><a href=\"/a1\"></a></blockquote><p><a href=\"/a1\">d1</a><br />\ntail</p></blockquote>",
            ),
        ];
        for (name, src, expected) in cases {
            assert_eq!(render_wikidot_allowing_errors(src), expected, "{name}");
        }
        let rc293_04 = render_wikidot_allowing_errors(
            "[[collapsible show=\"S\" hide=\"H\"]]\n[[a_ href=\"/m4\"]]c1\n> q1[[/a]]\n[[/collapsible]]",
        );
        assert!(
            rc293_04.contains("<p><a href=\"/m4\">c1</a></p><blockquote><a href=\"/m4\">q1</a></blockquote>"),
            "rc293-04: {rc293_04}"
        );
    }

    #[test]
    fn wikidot_refcorr300_and_refcorr301_blockquote_scored_anchor_joins() {
        let cases = [
            (
                "rc300-01",
                "> : t : [[a_ href=\"/u\"]]k[[/a]]\n> n",
                "<blockquote><dl>\n<dt>t</dt>\n<dd><a href=\"/u\">k</a>n</dd>\n</dl>\n</blockquote>",
            ),
            (
                "rc300-03",
                "> * a [[a_ href=\"/u\"]]k[[/a]]\n> n\n>\n> * b",
                "<blockquote><ul>\n<li>a <a href=\"/u\">k</a>n</li>\n<li>b</li>\n</ul></blockquote>",
            ),
            (
                "rc300-11",
                "> [[note]]\n> [[a_ href=\"/u\"]]k[[/a]]\n> [[/note]]",
                "<blockquote><p>[[note]]<a href=\"/u\">k</a>[[/note]]</p></blockquote>",
            ),
            (
                "rc301-02",
                "> [[div_]]\n> [[a_ href=\"/u\"]]k[[/a]]\n> [[/div]]\n> [[a_ href=\"/u\"]]a[[/a]]",
                "<blockquote>[[div_]]<a href=\"/u\">k</a>[[/div]]<a href=\"/u\">a</a></blockquote>",
            ),
            (
                "rc301-08",
                "> [[div]]\n> b\n>\n> [[a_ href=\"/u\"]]k[[/a]]\n> [[/div]]",
                "<blockquote><div><p>b<a href=\"/u\">k</a></p></div></blockquote>",
            ),
            (
                "rc301-14",
                "> p\n> [[a_ href=\"/u\"]]k[[/a]]\n> * i",
                "<blockquote><p>p<a href=\"/u\">k</a>* i</p></blockquote>",
            ),
        ];
        for (name, src, expected) in cases {
            assert_eq!(render_wikidot_allowing_errors(src), expected, "{name}");
        }
    }

    #[test]
    fn wikidot_empty_raw_and_angle_raw_pair_paragraphs() {
        assert_eq!(
            render_wikidot_allowing_errors(
                "@@@@ @<>@\n\n@<>@ @<>@\n\n@@@@ [!-- c --] @@@@"
            ),
            "<p></p><p></p><p></p>"
        );
    }

    #[test]
    fn wikidot_note_scored_ol_with_pipe_table_keeps_lead_paragraph() {
        let html = render_wikidot_allowing_errors(
            "[[note]]\nleadtxt\n[[ol_]][[li]]||a||b||\n[[/li]][[/ol]]\n[[/note]]",
        );
        assert!(
            html.contains("<p>leadtxt</p>"),
            "leadtxt should stay in <p>: {html:?}"
        );
    }

    #[test]
    fn wikidot_unscored_ul_followed_by_block_dissolves_plain_lead() {
        let html = render_wikidot_allowing_errors(
            "lead\n[[ul]][[li]]a[[/li]][[/ul]]\n[[div]]\ntail\n[[/div]]",
        );
        assert!(
            !html.contains("<p>lead"),
            "lead before [[ul]] + [[div]] should dissolve: {html:?}"
        );
    }

    #[test]
    fn wikidot_unscored_explicit_list_with_internal_blank_line_at_eof_keeps_lead_paragraph()
     {
        let html =
            render_wikidot_allowing_errors("p1\n\np2\n[[ul]][[li]]a\n\nb[[/li]][[/ul]]");
        assert!(
            html.contains("<p>p2<br /></p>"),
            "p2 before unscored list with internal blank line should stay in <p>: {html:?}"
        );
    }

    #[test]
    fn wikidot_div_followed_by_scored_explicit_list_drops_lone_break() {
        let html = render_wikidot_allowing_errors(
            "[[div]]\na\n[[/div]]\n[[ul_]][[li]]b[[/li]][[/ul]]",
        );
        assert!(
            !html.contains("</div><br /><ul>") && !html.contains("</div>\n<br />\n<ul>"),
            "lone break between div and scored list should be dropped: {html:?}"
        );
    }

    #[test]
    fn wikidot_refcorr256_scored_explicit_list_in_table_cell_after_prose() {
        assert_eq!(
            render_wikidot(
                "[[table]]\n[[row]][[hcell]]\nhead\n[[ol_]]\n[[li]]x[[/li]]\n[[/ol]]\n[[/hcell]][[/row]]\n[[/table]]",
            ),
            "<table>\n<tr>\n<th>head<ol>\n<li>x</li>\n</ol></th>\n</tr>\n</table>",
        );
        assert_eq!(
            render_wikidot(
                "[[table]]\n[[row]][[cell]]\nline1\nline2\n[[ul_]]\n[[li]]x[[/li]]\n[[/ul]]\n[[/cell]][[/row]]\n[[/table]]",
            ),
            "<table>\n<tr>\n<td>line1<br />\nline2<ul>\n<li>x</li>\n</ul></td>\n</tr>\n</table>",
        );
    }

    #[test]
    fn wikidot_deflist_continued_div_list_keeps_post_div_break_and_eof_scored_span_join()
    {
        let input = ": dt : dd\\\n[[div]]\n* [[a href=\"https://a.test\"]]a[[/a]]\n* [[a_ href=\"https://b.test\"]]b[[/a]]\n[[/div]]\n##red|x##\n[[=]]\nc\n[[/=]]\n\n# [[span]]sp[[/span]]\n# [[span_]]ssp[[/span]]";
        let html = render_wikidot_allowing_errors(input);
        assert_eq!(
            html,
            "<dl>\n<dt>dt</dt>\n<dd>dd</dd>\n</dl>\n<ul>\n<li><a href=\"https://a.test\">a</a></li>\n<li><a href=\"https://b.test\">b</a></li>\n</ul><br />\n<span style=\"color: red\">x</span><br />\n<div style=\"text-align: center;\"><p>c</p></div>\n# <span>sp</span><br />\n# <span>ssp</span>",
        );
    }
}
