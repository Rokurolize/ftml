/*
 * parsing/rule/impls/block/blocks/list/mod.rs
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

mod blank_head;
mod crossed_tail;
mod last_run;
mod parse;
mod row_tail;
mod scored;

#[cfg(all(test, feature = "html"))]
mod tests;

use super::element_source_offset;
use super::prelude::*;
use crate::parsing::rule::impls::block::parser::{
    BlockBodyStart, WikidotStashFollowerChrome,
};
use crate::parsing::{ParagraphSplitKind, ParserWrap, strip_newlines};
use crate::tree::{
    AcceptsPartial, AttributeMap, Container, ContainerType, ListItem, ListType,
    PartialElement, TableType, WIKIDOT_CROSSED_LIST, WIKIDOT_IMPLIED_LIST_MARKER,
    WIKIDOT_LIST_ITEM_BLANK_LINE_MARKER, WIKIDOT_LIST_TAIL_LEAD_SPACE_MARKER,
    WIKIDOT_POST_LIST_BLANK_GAP_MARKER, WikidotBlockCloseKind, WikidotInternalFlags,
};
use std::borrow::Cow;

use self::blank_head::*;
use self::crossed_tail::*;
use self::last_run::wikidot_last_run_is_paragraph;
pub(crate) use self::last_run::wikidot_run_before_list_is_paragraph;
pub(crate) use self::parse::parse_wikidot_implicit_list_block;
use self::parse::*;
pub(crate) use self::row_tail::WikidotListRowTail;
pub(crate) use self::scored::wikidot_li_body_crosses_deflist;
use self::scored::*;

pub const BLOCK_UL: BlockRule = BlockRule {
    kind: BlockKind::ListUnordered,
    name: "block-list-unordered",
    accepts_names: &["ul"],
    accepts_star: false,
    accepts_score: true,
    accepts_newlines_outside_body: true,
    parse_fn: parse_unordered_block,
};

pub const BLOCK_OL: BlockRule = BlockRule {
    kind: BlockKind::ListOrdered,
    name: "block-list-ordered",
    accepts_names: &["ol"],
    accepts_star: false,
    accepts_score: true,
    accepts_newlines_outside_body: true,
    parse_fn: parse_ordered_block,
};

pub const BLOCK_LI: BlockRule = BlockRule {
    kind: BlockKind::ListItem,
    name: "block-list-item",
    accepts_names: &["li"],
    accepts_star: false,
    accepts_score: true,
    accepts_newlines_outside_body: true,
    parse_fn: parse_list_item,
};

fn parse_unordered_block<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    _opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    let block = (&BLOCK_UL, ListType::Bullet);

    parse_list_block(
        block,
        parser,
        name,
        _opener_start,
        flag_star,
        flag_score,
        in_head,
    )
}

fn parse_ordered_block<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    _opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    // Live renders an explicit list by its raw opener spelling: only the exact
    // lowercase `[[ol]]` produces `<ol>`; `[[OL]]`, `[[Ol]]`, and `[[oL]]`
    // produce `<ul>`.
    let list_type = if parser.settings().layout.legacy() && name != "ol" {
        ListType::Bullet
    } else {
        ListType::Numbered
    };
    let block = (&BLOCK_OL, list_type);

    parse_list_block(
        block,
        parser,
        name,
        _opener_start,
        flag_star,
        flag_score,
        in_head,
    )
}

fn parse_list_block<'r, 't>(
    (block_rule, list_type): (&BlockRule, ListType),
    parser: &mut Parser<'r, 't>,
    name: &str,
    _opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    let depth = parser.wikidot_li_pairing_depth();
    parser.set_wikidot_li_pairing_depth(depth + 1);
    let track_collect = parser.settings().layout.legacy();
    if track_collect {
        parser.push_wikidot_li_collect(None);
        // BRIEF-MF65b: enclosing-list kind for the multi-formation
        // escape decision (nested lists push/pop their own kind).
        parser.push_enclosing_list_numbered(list_type == ListType::Numbered);
    }
    let result = parse_list_block_impl(
        (block_rule, list_type),
        parser,
        name,
        _opener_start,
        flag_star,
        flag_score,
        in_head,
    );
    if track_collect {
        parser.pop_wikidot_li_collect();
        parser.pop_enclosing_list_numbered();
    }
    if result.is_err() && depth == 0 {
        parser.wikidot_li_cross_clear();
    }
    parser.set_wikidot_li_pairing_depth(depth);
    if depth == 0
        && result.is_ok()
        && parser.settings().layout.legacy()
        && parser.in_wikidot_heading_line()
    {
        parser.set_in_wikidot_heading_line(false);
        parser.set_in_wikidot_single_line_content(false);
    }
    let mut result = result;
    if parser.settings().layout.legacy()
        && !flag_score
        && name != "ul"
        && name != "ol"
        && let Ok(success) = &mut result
    {
        stamp_wikidot_never_close_list(&mut success.item);
    }
    result
}

/// Text_Wiki writes `<ul>` / `<ol>` tags only for the exact lowercase
/// opener names; any other spelling leaves the list for libtidy to supply,
/// which keeps it open inside an enclosing `[[div]]`. Record that dialect
/// on the list's last item so the div settle pass can close the list where
/// the div closes.
fn stamp_wikidot_never_close_list(elements: &mut Elements<'_>) {
    let slice: &mut [Element<'_>] = match elements {
        Elements::Multiple(elements) => elements,
        Elements::Single(element) => std::slice::from_mut(element),
        Elements::None => &mut [],
    };
    for element in slice {
        if let Element::List {
            items,
            wikidot_explicit_block: true,
            ..
        } = element
            && let Some(crate::tree::ListItem::Elements { attributes, .. }) = items
                .iter_mut()
                .rfind(|item| matches!(item, crate::tree::ListItem::Elements { .. }))
        {
            attributes.insert(
                crate::tree::WIKIDOT_NEVER_CLOSE_LIST_MARKER,
                std::borrow::Cow::Borrowed(""),
            );
        }
    }
}
