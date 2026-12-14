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

mod crossed_tail;
mod parse;
mod scored;

#[cfg(test)]
mod tests;

use super::element_source_offset;
use super::prelude::*;
use crate::parsing::rule::impls::block::parser::{
    BlockBodyStart, WikidotStashFollowerChrome,
};
use crate::parsing::{ParagraphSplitKind, ParserWrap, strip_newlines};
use crate::tree::{
    AcceptsPartial, AttributeMap, Container, ContainerType, ListItem, ListType,
    PartialElement, TableType, WIKIDOT_LIST_ITEM_BLANK_LINE_MARKER,
    WIKIDOT_LIST_TAIL_LEAD_SPACE_MARKER, WIKIDOT_POST_LIST_BLANK_GAP_MARKER,
    WikidotBlockCloseKind,
};
use std::borrow::Cow;

use self::crossed_tail::*;
pub(crate) use self::parse::parse_wikidot_implicit_list_block;
use self::parse::*;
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
    result
}

thread_local! {
    static WIKIDOT_EXPLICIT_LIST_UPPER_STACK: std::cell::RefCell<Vec<bool>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static WIKIDOT_UPPER_LAST_ABSORBED_SCORED: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
    static WIKIDOT_FLATTENED_UPPER_META: std::cell::Cell<(bool, bool, bool)> =
        const { std::cell::Cell::new((false, false, false)) };
}

thread_local! {
    static WIKIDOT_BORROWED_LIST_CLOSERS: std::cell::RefCell<Vec<(usize, bool)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}
